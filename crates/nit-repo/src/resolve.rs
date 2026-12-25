//! A merge, rebase, cherry-pick or revert that stopped on conflicts: what is in conflict, read
//! from git's index (the base, ours and theirs of every unmerged path, whatever
//! `merge.conflictStyle` is), and the three things nit does about it: write a result and stage
//! it, take one side, and put a path back as it was. nit never commits, continues or aborts.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock};

use nit_core::{merge3, Chunk, Format, Lang, Proposal};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use tokio::io::AsyncWriteExt;

use super::{categories, git};
use nit_app::types::FileCategory;

/// A side is read as text up to this size; past it the file is one to pick a side of.
const MOST_TEXT: usize = 4_000_000;

/// A commit, as a side of the operation or the last change to a file on it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Label {
    /// The branch, where git knows one; empty otherwise.
    pub name: String,
    pub commit: String,
    pub author: String,
    pub subject: String,
}

/// What git is in the middle of. In a rebase "ours" is the branch being rebuilt onto and
/// "theirs" the commit being replayed, so the page names the sides by these labels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Operation {
    /// merge, rebase, cherry-pick or revert.
    pub kind: &'static str,
    pub ours: Label,
    pub theirs: Label,
    /// The commit being brought in, in full: what a saved path belongs to.
    #[serde(skip)]
    pub id: String,
    #[serde(skip)]
    theirs_ref: &'static str,
}

/// A path's entry at one of the index's stages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stage {
    pub mode: String,
    pub id: String,
}

/// A path git left unmerged, with its base, ours and theirs where each exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmerged {
    pub path: String,
    pub stages: [Option<Stage>; 3],
}

impl Unmerged {
    /// What happened to the path, by which sides have it.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self.stages.each_ref().map(Option::is_some) {
            [true, true, true] => "both-modified",
            [false, true, true] => "both-added",
            [true, true, false] => "deleted-by-them",
            [true, false, true] => "deleted-by-us",
            [false, true, false] => "added-by-us",
            [false, false, true] => "added-by-them",
            _ => "both-deleted",
        }
    }
}

/// An unmerged path read for the page.
#[derive(Debug, Default)]
pub struct File {
    /// The merge by lines; `None` when a side is missing, binary or too big to read as text.
    pub chunks: Merged,
    /// For each conflict of `chunks`, what a rule resolves it to ([`wand`]).
    pub rules: Ruled,
    /// The working file as it stands: what a write is checked against.
    pub seen: String,
    /// The last commit that changed the path on each side: ours, theirs.
    pub last: [Option<Label>; 2],
}

/// What to make of a path.
pub enum Take {
    Text(String),
    Ours,
    Theirs,
    Delete,
}

async fn label(root: &Path, args: &[&str]) -> Option<Label> {
    let line = git::out(
        root,
        ["log", "-1", "--format=%h%x00%an%x00%s"].iter().chain(args),
    )
    .await;
    let mut parts = line.split('\0').map(str::to_owned);
    Some(Label {
        name: String::new(),
        commit: parts.next().filter(|c| !c.is_empty())?,
        author: parts.next()?,
        subject: parts.next()?,
    })
}

/// The branch at `commit`, when one points right at it.
async fn branch_at(root: &Path, commit: &str) -> String {
    let args = [
        "name-rev",
        "--name-only",
        "--no-undefined",
        "--refs=refs/heads/*",
        "--refs=refs/remotes/*",
        commit,
    ];
    let name = git::out(root, args).await;
    if name.contains(['~', '^']) {
        return String::new();
    }
    name.trim_start_matches("remotes/").to_owned()
}

async fn git_dir(root: &Path) -> PathBuf {
    PathBuf::from(git::out(root, ["rev-parse", "--absolute-git-dir"]).await)
}

/// The operation git stopped in, if any.
pub async fn operation(root: &Path) -> Option<Operation> {
    let dir = git_dir(root).await;
    let has = |name: &str| dir.join(name).exists();
    let read = |name: String| {
        std::fs::read_to_string(dir.join(name))
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    // A rebase replays with cherry-picks, so it is asked about first.
    let rebase = ["rebase-merge", "rebase-apply"]
        .into_iter()
        .find(|d| has(d));
    let (kind, theirs_ref) = if rebase.is_some() {
        ("rebase", "REBASE_HEAD")
    } else if has("CHERRY_PICK_HEAD") {
        ("cherry-pick", "CHERRY_PICK_HEAD")
    } else if has("REVERT_HEAD") {
        ("revert", "REVERT_HEAD")
    } else if has("MERGE_HEAD") {
        ("merge", "MERGE_HEAD")
    } else {
        return None;
    };
    let mut ours = label(root, &["HEAD"]).await.unwrap_or_default();
    let mut theirs = label(root, &[theirs_ref]).await.unwrap_or_default();
    if let Some(dir) = rebase {
        ours.name = branch_at(root, &read(format!("{dir}/onto"))).await;
        read(format!("{dir}/head-name"))
            .trim_start_matches("refs/heads/")
            .clone_into(&mut theirs.name);
    } else {
        ours.name = git::current_branch(root).await;
        if kind == "merge" {
            theirs.name = branch_at(root, theirs_ref).await;
        }
    }
    let mut id = git::out(root, ["rev-parse", "--verify", "--quiet", theirs_ref]).await;
    if let (true, Some(dir)) = (id.is_empty(), rebase) {
        // `git am` stops with no commit to name: the patch is not one until it applies. The
        // patch's number and the commit it goes onto name the step, so what nit kept of one
        // patch is not taken for the next.
        let (patch, onto) = (read(format!("{dir}/next")), git::head(root).await);
        id = format!("patch {patch} onto {onto}");
    }
    Some(Operation {
        kind,
        ours,
        theirs,
        id,
        theirs_ref,
    })
}

/// Every path the index holds unmerged, in git's order.
pub async fn unmerged(root: &Path) -> Vec<Unmerged> {
    let listed = git::out(root, ["ls-files", "-u", "-z"]).await;
    let mut paths: Vec<Unmerged> = Vec::new();
    // `<mode> <id> <stage>\t<path>`, one per stage a path has.
    for entry in listed.split('\0') {
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let mut meta = meta.split(' ');
        let (Some(mode), Some(id), Some(stage)) = (meta.next(), meta.next(), meta.next()) else {
            continue;
        };
        let Some(slot) = stage.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) else {
            continue;
        };
        if paths.last().is_none_or(|p| p.path != path) {
            paths.push(Unmerged {
                path: path.to_owned(),
                stages: [None, None, None],
            });
        }
        if let Some(stage) = paths.last_mut().and_then(|p| p.stages.get_mut(slot)) {
            *stage = Some(Stage {
                mode: mode.to_owned(),
                id: id.to_owned(),
            });
        }
    }
    paths
}

/// git's mode for a symbolic link: its blob is the path it names, not a file's lines.
const LINK: &str = "120000";

