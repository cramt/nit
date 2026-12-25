//! Snapshots of the working tree before and after an agent's edits, for its diff and undo.
//!
//! A shadow git repo (copied from `OpenCode`): its own git directory and index, the checkout as its
//! work tree, and the real repo's objects through `objects/info/alternates`. Your branch, index
//! and stash are never touched. A snapshot is a tree id; the agent's changes are the diff between
//! the trees before and after it ran.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::Context;
use sha1::{Digest, Sha1};
use tokio::process::Command;
use tokio::sync::{Mutex, OnceCell};

use nit_app::types::ChangedFile;

pub struct Snapshots {
    root: PathBuf,
    dir: PathBuf,
    ready: OnceCell<()>,
    /// Held while the shadow index is written: git refuses a second writer.
    index: Mutex<()>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Undone {
    pub restored: Vec<String>,
    pub kept: Vec<String>,
}

/// git's output, or an error with what it printed to stderr.
async fn output(mut cmd: Command) -> anyhow::Result<String> {
    let o = cmd.output().await.context("couldn't run git")?;
    if !o.status.success() {
        anyhow::bail!("git: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

impl Snapshots {
    #[must_use]
    pub fn new(root: &Path, project: &str) -> Self {
        // sha1 of the root as the Bun server named it, so its snapshots can still be undone.
        let hash = format!("{:x}", Sha1::digest(root.to_string_lossy().as_bytes()));
        let dir = nit_app::store::data_dir()
            .join("snapshot")
            .join(project)
            .join(&hash[..16]);
        Self::in_dir(root, dir)
    }

    fn in_dir(root: &Path, dir: PathBuf) -> Self {
        Self {
            root: root.to_owned(),
            dir,
            ready: OnceCell::new(),
            index: Mutex::new(()),
        }
    }

    /// git on the shadow repo. Only these variables: an inherited `GIT_DIR` or `GIT_INDEX_FILE`
    /// would point git at the real repo.
    fn git(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new("git");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        cmd.args(args)
            .current_dir(&self.root)
            .env("GIT_DIR", &self.dir)
            .env("GIT_WORK_TREE", &self.root)
            .env("GIT_INDEX_FILE", self.dir.join("index"))
            // The files undo puts back are named, never matched as patterns.
            .env(crate::git::LITERAL_PATHS.0, crate::git::LITERAL_PATHS.1);
        cmd
    }

    /// A path the real repo names, made absolute.
    async fn real(&self, args: &[&str]) -> anyhow::Result<PathBuf> {
        let mut cmd = Command::new("git");
        cmd.args(args).current_dir(&self.root);
        let p = output(cmd).await?;
        Ok(self.root.join(p.trim()))
    }

    async fn ensure(&self) -> anyhow::Result<()> {
        // A failure isn't kept: the next call tries again.
        self.ready.get_or_try_init(|| self.init()).await?;
        Ok(())
    }

    async fn init(&self) -> anyhow::Result<()> {
        let dir = &self.dir;
        if !dir.join("HEAD").exists() {
            std::fs::create_dir_all(dir)?;
            let mut cmd = Command::new("git");
            cmd.arg("init")
                .arg("-q")
                .arg("--bare")
                .arg(dir)
                .env_remove("GIT_DIR");
            output(cmd).await?;
        }
        // Reuse the repo's objects, and its local ignore rules (.gitignore files apply anyway).
        let common = self.real(&["rev-parse", "--git-common-dir"]).await?;
        std::fs::create_dir_all(dir.join("objects/info"))?;
        std::fs::write(
            dir.join("objects/info/alternates"),
            format!("{}\n", common.join("objects").display()),
        )?;
        std::fs::create_dir_all(dir.join("info"))?;
        if common.join("info/exclude").exists() {
            std::fs::copy(common.join("info/exclude"), dir.join("info/exclude"))?;
        }
        // Start from the real index: it carries file stats, so the first snapshot only hashes
        // what changed instead of the whole checkout.
        if !dir.join("index").exists() {
            let index = self.real(&["rev-parse", "--git-path", "index"]).await?;
            if index.exists() {
                std::fs::copy(index, dir.join("index"))?;
            }
        }
        Ok(())
    }

    /// Records the checkout as it is now and returns the tree id.
    ///
    /// # Errors
    /// When git fails.
    pub async fn take(&self) -> anyhow::Result<String> {
        self.ensure().await?;
        let _one = self.index.lock().await;
        output(self.git(&["add", "-A", "."])).await?;
        Ok(output(self.git(&["write-tree"])).await?.trim().to_owned())
    }

    /// Unified diff between two snapshots, for the "agent's changes" view.
    ///
    /// # Errors
    /// When git fails.
    pub async fn diff(&self, from: &str, to: &str) -> anyhow::Result<String> {
        self.ensure().await?;
        let mut args = crate::git::PATCH.to_vec();
        args.extend([from, to]);
        output(self.git(&args)).await
    }

    /// Files that differ between two snapshots, with git's status letter (A, M, D…).
    ///
    /// # Errors
    /// When git fails.
    pub async fn changed(&self, from: &str, to: &str) -> anyhow::Result<Vec<ChangedFile>> {
        self.ensure().await?;
        let text =
            output(self.git(&["diff", "--name-status", "--no-renames", "-z", from, to])).await?;
        let parts: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
        Ok(parts
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| ChangedFile {
                status: p[0].to_owned(),
                path: p[1].to_owned(),
            })
            .collect())
    }

    /// Puts back the files the agent changed (between `before` and `after`). A file you edited
    /// after the agent ran is left alone and reported, so undo never loses your work.
    ///
    /// # Errors
    /// When git fails.
    pub async fn undo(&self, before: &str, after: &str) -> anyhow::Result<Undone> {
        let agent = self.changed(before, after).await?;
        let now = self.take().await?;
        let touched: HashSet<String> = self
            .changed(after, &now)
            .await?
            .into_iter()
            .map(|c| c.path)
            .collect();
        let mut done = Undone {
            restored: Vec::new(),
            kept: Vec::new(),
        };
        let mut back = Vec::new();
        for ChangedFile { status, path } in agent {
            if touched.contains(&path) {
                done.kept.push(path);
                continue;
            }
            if status == "A" {
                match std::fs::remove_file(self.root.join(&path)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            } else {
                back.push(path.clone());
            }
            done.restored.push(path);
        }
        if !back.is_empty() {
            let mut args = vec!["checkout", before, "--"];
            args.extend(back.iter().map(String::as_str));
            let _one = self.index.lock().await;
            output(self.git(&args)).await?;
        }
        self.take().await?; // keep the shadow index in step with the files
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::git;

    fn change(status: &str, path: &str) -> ChangedFile {
        ChangedFile {
            status: status.into(),
            path: path.into(),
        }
    }

    /// A committed repo, and snapshots kept beside it rather than in nit's data folder.
    fn setup() -> (tempfile::TempDir, PathBuf, Snapshots) {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(repo.join("b.ts"), "export const b = 2;\n").unwrap();
        std::fs::write(repo.join("gone.ts"), "export const gone = 3;\n").unwrap();
        std::fs::write(repo.join(".gitignore"), "secret.env\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "init"]);
        let snaps = Snapshots::in_dir(&repo, dir.path().join("data/snapshot"));
        (dir, repo, snaps)
    }

    #[tokio::test]
    async fn the_agents_changes_are_the_diff_between_snapshots_undo_puts_them_back() {
        let (_dir, repo, snaps) = setup();
        let write = |p: &str, s: &str| std::fs::write(repo.join(p), s).unwrap();
        let read = |p: &str| std::fs::read_to_string(repo.join(p)).unwrap();
        write("b.ts", "export const b = 22;\n"); // yours, before the agent: not its change
        let before = snaps.take().await.unwrap();
        let real_index = git(&repo, &["ls-files", "-s"]);

        // The agent edits one file, adds one, deletes one.
        write("a.ts", "export const a = 10;\n");
        write("new.ts", "export const fresh = true;\n");
        std::fs::remove_file(repo.join("gone.ts")).unwrap();
        write("secret.env", "TOKEN=x\n"); // ignored: never part of a snapshot
        let after = snaps.take().await.unwrap();

        assert_eq!(
            snaps.changed(&before, &after).await.unwrap(),
            [
                change("M", "a.ts"),
                change("D", "gone.ts"),
                change("A", "new.ts")
            ]
        );
        assert!(snaps
            .diff(&before, &after)
            .await
            .unwrap()
            .contains("+export const a = 10;"));
        assert_eq!(git(&repo, &["ls-files", "-s"]), real_index); // the real index never moves

        let r = snaps.undo(&before, &after).await.unwrap();
        assert_eq!(
            r,
            Undone {
                restored: vec!["a.ts".into(), "gone.ts".into(), "new.ts".into()],
                kept: vec![]
            }
        );
        assert_eq!(read("a.ts"), "export const a = 1;\n");
        assert_eq!(read("gone.ts"), "export const gone = 3;\n");
        assert!(!repo.join("new.ts").exists());
        assert_eq!(read("b.ts"), "export const b = 22;\n"); // your earlier edit stays
        assert_eq!(read("secret.env"), "TOKEN=x\n");
    }

    /// The watcher reads what the agent changed while an answer is being kept.
    #[tokio::test]
    async fn snapshots_asked_for_at_once_wait_for_each_other() {
        let (_dir, repo, snaps) = setup();
        for n in 0..5 {
            std::fs::write(repo.join("a.ts"), format!("export const a = {n};\n")).unwrap();
            let (one, two, three) = tokio::join!(snaps.take(), snaps.take(), snaps.take());
            assert_eq!(one.unwrap(), two.unwrap());
            three.unwrap();
        }
    }

    /// Undo names the files it puts back: `[id]` in a path is not a pattern for `i` beside it.
    #[tokio::test]
    async fn undo_puts_back_a_path_with_brackets_and_not_the_file_beside_it() {
        let (_dir, repo, snaps) = setup();
        let write = |p: &str, s: &str| {
            std::fs::create_dir_all(repo.join(p).parent().unwrap()).unwrap();
            std::fs::write(repo.join(p), s).unwrap();
        };
        let read = |p: &str| std::fs::read_to_string(repo.join(p)).unwrap();
        write("app/[id]/page.ts", "route\n");
        write("app/i/page.ts", "beside\n");
        let before = snaps.take().await.unwrap();
        write("app/[id]/page.ts", "route, by the agent\n");
        write("app/i/page.ts", "beside, by the agent\n");
        let after = snaps.take().await.unwrap();
        write("app/i/page.ts", "beside, by you since\n");

        let r = snaps.undo(&before, &after).await.unwrap();
        assert_eq!(r.restored, ["app/[id]/page.ts"]);
        assert_eq!(r.kept, ["app/i/page.ts"]);
        assert_eq!(read("app/[id]/page.ts"), "route\n");
        assert_eq!(read("app/i/page.ts"), "beside, by you since\n");
    }

    #[tokio::test]
    async fn undo_leaves_a_file_you_edited_after_the_agent_ran() {
        let (_dir, repo, snaps) = setup();
        let write = |p: &str, s: &str| std::fs::write(repo.join(p), s).unwrap();
        let before = snaps.take().await.unwrap();
        write("a.ts", "export const a = 100;\n"); // the agent
        write("b.ts", "export const b = 200;\n"); // the agent
        let after = snaps.take().await.unwrap();
        write("a.ts", "export const a = 100; // reviewed\n"); // you, afterwards

        let r = snaps.undo(&before, &after).await.unwrap();
        assert_eq!(
            r,
            Undone {
                restored: vec!["b.ts".into()],
                kept: vec!["a.ts".into()]
            }
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("a.ts")).unwrap(),
            "export const a = 100; // reviewed\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("b.ts")).unwrap(),
            "export const b = 2;\n"
        );
    }
}
