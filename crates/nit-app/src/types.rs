//! The page's wire shapes that more than one part of the server uses, as `web/core/types.ts` defines
//! them. Field names and values must match it exactly: the page is unchanged.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Additions,
    Deletions,
}

/// Why Claude proposed a comment: what it checked, and the rule it relies on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub verdict: Verdict,
    pub severity: Severity,
    pub trigger: Option<String>,
    pub evidence: Vec<String>,
    pub guideline: Option<GuidelineQuote>,
    /// `structure` for how the change is built (duplication, a function doing two jobs, a
    /// needless abstraction); none for what it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The reviewer dismissed it. It is kept, folded where it was, as a resolved thread is on
    /// GitHub: never posted, and there to come back to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dismissed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verdict {
    Confirmed,
    Plausible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Important,
    Nit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct GuidelineQuote {
    pub file: String,
    pub quote: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: String,
    pub path: String,
    pub side: Side,
    pub start: u32,
    pub end: u32,
    pub body: String,
    /// Replacement text for lines start..end on the additions side.
    pub suggestion: Option<String>,
    /// The commented lines' text when the draft was written, to re-anchor it later.
    pub anchor: Vec<String>,
    /// A reply to an existing GitHub review thread (its id), posted with the review.
    #[serde(default)]
    pub reply_to: Option<String>,
    /// Set while this is Claude's proposal: never posted or applied until accepted.
    #[serde(default)]
    pub proposal: Option<Proposal>,
    /// The thread with your coding agent under it, oldest first: its answers and yours. nit
    /// writes it, never the page.
    #[serde(default)]
    pub replies: Vec<Reply>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// One message under a comment, between you and your coding agent (`nit mcp`'s `reply`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    /// `agent` or `you`.
    pub from: String,
    pub body: String,
    pub at: i64,
    /// The agent's: the files it changed since its last answer, and the snapshots around them,
    /// for what changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ChangedFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

impl Draft {
    /// Waiting on your coding agent: your own comment on the code, neither an AI proposal nor a
    /// reply to GitHub, that the agent hasn't answered since you last wrote.
    #[must_use]
    pub fn for_agent(&self) -> bool {
        self.proposal.is_none()
            && self.reply_to.is_none()
            && (!self.body.trim().is_empty() || self.suggestion.is_some())
            && self.replies.last().is_none_or(|r| r.from == "you")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileCategory {
    Generated,
    Test,
    Docs,
    Formatting,
}

/// A few files that belong together, in the order to read them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct GuideChapter {
    pub title: String,
    pub why: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskTurn {
    pub question: String,
    pub answer: String,
    pub at: i64,
}

/// A conversation with the agent about some lines, kept for the review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskThread {
    pub id: String,
    pub path: String,
    pub side: Side,
    pub start: u32,
    pub end: u32,
    pub turns: Vec<AskTurn>,
    pub session_id: Option<String>,
    pub updated_at: i64,
    pub anchor: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outdated: Option<bool>,
}

/// A file's part of a review's patch, as the file list has it: its header (up to the first hunk)
/// and how many lines it adds and removes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PatchFile {
    pub head: String,
    pub add: u32,
    pub del: u32,
}

/// Where the repository's pages are on its host, read from git alone: the origin's address
/// says it, with no sign-in and no API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostWeb {
    /// The repository's page: `https://host/owner/name`.
    pub url: String,
    /// How the host writes its addresses; an unknown host is taken to write them as GitHub does.
    pub kind: &'static str,
    /// The host's name: `github.com`.
    pub host: String,
    /// A commit of this branch the host has, for a link to a file's lines; none when the branch
    /// was never pushed.
    pub commit: Option<String>,
    /// The branch, when one is checked out and pushed.
    pub branch: Option<String>,
    /// The pull request the review was opened for.
    pub pr: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewData {
    /// Where the repository is on its host; none without an origin nit can read.
    pub web: Option<HostWeb>,
    pub repo: String,
    pub branch: String,
    pub base: String,
    /// The base is the origin's default branch, taken because the host wasn't asked which
    /// branch the pull request is against.
    pub base_assumed: bool,
    pub merge_base: String,
    /// Each file's part of the patch, in the patch's order.
    pub files: Vec<PatchFile>,
    /// The whole patch, when it is small enough to send with the list; a bigger one is fetched
    /// apart, by its fingerprint.
    pub patch: Option<String>,
    /// The patch's fingerprint: the same patch has the same one.
    pub rev: String,
    /// The page said it has this patch (`have`): the file list and the patch aren't sent again.
    pub same: bool,
    /// How many changes to the working tree this review includes; none when another branch is
    /// checked out, which it can't follow.
    pub seen: Option<u64>,
    pub drafts: Vec<Draft>,
    pub categories: BTreeMap<String, FileCategory>,
    pub viewed: Vec<String>,
    pub changed_since_viewed: Vec<String>,
    pub asks: Vec<AskThread>,
    pub guide: Option<Vec<GuideChapter>>,
    /// The last co-review of this review, when there was one.
    pub coreview: Option<CoReview>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileContents {
    pub old: Option<String>,
    pub new: Option<String>,
}

/// Your preferences, shared by every review. `DEFAULT` is `DEFAULT_PREFS` in `web/core/types.ts`.
/// Its many switches are the page's settings screen, field for field.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    #[serde(serialize_with = "js_number")]
    pub font_size: f64,
    pub wrap: bool,
    pub indicators: String,
    pub inline_changes: String,
    pub model: String,
    pub effort: String,
    pub nits: bool,
    pub auth: String,
    pub hide_generated: bool,
    pub hide_tests: bool,
    pub hide_docs: bool,
    pub hide_viewed: bool,
    pub hide_whitespace: bool,
    pub hide_layout: bool,
    pub hide_trailing_commas: bool,
    pub hide_import_order: bool,
    pub guided: bool,
    /// `auto`, `nit`, `claude`, `codex` or `acp`.
    pub reviewer: String,
    /// nit's own engine: whose API (`auto`, `anthropic`, `openai`, `compatible`), the model,
    /// a model server's address, how hard it thinks.
    pub nit_provider: String,
    pub nit_model: String,
    pub nit_url: String,
    pub nit_effort: String,
    pub codex_auth: String,
    pub codex_model: String,
    pub codex_effort: String,
    /// The agent nit knows by name (`opencode`, `antigravity-acp`), when `reviewer` is `acp`; empty to
    /// use `acp_command`.
    pub acp_agent: String,
    /// The command of an ACP agent nit doesn't know by name.
    pub acp_command: String,
    /// The ACP agent's model, as the agent names it; empty is its own.
    pub acp_model: String,
    /// How hard the ACP agent thinks, as the agent names it; empty is its own.
    pub acp_effort: String,
    /// How often an open pull request is checked for changes, in seconds; 0 is off.
    pub poll_seconds: u64,
    /// Files marked viewed are kept the same here and on the pull request.
    pub sync_viewed: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            font_size: 12.5,
            wrap: false,
            indicators: "bars".into(),
            inline_changes: "syntax".into(),
            model: "default".into(),
            effort: "default".into(),
            nits: true,
            auth: "login".into(),
            hide_generated: true,
            hide_tests: false,
            hide_docs: false,
            hide_viewed: false,
            hide_whitespace: false,
            hide_layout: false,
            hide_trailing_commas: false,
            hide_import_order: false,
            guided: true,
            reviewer: "auto".into(),
            nit_provider: "auto".into(),
            nit_model: String::new(),
            nit_url: String::new(),
            nit_effort: "default".into(),
            codex_auth: "login".into(),
            codex_model: String::new(),
            codex_effort: "default".into(),
            acp_agent: String::new(),
            acp_command: String::new(),
            acp_model: String::new(),
            acp_effort: String::new(),
            poll_seconds: 30,
            sync_viewed: true,
        }
    }
}