/// A stage as text; `None` when it is binary, too big or a link. A missing stage is empty text.
fn text(root: &Path, stage: Option<&Stage>) -> Option<String> {
    let Some(stage) = stage else {
        return Some(String::new());
    };
    if stage.mode == LINK {
        return None;
    }
    let bytes = git::blob(root, &stage.id)?;
    if bytes.len() > MOST_TEXT || bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// The path's base, ours and theirs, when both sides have it as text.
fn sides(root: &Path, path: &Unmerged) -> Option<[String; 3]> {
    let [base, ours, theirs] = path.stages.each_ref().map(Option::as_ref);
    (ours.is_some() && theirs.is_some()).then_some(())?;
    Some([text(root, base)?, text(root, ours)?, text(root, theirs)?])
}

/// A path's lines merged; `None` when a side is missing, binary or too big to read as text.
type Merged = Option<Arc<Vec<Chunk>>>;
/// For each conflict of a merge, what a rule resolves it to.
type Ruled = Arc<Vec<Option<Proposal>>>;

/// A path's merge, kept by the ids of its three stages: the same three blobs merge the same
/// way, and the page asks for the list again every few seconds while a merge is stopped.
static MERGES: LazyLock<moka::future::Cache<[String; 3], Merged>> = LazyLock::new(|| {
    moka::future::Cache::builder()
        .max_capacity(64_000_000)
        .weigher(|_, merged: &Merged| {
            let chars = merged
                .iter()
                .flat_map(|chunks| chunks.iter())
                .map(|c| match c {
                    Chunk::Same(text) => text.len(),
                    Chunk::Conflict {
                        base, ours, theirs, ..
                    } => base.len() + ours.len() + theirs.len(),
                });
            u32::try_from(chars.sum::<usize>()).unwrap_or(u32::MAX)
        })
        .build()
});

/// What the rules make of a path's conflicts, kept the same way, by its name too: the rules
/// depend on what kind of file it is.
static RULED: LazyLock<moka::future::Cache<(String, [String; 3]), Ruled>> =
    LazyLock::new(|| moka::future::Cache::new(256));

fn ids(path: &Unmerged) -> [String; 3] {
    path.stages
        .each_ref()
        .map(|stage| stage.as_ref().map_or_default(|s| s.id.clone()))
}

/// The path's sides merged by lines, when both sides have it as text.
pub async fn merged(root: &Path, path: &Unmerged) -> Merged {
    let (key, root, path) = (ids(path), root.to_owned(), path.clone());
    let merge = async move {
        let read = move || {
            let [base, ours, theirs] = sides(&root, &path)?;
            Some(Arc::new(merge3(&base, &ours, &theirs)))
        };
        tokio::task::spawn_blocking(read).await.ok().flatten()
    };
    MERGES.get_with(key, merge).await
}

/// What the wand's rules make of each conflict of `chunks`. Worked out when a file is
/// opened, not for the list: it parses the file several times.
async fn ruled(root: &Path, path: &Unmerged, chunks: Arc<Vec<Chunk>>) -> Ruled {
    let (root, owned) = (root.to_owned(), path.clone());
    let rule = async move {
        let read = move || {
            let texts = sides(&root, &owned)?;
            let texts = texts.each_ref().map(String::as_str);
            Some(wand(&owned.path, texts, &chunks, RULES))
        };
        let rules = tokio::task::spawn_blocking(read).await.ok().flatten();
        Arc::new(rules.unwrap_or_default())
    };
    RULED.get_with((path.path.clone(), ids(path)), rule).await
}

async fn seen(root: &Path, path: &str) -> String {
    let Ok(file) = git::safe_path(root, path) else {
        return String::new();
    };
    tokio::fs::read(file)
        .await
        .map_or_default(|bytes| format!("{:x}", Sha1::digest(bytes)))
}

/// One unmerged path, read for the page. A `generated` one is not merged or parsed: a tool
/// writes it, so its lines are nobody's to choose between.
pub async fn file(root: &Path, op: &Operation, path: &Unmerged, generated: bool) -> File {
    let name = path.path.as_str();
    let chunks = if generated {
        None
    } else {
        merged(root, path).await
    };
    let rules = match &chunks {
        Some(chunks) => ruled(root, path, Arc::clone(chunks)).await,
        None => Arc::default(),
    };
    let not = |other: &str| format!("^{other}");
    File {
        chunks,
        rules,
        seen: seen(root, name).await,
        last: [
            label(root, &["HEAD", &not(op.theirs_ref), "--", name]).await,
            label(root, &[op.theirs_ref, &not("HEAD"), "--", name]).await,
        ],
    }
}

/// A path as it was before nit first wrote it: enough to put it back.
#[derive(Serialize, Deserialize)]
struct Saved {
    /// The operation it belongs to ([`Operation::id`]).
    op: String,
    path: String,
    stages: Vec<(u8, Stage)>,
    /// The working file; `None` when there was none.
    file: Option<Vec<u8>>,
    /// For a generated file resolved by taking a side: the working file right after. While
    /// the file is still that, the tool that makes it has not run.
    #[serde(default)]
    taken: Option<String>,
}

/// A path nit resolved in this operation, which it can put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub path: String,
    /// For a generated file a side was taken of: "stale" until the file changes, "unstaged"
    /// once it has and the index does not have the change, "done" after.
    pub made: Option<&'static str>,
}

async fn saved_dir(root: &Path) -> PathBuf {
    git_dir(root).await.join("nit-resolve")
}

fn saved_name(path: &str) -> String {
    format!("{:x}.json", Sha1::digest(path))
}

async fn read_saved(root: &Path, path: &str) -> Option<Saved> {
    let bytes = tokio::fs::read(saved_dir(root).await.join(saved_name(path)))
        .await
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// The paths nit resolved in this operation. Records of an operation that has ended are
/// removed.
pub async fn resolved(root: &Path, op: Option<&Operation>) -> Vec<Resolved> {
    let dir = saved_dir(root).await;
    let Some(op) = op else {
        let _ = tokio::fs::remove_dir_all(dir).await;
        return Vec::new();
    };
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let saved = tokio::fs::read(entry.path()).await.ok();
        match saved.and_then(|b| serde_json::from_slice::<Saved>(&b).ok()) {
            Some(saved) if saved.op == op.id => {
                let made = match &saved.taken {
                    None => None,
                    Some(taken) if *taken == seen(root, &saved.path).await => Some("stale"),
                    Some(_) => {
                        let changed = ["diff", "--name-only", "--", &saved.path];
                        let unstaged = !git::out(root, changed).await.is_empty();
                        Some(if unstaged { "unstaged" } else { "done" })
                    }
                };
                paths.push(Resolved {
                    path: saved.path,
                    made,
                });
            }
            _ => {
                let _ = tokio::fs::remove_file(entry.path()).await;
            }
        }
    }
    paths.sort_by(|a, b| a.path.cmp(&b.path));
    paths
}

use git::write_file as write;

async fn git_ok(root: &Path, args: &[&str]) -> Result<(), String> {
    match git::run(root, args).await {
        Some(o) if o.status.success() => Ok(()),
        Some(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_owned()),
        None => Err("git could not be started.".to_owned()),
    }
}

