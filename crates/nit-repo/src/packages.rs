//! A checkout's JavaScript packages, which a language server reads every package's types from: a
//! pull request's worktree borrows the main clone's, says when they are missing or may be wrong,
//! and installs its own on request.

use std::path::Path;
use std::process::Stdio;

/// Why a checkout's packages make types poor, and the command that installs its own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Problem {
    pub warning: &'static str,
    pub install: String,
    /// An install is under way.
    pub installing: bool,
}

/// One install at a time, in any checkout: a second waits for the first.
static INSTALLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The lockfiles nit knows, and the install from each that leaves it as it is (the checkout is
/// the branch's) and runs no install scripts (types need none, and they are the branch's to run).
const LOCKFILES: &[(&str, &str)] = &[
    (
        "pnpm-lock.yaml",
        "pnpm install --frozen-lockfile --ignore-scripts",
    ),
    (
        "yarn.lock",
        "yarn install --frozen-lockfile --ignore-scripts",
    ),
    ("bun.lock", "bun install --frozen-lockfile --ignore-scripts"),
    (
        "bun.lockb",
        "bun install --frozen-lockfile --ignore-scripts",
    ),
    ("package-lock.json", "npm ci --ignore-scripts"),
];

/// What is wrong with the packages at `root`, if anything: none installed, or the main clone's
/// borrowed while the review (`changed`, its paths) changes a manifest or a lockfile.
#[must_use]
pub fn problem(root: &Path, changed: &[String]) -> Option<Problem> {
    if !root.join("package.json").is_file() {
        return None;
    }
    let modules = root.join("node_modules");
    // Node looks for packages in the folders above too.
    let installed = root
        .ancestors()
        .any(|dir| dir.join("node_modules").is_dir());
    let borrowed = modules.is_symlink();
    let changes_packages = changed.iter().any(|p| {
        let name = Path::new(p).file_name().and_then(|n| n.to_str());
        name.is_some_and(|n| n == "package.json" || LOCKFILES.iter().any(|(f, _)| *f == n))
    });
    let warning = if !installed {
        "Packages aren't installed here, so their types read as any."
    } else if borrowed && changes_packages {
        "This pull request changes its packages, and the ones here are your main clone's, so some types may be wrong."
    } else {
        return None;
    };
    let install = LOCKFILES
        .iter()
        .find(|(f, _)| root.join(f).is_file())
        .map_or("npm install --no-package-lock --ignore-scripts", |(_, i)| i);
    Some(Problem {
        warning,
        install: install.to_owned(),
        installing: INSTALLING.try_lock().is_err(),
    })
}

/// Installs the packages at `root` with `problem`'s command, after taking away the links to the
/// main clone's (an install through them would write into it). Gives the command's last line
/// when it fails.
///
/// # Errors
/// What the command said, when it didn't install.
pub async fn install(root: &Path, command: &str) -> Result<(), String> {
    let _one = INSTALLING.lock().await;
    for rel in manifest_dirs(root).await {
        let link = root.join(rel).join("node_modules");
        if link.is_symlink() {
            std::fs::remove_file(&link)
                .map_err(|e| format!("couldn't remove {}: {e}", link.display()))?;
        }
    }
    let mut words = command.split_whitespace();
    let program = words.next().unwrap_or("npm");
    let out = tokio::process::Command::new(program)
        .args(words)
        .current_dir(root)
        .env("CI", "true")
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("couldn't run {program}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(if out.stderr.is_empty() {
        &out.stdout
    } else {
        &out.stderr
    })
    .into_owned();
    Err(said.trim().lines().last().unwrap_or("it failed").to_owned())
}

