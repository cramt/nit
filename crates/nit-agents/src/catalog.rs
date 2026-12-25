//! The agents nit knows by name, beyond the two it drives itself: every one in the public ACP
//! registry that is run as a program, with the command that starts it in ACP mode. The list is a
//! snapshot (`agents.json`, written by `scripts/agents.ts`), so nit asks no one at run time, and
//! it only looks for a program on your PATH: it installs nothing.

use std::ffi::OsStr;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

/// An agent that speaks the Agent Client Protocol, and how it is started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    /// Its id in the registry, and in nit's config: `opencode`, `antigravity-acp`.
    pub id: String,
    pub name: String,
    /// The program looked for on your PATH.
    pub program: String,
    /// What puts it in ACP mode.
    pub args: Vec<String>,
}

impl Known {
    /// The program and its arguments, as `AcpDriver` takes them.
    #[must_use]
    pub fn command(&self) -> Vec<String> {
        std::iter::once(&self.program)
            .chain(&self.args)
            .cloned()
            .collect()
    }
}

static KNOWN: LazyLock<Vec<Known>> = LazyLock::new(|| {
    // The snapshot is nit's own file, checked by this module's tests.
    serde_json::from_str(include_str!("agents.json")).unwrap_or_default()
});

/// Every agent nit knows by name, by name.
#[must_use]
pub fn known() -> &'static [Known] {
    &KNOWN
}

/// The agent with this id.
#[must_use]
pub fn find(id: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.id == id)
}

/// Whether `program` is a file in one of the folders of `path` (a `PATH`).
#[must_use]
pub fn on_path(program: &str, path: &OsStr) -> bool {
    std::env::split_paths(path).any(|dir| dir.join(program).is_file())
}

/// The known agents whose program is in `path`. A program of the same name that is something
/// else counts too: only starting it tells them apart.
#[must_use]
pub fn installed_in(path: &OsStr) -> Vec<&'static Known> {
    KNOWN.iter().filter(|k| on_path(&k.program, path)).collect()
}

/// The known agents on this machine's PATH, which is the PATH an agent is started with.
#[must_use]
pub fn installed() -> Vec<&'static Known> {
    installed_in(&std::env::var_os("PATH").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use super::*;

    /// Whether `program` names a file by itself, not a path to one: what a PATH lookup needs.
    fn bare(program: &str) -> bool {
        !program.is_empty() && Path::new(program).components().count() == 1
    }

    #[test]
    fn the_snapshot_reads_and_names_each_agent_once() {
        let known = known();
        assert!(known.len() > 20, "the snapshot is empty or didn't parse");
        let ids: HashSet<&str> = known.iter().map(|k| k.id.as_str()).collect();
        assert_eq!(ids.len(), known.len(), "an id is listed twice");
        for k in known {
            assert!(bare(&k.program), "{} has no program to look for", k.id);
            assert!(!k.name.is_empty(), "{} has no name", k.id);
        }
        // The two nit drives itself are not in it, under any spelling.
        assert!(!known
            .iter()
            .any(|k| k.program == "claude" || k.program == "codex"));
        assert!(find("claude-acp").is_none() && find("codex-acp").is_none());
        // Gemini CLI is left out for Antigravity, which Google sends its users to.
        assert!(find("gemini").is_none());
        // Antigravity is its own command-line program, not the server file the registry lists.
        assert_eq!(
            find("antigravity-acp").map(Known::command),
            Some(vec!["agy".to_owned(), "acp".to_owned()])
        );
    }

    #[test]
    fn an_agent_is_found_by_its_program_on_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().as_os_str();
        assert_eq!(installed_in(path).len(), 0);
        std::fs::write(dir.path().join("opencode"), "").unwrap();
        let found = installed_in(path);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "OpenCode");
        assert_eq!(found[0].command(), ["opencode", "acp"]);
        assert_eq!(find("opencode"), Some(found[0]));
        // A folder of that name is not the program.
        std::fs::create_dir(dir.path().join("goose")).unwrap();
        assert_eq!(installed_in(path).len(), 1);
    }
}