/// Resolves `path`: writes the result (or takes a side, or deletes) and stages it. `seen` is
/// the working file as the page last read it; a file that changed since is left alone. A side
/// taken of a `generated` file is remembered, so the file is known stale until it is made again.
///
/// # Errors
/// With what to tell the reader, when nothing was written.
pub async fn resolve(
    root: &Path,
    path: &str,
    take: Take,
    seen_before: &str,
    generated: bool,
) -> Result<(), String> {
    let op = operation(root)
        .await
        .ok_or("The merge ended outside nit.")?;
    let entry = unmerged(root)
        .await
        .into_iter()
        .find(|p| p.path == path)
        .ok_or("This file is no longer in conflict.")?;
    let file = git::safe_path(root, path).map_err(|e| e.to_string())?;
    if seen(root, path).await != seen_before {
        return Err("The file changed since it was read. Nothing was written.".to_owned());
    }
    // Asked before anything is kept: a side that isn't there resolves nothing.
    let side = |n: usize, flag: &'static str| {
        let has = entry.stages.get(n).is_some_and(Option::is_some);
        has.then_some(flag)
            .ok_or("That side does not have this file.")
    };
    let link = entry.stages.iter().flatten().any(|s| s.mode == LINK);
    let flag = match take {
        Take::Ours => side(1, "--ours")?,
        Take::Theirs => side(2, "--theirs")?,
        // Written as text, a link's result would go to the file the link names.
        Take::Text(_) if link => return Err("This is a link: take one side of it.".to_owned()),
        Take::Text(_) | Take::Delete => "",
    };
    // Before the first write: what "start over" puts back.
    let record = saved_dir(root).await.join(saved_name(path));
    let save = async |saved: &Saved| {
        let bytes = serde_json::to_vec(saved).map_err(|e| e.to_string())?;
        write(&record, &bytes).await.map_err(|e| e.to_string())
    };
    let first = read_saved(root, path).await.is_none_or(|s| s.op != op.id);
    if first {
        let saved = Saved {
            op: op.id,
            path: path.to_owned(),
            stages: (1..)
                .zip(entry.stages.clone())
                .filter_map(|(n, stage)| Some((n, stage?)))
                .collect(),
            file: tokio::fs::read(&file).await.ok(),
            taken: None,
        };
        save(&saved).await?;
    }
    let (a_side, delete) = (!flag.is_empty(), matches!(take, Take::Delete));
    let written = match take {
        Take::Text(text) => write(&file, text.as_bytes())
            .await
            .map_err(|e| e.to_string()),
        Take::Ours | Take::Theirs => git_ok(root, &["checkout", flag, "--", path]).await,
        Take::Delete => git_ok(root, &["rm", "-q", "--", path]).await,
    };
    if let Err(why) = written {
        // Nothing was written: a record made just now has nothing to put back.
        if first {
            let _ = tokio::fs::remove_file(&record).await;
        }
        return Err(why);
    }
    if delete {
        return Ok(());
    }
    git_ok(root, &["add", "--", path]).await?;
    if let Some(mut saved) = read_saved(root, path).await.filter(|_| generated && a_side) {
        saved.taken = Some(seen(root, path).await);
        save(&saved).await?;
    }
    Ok(())
}

/// Stages `path` as it is now: for a generated file made again after nit resolved it.
///
/// # Errors
/// With what to tell the reader, when nothing was staged.
pub async fn stage(root: &Path, path: &str) -> Result<(), String> {
    let op = operation(root)
        .await
        .ok_or("The merge ended outside nit.")?;
    read_saved(root, path)
        .await
        .filter(|s| s.op == op.id)
        .ok_or("nit did not resolve this file.")?;
    git::safe_path(root, path).map_err(|e| e.to_string())?;
    git_ok(root, &["add", "--", path]).await
}

/// Starts merging `base` into the branch checked out, stopped before its commit: with
/// conflicts where git stops on its own, and without them too, so the commit stays the
/// reader's. Only from a clean checkout on a branch, so `git merge --abort` puts back
/// everything there was.
///
/// # Errors
/// With what to tell the reader, when no merge was started.
pub async fn start_merge(root: &Path, base: &str) -> Result<(), String> {
    if operation(root).await.is_some() {
        return Err("git is already in the middle of a merge or rebase here.".into());
    }
    if git::out(root, ["symbolic-ref", "-q", "HEAD"])
        .await
        .is_empty()
    {
        return Err("No branch is checked out here. Check one out, then merge.".into());
    }
    let changed = git::out(root, ["status", "--porcelain", "--untracked-files=no"]).await;
    if !changed.is_empty() {
        return Err(
            "This checkout has changes that aren't committed. Commit or stash them, then merge."
                .into(),
        );
    }
    let out = git::run(root, ["merge", "--no-commit", "--no-ff", base])
        .await
        .ok_or("git could not be started.")?;
    // git exits with an error when it stops on conflicts: the merge under way is what tells.
    if operation(root).await.is_some() {
        return Ok(());
    }
    let said = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    Err(match (out.status.success(), said(&out.stderr)) {
        (true, _) => format!("Nothing to merge: the branch already has {base}."),
        (false, why) if why.is_empty() => said(&out.stdout),
        (false, why) => why,
    })
}

/// Ends the merge under way and puts the checkout back as it was before it (`git merge --abort`).
///
/// # Errors
/// With what to tell the reader, when the merge goes on.
pub async fn abort_merge(root: &Path) -> Result<(), String> {
    match operation(root).await {
        Some(op) if op.kind == "merge" => git_ok(root, &["merge", "--abort"]).await,
        Some(_) => Err("This is not a merge: end it from the terminal.".into()),
        None => Err("The merge ended outside nit.".into()),
    }
}

/// Puts `path` back as it was before nit first wrote it: its stages and its working file.
///
/// # Errors
/// With what to tell the reader, when nothing was changed.
pub async fn start_over(root: &Path, path: &str) -> Result<(), String> {
    let op = operation(root)
        .await
        .ok_or("The merge ended outside nit.")?;
    let saved = read_saved(root, path)
        .await
        .filter(|s| s.op == op.id)
        .ok_or("nit has no earlier state of this file.")?;
    let file = git::safe_path(root, path).map_err(|e| e.to_string())?;
    // The path out of the index, then each stage back in.
    let none = "0".repeat(saved.stages.first().map_or(40, |(_, s)| s.id.len()));
    let mut input = format!("0 {none}\t{path}\0");
    for (n, stage) in &saved.stages {
        let _ = write!(input, "{} {} {n}\t{path}\0", stage.mode, stage.id);
    }
    let mut child = crate::git::command(root)
        .args(["update-index", "-z", "--index-info"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
    }
    if !child.wait().await.is_ok_and(|s| s.success()) {
        return Err("git could not put the file's sides back.".to_owned());
    }
    match &saved.file {
        Some(bytes) => write(&file, bytes).await.map_err(|e| e.to_string())?,
        None => {
            let _ = tokio::fs::remove_file(&file).await;
        }
    }
    let _ = tokio::fs::remove_file(saved_dir(root).await.join(saved_name(path))).await;
    Ok(())
}

/// What is wrong with a result, as code can tell.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Checks {
    /// The first line that does not parse, when both sides did.
    pub syntax: Option<u32>,
    /// Names the result declares more often in one scope than either side did.
    pub duplicates: Vec<String>,
}