/// An agent's sign-in, as the page sees it (`AuthStatus` and `CodexStatus`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub installed: bool,
    pub logged_in: bool,
    pub method: Option<String>,
    pub has_key: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobKind {
    Review,
    Ask,
    Guide,
    Learn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dropped {
    pub reason: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub path: String,
    pub side: Side,
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct JobGuidelines {
    pub inline: Vec<String>,
    pub indexed: usize,
}

/// A changed file a co-review read, and what it checked there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Covered {
    pub path: String,
    pub note: String,
}

/// What a co-review followed beyond the diff ("the 6 callers of `resolveToken`"), and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Traced {
    pub what: String,
    pub evidence: Vec<String>,
}

/// Something a co-review looked into and let go, with why it is fine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Cleared {
    pub path: String,
    pub line: Option<u32>,
    pub concern: String,
    pub why: String,
    pub evidence: Vec<String>,
}

/// Something a co-review could not verify.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Unchecked {
    pub path: Option<String>,
    pub what: String,
}

/// What a co-review thought of how the change is built: a line always, and what it noticed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Structure {
    pub said: String,
    pub notes: Vec<StructureNote>,
}

/// One thing about the change's structure, short of a comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct StructureNote {
    pub path: Option<String>,
    pub line: Option<u32>,
    pub note: String,
}

