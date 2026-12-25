//! git: read in-process with gix where a read is frequent (a file at a commit, the origin, HEAD),
//! and run as a child process for everything else: the patch, which must be exactly git's, and
//! anything that changes the checkout or talks to a remote.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::LazyLock;

use futures_util::StreamExt;
use sha1::{Digest, Sha1};
use tokio::process::Command;

use nit_app::term::NitError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub host: String,
    pub owner: String,
    pub name: String,
}

/// What makes git read every path it is given as that file's name, never as a pattern: nit
/// names files, and `app/[id]/page.tsx` must not also mean `app/i/page.tsx`.
pub(crate) const LITERAL_PATHS: (&str, &str) = ("GIT_LITERAL_PATHSPECS", "1");

/// Variables that point git at another repository than `dir`'s: one inherited from a hook or a
/// shell would make nit read, or write, the wrong one.
const LOCATION_VARS: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
];

/// git in `dir`, on `dir`'s repository. Optional locks are off: nit's reads run in the
/// background, and a `status` that refreshes the index takes `index.lock` from the user's own
/// `git commit`.
pub(crate) fn command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    for var in LOCATION_VARS {
        cmd.env_remove(var);
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0")
        .current_dir(dir)
        .stdin(Stdio::null());
    cmd
}

/// git in `dir`, or `None` when git can't be started.
pub async fn run<I, S>(dir: &Path, args: I) -> Option<Output>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    command(dir)
        .args(args)
        .env(LITERAL_PATHS.0, LITERAL_PATHS.1)
        .output()
        .await
        .ok()
}

/// What git printed, trimmed. A command that fails isn't an error: it gives what it printed,
/// usually nothing.
pub async fn out<I, S>(dir: &Path, args: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run(dir, args)
        .await
        .map_or_default(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

/// The repository at `root`, opened for one read: about 0.2 ms on a large repository, against
/// 10 ms or more to start git.
// Opened per read: keeping it open needs gix's "parallel" feature (its handle isn't
// Send without it), worth it only if these reads show up in a profile.
fn repo(root: &Path) -> Option<gix::Repository> {
    gix::open(root).ok()
}

/// HEAD's commit, in full; empty when there is none (an empty repository, or no repository).
pub async fn head(root: &Path) -> String {
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        repo(&root)
            .and_then(|r| r.head_id().ok().map(|id| id.to_string()))
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default()
}

/// The URL `git remote get-url <name>` prints: the fetch URL, with `insteadOf` applied.
fn remote_url(root: &Path, name: &str) -> Option<String> {
    let r = repo(root)?;
    let remote = r.find_remote(name).ok()?;
    let url = remote.url(gix::remote::Direction::Fetch)?;
    Some(url.to_bstring().to_string())
}

/// `refs/remotes/<remote>/HEAD`'s branch, as `git symbolic-ref --short` names it (`origin/main`).
pub fn remote_head(root: &Path, remote: &str) -> Option<String> {
    let r = repo(root)?;
    let reference = r
        .find_reference(format!("refs/remotes/{remote}/HEAD").as_str())
        .ok()?;
    let target = reference.target().try_name()?.as_bstr().to_string();
    target.strip_prefix("refs/remotes/").map(str::to_owned)
}

/// Whether git tracks `path` (it's in the index).
#[must_use]
pub fn tracked(root: &Path, path: &str) -> bool {
    repo(root)
        .and_then(|r| r.index_or_empty().ok())
        .is_some_and(|index| index.entry_by_path(path.into()).is_some())
}

/// The top of the repository `cwd` is in.
pub async fn repo_root(cwd: &Path) -> Option<PathBuf> {
    let top = out(cwd, ["rev-parse", "--show-toplevel"]).await;
    (!top.is_empty()).then(|| PathBuf::from(top))
}

pub async fn exists(root: &Path, git_ref: &str) -> bool {
    let commit = format!("{git_ref}^{{commit}}");
    let args = [
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        &commit,
    ];
    run(root, args).await.is_some_and(|o| o.status.success())
}

/// The files whose working copy isn't what `commit` has, by name; `None` when the commit isn't in
/// this clone. A file `commit` has and git doesn't track here is one of them.
pub async fn unlike(root: &Path, commit: &str) -> Option<HashSet<String>> {
    if !exists(root, commit).await {
        return None;
    }
    let args = ["diff", "--name-only", "--no-renames", "-z", "--no-ext-diff"];
    let diff = run(root, args.into_iter().chain([commit, "--"])).await?;
    diff.status.success().then(|| {
        String::from_utf8_lossy(&diff.stdout)
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect()
    })
}

/// How a file changed: for each change, where it starts and how many lines it has in the file
/// before, and the same in the file after. `git diff -U0`'s hunks.
pub type Changes = Vec<((u32, u32), (u32, u32))>;

/// How `path` changed from `commit` to its working copy.
pub async fn changes_since(root: &Path, commit: &str, path: &str) -> Option<Changes> {
    let args = ["diff", "-U0", "--no-color", "--no-ext-diff", "--no-renames"];
    let diff = run(root, args.into_iter().chain([commit, "--", path])).await?;
    diff.status.success().then(|| {
        String::from_utf8_lossy(&diff.stdout)
            .lines()
            .filter_map(hunk_header)
            .collect()
    })
}

/// `@@ -a,b +c,d @@`: `((a, b), (c, d))`. A count left out is 1.
fn hunk_header(line: &str) -> Option<((u32, u32), (u32, u32))> {
    let mut parts = line.strip_prefix("@@ -")?.split(' ');
    let range = |r: &str| -> Option<(u32, u32)> {
        match r.split_once(',') {
            Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
            None => Some((r.parse().ok()?, 1)),
        }
    };
    let before = range(parts.next()?)?;
    let after = range(parts.next()?.strip_prefix('+')?)?;
    Some((before, after))
}

/// Where line `line` of the file before `changes` (from [`changes_since`]) is after them; `None`
/// when a change took it out.
#[must_use]
pub fn follow_line(line: u32, changes: &Changes) -> Option<u32> {
    moved(
        line,
        changes.iter().map(|&(before, after)| (before, after.1)),
    )
}

/// Where line `line` of the file after `changes` was before them; `None` when a change put it in.
#[must_use]
pub fn line_before(line: u32, changes: &Changes) -> Option<u32> {
    moved(
        line,
        changes.iter().map(|&(before, after)| (after, before.1)),
    )
}

/// `line` moved through changes given as where each starts and how many lines it has on the side
/// `line` is on, and how many it has on the other.
fn moved(line: u32, changes: impl Iterator<Item = ((u32, u32), u32)>) -> Option<u32> {
    let mut at = i64::from(line);
    for ((start, taken), put) in changes {
        // With nothing taken, `start` is the line the new ones come after.
        let after = if taken == 0 { start } else { start + taken - 1 };
        if taken > 0 && (start..=after).contains(&line) {
            return None;
        }
        if line > after {
            at += i64::from(put) - i64::from(taken);
        }
    }
    u32::try_from(at).ok()
}

/// The branch to diff against: `named` when given (or origin's copy of it), else origin's
/// default branch, else main/master.
///
/// # Errors
/// With an explained failure when `named` is not a branch or commit.
pub async fn resolve_base(root: &Path, named: Option<&str>) -> anyhow::Result<String> {
    if let Some(named) = named {
        if exists(root, named).await {
            return Ok(named.to_owned());
        }
        let remote = format!("origin/{named}");
        if exists(root, &remote).await {
            return Ok(remote);
        }
        return Err(NitError::new(
            format!("There's no branch or commit called {named}"),
            Some("It isn't here, and origin doesn't have it either.".into()),
            Some("Fetch it first: git fetch origin".into()),
        )
        .into());
    }
    let head = out(
        root,
        ["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .await;
    let first = if head.is_empty() { "main" } else { &head };
    for candidate in [first, "origin/main", "main", "origin/master", "master"] {
        if exists(root, candidate).await {
            return Ok(candidate.to_owned());
        }
    }
    Err(NitError::new(
        "Couldn't tell which branch to compare against",
        Some("This repository has no origin default branch, main or master.".into()),
        Some("Name it: nit <branch>".into()),
    )
    .into())
}

/// The branches a review can be compared with, the most recently committed to first: this
/// clone's own, and those of its remotes as last fetched. The one checked out is left out.
pub async fn branches(root: &Path) -> Vec<String> {
    let here = current_branch(root).await;
    let refs = out(
        root,
        [
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)%09%(symref)",
            "refs/heads",
            "refs/remotes",
        ],
    )
    .await;
    refs.lines()
        .filter_map(|l| {
            // A symbolic ref (`origin/HEAD`) is another branch's name, which is listed as itself.
            let (name, symbolic) = l.split_once('\t').unwrap_or((l, ""));
            let name = match name.strip_prefix("refs/heads/") {
                Some(own) if own == here => return None,
                Some(own) => own,
                None => name.strip_prefix("refs/remotes/")?,
            };
            symbolic.is_empty().then(|| name.to_owned())
        })
        .collect()
}

pub async fn merge_base(root: &Path, base: &str) -> Option<String> {
    let sha = out(root, ["merge-base", base, "HEAD"]).await;
    (!sha.is_empty()).then_some(sha)
}

pub async fn current_branch(root: &Path) -> String {
    let name = out(root, ["rev-parse", "--abbrev-ref", "HEAD"]).await;
    if name == "HEAD" {
        out(root, ["rev-parse", "--short", "HEAD"]).await
    } else {
        name
    }
}

static SCHEME: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)^[a-z][a-z0-9+.-]*://").unwrap_or_else(|_| unreachable!())
});
static SCP: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^(?:[^@/]+@)?([^/:]+):(.+)$").unwrap_or_else(|_| unreachable!())
});