/// How often each name is declared in each scope: (the holder's name, the name, its kind).
fn declared(source: &str, lang: Lang) -> HashMap<(String, String, &'static str), usize> {
    let symbols = nit_core::analyze(source, lang).map_or_default(|a| a.definitions);
    let mut counts = HashMap::new();
    for (i, symbol) in symbols.iter().enumerate() {
        // Ordered outer before inner: the nearest one before it that holds it.
        let holder = symbols.iter().take(i).rev().find(|o| {
            (o.line, o.end_line) != (symbol.line, symbol.end_line)
                && o.line <= symbol.line
                && symbol.end_line <= o.end_line
        });
        let scope = holder.map_or_default(|h| h.name.clone());
        *counts
            .entry((scope, symbol.name.clone(), symbol.kind))
            .or_default() += 1;
    }
    counts
}

/// Checks `result` for `path` against the two sides it was made from.
#[must_use]
pub fn check(root: &Path, path: &Unmerged, result: &str) -> Checks {
    let [_, ours, theirs] = path.stages.each_ref().map(Option::as_ref);
    let sides: Vec<String> = [ours, theirs]
        .into_iter()
        .flatten()
        .filter_map(|stage| text(root, Some(stage)))
        .collect();
    let sides: Vec<&str> = sides.iter().map(String::as_str).collect();
    Lang::from_path(&path.path).map_or_default(|lang| check_text(lang, &sides, result))
}

fn check_text(lang: Lang, sides: &[&str], result: &str) -> Checks {
    Sides::read(lang, sides).check(result)
}

/// The two sides a result is checked against, read once: a file's results are many.
struct Sides {
    lang: Lang,
    /// Whether both parse: a result that doesn't is the result's fault only then.
    parse: bool,
    declared: Vec<HashMap<(String, String, &'static str), usize>>,
}

impl Sides {
    fn read(lang: Lang, sides: &[&str]) -> Self {
        let parses = |source: &&str| matches!(nit_core::syntax_error(source, lang), Ok(None));
        Self {
            lang,
            parse: sides.iter().all(parses),
            declared: sides.iter().map(|s| declared(s, lang)).collect(),
        }
    }

    fn check(&self, result: &str) -> Checks {
        let syntax = self
            .parse
            .then(|| nit_core::syntax_error(result, self.lang).ok().flatten())
            .flatten();
        let mut duplicates: Vec<String> = declared(result, self.lang)
            .into_iter()
            .filter(|(key, count)| {
                let had = |b: &HashMap<_, usize>| b.get(key).copied().unwrap_or(0);
                *count > 1 && self.declared.iter().all(|b| had(b) < *count)
            })
            .map(|((_, name, _), _)| name)
            .collect();
        duplicates.sort();
        Checks { syntax, duplicates }
    }
}

/// The rules the wand may use. One joins this list when its results on real merges
/// (`measure_the_wand_on_a_repositorys_merges`) match what people committed.
const RULES: &[&str] = &["same", "reformat", "apart", "entries"];

/// How a file's past merges went, where both sides had changed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Remade {
    /// The merges looked at: the last few that changed the file on both sides.
    pub merges: usize,
    /// How many of them committed lines that neither side nor their base had.
    pub novel: usize,
}

/// Kept by the repository, the path and HEAD: history behind HEAD doesn't change.
static REMADE: LazyLock<moka::future::Cache<(PathBuf, String, String), Option<Remade>>> =
    LazyLock::new(|| moka::future::Cache::new(512));

/// The merges looked at, at most; a file needs this many of them to be said anything about.
const MOST_MERGES: &str = "12";
const FEWEST_MERGES: usize = 5;

/// Whether `path` looks made by a tool, from its own history: in at least four of five of its
/// last merges the committed file had lines that were in neither side, so merging its text
/// has not been what produced it. `None` when its history doesn't say that. A guess for the
/// reader to confirm, never acted on by itself.
pub async fn remade(root: &Path, path: &str) -> Option<Remade> {
    let key = (root.to_owned(), path.to_owned(), git::head(root).await);
    let (root, path) = (root.to_owned(), path.to_owned());
    let look = async move {
        // With a path, git lists a merge only when the file differs from both its parents.
        let args = [
            "log",
            "--merges",
            "-n",
            MOST_MERGES,
            "--format=%H",
            "--",
            &path,
        ];
        let merges = git::out(&root, args).await;
        let mut seen = Remade {
            merges: 0,
            novel: 0,
        };
        for merge in merges.lines() {
            let (ours, theirs) = (format!("{merge}^1"), format!("{merge}^2"));
            let base = git::out(&root, ["merge-base", &ours, &theirs]).await;
            let base = base.lines().next().map(str::to_owned);
            let (root, path, merge) = (root.clone(), path.clone(), merge.to_owned());
            // Four files read from git's store and compared: off the threads that answer
            // requests, which a large file would hold.
            let novel = tokio::task::spawn_blocking(move || {
                let read = |rev: &str| {
                    let blob = git::blob(&root, &format!("{rev}:{path}"));
                    blob.and_then(|bytes| String::from_utf8(bytes).ok())
                };
                let (ours, theirs, done) = (read(&ours)?, read(&theirs)?, read(&merge)?);
                let base = base.as_deref().and_then(read).unwrap_or_default();
                let sides = base.lines().chain(ours.lines()).chain(theirs.lines());
                let known: std::collections::HashSet<&str> = sides.collect();
                let new = |line: &str| !line.trim().is_empty() && !known.contains(line);
                Some(done.lines().any(new))
            });
            let Some(novel) = novel.await.ok().flatten() else {
                continue;
            };
            seen.merges += 1;
            seen.novel += usize::from(novel);
        }
        (seen.merges >= FEWEST_MERGES && seen.novel * 5 >= seen.merges * 4).then_some(seen)
    };
    REMADE.get_with(key, look).await
}

/// Whether a file a tool writes is one to make again. A gettext catalog is not: a tool
/// extracts its messages, but people write its translations, so it is merged by message.
#[must_use]
pub fn made_again(path: &str) -> bool {
    Format::from_path(path) != Some(Format::Po)
}

/// The file with every conflict as ours, but for conflict `n` as `text`.
fn with(chunks: &[Chunk], n: usize, text: &str) -> String {
    let mut at = 0;
    let parts = chunks.iter().map(|chunk| match chunk {
        Chunk::Same(same) => same.as_str(),
        Chunk::Conflict { ours, .. } => {
            at += 1;
            if at - 1 == n {
                text
            } else {
                ours.as_str()
            }
        }
    });
    parts.collect()
}