/// An earlier proposal that commits pushed since resolved, as it read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedNote {
    pub path: String,
    pub line: u32,
    pub body: String,
}

/// What a co-review did, kept per review whether or not it proposed anything: an empty review
/// reads as "covered, nothing to raise". Every path in it was checked against the diff.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CoReview {
    pub at: i64,
    /// How many files the change had when it was reviewed.
    pub files: usize,
    pub found: usize,
    pub dropped: Vec<Dropped>,
    pub summary: Option<String>,
    pub covered: Vec<Covered>,
    pub traced: Vec<Traced>,
    pub cleared: Vec<Cleared>,
    /// What the reviewer still couldn't verify after nit sent it back to check (`coreview::open`).
    pub unchecked: Vec<Unchecked>,
    /// Changed behaviour no test in the change touches, by nit's own reading: about the tests,
    /// not something the reviewer failed to check.
    pub untested: Vec<Unchecked>,
    /// Changed code the reviewer did not say it read (generated files and docs don't count).
    pub unread: Vec<String>,
    pub guidelines: JobGuidelines,
    /// The focus it was asked for: general, security, data, api, performance.
    pub lens: String,
    /// The commit it reviewed: the next one reviews only what came after it.
    pub head: String,
    /// It reviewed only the changes since this commit, the last co-review's.
    pub since: Option<String>,
    /// Earlier proposals the commits since resolved, taken off the diff.
    pub resolved: Vec<ResolvedNote>,
    /// What it thought of how the change is built.
    pub structure: Structure,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub kind: JobKind,
    /// running, done, stopped, failed
    pub state: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub error: Option<String>,
    pub found: usize,
    pub dropped: Vec<Dropped>,
    pub summary: Option<String>,
    pub at: Option<Place>,
    pub question: Option<String>,
    pub answer: String,
    pub session_id: Option<String>,
    pub guidelines: JobGuidelines,
    /// review: what it covered, once it is done.
    #[serde(default)]
    pub report: Option<Box<CoReview>>,
    /// review: how far it is, while it runs.
    #[serde(default)]
    pub progress: Option<JobProgress>,
}

/// How far a co-review is: the parts a large change is reviewed in, and the changed files read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub parts: usize,
    /// Parts finished.
    pub done: usize,
    /// Changed files read so far, by any part.
    pub read: usize,
    /// Changed files the parts review.
    pub files: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOutcome {
    pub id: String,
    /// done, skipped, question
    pub status: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub status: String,
    pub path: String,
}

/// One agent pass over the drafts, kept per review so results and undo outlive a restart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRun {
    pub id: String,
    pub drafts: Vec<String>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    /// running, done, stopped, failed, undone
    pub state: String,
    pub before: String,
    pub after: Option<String>,
    pub files: Vec<ChangedFile>,
    pub outcomes: Vec<AgentOutcome>,
    pub error: Option<String>,
    pub cost_usd: Option<f64>,
    pub session_id: Option<String>,
}