/// owner/name from an origin URL in any form git accepts: `git@host:o/r.git`, `https://host/o/r`,
/// `ssh://git@host:port/o/r`. GitHub's SSH-over-443 host (ssh.github.com) means github.com.
#[must_use]
pub fn parse_remote(url: &str) -> Option<Remote> {
    let u = url.trim();
    let u = u.strip_prefix("git+").unwrap_or(u);
    let (host, path) = if let Some(scheme) = SCHEME.find(u) {
        let rest = &u[scheme.end()..];
        let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
        let host = authority.rsplit('@').next().unwrap_or(authority);
        (host.split(':').next().unwrap_or(host), path)
    } else {
        let caps = SCP.captures(u)?;
        (caps.get(1)?.as_str(), caps.get(2)?.as_str())
    };
    let path = path.trim_matches('/');
    let mut parts = path.strip_suffix(".git").unwrap_or(path).split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    if owner.is_empty() || name.is_empty() || host.is_empty() {
        return None;
    }
    let host = host.to_lowercase();
    Some(Remote {
        host: if host == "ssh.github.com" {
            "github.com".into()
        } else {
            host
        },
        owner: owner.into(),
        name: name.into(),
    })
}

/// The origin's default branch, by git alone: what this clone recorded as `origin/HEAD`, else
/// what the origin answers, else `main`.
pub async fn default_branch(root: &Path) -> String {
    let recorded = out(
        root,
        ["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .await;
    if let Some(name) = recorded.strip_prefix("origin/") {
        return name.to_owned();
    }
    // "ref: refs/heads/main\tHEAD"
    let asked = out(root, ["ls-remote", "--symref", "origin", "HEAD"]).await;
    asked
        .lines()
        .find_map(|l| l.strip_prefix("ref: refs/heads/"))
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("main")
        .to_owned()
}

/// The repo's origin remote, or `None` when it has none nit can read.
pub async fn origin(root: &Path) -> Option<Remote> {
    let root = root.to_owned();
    let url = tokio::task::spawn_blocking(move || remote_url(&root, "origin"))
        .await
        .ok()
        .flatten()?;
    parse_remote(&url)
}

/// How a host writes its addresses, by its name. One nit doesn't know is taken as GitHub's
/// shape: GitHub Enterprise has any name, and GitLab sends that shape on to its own.
#[must_use]
pub fn host_kind(host: &str) -> &'static str {
    match host {
        h if h.contains("gitlab") => "gitlab",
        h if h.contains("bitbucket") => "bitbucket",
        h if h.contains("gitea") || h.contains("codeberg") || h.contains("forgejo") => "gitea",
        _ => "github",
    }
}

/// Where the repository is on its host, from the origin's address and the branch's upstream:
/// no sign-in, no API. `base` is the branch the review compares against, and `pr` the pull
/// request it was opened for.
pub async fn host_web(root: &Path, base: &str, pr: Option<u64>) -> Option<nit_app::types::HostWeb> {
    let remote = origin(root).await?;
    let branch = current_branch(root).await;
    let detached = branch.is_empty() || branch == "HEAD";
    let upstream = out(
        root,
        [
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
    )
    .await;
    // A branch that tracks the base itself (made from it, never pushed) has no commit of its own there.
    // The default branch too, whatever the base is: a review can be compared with something else.
    let default = remote_head(root, "origin").unwrap_or_default();
    let on_default = upstream == default && default.strip_prefix("origin/") != Some(&branch);
    let pushed = !upstream.is_empty() && upstream != base && !on_default;
    let commit = if detached {
        // A pull request's worktree: its head came from the host.
        out(root, ["rev-parse", "HEAD"]).await
    } else if pushed {
        out(
            root,
            ["rev-parse", "--verify", "--quiet", "@{upstream}^{commit}"],
        )
        .await
    } else {
        String::new()
    };
    Some(nit_app::types::HostWeb {
        url: format!("https://{}/{}/{}", remote.host, remote.owner, remote.name),
        kind: host_kind(&remote.host),
        host: remote.host,
        commit: (!commit.is_empty()).then_some(commit),
        branch: (pushed && !detached).then(|| {
            upstream
                .split_once('/')
                .map_or(upstream.clone(), |(_, name)| name.to_owned())
        }),
        pr,
    })
}

/// A stable id for the repository, shared by its clones and worktrees: the origin's
/// host/owner/name, else the first commit.
pub async fn project_id(root: &Path) -> String {
    let key = match origin(root).await {
        Some(r) => format!("{}/{}/{}", r.host, r.owner, r.name).to_lowercase(),
        None => out(root, ["rev-list", "--max-parents=0", "HEAD"]).await,
    };
    let hex = format!("{:x}", Sha1::digest(key.as_bytes()));
    hex[..16].to_owned()
}

/// How many untracked files are diffed at once: 300 of them took 580 ms all at once and 540 ms
/// sixteen at a time.
const UNTRACKED_AT_ONCE: usize = 16;

/// How nit asks git for a patch it reads itself: `git <these> <what to compare>`. Your own git
/// settings are for the diffs you read. A patch nit parses always names its files `a/` and
/// `b/`, keeps a blank context line's space, shows a submodule as its commit, and holds the
/// file's own lines (no external program, no text conversion), so a line in it is a line of
/// the file. A name is written as it is, not quoted for its letters outside ASCII.
pub(crate) const PATCH: [&str; 20] = [
    "-c",
    "core.quotePath=false",
    "-c",
    "diff.noprefix=false",
    "-c",
    "diff.mnemonicPrefix=false",
    "-c",
    "diff.srcPrefix=a/",
    "-c",
    "diff.dstPrefix=b/",
    "-c",
    "diff.relative=false",
    "-c",
    "diff.suppressBlankEmpty=false",
    "-c",
    "diff.submodule=short",
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
];

/// An untracked file as a patch: one that adds it, or, when the commits under review deleted a
/// file of its name (`deleted`), its change from `base`'s. Two entries for one path, a deletion
/// and an addition, are not a file the page can show.
async fn added_file(
    root: &Path,
    base: &str,
    ignore_space: bool,
    file: String,
    deleted: bool,
) -> Option<Output> {
    if !deleted {
        let compared = ["--no-index", "--", "/dev/null", &file];
        return run(root, PATCH.into_iter().chain(compared)).await;
    }
    let was = format!("{base}:{file}");
    let space = ignore_space.then_some("-w");
    run(
        root,
        PATCH.into_iter().chain(space).chain([was.as_str(), &file]),
    )
    .await
}

/// `git diff <args>` for the tracked files, `args` ending with the base. When the checkout holds
/// nothing HEAD doesn't, that is HEAD's tree against the base's: git compares two trees in time
/// linear in the files, where its working-tree diff slows faster than the files grow (8 s
/// against 2.4 s for 100,000 changed files), and a big one is split by folder across runs on
/// every core (0.3 s). A checkout with changes of its own is read as before.
async fn tracked_patch(root: &Path, args: &[&str]) -> Vec<u8> {
    let base = args.last().copied().unwrap_or_default();
    let committed: Vec<String> = args
        .iter()
        .copied()
        .chain(["HEAD"])
        .map(str::to_owned)
        .collect();
    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    // Asked while git looks at the working tree (lstat of every file: most of a second for
    // 100,000), and dropped if the checkout has changes of its own.
    let split = async {
        let listed = run(
            root,
            ["diff", "--no-ext-diff", "--raw", "-z", "-M", base, "HEAD"],
        )
        .await
        .filter(|o| o.status.success())?;
        in_folders(
            root,
            &committed,
            &raw_entries(&listed.stdout),
            cores,
            ONE_RUN,
        )
        .await
    };
    // And the one run a small change needs, at the same time: a big one's is stopped unread.
    let whole = command(root)
        .args(&committed)
        .env(LITERAL_PATHS.0, LITERAL_PATHS.1)
        .kill_on_drop(true)
        .output();
    let own = run(root, ["diff", "--no-ext-diff", "--raw", "-z", "HEAD"]);
    let mut whole = std::pin::pin!(whole);
    let mut work = std::pin::pin!(async { tokio::join!(own, split) });
    let mut written = None;
    let (own, split) = loop {
        tokio::select! {
            done = &mut work => break done,
            out = &mut whole, if written.is_none() => written = Some(out),
        }
    };
    if !own.is_some_and(|o| o.status.success() && o.stdout.is_empty()) {
        return run(root, args).await.map_or_default(|o| o.stdout);
    }
    if let Some(patch) = split {
        return patch;
    }
    let written = match written {
        Some(out) => out,
        None => whole.await,
    };
    written.ok().map_or_default(|o| o.stdout)
}

/// Where a file's part of a patch starts.
static ENTRY: std::sync::LazyLock<Option<regex::bytes::Regex>> =
    std::sync::LazyLock::new(|| regex::bytes::Regex::new(r"(?m)^diff --git ").ok());

/// Below this many changed files git writes the patch in one run.
const ONE_RUN: usize = 2_000;
/// The most pathspecs a run is given: git matches every path against each of them.
const SPECS_PER_RUN: usize = 64;
/// The most renamed paths the run that finds renames is given, for the same reason (about 0.3 s
/// for 1,024 against 100,000 files).
const RENAMED_PATHS: usize = 1_024;

/// The patch `git <args>` writes for `entries` (its raw listing, in its order), from runs of whole
/// folders on `cores` cores. They leave renames out (`--no-renames`); one more run, given just
/// the renamed paths, finds those. Each file's part is then put where the listing has it, found
/// by its exact first line. `None` when the change is too small or too spread out to split, or
/// there are parts the listing doesn't name (a name git quotes): one run then.
async fn in_folders(
    root: &Path,
    args: &[String],
    entries: &[Vec<&str>],
    cores: usize,
    one_run: usize,
) -> Option<Vec<u8>> {
    let renames: Vec<&str> = entries
        .iter()
        .filter(|e| e.len() == 2)
        .flatten()
        .copied()
        .collect();
    let runs = by_folder(entries, cores, one_run);
    if runs.len() < 2 || renames.len() > RENAMED_PATHS {
        return None;
    }
    let plain: Vec<String> = args
        .iter()
        .filter(|a| *a != "-M")
        .cloned()
        .chain(["--no-renames".to_owned()])
        .collect();
    let mut asked: Vec<(&[String], Vec<String>)> = runs
        .into_iter()
        .map(|specs| (plain.as_slice(), specs))
        .collect();
    if !renames.is_empty() {
        asked.push((args, renames.iter().map(|p| (*p).to_owned()).collect()));
    }
    // Owned, so the stream of runs is Send whatever lifetimes the paths have.
    let asked: Vec<Vec<String>> = asked
        .into_iter()
        .map(|(args, specs)| {
            args.iter()
                .cloned()
                .chain(["--".to_owned()])
                .chain(specs)
                .collect()
        })
        .collect();
    let parts: Vec<Option<Output>> = futures_util::stream::iter(asked)
        .map(|run_args| async move { run(root, run_args).await })
        .buffered(cores)
        .collect()
        .await;
    let parts: Vec<Vec<u8>> = parts
        .into_iter()
        .map(|p| p.filter(|o| o.status.success()).map(|o| o.stdout))
        .collect::<Option<_>>()?;
    // Each file's part by its first line. A rename's two paths also come out of the folders as a
    // deletion and an addition, under first lines the listing never asks for.
    let entry_starts = ENTRY.as_ref()?;
    let mut by_header: std::collections::HashMap<&[u8], &[u8]> = std::collections::HashMap::new();
    for part in &parts {
        let mut starts: Vec<usize> = entry_starts.find_iter(part).map(|m| m.start()).collect();
        if starts.first() != Some(&0) {
            starts.insert(0, 0);
        }
        starts.push(part.len());
        for w in starts.windows(2) {
            let entry = &part[w[0]..w[1]];
            let header = entry.split(|&b| b == b'\n').next().unwrap_or_default();
            by_header.entry(header).or_insert(entry);
        }
    }
    let mut patch = Vec::with_capacity(parts.iter().map(Vec::len).sum());
    let mut known = std::collections::HashSet::new();
    for entry in entries {
        let (old, new) = (entry[0], entry[entry.len() - 1]);
        let header = format!("diff --git a/{old} b/{new}");
        // A file git writes nothing for (only whitespace changed, under -w) has no part.
        if let Some(part) = by_header.get(header.as_bytes()) {
            patch.extend_from_slice(part);
        }
        known.insert(header);
        // A rename's paths also come out of the folders, as a deletion and an addition.
        if entry.len() == 2 {
            known.extend(entry.iter().map(|p| format!("diff --git a/{p} b/{p}")));
        }
    }
    // A part the listing doesn't name (a name git quotes) means they don't agree.
    by_header
        .keys()
        .all(|h| std::str::from_utf8(h).is_ok_and(|h| known.contains(h)))
        .then_some(patch)
}

/// The paths of each entry of `git diff --raw -z`: one, or a rename's or copy's two. Empty when
/// a name isn't UTF-8.
fn raw_entries(raw: &[u8]) -> Vec<Vec<&str>> {
    let mut fields = raw.split(|&b| b == 0).filter(|f| !f.is_empty());
    let mut entries = Vec::new();
    while let Some(head) = fields.next() {
        // ":<mode> <mode> <sha> <sha> <status>", then its path or paths.
        let status = head.rsplit(|&b| b == b' ').next().and_then(|st| st.first());
        let count = if matches!(status, Some(b'R' | b'C')) {
            2
        } else {
            1
        };
        let paths: Vec<&str> = fields
            .by_ref()
            .take(count)
            .filter_map(|p| std::str::from_utf8(p).ok())
            .collect();
        if paths.len() < count {
            return Vec::new();
        }
        entries.push(paths);
    }
    entries
}

/// The changed paths cut into about `cores` runs of whole folders, each a few pathspecs. None
/// when the change is small, or its files are too spread out for a few folders to hold them.
fn by_folder(entries: &[Vec<&str>], cores: usize, one_run: usize) -> Vec<Vec<String>> {
    let mut paths: Vec<&str> = entries.iter().flatten().copied().collect();
    if paths.len() < one_run {
        return Vec::new();
    }
    // Git's order is the bytes' order.
    paths.sort_unstable();
    paths.dedup();
    let target = paths.len().div_ceil(cores);
    // Folders (or files) of at most `target` paths, in order: a folder too big is cut into what
    // it holds.
    let mut units: Vec<(&str, std::ops::Range<usize>)> = Vec::new();
    let mut stack = vec![("", 0..paths.len())];
    while let Some((prefix, range)) = stack.pop() {
        if range.len() <= target {
            // A folder keeps its slash: "a/b/" is the folder's paths, never a file "a/b".
            units.push((prefix, range));
            continue;
        }
        let mut children = Vec::new();
        let mut at = range.start;
        while at < range.end {
            let rest = &paths[at][prefix.len()..];
            let child = match rest.find('/') {
                Some(slash) => &paths[at][..=prefix.len() + slash],
                None => paths[at],
            };
            let end = at
                + paths[at..range.end].partition_point(|p| {
                    p.starts_with(child) && (child.ends_with('/') || *p == child)
                });
            children.push((child, at..end));
            at = end;
        }
        stack.extend(children.into_iter().rev());
    }
    if units.len() > cores * SPECS_PER_RUN {
        return Vec::new();
    }
    // Units into runs of about `target` paths each.
    let mut runs: Vec<Vec<String>> = vec![Vec::new()];
    let mut size = 0;
    for (spec, range) in &units {
        if size >= target {
            runs.push(Vec::new());
            size = 0;
        }
        size += range.len();
        if let Some(run) = runs.last_mut() {
            run.push((*spec).to_owned());
        }
    }
    runs
}

/// The paths `patch` deletes, each with where its entry is in the text. A name git had to quote
/// is left out: nit asks for names unquoted, so that is one with a quote or a control character.
fn deletions(patch: &str) -> Vec<(&str, std::ops::Range<usize>)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = patch[at..]
        .find("diff --git a/")
        .map(|i| at + i)
        .filter(|&i| i == 0 || patch.as_bytes()[i - 1] == b'\n')
    {
        let end = patch[start + 1..]
            .find("\ndiff --git ")
            .map_or(patch.len(), |i| start + 1 + i + 1);
        let entry = &patch[start..end];
        let mut lines = entry.lines();
        let names = lines.next().and_then(|l| l.strip_prefix("diff --git a/"));
        if let Some(names) = names.filter(|_| {
            lines
                .next()
                .is_some_and(|l| l.starts_with("deleted file mode "))
        }) {
            // `a/<name> b/<name>`, the same name twice.
            let name = &names[..names.len().saturating_sub(3) / 2];
            if names.len() > 3 && names == format!("{name} b/{name}") {
                found.push((name, start..end));
            }
        }
        at = end;
    }
    found
}

/// The review's patch against `base`: committed, staged, unstaged and untracked changes.
/// `ignore_space` leaves out whitespace changes (-w); a file where only whitespace changed drops out.
pub async fn diff(root: &Path, base: &str, ignore_space: bool) -> String {
    let mut args = PATCH.to_vec();
    args.push("-M");
    if ignore_space {
        args.push("-w");
    }
    args.push(base);
    let tracked = tracked_patch(root, &args).await;
    // NUL between names (-z): a line each would come quoted for any letter outside ASCII, and
    // a quoted name is not the file's.
    let untracked = run(root, ["ls-files", "-z", "--others", "--exclude-standard"])
        .await
        .map_or_default(|o| o.stdout);
    let untracked = String::from_utf8_lossy(&untracked);
    // One git process per untracked file (git has no way to ask for several); a few
    // at a time, in order, so hundreds of new files don't start hundreds of processes at once.
    let files: Vec<String> = untracked
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect();
    let mut text = String::from_utf8_lossy(&tracked).into_owned();
    // A file the commits deleted that is back on disk, untracked: its one entry is what it is
    // now against the base's, so the deletion's own entry goes.
    let untracked: std::collections::HashSet<&str> = files.iter().map(String::as_str).collect();
    let back: Vec<(String, std::ops::Range<usize>)> = if untracked.is_empty() {
        Vec::new()
    } else {
        deletions(&text)
            .into_iter()
            .filter(|(name, _)| untracked.contains(name))
            .map(|(name, at)| (name.to_owned(), at))
            .collect()
    };
    for (_, at) in back.iter().rev() {
        text.replace_range(at.clone(), "");
    }
    let back: std::collections::HashSet<String> = back.into_iter().map(|(name, _)| name).collect();
    let added: Vec<Option<Output>> = futures_util::stream::iter(files.into_iter().map(|file| {
        let deleted = back.contains(&file);
        added_file(root, base, ignore_space, file, deleted)
    }))
    .buffered(UNTRACKED_AT_ONCE)
    .collect()
    .await;
    for o in added.into_iter().flatten() {
        text.push_str(&String::from_utf8_lossy(&o.stdout));
    }
    text
}

/// `path` resolved against `root` without touching the disk, as Node's `path.resolve` does.
fn resolve(root: &Path, path: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for c in root.join(path).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The real path of `p`, following symlinks through its nearest existing ancestor (new files
/// don't exist yet).
#[must_use]
pub fn real_of(p: &Path) -> PathBuf {
    for dir in p.ancestors() {
        if let Ok(real) = std::fs::canonicalize(dir) {
            return match p.strip_prefix(dir) {
                Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
                _ => real,
            };
        }
    }
    p.to_owned()
}

/// A path inside the repo, not the repo itself, judged as written.
fn in_repo(root: &Path, path: &str) -> anyhow::Result<PathBuf> {
    let full = resolve(root, path);
    match full.strip_prefix(resolve(root, "")) {
        Ok(rel) if !rel.as_os_str().is_empty() => Ok(full),
        _ => anyhow::bail!("path outside repo: {path}"),
    }
}

/// `path` inside the repository, refusing anything that leaves it, symlinks included.
///
/// # Errors
/// When the path escapes the repository.
pub fn safe_path(root: &Path, path: &str) -> anyhow::Result<PathBuf> {
    let full = in_repo(root, path)?;
    if !real_of(&full).starts_with(real_of(&resolve(root, ""))) {
        anyhow::bail!("path outside repo: {path}");
    }
    Ok(full)
}

/// Reads at a full sha (a commit's files never change), kept by how much text they hold: a big
/// review's old sides added up to hundreds of MB.
const MAX_AT_REF_CHARS: u64 = 16_000_000;
static AT_REF: LazyLock<moka::future::Cache<String, Option<String>>> = LazyLock::new(|| {
    moka::future::Cache::builder()
        .max_capacity(MAX_AT_REF_CHARS)
        // A missing file still weighs its key, so misses cannot pile up unbounded.
        .weigher(|key: &String, text: &Option<String>| {
            u32::try_from(key.len() + text.as_ref().map_or(0, String::len)).unwrap_or(u32::MAX)
        })
        .build()
});
static FULL_SHA: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new("^[0-9a-f]{40}([0-9a-f]{24})?$").unwrap_or_else(|_| unreachable!())
});

/// The dated files among `added` (a migration's `20261117234701_…`) that are older than the
/// newest dated file in their folder on `base`: `(added, newest)`. Whatever runs a folder's files
/// in name order runs such a file out of order, or never where it already ran the newer one.
pub async fn backdated(root: &Path, base: &str, added: &[String]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for path in added {
        // Only what runs in name order: a migration (in a migrations or migrate folder, or SQL).
        // A dated note or plan elsewhere sorts by date too, and running out of order means
        // nothing for it.
        let lower = path.to_ascii_lowercase();
        let sql = Path::new(path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("sql"));
        if !(lower.contains("migrat") || sql) {
            continue;
        }
        let Some(stamp) = nit_core::stamp(path) else {
            continue;
        };
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let mut args = vec!["ls-tree", "--name-only", base];
        let inside = format!("{folder}/");
        if !folder.is_empty() {
            args.extend(["--", &inside]);
        }
        let listed = out(root, &args).await;
        let newest = listed
            .lines()
            .filter_map(|p| Some((nit_core::stamp(p)?, p)))
            .max();
        if let Some((_, file)) = newest.filter(|(newer, _)| *newer > stamp) {
            found.push((path.clone(), file.to_owned()));
        }
    }
    found
}

/// # Errors
/// When the path is not safe.
pub async fn read_at_ref(root: &Path, git_ref: &str, path: &str) -> anyhow::Result<Option<String>> {
    in_repo(root, path)?;
    let read = async {
        bytes_at(root, git_ref, path)
            .await
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    // At a full sha (the session's merge base) the answer is kept, and asked for once.
    if FULL_SHA.is_match(git_ref) {
        let key = format!("{}\0{git_ref}\0{path}", root.display());
        return Ok(AT_REF.get_with(key, read).await);
    }
    Ok(read.await)
}

/// The blob at `<git_ref>:<path>`, as `git show` prints it; `None` when it isn't a file there.
async fn bytes_at(root: &Path, git_ref: &str, path: &str) -> Option<Vec<u8>> {
    let (root, spec) = (root.to_owned(), format!("{git_ref}:{path}"));
    tokio::task::spawn_blocking(move || blob(&root, &spec))
        .await
        .ok()
        .flatten()
}

/// The bytes `spec` (`<commit>:<path>`) names, when it names a file.
#[must_use]
pub fn blob(root: &Path, spec: &str) -> Option<Vec<u8>> {
    with_repo(root, |r| {
        let object = r.rev_parse_single(spec).ok()?.object().ok()?;
        (object.kind == gix::object::Kind::Blob).then(|| object.detach().data)
    })
}

/// The file the object `id` (full hex) is.
#[must_use]
pub fn blob_by_id(root: &Path, id: &str) -> Option<Vec<u8>> {
    let id = gix::ObjectId::from_hex(id.as_bytes()).ok()?;
    with_repo(root, |r| {
        let object = r.find_object(id).ok()?;
        (object.kind == gix::object::Kind::Blob).then(|| object.detach().data)
    })
}

/// What a thread's kept repository holds of delta bases at most: git keeps 96 MiB in its one
/// thread; a source file's bases are a few KiB, and each reading thread has its own.
const DELTA_BASES: usize = 8 * 1024 * 1024;

/// `read` with the repository at `root`. A thread keeps the one it opened: opening one loads
/// its pack indexes again, and a review reads a file of the base for each of thousands of files.
/// gix looks for new packs when an object isn't in the ones it has.
fn with_repo<T>(root: &Path, read: impl FnOnce(&gix::Repository) -> Option<T>) -> Option<T> {
    thread_local! {
        static OPEN: std::cell::RefCell<Option<(PathBuf, gix::Repository)>> = const { std::cell::RefCell::new(None) };
    }
    OPEN.with_borrow_mut(|open| {
        if open.as_ref().is_none_or(|(at, _)| at != root) {
            let mut r = repo(root)?;
            // The bases of delta chains, as git keeps them: without them every file read
            // inflates its chain from the start (most of 4 s for 100,000 files).
            r.objects.set_pack_cache(|| {
                Box::new(gix::odb::pack::cache::lru::MemoryCappedHashmap::new(
                    DELTA_BASES,
                ))
            });
            *open = Some((root.to_owned(), r));
        }
        read(&open.as_ref()?.1)
    })
}

/// A file's bytes at `git_ref` (an image, say), or `None` when it isn't there or the path isn't
/// safe.
pub async fn bytes_at_ref(root: &Path, git_ref: &str, path: &str) -> Option<Vec<u8>> {
    in_repo(root, path).ok()?;
    bytes_at(root, git_ref, path).await
}

/// The file in the working tree, or `None` when it is missing or not safe.
pub async fn read_working(root: &Path, path: &str) -> Option<String> {
    let bytes = tokio::fs::read(safe_path(root, path).ok()?).await.ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Writes `file` whole: under another name beside it first, then renamed over it, so a reader
/// never sees half a file and a write that fails leaves the file as it was. It keeps the
/// file's permissions, and a link is written through to the file it names.
///
/// # Errors
/// When the folder can't be made or the file written.
pub async fn write_file(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // A name of each write's own: two writes of one file in this process never share it.
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(parent) = file.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    // A link stays a link: the file it names is the one replaced.
    let real = tokio::fs::canonicalize(file).await;
    let file = real.as_deref().unwrap_or(file);
    let write = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(format!(".nit-{}-{write}", std::process::id()));
    let temporary = file.with_file_name(name);
    let written = async {
        tokio::fs::write(&temporary, bytes).await?;
        if let Ok(meta) = tokio::fs::metadata(file).await {
            let _ = tokio::fs::set_permissions(&temporary, meta.permissions()).await;
        }
        tokio::fs::rename(&temporary, file).await
    }
    .await;
    if written.is_err() {
        // Nothing of nit's is left beside the file.
        let _ = tokio::fs::remove_file(&temporary).await;
    }
    written
}

/// `git ls-files`.
pub async fn ls_files(root: &Path) -> Vec<String> {
    // NUL between names: a line each would come quoted for any letter outside ASCII.
    out(root, ["ls-files", "-z"])
        .await
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[tokio::test]
    async fn a_line_is_followed_through_the_lines_added_and_taken_above_it() {
        let dir = repo();
        let d = dir.path();
        let lines: Vec<String> = (1..=20).map(|i| format!("l{i}")).collect();
        std::fs::write(d.join("f.txt"), lines.join("\n") + "\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-q", "-m", "f"]);
        let head = git(d, &["rev-parse", "HEAD"]);
        // Three new lines after l2, l5 changed, l10 and l11 gone.
        let mut text: Vec<String> = (1..=20).map(|i| format!("l{i}")).collect();
        text[4] = "five".into();
        text.drain(9..11);
        for (i, new) in ["a", "b", "c"].iter().enumerate() {
            text.insert(2 + i, (*new).into());
        }
        std::fs::write(d.join("f.txt"), text.join("\n") + "\n").unwrap();
        let changes = changes_since(d, head.trim(), "f.txt").await.unwrap();
        let at = |line| follow_line(line, &changes);
        assert_eq!(at(1), Some(1));
        assert_eq!(at(3), Some(6));
        assert_eq!(at(5), None);
        assert_eq!(at(9), Some(12));
        assert_eq!(at(10), None);
        assert_eq!(at(12), Some(13));
        assert_eq!(at(20), Some(21));
        // And back.
        let back = |line| line_before(line, &changes);
        assert_eq!(back(6), Some(3));
        assert_eq!(back(3), None);
        assert_eq!(back(8), None);
        assert_eq!(back(13), Some(12));
        assert_eq!(back(21), Some(20));
        assert_eq!(hunk_header("@@ -0,0 +1,3 @@"), Some(((0, 0), (1, 3))));
        assert_eq!(follow_line(1, &vec![((0, 0), (1, 3))]), Some(4));
    }

    #[tokio::test]
    async fn a_patch_cut_into_runs_by_folder_is_the_one_patch() {
        use std::fmt::Write as _;
        let dir = repo();
        let d = dir.path();
        let write = |p: &str, text: &str| {
            let file = d.join(p);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        let body = |i: usize, edit: &str| {
            (0..30).fold(String::new(), |mut out, n| {
                let _ = writeln!(out, "line {i} {n}{}", if n == 5 { edit } else { "" });
                out
            })
        };
        let names: Vec<String> = (0..60)
            .map(|i| match i % 6 {
                0 => format!("a/f{i}.ts"),
                1 => format!("a/b/f{i}.ts"),
                2 => format!("c/f{i}.ts"),
                3 => format!("sp ace/f{i}.ts"),
                4 => format!("e-f/f{i}.ts"),
                _ => format!("f{i}.ts"),
            })
            .collect();
        for (i, n) in names.iter().enumerate() {
            write(n, &body(i, ""));
        }
        write("e", "a file that becomes a folder\n");
        git(d, &["add", "."]);
        git(d, &["commit", "-q", "-m", "base"]);
        let base = git(d, &["rev-parse", "HEAD"]).trim().to_owned();
        for (i, n) in names.iter().enumerate().skip(1) {
            // Some only gain a trailing space: under -w git writes nothing for them.
            write(n, &body(i, if i % 5 == 0 { " " } else { " changed" }));
        }
        // Renamed into another folder, deleted, and a file turned into a folder: "e" is a
        // pathspec that takes "e/" too, and git puts "e-f/" between them.
        git(d, &["mv", &names[0], "c/moved.ts"]);
        git(d, &["rm", "-q", "-f", &names[7]]);
        git(d, &["rm", "-q", "e"]);
        write("e/inside.ts", "now a folder\n");
        git(d, &["add", "."]);
        git(d, &["commit", "-q", "-m", "change"]);
        let mut args: Vec<String> = PATCH.iter().map(|a| (*a).to_owned()).collect();
        args.extend(["-M".to_owned(), base.clone(), "HEAD".to_owned()]);
        let whole = run(d, &args).await.unwrap().stdout;
        let listed = run(
            d,
            ["diff", "--no-ext-diff", "--raw", "-z", "-M", &base, "HEAD"],
        )
        .await
        .unwrap()
        .stdout;
        let entries = raw_entries(&listed);
        assert!(entries.iter().any(|e| e.len() == 2), "a rename");
        let mut spaced = args.clone();
        spaced.insert(spaced.len() - 2, "-w".to_owned());
        let whole_spaced = run(d, &spaced).await.unwrap().stdout;
        assert!(whole_spaced.len() < whole.len(), "-w leaves files out");
        for cores in [2, 3, 4, 7] {
            for (args, whole) in [(&args, &whole), (&spaced, &whole_spaced)] {
                let cut = in_folders(d, args, &entries, cores, 1).await;
                assert_eq!(
                    String::from_utf8_lossy(&cut.expect("cut into runs")),
                    String::from_utf8_lossy(whole),
                    "{cores} cores, {args:?}"
                );
            }
        }
        // A small change stays one run.
        assert_eq!(in_folders(d, &args, &entries, 4, 1000).await, None);
        // So does one with a name git quotes: its part's first line isn't the listing's.
        write("c/q\"uote.ts", "quoted\n");
        git(d, &["add", "."]);
        git(d, &["commit", "-q", "-m", "quoted"]);
        let listed = run(
            d,
            ["diff", "--no-ext-diff", "--raw", "-z", "-M", &base, "HEAD"],
        )
        .await
        .unwrap()
        .stdout;
        assert_eq!(
            in_folders(d, &args, &raw_entries(&listed), 4, 1).await,
            None
        );
    }

    /// A throwaway repo with one commit on main.
    pub(crate) fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-q", "-m", "init"]);
        dir
    }

    pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
        let o = std::process::Command::new("git")
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    }

    #[test]
    fn git_runs_on_its_own_folder_without_optional_locks() {
        let cmd = command(Path::new("."));
        let envs: Vec<_> = cmd.as_std().get_envs().collect();
        for var in LOCATION_VARS {
            assert!(envs.contains(&(OsStr::new(var), None)), "{var}");
        }
        assert!(envs.contains(&(OsStr::new("GIT_OPTIONAL_LOCKS"), Some(OsStr::new("0")))));
    }

    #[test]
    fn parse_remote_reads_every_origin_form_git_accepts() {
        let want = Some(Remote {
            host: "github.com".into(),
            owner: "acme".into(),
            name: "shop".into(),
        });
        assert_eq!(
            parse_remote("ssh://git@ssh.github.com:443/acme/shop.git"),
            want
        );
        assert_eq!(parse_remote("git@github.com:acme/shop.git"), want);
        assert_eq!(parse_remote("https://github.com/acme/shop"), want);
        assert_eq!(parse_remote("https://github.com/acme/shop.git/"), want);
        assert_eq!(parse_remote("git+https://github.com/acme/shop.git"), want);
        assert_eq!(
            parse_remote("ssh://git@ghe.example.com:2222/team/tool.git"),
            Some(Remote {
                host: "ghe.example.com".into(),
                owner: "team".into(),
                name: "tool".into()
            })
        );
        assert_eq!(parse_remote("not a remote"), None);
        assert_eq!(parse_remote(""), None);
    }

    #[tokio::test]
    async fn the_branches_to_compare_with_leave_out_the_one_checked_out() {
        let dir = repo();
        let root = dir.path();
        git(root, &["branch", "feature/a"]);
        git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(
            root,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        );
        let mut found = branches(root).await;
        found.sort();
        assert_eq!(found, ["feature/a", "origin/main"]);
    }

    #[tokio::test]
    async fn base_branch_and_project() {
        let dir = repo();
        let root = repo_root(dir.path()).await.unwrap();
        assert_eq!(
            std::fs::canonicalize(&root).unwrap(),
            std::fs::canonicalize(dir.path()).unwrap()
        );
        assert_eq!(resolve_base(&root, None).await.unwrap(), "main");
        assert_eq!(resolve_base(&root, Some("main")).await.unwrap(), "main");
        let e = resolve_base(&root, Some("nope")).await.unwrap_err();
        assert_eq!(e.to_string(), "There's no branch or commit called nope");
        // Never an option of git's.
        assert!(resolve_base(&root, Some("--all")).await.is_err());
        assert_eq!(current_branch(&root).await, "main");
        let head = git(&root, &["rev-parse", "HEAD"]);
        assert_eq!(
            merge_base(&root, "main").await.as_deref(),
            Some(head.trim())
        );
        assert_eq!(merge_base(&root, "nope").await, None);
        let id = project_id(&root).await;
        assert_eq!(
            id,
            format!("{:x}", Sha1::digest(head.trim()))
                .get(..16)
                .unwrap()
        );
        git(
            &root,
            &["remote", "add", "origin", "git@github.com:Acme/Shop.git"],
        );
        assert_eq!(
            project_id(&root).await,
            format!("{:x}", Sha1::digest("github.com/acme/shop"))[..16]
        );
        git(&root, &["checkout", "-q", "--detach"]);
        assert_eq!(
            current_branch(&root).await,
            git(&root, &["rev-parse", "--short", "HEAD"]).trim()
        );
    }

    #[tokio::test]
    async fn the_files_unlike_a_commit_are_the_edited_removed_and_untracked_ones() {
        let dir = repo();
        let d = dir.path();
        for name in [
            "same.ts",
            "edited.ts",
            "naïve.ts",
            "gone.ts",
            "untracked.ts",
        ] {
            std::fs::write(d.join(name), "one\n").unwrap();
        }
        git(d, &["add", "."]);
        git(d, &["commit", "-q", "-m", "a"]);
        let head = head(d).await;
        assert_eq!(unlike(d, &head).await, Some(HashSet::new()));
        std::fs::write(d.join("edited.ts"), "two\n").unwrap();
        std::fs::write(d.join("naïve.ts"), "two\n").unwrap();
        std::fs::remove_file(d.join("gone.ts")).unwrap();
        git(d, &["rm", "-q", "--cached", "untracked.ts"]);
        let unlike_now = unlike(d, &head).await.unwrap();
        let mut names: Vec<&str> = unlike_now.iter().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["edited.ts", "gone.ts", "naïve.ts", "untracked.ts"]);
        // A commit this clone doesn't have says nothing, rather than that nothing differs.
        assert_eq!(unlike(d, &"0".repeat(40)).await, None);
    }

    #[tokio::test]
    async fn diff_has_tracked_and_untracked_changes() {
        let dir = repo();
        let root = dir.path();
        std::fs::write(root.join("a.txt"), "one  \ntwo\n").unwrap();
        std::fs::write(root.join("new.txt"), "fresh\n").unwrap();
        let d = diff(root, "main", false).await;
        assert!(d.contains("+two"), "{d}");
        assert!(d.contains("+fresh"), "{d}");
        assert!(d.contains("b/new.txt"), "{d}");
        std::fs::write(root.join("a.txt"), "one  \n").unwrap();
        assert!(!diff(root, "main", true).await.contains("a.txt"));
    }

    /// A file deleted in a commit and back on disk untracked is one entry, not a deletion and
    /// an addition of the same path (sidwebworks/nit#3).
    #[tokio::test]
    async fn a_file_the_branch_deleted_that_is_back_untracked_is_one_entry() {
        let dir = repo();
        let root = dir.path();
        std::fs::create_dir(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/notes.md"), "original\n").unwrap();
        std::fs::write(root.join("gone.md"), "gone\n").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", "base"]);
        git(root, &["branch", "was"]);
        git(root, &["rm", "-q", "docs/notes.md", "gone.md"]);
        git(root, &["commit", "-qm", "delete them"]);
        let entries =
            |d: &str, path: &str| d.matches(&format!("diff --git a/{path} b/{path}")).count();

        // Back with other text: one entry, a change from the base's.
        std::fs::create_dir(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/notes.md"), "recreated\n").unwrap();
        let d = diff(root, "was", false).await;
        assert_eq!(entries(&d, "docs/notes.md"), 1, "{d}");
        assert!(d.contains("-original") && d.contains("+recreated"), "{d}");
        assert!(
            !d.contains("new file mode") && d.matches("deleted file mode").count() == 1,
            "{d}"
        );
        // One only deleted is still a deletion.
        assert_eq!(entries(&d, "gone.md"), 1, "{d}");
        assert!(d.contains("-gone"), "{d}");

        // Back as it was in the base: nothing changed, so no entry at all.
        std::fs::write(root.join("docs/notes.md"), "original\n").unwrap();
        let d = diff(root, "was", false).await;
        assert_eq!(entries(&d, "docs/notes.md"), 0, "{d}");
        // Back with only its spacing changed, and spacing left out: no entry either.
        std::fs::write(root.join("docs/notes.md"), "original  \n").unwrap();
        assert_eq!(entries(&diff(root, "was", true).await, "docs/notes.md"), 0);
        assert_eq!(entries(&diff(root, "was", false).await, "docs/notes.md"), 1);
    }

    /// git quotes a name it prints when the name has letters outside ASCII: nit reads names
    /// that are never quoted for that.
    #[tokio::test]
    async fn a_file_named_in_any_letters_is_in_the_patch_and_the_list() {
        let dir = repo();
        let root = dir.path();
        std::fs::write(root.join("naïve.txt"), "one\n").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", "named"]);
        std::fs::write(root.join("naïve.txt"), "two\n").unwrap();
        std::fs::write(root.join("café.txt"), "fresh\n").unwrap();
        let d = diff(root, "HEAD", false).await;
        assert!(d.contains("diff --git a/naïve.txt b/naïve.txt"), "{d}");
        assert!(d.contains("diff --git a/café.txt b/café.txt"), "{d}");
        assert!(d.contains("+fresh"), "an untracked one is read: {d}");
        assert_eq!(ls_files(root).await, ["a.txt", "naïve.txt"]);
    }

    /// The patch is nit's to read, whatever your git config makes of a diff you read yourself.
    #[tokio::test]
    async fn the_patch_reads_the_same_whatever_your_diff_settings() {
        let dir = repo();
        let root = dir.path();
        std::fs::write(root.join("a.txt"), "one\n\nthree\nfour\n").unwrap();
        git(root, &["commit", "-qam", "more lines"]);
        std::fs::write(root.join("a.txt"), "one\n\nthree\nFOUR\n").unwrap();
        std::fs::write(root.join("new.txt"), "fresh\n").unwrap();
        let plain = diff(root, "HEAD", false).await;
        assert!(plain.contains("diff --git a/a.txt b/a.txt"), "{plain}");
        for setting in [
            "diff.mnemonicPrefix",
            "diff.noprefix",
            "diff.suppressBlankEmpty",
        ] {
            git(root, &["config", setting, "true"]);
            assert_eq!(diff(root, "HEAD", false).await, plain, "{setting}");
            git(root, &["config", "--unset", setting]);
        }
    }

    #[tokio::test]
    async fn paths_stay_inside_the_repo() {
        let dir = repo();
        let root = dir.path();
        assert!(safe_path(root, "a.txt").is_ok());
        assert!(safe_path(root, "new/dir/file.txt").is_ok());
        assert!(safe_path(root, "../x").is_err());
        assert!(safe_path(root, "").is_err());
        assert!(safe_path(root, "/etc/passwd").is_err());
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
        assert!(safe_path(root, "link/secret").is_err());
        assert_eq!(read_working(root, "a.txt").await.as_deref(), Some("one\n"));
        assert_eq!(read_working(root, "missing.txt").await, None);
        assert_eq!(read_working(root, "../a.txt").await, None);

        std::fs::write(root.join("a.txt"), "changed\n").unwrap();
        let head = git(root, &["rev-parse", "HEAD"]);
        for _ in 0..2 {
            assert_eq!(
                read_at_ref(root, head.trim(), "a.txt")
                    .await
                    .unwrap()
                    .as_deref(),
                Some("one\n")
            );
        }
        assert_eq!(read_at_ref(root, "main", "gone.txt").await.unwrap(), None);
        assert!(read_at_ref(root, "main", "../a.txt").await.is_err());
        assert_eq!(
            bytes_at_ref(root, "main", "a.txt").await.as_deref(),
            Some(&b"one\n"[..])
        );
        assert_eq!(ls_files(root).await, ["a.txt"]);
    }

    /// What the git program says, for comparing: stdout, or `None` when it fails.
    fn by_git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
        let o = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        o.status.success().then_some(o.stdout)
    }

    fn trimmed(b: Option<Vec<u8>>) -> Option<String> {
        b.map(|b| String::from_utf8_lossy(&b).trim().to_owned())
    }

    /// gix's reads give what git gives, in each shape a repository can be in.
    async fn same_as_git(d: &Path) {
        let head = trimmed(by_git(d, &["rev-parse", "HEAD"])).unwrap();
        assert_eq!(super::head(d).await, head, "HEAD");
        for spec in [
            "HEAD:a.txt",
            "main:a.txt",
            "main:dir/b.txt",
            "HEAD~1:a.txt",
            "main:gone.txt",
            "main:dir",
            &format!("{head}:a.txt"),
        ] {
            assert_eq!(
                blob(d, spec),
                by_git(d, &["show", spec]).filter(|_| !spec.ends_with(":dir")),
                "{spec}"
            );
        }
        assert_eq!(
            remote_url(d, "origin"),
            trimmed(by_git(d, &["remote", "get-url", "origin"])),
            "origin"
        );
        assert_eq!(
            remote_head(d, "origin"),
            trimmed(by_git(
                d,
                &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]
            )),
            "origin/HEAD"
        );
        for path in ["a.txt", "dir/b.txt", "untracked.txt"] {
            assert_eq!(
                tracked(d, path),
                by_git(d, &["ls-files", "--error-unmatch", path]).is_some(),
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn in_process_reads_match_git() {
        let dir = repo();
        let d = dir.path();
        std::fs::create_dir(d.join("dir")).unwrap();
        std::fs::write(d.join("dir/b.txt"), "b\n").unwrap();
        std::fs::write(d.join("a.txt"), "two\n").unwrap();
        git(d, &["add", "."]);
        git(d, &["commit", "-qm", "two"]);
        std::fs::write(d.join("untracked.txt"), "u\n").unwrap();
        // An origin spelled through insteadOf, and its HEAD pointing at main.
        git(d, &["config", "url.https://github.com/.insteadOf", "gh:"]);
        git(d, &["remote", "add", "origin", "gh:acme/widgets.git"]);
        git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(
            d,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        );
        assert_eq!(
            remote_url(d, "origin").as_deref(),
            Some("https://github.com/acme/widgets.git")
        );
        same_as_git(d).await;
        // Packed refs.
        git(d, &["pack-refs", "--all"]);
        same_as_git(d).await;
        // A detached HEAD.
        git(d, &["checkout", "-q", "--detach", "HEAD~1"]);
        same_as_git(d).await;
        // A linked worktree.
        git(d, &["checkout", "-q", "main"]);
        let wt = tempfile::tempdir().unwrap();
        let w = wt.path().join("w");
        git(
            d,
            &["worktree", "add", "-q", "-b", "other", w.to_str().unwrap()],
        );
        std::fs::write(w.join("a.txt"), "three\n").unwrap();
        git(&w, &["commit", "-qam", "three"]);
        std::fs::write(w.join("untracked.txt"), "u\n").unwrap();
        same_as_git(&w).await;
        // No repository at all.
        let none = tempfile::tempdir().unwrap();
        assert_eq!(super::head(none.path()).await, "");
        assert_eq!(blob(none.path(), "HEAD:a.txt"), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn writes_of_one_file_at_once_each_land_whole() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f.txt");
        let (a, b) = (vec![b'a'; 1 << 20], vec![b'b'; 1 << 20]);
        for _ in 0..20 {
            let (x, y) = tokio::join!(write_file(&file, &a), write_file(&file, &b));
            x.unwrap();
            y.unwrap();
            let got = std::fs::read(&file).unwrap();
            assert!(got == a || got == b, "a mix of both writes");
        }
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "only the file, no temporary beside it");
    }

    #[tokio::test]
    async fn a_dated_file_older_than_its_folders_newest_on_the_base_is_backdated() {
        let dir = repo();
        let root = dir.path();
        std::fs::create_dir_all(root.join("db/migrations")).unwrap();
        for name in ["20261117205342_a.sql", "20261118225421_b.sql"] {
            std::fs::write(root.join("db/migrations").join(name), "select 1;\n").unwrap();
        }
        git(root, &["add", "."]);
        git(root, &["commit", "-q", "-m", "migrations"]);
        let added = [
            "db/migrations/20261117234701_late.sql",
            "db/migrations/20261119125737_fine.sql",
            "db/seed.sql",
            "notes/2026-01-01-new-folder.md",
        ]
        .map(String::from);
        assert_eq!(
            backdated(root, "main", &added).await,
            [(
                "db/migrations/20261117234701_late.sql".to_owned(),
                "db/migrations/20261118225421_b.sql".to_owned()
            )]
        );
    }
}