/// For each conflict of `chunks`, in order, what a rule resolves it to. A rule's result counts
/// only when all three versions parse and the file with it in place still does and declares
/// nothing twice. A file nit reads as entries (JSON, Markdown) is merged by key instead; any
/// other file without a grammar has no rules.
#[must_use]
pub fn wand(
    path: &str,
    [base, ours, theirs]: [&str; 3],
    chunks: &[Chunk],
    rules: &[&str],
) -> Vec<Option<Proposal>> {
    let conflicts = chunks
        .iter()
        .filter(|c| matches!(c, Chunk::Conflict { .. }));
    let none = || conflicts.clone().map(|_| None).collect();
    // A file a tool writes is made again, never merged: no rule has a say in it.
    if categories::category_by_path(path) == Some(FileCategory::Generated) && made_again(path) {
        return none();
    }
    let Some(lang) = Lang::from_path(path) else {
        return by_entries(path, [base, ours, theirs], chunks, rules).unwrap_or_else(none);
    };
    let parses = |source: &str| matches!(nit_core::syntax_error(source, lang), Ok(None));
    if !parses(base) || !parses(&with(chunks, usize::MAX, "")) {
        return none();
    }
    let sides = Sides::read(lang, &[ours, theirs]);
    if !sides.parse {
        return none();
    }
    conflicts
        .enumerate()
        .map(|(n, chunk)| {
            let Chunk::Conflict {
                base: b,
                ours: o,
                theirs: t,
                ..
            } = chunk
            else {
                return None;
            };
            nit_core::propose(b, o, t, lang)
                .filter(|p| rules.contains(&p.rule))
                .filter(|p| sides.check(&with(chunks, n, &p.text)) == Checks::default())
        })
        .collect()
}