/// Links the main clone's installed `node_modules` into the worktree beside each `package.json`
/// that has none there: a new worktree has no packages, so a language server reads every package
/// import as `any`. They are the main clone's versions, not the pull request's. Only where git
/// ignores the link, so it is never a change in the worktree.
pub async fn link(main: &Path, worktree: &Path) {
    if main == worktree {
        return;
    }
    let wanted: Vec<String> = manifest_dirs(worktree)
        .await
        .into_iter()
        .map(|dir| Path::new(&dir).join("node_modules"))
        .filter(|rel| main.join(rel).is_dir() && worktree.join(rel).symlink_metadata().is_err())
        .map(|rel| rel.display().to_string())
        .collect();
    if wanted.is_empty() {
        return;
    }
    // Not git::out: check-ignore refuses the literal pathspecs it sets.
    let Ok(ignored) = crate::git::command(worktree)
        .args(["check-ignore", "--"])
        .args(&wanted)
        .output()
        .await
    else {
        return;
    };
    for rel in String::from_utf8_lossy(&ignored.stdout).lines() {
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(main.join(rel), worktree.join(rel));
    }
}

/// The folders (from `root`, the root as "") with a tracked `package.json`.
async fn manifest_dirs(root: &Path) -> Vec<String> {
    crate::git::out(root, ["ls-files"])
        .await
        .lines()
        .map(Path::new)
        .filter(|f| f.file_name().is_some_and(|n| n == "package.json"))
        .filter_map(|f| Some(f.parent()?.display().to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::git::tests::git;

    #[test]
    fn missing_or_borrowed_and_changed_packages_are_named_with_their_managers_install() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("worktree");
        std::fs::create_dir_all(&app).unwrap();
        assert_eq!(problem(&app, &[]), None, "not a JavaScript project");
        std::fs::write(app.join("package.json"), "{}").unwrap();
        let none = problem(&app, &[]).unwrap();
        assert!(none.warning.contains("aren't installed"));
        assert_eq!(
            none.install,
            "npm install --no-package-lock --ignore-scripts"
        );
        std::fs::write(app.join("pnpm-lock.yaml"), "").unwrap();
        assert_eq!(
            problem(&app, &[]).unwrap().install,
            "pnpm install --frozen-lockfile --ignore-scripts"
        );

        // Borrowed: fine until the review changes a manifest or a lockfile.
        let main = dir.path().join("main/node_modules");
        std::fs::create_dir_all(&main).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&main, app.join("node_modules")).unwrap();
        assert_eq!(problem(&app, &["src/a.ts".into()]), None);
        let changed = problem(&app, &["apps/web/package.json".into()]).unwrap();
        assert!(changed.warning.contains("changes its packages"));
        // Its own, installed: changing them is the reviewer's to install.
        std::fs::remove_file(app.join("node_modules")).unwrap();
        std::fs::create_dir(app.join("node_modules")).unwrap();
        assert_eq!(problem(&app, &["pnpm-lock.yaml".into()]), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_worktree_gets_the_main_clones_packages_where_git_ignores_them_and_loses_them_to_an_install(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let (main, tree) = (dir.path().join("main"), dir.path().join("tree"));
        for f in ["package.json", "app/package.json", "lib/package.json"] {
            std::fs::create_dir_all(main.join(f).parent().unwrap()).unwrap();
            std::fs::write(main.join(f), "{}").unwrap();
        }
        // The root's and app's are ignored as files and folders, lib's only as a folder.
        std::fs::write(
            main.join(".gitignore"),
            "/node_modules\napp/node_modules\nlib/node_modules/\n",
        )
        .unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        git(&main, &["add", "."]);
        git(&main, &["commit", "-qm", "base"]);
        for d in ["node_modules/react", "app/node_modules", "lib/node_modules"] {
            std::fs::create_dir_all(main.join(d)).unwrap();
        }
        git(&main, &["worktree", "add", "-q", tree.to_str().unwrap()]);

        link(&main, &tree).await;
        assert!(tree.join("node_modules/react").is_dir());
        assert!(tree.join("app/node_modules").is_symlink());
        assert!(
            !tree.join("lib/node_modules").exists(),
            "a link git sees is never made"
        );
        assert_eq!(git(&tree, &["status", "--porcelain"]), "");
        link(&main, &tree).await;
        assert_eq!(git(&tree, &["status", "--porcelain"]), "");

        // An install takes the links away first, and the main clone's packages stay.
        install(&tree, "true").await.unwrap();
        assert!(!tree.join("node_modules").exists() && !tree.join("app/node_modules").exists());
        assert!(main.join("node_modules/react").is_dir());
        assert!(install(&tree, "false").await.is_err());
    }
}