/// The live stream every open page hears over `/api/live`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum LiveEvent {
    Run {
        run: AgentRun,
    },
    Job {
        job: Job,
    },
    Delta {
        text: String,
    },
    Text {
        text: String,
    },
    Tool {
        tool: String,
        target: String,
    },
    /// The code under review changed since the page loaded it: a marker and a refresh, never a
    /// swap under the reader.
    Stale {
        #[serde(flatten)]
        change: CodeChange,
        /// How many changes to the working tree were seen when it was found: a load that
        /// includes as many (`ReviewData::seen`) has it. None for a change on GitHub, which
        /// only a refresh brings here.
        seen: Option<u64>,
    },
    /// The pull request's conversation, state or checks changed: its new state, applied live.
    Github {
        github: Value,
    },
    /// Drafts were added or answered outside the page (over `nit mcp`).
    Drafts {
        drafts: Vec<Draft>,
    },
    /// Your coding agent's place in the review: whether it is listening, and the comments it
    /// took and hasn't answered yet.
    Desk {
        listening: bool,
        working: Vec<String>,
    },
    /// Files marked viewed or not, in this page, another of the same review, or on GitHub.
    Viewed {
        paths: Vec<String>,
        viewed: bool,
    },
    /// GitHub refused your viewed marks, and why: said once for each reason.
    #[serde(rename = "viewed-refused")]
    ViewedRefused {
        reason: String,
    },
    /// config.toml read again with a different result (a setting, or a problem in the file):
    /// the page asks for its listing again.
    Config,
    /// Settings saved elsewhere (another tab, another repo's nit).
    Settings {
        prefs: Prefs,
        theme: Value,
    },
    /// Which nit serves the page, said when it connects: a page from another build reloads.
    Hello {
        version: String,
        build: String,
    },
    /// A newer nit is out; `install` is how this one was installed: binary, brew or source, and
    /// `auto` says nit installs it itself once nothing is running (the setting, which only a
    /// `binary` install acts on).
    Update {
        current: String,
        latest: String,
        install: String,
        auto: bool,
    },
    /// How an update from the page is going: `start`, `download` (`done` of `total` bytes),
    /// `install`, `brew`, then `restart`; and when it began (`since`, ms), the same in every step.
    #[serde(rename = "update-progress")]
    UpdateProgress {
        stage: String,
        done: u64,
        total: u64,
        since: i64,
    },
    /// The update didn't happen, and why; the running nit is as it was.
    #[serde(rename = "update-failed")]
    UpdateFailed {
        reason: String,
    },
    /// A notification the system can't show (none on this machine, or turned off for nit): an
    /// open tab shows it with the browser's own, if you allowed that. `to` is where a click goes.
    Notify {
        title: String,
        body: String,
        to: String,
    },
}

/// A number as JavaScript prints it: `14`, not `14.0`.
#[allow(clippy::trivially_copy_pass_by_ref, clippy::cast_possible_truncation)]
fn js_number<S: serde::Serializer>(n: &f64, s: S) -> Result<S::Ok, S::Error> {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        s.serialize_i64(*n as i64)
    } else {
        s.serialize_f64(*n)
    }
}

/// Milliseconds since the epoch, as `Date.now()` gives them.
#[must_use]
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Seconds since the epoch, as GitHub's rate-limit headers count them.
#[must_use]
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// How the code under review changed since the page loaded it: told to the page as a stale
/// marker, never applied on its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeChange {
    /// New commits on the head (or on HEAD, locally).
    pub commits: u64,
    /// The head was rewritten: a force-push, a rebase, an amend.
    pub force_pushed: bool,
    /// The base moved: its merge base with the head is another commit.
    pub base_moved: bool,
    /// Files changed in the working tree.
    pub files: bool,
    /// When all of it came while your coding agent was on your comments: the files it changed.
    /// Empty when the change is yours, or partly.
    pub agent: Vec<String>,
}

impl CodeChange {
    #[must_use]
    pub fn any(&self) -> bool {
        self.commits > 0 || self.force_pushed || self.base_moved || self.files
    }
}
