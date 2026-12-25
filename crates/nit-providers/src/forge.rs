//! The forge seam, which nit's GitHub (`crates/nit-repo/src/github.rs`) implements. The types
//! serialize as the page reads them (`web/platform/types.ts`).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[async_trait]
pub trait Forge: Send + Sync {
    /// `"github"`.
    fn id(&self) -> &'static str;
    /// Never fails: a host nobody is signed in to is an account without a login.
    async fn probe(&self, host: &str) -> ForgeAccount;
    /// The pull request for `branch`, or `forced` when the user named one.
    async fn pull_request(
        &self,
        repo: &RepoRef,
        branch: &str,
        forced: Option<u64>,
    ) -> Result<Option<PullRequest>, ForgeError>;
    async fn threads(&self, pr: &PullRequest) -> Result<Vec<Thread>, ForgeError>;
    async fn checks(&self, pr: &PullRequest) -> Result<Vec<Check>, ForgeError>;
    async fn post_review(&self, pr: &PullRequest, review: Review)
        -> Result<PostResult, ForgeError>;
    async fn set_resolved(&self, thread: &ThreadId, resolved: bool) -> Result<(), ForgeError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRef {
    pub host: String,
    pub owner: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeAccount {
    pub host: String,
    pub login: Option<String>,
    /// Where the token came from (`"gh"`, `"nit"`), when there is one.
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: String,
    pub head_sha: String,
}

pub type ThreadId = String;

/// The diff's side, as the page names it: GitHub's LEFT is deletions, RIGHT additions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Additions,
    Deletions,
}

/// A review thread already on the pull request. `line` is `None` for file-level or outdated
/// threads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: ThreadId,
    pub path: String,
    pub side: Side,
    pub line: Option<u32>,
    pub start_line: Option<u32>,
    pub subject: ThreadSubject,
    pub resolved: bool,
    pub outdated: bool,
    pub comments: Vec<ThreadComment>,
}

/// Whether a thread is on lines or on the whole file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThreadSubject {
    Line,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadComment {
    pub id: String,
    pub author: String,
    pub avatar: Option<String>,
    pub body: String,
    pub created_at: String,
    pub url: String,
}

/// A CI check on the pull request's head commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckState {
    Success,
    Failure,
    Pending,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub event: ReviewEvent,
    pub summary: String,
    pub comments: Vec<ReviewComment>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

/// One drafted comment. `id` is nit's, so the result can say which drafts were posted. `line`
/// is `None` for a file comment; `reply_to` answers an existing thread instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewComment {
    pub id: String,
    pub path: String,
    pub side: Side,
    pub line: Option<u32>,
    pub start_line: Option<u32>,
    pub body: String,
    pub reply_to: Option<ThreadId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostResult {
    pub url: Option<String>,
    pub posted: Vec<String>,
    /// Drafts posted as file comments because their lines are not in the pull request's diff.
    pub as_file_comments: Vec<String>,
    pub failed: Vec<PostFailure>,
    /// Why the forge did not publish the review, when it took the comments and refused the
    /// verdict (approving your own pull request): they wait in your pending review there.
    #[serde(default)]
    pub submit_error: Option<String>,
}

/// A draft that wasn't posted, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostFailure {
    pub id: String,
    pub error: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ForgeError {
    #[error("not signed in to {0}")]
    SignedOut(String),
    #[error("{0}")]
    Other(String),
}
