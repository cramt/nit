//! What merging a review's base into its branch would do, worked out without touching the
//! working tree or the index: the files that would conflict, and the base's own changes since
//! the two parted. git writes the merged tree's objects to its store and nothing else.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use super::git;

/// A file the merge would leave in conflict.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Conflict {
    pub path: String,
    /// The regions git would mark in it; 0 for a conflict with no text to mark (deleted on one
    /// side, a binary file).
    pub regions: usize,
}

/// A base as it stands against a branch.
#[derive(Debug, Default)]
pub struct Check {
    /// The base's commit.
    pub tip: String,
    /// The commits the base has that the branch doesn't.
    pub behind: usize,
    /// `None` when git can't say: older than 2.38, or a base that is no commit.
    pub conflicts: Option<Vec<Conflict>>,
    /// The base's changes since the merge base, as a patch.
    pub theirs: String,
}

/// Checks already made, by repository and the two commits: neither changes what it holds.
static CHECKS: LazyLock<moka::future::Cache<(PathBuf, String, String), Arc<Check>>> =
    LazyLock::new(|| moka::future::Cache::new(16));

/// How `base` stands against HEAD, whose merge base with it is `merge_base`.
pub async fn check(root: &Path, base: &str, merge_base: &str) -> Arc<Check> {
    let commit = |name: &str| format!("{name}^{{commit}}");
    let tip = git::out(root, ["rev-parse", "--verify", "--quiet", &commit(base)]).await;
    let head = git::out(root, ["rev-parse", "--verify", "--quiet", &commit("HEAD")]).await;
    if tip.is_empty() || head.is_empty() {
        return Arc::default();
    }
    let key = (root.to_owned(), head.clone(), tip.clone());
    CHECKS
        .get_with(key, async {
            let range = format!("{head}..{tip}");
            let behind = git::out(root, ["rev-list", "--count", &range])
                .await
                .parse()
                .unwrap_or(0);
            // Nothing new on the base: nothing to merge.
            if behind == 0 {
                return Arc::new(Check {
                    tip,
                    conflicts: Some(Vec::new()),
                    ..Check::default()
                });
            }
            let since = format!("{merge_base}..{tip}");
            let compared = git::PATCH.into_iter().chain(["-M", since.as_str()]);
            let theirs = git::run(root, compared)
                .await
                .map_or_default(|o| String::from_utf8_lossy(&o.stdout).into_owned());
            Arc::new(Check {
                conflicts: would_conflict(root, &head, &tip).await,
                tip,
                behind,
                theirs,
            })
        })
        .await
}

/// The files that would conflict if `theirs` were merged into `ours`.
async fn would_conflict(root: &Path, ours: &str, theirs: &str) -> Option<Vec<Conflict>> {
    let args = [
        "merge-tree",
        "--write-tree",
        "--name-only",
        "-z",
        ours,
        theirs,
    ];
    let merged = git::run(root, args).await?;
    // 0 is a clean merge and 1 one with conflicts; anything else is git saying it can't.
    if !matches!(merged.status.code(), Some(0 | 1)) {
        return None;
    }
    // The merged tree's id, the conflicted paths, an empty entry, then git's messages.
    let text = String::from_utf8_lossy(&merged.stdout);
    let mut parts = text.split('\0');
    let tree = parts.next()?.to_owned();
    let paths: Vec<String> = parts
        .take_while(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|path| {
                let merged = git::blob(&root, &format!("{tree}:{path}")).unwrap_or_default();
                let regions = merged
                    .split(|b| *b == b'\n')
                    .filter(|line| line.starts_with(b"<<<<<<< "))
                    .count();
                Conflict { path, regions }
            })
            .collect()
    })
    .await
    .ok()
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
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
            .success();
        assert!(ok, "git {args:?}");
    }

    #[tokio::test]
    async fn a_base_that_moved_is_checked_without_touching_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        git(root, &["init", "-q", "-b", "main"]);
        write("a.txt", "one\ntwo\nthree\n");
        write("b.txt", "kept\n");
        git(root, &["add", "-A"]);
        git(root, &["commit", "-qm", "base"]);
        let merge_base = super::git::out(root, ["rev-parse", "HEAD"]).await;
        git(root, &["checkout", "-qb", "work"]);
        write("a.txt", "one\nours\nthree\n");
        git(root, &["commit", "-qam", "ours"]);

        // The base hasn't moved: nothing to merge.
        let same = check(root, "main", &merge_base).await;
        assert_eq!((same.behind, same.conflicts.clone()), (0, Some(Vec::new())));

        git(root, &["checkout", "-q", "main"]);
        write("a.txt", "one\ntheirs\nthree\n");
        write("b.txt", "changed\n");
        git(root, &["commit", "-qam", "theirs"]);
        git(root, &["checkout", "-q", "work"]);

        let moved = check(root, "main", &merge_base).await;
        assert_eq!(moved.behind, 1);
        let conflict = Conflict {
            path: "a.txt".into(),
            regions: 1,
        };
        assert_eq!(moved.conflicts, Some(vec![conflict]));
        assert!(moved.theirs.contains("+changed"), "{}", moved.theirs);
        // Nothing in the working tree or the index changed.
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "one\nours\nthree\n"
        );
        assert_eq!(super::git::out(root, ["status", "--porcelain"]).await, "");
        // A base that is no commit is not an answer.
        assert!(check(root, "nowhere", &merge_base)
            .await
            .conflicts
            .is_none());
    }
}