/// [`wand`] for a file of entries: each conflict that is whole entries on every side, merged
/// by key. Counts only when the file with it in place is still a file of its format.
fn by_entries(
    path: &str,
    texts: [&str; 3],
    chunks: &[Chunk],
    rules: &[&str],
) -> Option<Vec<Option<Proposal>>> {
    let format = Format::from_path(path).filter(|_| rules.contains(&"entries"))?;
    if texts.iter().any(|t| format.broken(t)) || format.broken(&with(chunks, usize::MAX, "")) {
        return None;
    }
    let [base, ours, theirs] = texts.map(|t| format.entries(t).ok());
    let files = [&base?, &ours?, &theirs?];
    let conflicts = chunks.iter().filter_map(|chunk| match chunk {
        Chunk::Conflict {
            base,
            ours,
            theirs,
            lines,
        } => Some(([base.as_str(), ours, theirs], *lines)),
        Chunk::Same(_) => None,
    });
    let proposals = conflicts.enumerate().map(|(n, (texts, lines))| {
        let text = nit_core::merge_entries(format, files, lines, texts)?;
        (!format.broken(&with(chunks, n, &text))).then_some(Proposal {
            rule: "entries",
            text,
        })
    });
    Some(proposals.collect())
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;
    use nit_app::conf::Files;

    fn git(dir: &Path, args: &[&str]) -> bool {
        Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap()
            .status
            .success()
    }

    /// A merge of `side` into `main` stopped on two paths: `a.rs` changed both ways, and
    /// `gone.txt` changed on main and deleted on the side.
    fn conflicted() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        assert!(git(root, &["init", "-q", "-b", "main"]));
        // nit's own `git merge` needs a name too, and the machine may have none.
        git(root, &["config", "user.name", "t"]);
        git(root, &["config", "user.email", "t@t"]);
        write("a.rs", "fn a() {}\nfn b() -> u8 {\n    1\n}\nfn c() {}\n");
        write("gone.txt", "one\n");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "base"]);
        git(root, &["checkout", "-qb", "side"]);
        write("a.rs", "fn a() {}\nfn b() -> u8 {\n    3\n}\nfn c() {}\n");
        git(root, &["rm", "-q", "gone.txt"]);
        git(root, &["commit", "-qam", "theirs: three"]);
        git(root, &["checkout", "-q", "main"]);
        write("a.rs", "fn a() {}\nfn b() -> u8 {\n    2\n}\nfn c() {}\n");
        write("gone.txt", "two\n");
        git(root, &["commit", "-qam", "ours: two"]);
        assert!(!git(root, &["merge", "-q", "side"]), "the merge conflicts");
        dir
    }

    #[tokio::test]
    async fn a_merge_starts_stopped_before_its_commit_and_aborts_to_how_it_was() {
        let dir = conflicted();
        let root = dir.path();
        // Already in a merge: no second one.
        assert!(start_merge(root, "side").await.is_err());
        abort_merge(root).await.unwrap();
        assert!(operation(root).await.is_none());
        assert!(abort_merge(root).await.is_err());
        let head = git::out(root, ["rev-parse", "HEAD"]).await;
        let clean = || git::out(root, ["status", "--porcelain"]);

        // Changes not committed: nothing is started, and they stay.
        std::fs::write(root.join("a.rs"), "mine\n").unwrap();
        assert!(start_merge(root, "side")
            .await
            .unwrap_err()
            .contains("aren't committed"));
        assert!(operation(root).await.is_none());
        assert_eq!(
            std::fs::read_to_string(root.join("a.rs")).unwrap(),
            "mine\n"
        );
        git(root, &["checkout", "-q", "a.rs"]);

        // With conflicts it stops where git does, and aborting puts everything back.
        start_merge(root, "side").await.unwrap();
        assert_eq!(operation(root).await.unwrap().kind, "merge");
        assert_eq!(unmerged(root).await.len(), 2);
        abort_merge(root).await.unwrap();
        assert_eq!(clean().await, "");
        assert_eq!(git::out(root, ["rev-parse", "HEAD"]).await, head);

        // Without conflicts it still stops before the commit: that one is the reader's.
        git(root, &["checkout", "-qb", "apart", "main~1"]);
        std::fs::write(root.join("new.txt"), "new\n").unwrap();
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "apart"]);
        git(root, &["checkout", "-q", "main"]);
        start_merge(root, "apart").await.unwrap();
        assert!(operation(root).await.is_some());
        assert_eq!(git::out(root, ["rev-parse", "HEAD"]).await, head);
        abort_merge(root).await.unwrap();
        assert_eq!(clean().await, "");

        // Nothing new on the base, and no branch checked out: said, not started.
        assert!(start_merge(root, "main~1")
            .await
            .unwrap_err()
            .starts_with("Nothing to merge"));
        git(root, &["checkout", "-q", "--detach"]);
        assert!(start_merge(root, "side")
            .await
            .unwrap_err()
            .contains("No branch"));
    }

    #[tokio::test]
    async fn a_stopped_merge_is_read_resolved_and_put_back() {
        let dir = conflicted();
        let root = dir.path();
        let op = operation(root).await.unwrap();
        assert_eq!(
            (op.kind, op.ours.name.as_str(), op.theirs.name.as_str()),
            ("merge", "main", "side")
        );
        assert_eq!(op.theirs.subject, "theirs: three");

        let paths = unmerged(root).await;
        let kinds: Vec<_> = paths.iter().map(|p| (p.path.as_str(), p.kind())).collect();
        assert_eq!(
            kinds,
            [("a.rs", "both-modified"), ("gone.txt", "deleted-by-them")]
        );
        let a = file(root, &op, &paths[0], false).await;
        let conflict = Chunk::Conflict {
            base: "    1\n".into(),
            ours: "    2\n".into(),
            theirs: "    3\n".into(),
            lines: [3, 3, 3],
        };
        assert_eq!(a.chunks.as_ref().map(|c| &c[1]), Some(&conflict));
        assert_eq!(
            a.last.map(|l| l.map(|l| l.subject)),
            [Some("ours: two".into()), Some("theirs: three".into())]
        );
        assert!(file(root, &op, &paths[1], false).await.chunks.is_none());

        // A result with a marker left does not parse; two declarations of one name are named.
        let marked = "fn a() {}\n<<<<<<< HEAD\nfn c() {}\n";
        assert_eq!(check(root, &paths[0], marked).syntax, Some(2));
        let twice = "fn a() {}\nfn b() -> u8 {\n    2\n}\nfn b() -> u8 {\n    3\n}\nfn c() {}\n";
        assert_eq!(check(root, &paths[0], twice).duplicates, ["b"]);

        // A file that changed since it was read is left alone.
        let result = "fn a() {}\nfn b() -> u8 {\n    5\n}\nfn c() {}\n";
        let stale = resolve(root, "a.rs", Take::Text(result.into()), "old", false).await;
        assert!(stale.is_err());
        let before = std::fs::read_to_string(root.join("a.rs")).unwrap();
        assert!(before.contains("<<<<<<<"));

        resolve(root, "a.rs", Take::Text(result.into()), &a.seen, false)
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.rs")).unwrap(), result);
        let left: Vec<_> = unmerged(root).await.into_iter().map(|p| p.path).collect();
        assert_eq!(left, ["gone.txt"]);
        let by_nit = resolved(root, Some(&op)).await;
        let by_nit: Vec<_> = by_nit.iter().map(|r| (r.path.as_str(), r.made)).collect();
        assert_eq!(by_nit, [("a.rs", None)]);

        // Put back: in conflict again, with the file git left.
        start_over(root, "a.rs").await.unwrap();
        assert_eq!(unmerged(root).await, paths);
        assert_eq!(std::fs::read_to_string(root.join("a.rs")).unwrap(), before);
        assert_eq!(resolved(root, Some(&op)).await, []);

        // One side, and a delete.
        let seen_gone = seen(root, "gone.txt").await;
        resolve(root, "a.rs", Take::Theirs, &a.seen, false)
            .await
            .unwrap();
        assert!(std::fs::read_to_string(root.join("a.rs"))
            .unwrap()
            .contains("    3\n"));
        assert!(resolve(root, "gone.txt", Take::Theirs, &seen_gone, false)
            .await
            .is_err());
        // A side that isn't there resolved nothing: nit has nothing of that path to put back.
        let by_nit = resolved(root, Some(&op)).await;
        let by_nit: Vec<_> = by_nit.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(by_nit, ["a.rs"]);
        resolve(root, "gone.txt", Take::Delete, &seen_gone, false)
            .await
            .unwrap();
        assert!(!root.join("gone.txt").exists());
        assert_eq!(unmerged(root).await, []);
        // The merge is still for the reader to finish.
        assert!(operation(root).await.is_some());
    }

    /// `git am -3` stops on a conflict with no commit that names the patch: each step still
    /// has an identity of its own, so a record kept of one patch isn't used for the next.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_in_conflict_takes_a_side_and_its_target_is_never_written() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let link = |to: &str| {
            let _ = std::fs::remove_file(root.join("l"));
            symlink(to, root.join("l")).unwrap();
        };
        assert!(git(root, &["init", "-q", "-b", "main"]));
        for name in ["a", "b", "c"] {
            std::fs::write(root.join(name), format!("{name}\n")).unwrap();
        }
        link("a");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "base"]);
        git(root, &["checkout", "-qb", "side"]);
        link("c");
        git(root, &["commit", "-qam", "theirs"]);
        git(root, &["checkout", "-q", "main"]);
        link("b");
        git(root, &["commit", "-qam", "ours"]);
        assert!(!git(root, &["merge", "-q", "side"]), "the merge conflicts");

        let op = operation(root).await.unwrap();
        let paths = unmerged(root).await;
        let l = paths.iter().find(|p| p.path == "l").unwrap();
        let read = file(root, &op, l, false).await;
        assert!(read.chunks.is_none());
        let wrote = resolve(root, "l", Take::Text("x\n".into()), &read.seen, false).await;
        assert!(wrote.is_err());
        for name in ["a", "b", "c"] {
            let text = std::fs::read_to_string(root.join(name)).unwrap();
            assert_eq!(text, format!("{name}\n"));
        }
        resolve(root, "l", Take::Theirs, &read.seen, false)
            .await
            .unwrap();
        assert_eq!(std::fs::read_link(root.join("l")).unwrap(), Path::new("c"));
    }

    #[tokio::test]
    async fn a_stopped_git_am_names_its_step() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        let root = root.as_path();
        let write = |text: &str| std::fs::write(root.join("a.txt"), text).unwrap();
        assert!(git(root, &["init", "-q", "-b", "main"]));
        write("one\n");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "base"]);
        git(root, &["checkout", "-qb", "side"]);
        write("theirs\n");
        git(root, &["commit", "-qam", "theirs"]);
        let patches = dir.path().to_str().unwrap();
        assert!(git(root, &["format-patch", "-q", "-1", "-o", patches]));
        git(root, &["checkout", "-q", "main"]);
        write("ours\n");
        git(root, &["commit", "-qam", "ours"]);
        let patch = dir.path().join("0001-theirs.patch");
        assert!(
            !git(root, &["am", "-3", patch.to_str().unwrap()]),
            "the patch conflicts"
        );

        let op = operation(root).await.unwrap();
        let head = git::head(root).await;
        assert_eq!(op.id, format!("patch 1 onto {head}"));
        assert_eq!(unmerged(root).await.len(), 1);
    }

    /// A path is a file's name to git, never a pattern: `[id]` in a route's folder must not
    /// reach the files of `i` and `d` beside it.
    #[tokio::test]
    async fn a_path_with_brackets_is_resolved_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |name: &str, text: &str| {
            let file = root.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
        let (route, beside) = ("app/[id]/page.txt", "app/i/page.txt");
        assert!(git(root, &["init", "-q", "-b", "main"]));
        write(route, "base\n");
        write(beside, "beside\n");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "base"]);
        git(root, &["checkout", "-qb", "side"]);
        write(route, "theirs\n");
        git(root, &["commit", "-qam", "theirs"]);
        git(root, &["checkout", "-q", "main"]);
        write(route, "ours\n");
        git(root, &["commit", "-qam", "ours"]);
        assert!(!git(root, &["merge", "-q", "side"]), "the merge conflicts");
        // Your own edit to the file beside it, not staged.
        write(beside, "mine\n");

        let seen_route = seen(root, route).await;
        resolve(root, route, Take::Ours, &seen_route, false)
            .await
            .unwrap();
        assert_eq!(read(route), "ours\n");
        assert_eq!(
            read(beside),
            "mine\n",
            "the file beside it is not checked out"
        );
        let staged = git::out(root, ["diff", "--cached", "--name-only"]).await;
        assert!(!staged.contains(beside), "nor staged: {staged}");
        start_over(root, route).await.unwrap();
        let seen_route = seen(root, route).await;
        resolve(root, route, Take::Delete, &seen_route, false)
            .await
            .unwrap();
        assert!(!root.join(route).exists());
        assert_eq!(read(beside), "mine\n", "nor removed");
    }

    /// A file a tool writes is not merged: a side is taken, and it is stale until made again.
    #[tokio::test]
    async fn a_generated_file_takes_a_side_and_is_stale_until_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let name = "package-lock.json";
        let lock = |hash: &str| {
            std::fs::write(root.join(name), format!("{{\n  \"hash\": \"{hash}\"\n}}\n")).unwrap();
        };
        assert!(git(root, &["init", "-q", "-b", "main"]));
        lock("base");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "base"]);
        git(root, &["checkout", "-qb", "side"]);
        lock("theirs");
        git(root, &["commit", "-qam", "theirs"]);
        git(root, &["checkout", "-q", "main"]);
        lock("ours");
        git(root, &["commit", "-qam", "ours"]);
        assert!(!git(root, &["merge", "-q", "side"]), "the merge conflicts");
        let op = operation(root).await.unwrap();
        let paths = unmerged(root).await;

        // The review's own answer for what a tool writes, and nothing of it is merged.
        let kinds = categories::categorize(root, &[name.to_owned()], &Files::default()).await;
        assert_eq!(kinds.get(name), Some(&FileCategory::Generated));
        let read = file(root, &op, &paths[0], true).await;
        assert!(read.chunks.is_none() && read.rules.is_empty());
        let conflicted = std::fs::read(root.join(name)).unwrap();

        resolve(root, name, Take::Theirs, &read.seen, true)
            .await
            .unwrap();
        let made = async || {
            let by_nit = resolved(root, Some(&op)).await;
            by_nit.into_iter().map(|r| r.made).collect::<Vec<_>>()
        };
        assert_eq!(made().await, [Some("stale")]);
        // The tool ran: the file is new, and the index does not have it yet.
        lock("made again");
        assert_eq!(made().await, [Some("unstaged")]);
        stage(root, name).await.unwrap();
        assert_eq!(made().await, [Some("done")]);
        assert_eq!(
            git::out(root, ["status", "--porcelain"]).await,
            "M  package-lock.json"
        );
        // Only what nit resolved is nit's to stage.
        assert!(stage(root, "other.txt").await.is_err());

        // And still nit's to put back.
        start_over(root, name).await.unwrap();
        assert_eq!(unmerged(root).await, paths);
        assert_eq!(std::fs::read(root.join(name)).unwrap(), conflicted);
    }

    #[tokio::test]
    async fn a_file_whose_merges_are_never_its_two_sides_looks_made_by_a_tool() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        assert!(git(root, &["init", "-q", "-b", "main"]));
        write("made.json", "0\n");
        write("notes.txt", "start\n");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "base"]);
        // Five merges, both sides changing both files each time. The first file is written
        // anew in every merge; the second is always both sides' lines.
        let mut notes = String::from("start\n");
        for n in 1..=5 {
            git(root, &["checkout", "-qb", &format!("side{n}")]);
            write("made.json", &format!("side {n}\n"));
            write("notes.txt", &format!("{notes}side {n}\n"));
            git(root, &["commit", "-qam", "side"]);
            git(root, &["checkout", "-q", "main"]);
            write("made.json", &format!("main {n}\n"));
            write("notes.txt", &format!("{notes}main {n}\n"));
            git(root, &["commit", "-qam", "main"]);
            assert!(!git(root, &["merge", "-q", &format!("side{n}")]));
            notes = format!("{notes}main {n}\nside {n}\n");
            write("made.json", &format!("made again {n}\n"));
            write("notes.txt", &notes);
            git(root, &["commit", "-qam", "merge"]);
        }
        let made = Remade {
            merges: 5,
            novel: 5,
        };
        assert_eq!(remade(root, "made.json").await, Some(made));
        assert_eq!(remade(root, "notes.txt").await, None);
        // Too few merges say nothing.
        assert_eq!(remade(root, "absent.json").await, None);
    }

    /// The grammar nit reads SQL with cannot parse a PL/pgSQL loop, so it could not say these
    /// versions are sound. PostgreSQL's parser can, and the rules follow.
    #[test]
    fn a_sql_file_with_a_plpgsql_body_gets_rules() {
        let body = "CREATE FUNCTION f() RETURNS INT LANGUAGE plpgsql AS $$\nDECLARE\n  r RECORD;\nBEGIN\n  FOR r IN SELECT * FROM t LOOP\n    RETURN 1;\n  END LOOP;\n  RETURN 0;\nEND;\n$$;\n";
        let file = |table: &str| format!("{table}\n{body}");
        let base = file("CREATE TABLE t (id INT, n INT);");
        // One side laid the table out again; the other changed a type.
        let ours = file("CREATE TABLE t (\n  id INT,\n  n INT\n);");
        let theirs = file("CREATE TABLE t (id INT, n BIGINT);");
        let chunks = merge3(&base, &ours, &theirs);
        let rules = wand("migrations/1.sql", [&base, &ours, &theirs], &chunks, RULES);
        let rules: Vec<_> = rules
            .iter()
            .flatten()
            .map(|p| (p.rule, p.text.as_str()))
            .collect();
        assert_eq!(
            rules,
            [("reformat", "CREATE TABLE t (id INT, n BIGINT);\n")]
        );
    }

    /// What the merge's author left between the lines around a conflict, when those lines can
    /// be found once in the committed file.
    fn committed_for<'a>(committed: &'a str, chunks: &[Chunk], at: usize) -> Option<&'a str> {
        let edge = |chunk: Option<&Chunk>, last: bool| match chunk {
            None => Some(String::new()),
            Some(Chunk::Same(text)) => {
                let lines: Vec<&str> = text.split_inclusive('\n').collect();
                let take = lines.len().min(3);
                let kept = if last {
                    &lines[lines.len() - take..]
                } else {
                    &lines[..take]
                };
                Some(kept.concat())
            }
            Some(Chunk::Conflict { .. }) => None,
        };
        let before = edge(at.checked_sub(1).and_then(|i| chunks.get(i)), true)?;
        let after = edge(chunks.get(at + 1), false)?;
        let start = if before.is_empty() {
            0
        } else {
            let mut found = committed.match_indices(&before);
            let (first, more) = (found.next()?, found.next());
            more.is_none().then_some(first.0 + before.len())?
        };
        let rest = committed.get(start..)?;
        let end = if after.is_empty() {
            rest.len()
        } else {
            rest.find(&after)?
        };
        rest.get(..end)
    }

    /// Whether a rule's `text` is what was committed: the `region` between the lines around the
    /// conflict, space aside. Entries match when the committed `file` has each of their lines,
    /// wherever: files of entries get sorted, and a comma after a pair depends on what follows.
    fn same(rule: &str, region: &str, file: &str, text: &str) -> bool {
        let spaceless = |text: &str| text.split_whitespace().collect::<String>();
        let lines = |text: &str| -> Vec<String> {
            let bare = |l: &str| spaceless(l).trim_end_matches(',').to_owned();
            text.lines().map(bare).filter(|l| !l.is_empty()).collect()
        };
        let has: std::collections::HashSet<String> = lines(file).into_iter().collect();
        spaceless(region) == spaceless(text)
            || (rule == "entries" && lines(text).iter().all(|l| has.contains(l)))
    }

    /// What the rules did on some merges. A row is: applied, matched, did not match, could not
    /// tell.
    #[derive(Default)]
    struct Tally {
        conflicted: usize,
        conflicts: usize,
        readable: usize,
        by_rule: std::collections::BTreeMap<&'static str, [usize; 4]>,
        /// By rule and file name: a file made by a command shows here as misses.
        by_file: std::collections::BTreeMap<String, [usize; 4]>,
        /// The results that did not match, when they are asked for.
        missed: String,
    }

    impl Tally {
        fn add(mut self, other: Self) -> Self {
            self.conflicted += other.conflicted;
            self.conflicts += other.conflicts;
            self.readable += other.readable;
            for (rule, row) in other.by_rule {
                let mine = self.by_rule.entry(rule).or_default();
                (0..4).for_each(|i| mine[i] += row[i]);
            }
            for (file, row) in other.by_file {
                let mine = self.by_file.entry(file).or_default();
                (0..4).for_each(|i| mine[i] += row[i]);
            }
            self.missed.push_str(&other.missed);
            self
        }

        /// Redoes `merge` and scores the rules on each of its conflicts.
        fn merge(&mut self, root: &Path, repo: &gix::Repository, merge: &str, show: bool) {
            let run = |args: &[&str]| {
                let out = Command::new("git").args(args).current_dir(root).output();
                let out = out.unwrap();
                let printed = String::from_utf8_lossy(&out.stdout).into_owned();
                (out.status.code(), printed)
            };
            let read = |rev: &str, path: &str| {
                let object = repo.rev_parse_single(format!("{rev}:{path}").as_str());
                String::from_utf8(object.ok()?.object().ok()?.detach().data).ok()
            };
            let (ours, theirs) = (format!("{merge}^1"), format!("{merge}^2"));
            let tree = ["merge-tree", "--write-tree", "--name-only", "-z"];
            let (code, listed) = run(&[&tree[..], &[&ours, &theirs]].concat());
            if code != Some(1) {
                return;
            }
            self.conflicted += 1;
            let (_, base) = run(&["merge-base", &ours, &theirs]);
            let Some(base) = base.lines().next() else {
                return;
            };
            for path in listed.split('\0').skip(1).take_while(|p| !p.is_empty()) {
                let b = read(base, path).unwrap_or_default();
                let (Some(o), Some(t), Some(done)) =
                    (read(&ours, path), read(&theirs, path), read(merge, path))
                else {
                    continue;
                };
                let chunks = merge3(&b, &o, &t);
                let at: Vec<usize> = (0..chunks.len())
                    .filter(|i| matches!(chunks[*i], Chunk::Conflict { .. }))
                    .collect();
                self.conflicts += at.len();
                if Lang::from_path(path).is_some() {
                    self.readable += at.len();
                }
                let rules = ["same", "reformat", "apart", "entries"];
                let proposals = wand(path, [&b, &o, &t], &chunks, &rules);
                for (proposal, at) in proposals.into_iter().zip(at) {
                    let Some(proposal) = proposal else {
                        continue;
                    };
                    // 1 matched, 2 did not, 3 could not tell.
                    let region = committed_for(&done, &chunks, at);
                    let outcome = match region {
                        // Entries are looked for in the whole file, so there is always an answer.
                        None if proposal.rule != "entries" => 3,
                        _ if same(proposal.rule, region.unwrap_or(""), &done, &proposal.text) => 1,
                        _ => 2,
                    };
                    let name = path.rsplit('/').next().unwrap_or(path);
                    let file = format!("{} {name}", proposal.rule);
                    for row in [
                        self.by_rule.entry(proposal.rule).or_default(),
                        self.by_file.entry(file).or_default(),
                    ] {
                        row[0] += 1;
                        row[outcome] += 1;
                    }
                    if show && outcome == 2 {
                        let _ = writeln!(
                            self.missed,
                            "--- {} {path} ({})\nrule:\n{}committed:\n{}",
                            &merge[..8],
                            proposal.rule,
                            proposal.text,
                            region.unwrap_or("")
                        );
                    }
                }
            }
        }
    }

    /// Scores every rule on a repository's own merges: each merge commit is redone, each
    /// conflict is given to the rules, and a rule's result is compared (space aside) with what
    /// was committed. Run with
    /// `NIT_MERGE_CORPUS=<repository> cargo test -p nit measure_the_wand -- --ignored --nocapture`;
    /// `NIT_MEASURE_SHOW=1` prints each result that did not match.
    #[test]
    #[ignore = "reads the repository NIT_MERGE_CORPUS names"]
    fn measure_the_wand_on_a_repositorys_merges() {
        let Ok(root) = std::env::var("NIT_MERGE_CORPUS") else {
            return;
        };
        let root = Path::new(&root);
        let show = std::env::var("NIT_MEASURE_SHOW").is_ok();
        let listed = Command::new("git")
            .args(["rev-list", "--all", "--min-parents=2", "--max-parents=2"])
            .current_dir(root)
            .output()
            .unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        let merges: Vec<&str> = listed.lines().collect();
        // One merge is independent of the next, so every core takes the next one not taken.
        // Each thread opens the repository once: a handle opened per read loads the pack
        // indexes again each time, which was most of this test's time on a large repository.
        let next = std::sync::atomic::AtomicUsize::new(0);
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        let tally = std::thread::scope(|scope| {
            let work = || {
                let repo = gix::open(root).unwrap();
                let mut tally = Tally::default();
                while let Some(merge) =
                    merges.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    tally.merge(root, &repo, merge, show);
                }
                tally
            };
            let running: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
            let done = running.into_iter().map(|thread| thread.join().unwrap());
            done.fold(Tally::default(), Tally::add)
        });
        print!("{}", tally.missed);
        println!(
            "{} merges, {} with conflicts; {} conflicts, {} in files nit has a grammar for",
            merges.len(),
            tally.conflicted,
            tally.conflicts,
            tally.readable
        );
        println!("rule       applied  matched  did not  could not tell");
        for (rule, [applied, matched, not, unknown]) in tally.by_rule {
            println!("{rule:<10} {applied:>7}  {matched:>7}  {not:>7}  {unknown:>7}");
        }
        let mut files: Vec<_> = tally.by_file.into_iter().collect();
        files.sort_by_key(|(_, row)| std::cmp::Reverse(row[0]));
        for (file, [applied, matched, not, unknown]) in files.into_iter().take(25) {
            println!("file {file:<44} {applied:>6}  {matched:>6}  {not:>6}  {unknown:>6}");
        }
    }
}
