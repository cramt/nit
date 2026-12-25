//! What nit read from a file's syntax, kept on disk between runs (`nit_core::KeptFacts`): one
//! redb file in nit's data folder, keyed by the git blob id of the file's text. The same text
//! is parsed once, whatever branch, worktree or restart reads it next. It is a cache: a file
//! nit can't open, or one written by another build, is thrown away and started again.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use redb::{Database, ReadableDatabase, TableDefinition};

const FACTS: TableDefinition<&[u8], &[u8]> = TableDefinition::new("facts");
const META: TableDefinition<&str, &str> = TableDefinition::new("meta");

/// The file starts again past this size.
// One size limit, no eviction; evict by last use if a reset is ever felt.
const MOST_BYTES: u64 = 512 * 1024 * 1024;
/// How often what was parsed lately is written.
const EVERY: Duration = Duration::from_secs(2);

type Pending = Arc<Mutex<Vec<(Vec<u8>, Vec<u8>)>>>;

pub struct Kept {
    db: Arc<Database>,
    pending: Pending,
}

/// The key of a file's facts: its blob id as git computes it, then the language it was read as.
fn key(source: &[u8], lang: &str) -> Option<Vec<u8>> {
    let id = gix::objs::compute_hash(gix::hash::Kind::Sha1, gix::objs::Kind::Blob, source).ok()?;
    Some([id.as_bytes(), lang.as_bytes()].concat())
}

fn written_by(db: &Database, build: &str) -> bool {
    let known = || {
        let table = db.begin_read().ok()?.open_table(META).ok()?;
        Some(table.get("build").ok()??.value() == build)
    };
    known().unwrap_or(false)
}

fn write(db: &Database, entries: &[(Vec<u8>, Vec<u8>)], build: Option<&str>) -> Option<()> {
    let txn = db.begin_write().ok()?;
    {
        let mut facts = txn.open_table(FACTS).ok()?;
        for (key, value) in entries {
            facts.insert(key.as_slice(), value.as_slice()).ok()?;
        }
        if let Some(build) = build {
            txn.open_table(META).ok()?.insert("build", build).ok()?;
        }
    }
    txn.commit().ok()
}

impl Kept {
    /// The store at `path`, for facts as `build` of nit reads them. `None` when the file can't
    /// be made: nit parses as it did without one.
    #[must_use]
    pub fn open(path: &Path, build: &str) -> Option<Self> {
        if std::fs::metadata(path).is_ok_and(|m| m.len() > MOST_BYTES) {
            let _ = std::fs::remove_file(path);
        }
        let mut db = match Database::create(path) {
            // Another nit has it: that one keeps the facts.
            Err(redb::DatabaseError::DatabaseAlreadyOpen) => return None,
            opened => opened.ok(),
        };
        if !db.as_ref().is_some_and(|db| written_by(db, build)) {
            // Another build's facts, or not a file redb reads: start again.
            drop(db.take());
            let _ = std::fs::remove_file(path);
            db = Database::create(path).ok();
            write(db.as_ref()?, &[], Some(build))?;
        }
        let (db, pending) = (Arc::new(db?), Pending::default());
        let (writer, queue) = (Arc::downgrade(&db), Arc::clone(&pending));
        // One commit for everything parsed in the last moments: a commit per file would wait
        // on the disk hundreds of times while a repository is first read.
        std::thread::spawn(move || loop {
            std::thread::sleep(EVERY);
            let Some(db) = writer.upgrade() else {
                break;
            };
            let entries =
                std::mem::take(&mut *queue.lock().unwrap_or_else(PoisonError::into_inner));
            if !entries.is_empty() {
                let _ = write(&db, &entries, None);
            }
        });
        Some(Self { db, pending })
    }
}

/// Keeps what nit reads from files' syntax at `path` from now on, when the file can be made.
pub fn keep(path: &Path, build: &str) {
    if let Some(kept) = Kept::open(path, build) {
        nit_core::keep_facts(Box::new(kept));
    }
}

impl nit_core::KeptFacts for Kept {
    fn get(&self, source: &[u8], lang: &str) -> Option<Vec<u8>> {
        let key = key(source, lang)?;
        let table = self.db.begin_read().ok()?.open_table(FACTS).ok()?;
        let found = table.get(key.as_slice()).ok()??;
        Some(found.value().to_vec())
    }

    fn put(&self, source: &[u8], lang: &str, facts: &[u8]) {
        if let Some(key) = key(source, lang) {
            let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
            pending.push((key, facts.to_vec()));
        }
    }
}

#[cfg(test)]
mod tests {
    use nit_core::KeptFacts;

    use super::*;

    #[test]
    fn facts_are_found_by_content_after_reopening_and_dropped_by_another_build() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("facts.redb");
        {
            let kept = Kept::open(&path, "1").unwrap();
            assert_eq!(kept.get(b"fn a() {}", "rust"), None);
            write(
                &kept.db,
                &[(key(b"fn a() {}", "rust").unwrap(), b"facts".to_vec())],
                None,
            )
            .unwrap();
            assert_eq!(
                kept.get(b"fn a() {}", "rust").as_deref(),
                Some(&b"facts"[..])
            );
            // The same text read as another language, and other text, are other files.
            assert_eq!(kept.get(b"fn a() {}", "go"), None);
            assert_eq!(kept.get(b"fn b() {}", "rust"), None);
        }
        // git's own id for this text: `printf 'fn a() {}' | git hash-object --stdin`.
        let id =
            gix::hash::ObjectId::from_hex(b"1e7477ee9eebdae2cbf7c01a0cb2c79c289bcef3").unwrap();
        assert_eq!(key(b"fn a() {}", "").unwrap(), id.as_bytes());
        let again = Kept::open(&path, "1").unwrap();
        assert_eq!(
            again.get(b"fn a() {}", "rust").as_deref(),
            Some(&b"facts"[..])
        );
        drop(again);
        let other = Kept::open(&path, "2").unwrap();
        assert_eq!(other.get(b"fn a() {}", "rust"), None);
    }
}
