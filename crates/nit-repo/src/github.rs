//! GitHub, over its GraphQL and REST APIs. Everything is lazy and cached so the page never waits on the
//! network: the pull request and its threads load in the background.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_util::stream::{self, StreamExt};
use nit_providers::{
    Check, CheckState, Forge, ForgeAccount, ForgeError, PostFailure, PullRequest, RepoRef, Review,
    ReviewComment, ReviewEvent, Side, Thread, ThreadComment, ThreadSubject,
};
use reqwest::header::{ACCEPT, AUTHORIZATION, USER_AGENT};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::git::{self, Remote};
use nit_app::keychain;
use nit_app::types::{self, Draft};

/// A failed call, in GitHub's words: the page shows these messages.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ApiError {
    /// An error status, or no response at all (status 500, as octokit has it).
    #[error("{message}")]
    Http { status: u16, message: String },
    #[error("{0}")]
    Graphql(String),
    /// A response that isn't the shape asked for.
    #[error("{0}")]
    Shape(String),
}

impl ApiError {
    /// As JavaScript's `String(error)` printed it, for the reasons the Bun server gave.
    fn named(&self) -> String {
        match self {
            Self::Http { .. } => format!("HttpError: {self}"),
            Self::Graphql(_) => format!("GraphqlResponseError: {self}"),
            Self::Shape(_) => format!("TypeError: {self}"),
        }
    }
}

/// An error response's message, as octokit's `toErrorMessage` builds it.
fn error_message(body: &str) -> String {
    let Ok(data) = serde_json::from_str::<Value>(body) else {
        return body.to_owned();
    };
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    let Some(message) = data.get("message") else {
        return format!("Unknown error: {data}");
    };
    let suffix = data
        .get("documentation_url")
        .map_or_default(|u| format!(" - {}", text(u)));
    match data.get("errors").and_then(Value::as_array) {
        Some(errors) => {
            let errors: Vec<String> = errors.iter().map(Value::to_string).collect();
            format!("{}: {}{suffix}", text(message), errors.join(", "))
        }
        None => format!("{}{suffix}", text(message)),
    }
}

/// A GraphQL response's data, or its errors as one message, in GitHub's own words.
/// With `partial`, data that came with errors is kept when it still reads as `T`: GitHub gives
/// the fields it couldn't (checks, to a token without Checks access) as null beside the rest.
fn graphql_data<T: DeserializeOwned>(mut response: Value, partial: bool) -> Result<T, ApiError> {
    let data = response.get_mut("data").map_or_default(Value::take);
    if let Some(errors) = response.get("errors").and_then(Value::as_array) {
        if let Some(kept) = (partial && !data.is_null())
            .then(|| serde_json::from_value(data).ok())
            .flatten()
        {
            return Ok(kept);
        }
        // One refusal is repeated for each thing it refuses.
        let mut said: Vec<&str> = errors
            .iter()
            .map(|e| e["message"].as_str().unwrap_or_default())
            .collect();
        said.dedup();
        return Err(ApiError::Graphql(said.join("; ")));
    }
    serde_json::from_value(data).map_err(|e| ApiError::Shape(e.to_string()))
}

/// One poll's answer: the body when it changed (`None` on a 304 or when rate limited), its `ETag`,
/// and how long GitHub asks nit to wait before the next one.
pub(crate) struct Polled {
    pub body: Option<Value>,
    pub etag: Option<String>,
    pub wait: Option<Duration>,
    /// Rate limited (a secondary limit, or none left): back off by `wait`.
    pub limited: bool,
}

/// How long GitHub gets to answer one call before it counts as failed.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// GitHub's API for one host and token.
pub(crate) struct Api {
    http: reqwest::Client,
    token: String,
    rest: String,
    graphql: String,
}

impl Api {
    /// github.com, or a GitHub Enterprise server's own address.
    pub(crate) fn new(host: &str, token: &str) -> Self {
        // The browser tests (e2e/) give a debug nit their own GitHub; a release build never reads it.
        #[cfg(debug_assertions)]
        if let Ok(at) = std::env::var("NIT_TEST_GITHUB") {
            return Self::at(&at, &format!("{at}/graphql"), token);
        }
        if host == "github.com" {
            Self::at(
                "https://api.github.com",
                "https://api.github.com/graphql",
                token,
            )
        } else {
            Self::at(
                &format!("https://{host}/api/v3"),
                &format!("https://{host}/api/graphql"),
                token,
            )
        }
    }

    pub(crate) fn at(rest: &str, graphql: &str, token: &str) -> Self {
        Self::within(rest, graphql, token, ANSWER_WITHIN)
    }

    /// The API at these addresses, each call given `wait` to answer. A call with no end (a
    /// connection that went quiet while the laptop slept) would hold whoever waits on it, and
    /// everyone waiting behind them, for good.
    fn within(rest: &str, graphql: &str, token: &str, wait: Duration) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(wait.min(Duration::from_secs(10)))
            .timeout(wait)
            .build()
            .unwrap_or_default();
        Self {
            http,
            token: token.to_owned(),
            rest: rest.to_owned(),
            graphql: graphql.to_owned(),
        }
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> Result<Value, ApiError> {
        let unreachable = |e: reqwest::Error| ApiError::Http {
            status: 500,
            message: e.to_string(),
        };
        let response = request
            .header(AUTHORIZATION, format!("token {}", self.token))
            .header(USER_AGENT, "nit")
            .header(ACCEPT, "application/vnd.github.v3+json")
            .send()
            .await
            .map_err(unreachable)?;
        let status = response.status();
        let body = response.text().await.map_err(unreachable)?;
        if !status.is_success() {
            return Err(ApiError::Http {
                status: status.as_u16(),
                message: error_message(&body),
            });
        }
        serde_json::from_str(&body).map_err(|e| ApiError::Shape(e.to_string()))
    }

    pub(crate) async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ApiError> {
        let value = self
            .send(self.http.get(format!("{}{path}", self.rest)).query(query))
            .await?;
        serde_json::from_value(value).map_err(|e| ApiError::Shape(e.to_string()))
    }

    /// A conditional GET for polling: with the `ETag` of the last answer, an unchanged resource is a
    /// 304 (free against GitHub's rate limit). Rate limiting is an answer too: it says how long to
    /// wait instead of failing.
    pub(crate) async fn poll(&self, path: &str, etag: Option<&str>) -> Result<Polled, ApiError> {
        let mut request = self
            .http
            .get(format!("{}{path}", self.rest))
            .header(AUTHORIZATION, format!("token {}", self.token))
            .header(USER_AGENT, "nit")
            .header(ACCEPT, "application/vnd.github.v3+json");
        if let Some(etag) = etag {
            request = request.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        let response = request.send().await.map_err(|e| ApiError::Http {
            status: 500,
            message: e.to_string(),
        })?;
        let status = response.status().as_u16();
        let headers = response.headers();
        let number = |name: &str| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
        };
        let reset_in = (number("x-ratelimit-remaining") == Some(0))
            .then(|| number("x-ratelimit-reset"))
            .flatten()
            .map(|reset| reset.saturating_sub(types::now_secs()));
        let wait = number("retry-after")
            .or(reset_in)
            .or_else(|| number("x-poll-interval"))
            .map(Duration::from_secs);
        let etag = headers
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        if status == 304 {
            return Ok(Polled {
                body: None,
                etag,
                wait,
                limited: false,
            });
        }
        let limited = matches!(status, 403 | 429) && wait.is_some();
        if limited {
            return Ok(Polled {
                body: None,
                etag: None,
                wait,
                limited,
            });
        }
        let text = response.text().await.map_err(|e| ApiError::Http {
            status: 500,
            message: e.to_string(),
        })?;
        if !(200..300).contains(&status) {
            return Err(ApiError::Http {
                status,
                message: error_message(&text),
            });
        }
        let body = serde_json::from_str(&text).map_err(|e| ApiError::Shape(e.to_string()))?;
        Ok(Polled {
            body: Some(body),
            etag,
            wait,
            limited,
        })
    }

    /// Any error fails it. For every mutation (one that errored did not happen, whatever data
    /// came with it) and every query a write is decided on: a field missing there would make a
    /// wrong write, as a pending review that can't be read would start a second one.
    async fn graphql<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<T, ApiError> {
        self.graphql_with(query, variables, false).await
    }

    /// Keeps data that came with errors, when it still reads as `T`. Only for what is shown and
    /// never written from, where a field GitHub couldn't give is shown missing.
    async fn graphql_partial<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<T, ApiError> {
        self.graphql_with(query, variables, true).await
    }

    async fn graphql_with<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
        partial: bool,
    ) -> Result<T, ApiError> {
        let body = json!({ "query": query, "variables": variables });
        let response = self.send(self.http.post(&self.graphql).json(&body)).await?;
        graphql_data(response, partial)
    }
}

/// What gh may see of nit's environment: only what a command-line tool needs to run as you.
/// gh reads `GH_TOKEN`, `GITHUB_TOKEN` and `GH_CONFIG_DIR` ahead of its own
/// login, and those must not decide which token nit uses.
fn kept(name: &str) -> bool {
    const KEEP: [&str; 22] = [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "TMPDIR",
        "TERM",
        "COLORTERM",
        "LANG",
        "TZ",
        "SSH_AUTH_SOCK",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
        // A corporate network needs these to reach GitHub at all.
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "no_proxy",
    ];
    KEEP.contains(&name) || name.starts_with("LC_")
}

/// Your GitHub token and where it comes from: the one saved in nit, else the GitHub CLI's own.
async fn sign_in(host: &str) -> Option<(String, &'static str)> {
    if let Some(saved) = keychain::get(&keychain::github_token_name(host)).filter(|t| !t.is_empty())
    {
        return Some((saved, "nit"));
    }
    let out = tokio::process::Command::new("gh")
        .args(["auth", "token", "--hostname", host])
        .env_clear()
        .envs(std::env::vars_os().filter(|(k, _)| k.to_str().is_some_and(kept)))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    let token = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!token.is_empty()).then_some((token, "gh"))
}

/// The token to call GitHub with, or `None` when you aren't signed in.
pub(crate) async fn token(host: &str) -> Option<String> {
    sign_in(host).await.map(|(token, _)| token)
}

#[derive(Deserialize)]
struct Login {
    login: String,
}

async fn probe(host: &str) -> ForgeAccount {
    let Some((token, source)) = sign_in(host).await else {
        return ForgeAccount {
            host: host.to_owned(),
            login: None,
            source: None,
        };
    };
    let login = Api::new(host, &token)
        .get::<Login>("/user", &[])
        .await
        .ok()
        .map(|u| u.login);
    ForgeAccount {
        host: host.to_owned(),
        login,
        source: Some(source.to_owned()),
    }
}

/// `GitHubAccount` as the page reads it: where the token comes from and whose it is.
pub async fn account(host: &str) -> Value {
    let a = probe(host).await;
    json!({ "host": a.host, "source": a.source, "login": a.login, "saved": a.source.as_deref() == Some("nit") })
}

#[derive(Deserialize)]
struct Found {
    items: Vec<Value>,
}

/// Open pull requests on `host` that ask for your review, most recently updated first: the
/// repository (`owner/name`), number, title, address and author of each.
async fn waiting(host: &str, token: &str) -> Result<Vec<Value>, ApiError> {
    let query = [
        ("q", "is:open is:pr review-requested:@me archived:false"),
        ("sort", "updated"),
        ("per_page", "30"),
    ];
    let found = Api::new(host, token)
        .get::<Found>("/search/issues", &query)
        .await?;
    Ok(found
        .items
        .iter()
        .map(|pr| {
            // .../repos/<owner>/<name>
            let repo = pr["repository_url"]
                .as_str()
                .unwrap_or_default()
                .rsplitn(3, '/')
                .take(2)
                .collect::<Vec<_>>();
            json!({
                "repo": format!("{}/{}", repo.get(1).unwrap_or(&""), repo.first().unwrap_or(&"")),
                "number": pr["number"],
                "title": pr["title"],
                "url": pr["html_url"],
                "author": pr["user"]["login"],
                "updatedAt": pr["updated_at"],
                "draft": pr["draft"],
            })
        })
        .collect())
}

/// The pull requests on one host that wait for you.
pub struct ForYou {
    /// They ask for your review ([`waiting`]).
    pub requested: Vec<Value>,
    /// You reviewed them and they changed since ([`changed_since_review`]).
    pub changed: Vec<Value>,
}

/// The pull requests on `host` that wait for you; `None` when you aren't signed in.
///
/// # Errors
/// Why GitHub couldn't be asked, in its words.
pub async fn for_you(host: &str) -> Result<Option<ForYou>, String> {
    let Some(token) = token(host).await else {
        return Ok(None);
    };
    let (requested, changed) =
        tokio::try_join!(waiting(host, &token), changed_since_review(host, &token))
            // Without the address of GitHub's documentation, which says nothing more here.
            .map_err(|e| match e.to_string().split_once(" - http") {
                Some((why, _)) => why.to_owned(),
                None => e.to_string(),
            })?;
    Ok(Some(ForYou { requested, changed }))
}

const REVIEWED_QUERY: &str =
    "query($q: String!) { search(query: $q, type: ISSUE, first: 30) { nodes {
          ... on PullRequest { number title url isDraft updatedAt headRefOid author { login }
            repository { nameWithOwner } viewerLatestReview { state commit { oid } } }
        } } }";

/// Open pull requests on `host` that you reviewed and that changed since, most recently updated
/// first, as [`waiting`] lists its own with how you reviewed each (`yourReview`). Once you review,
/// GitHub drops the request, so [`waiting`] no longer has them.
async fn changed_since_review(host: &str, token: &str) -> Result<Vec<Value>, ApiError> {
    let q = "is:open is:pr reviewed-by:@me -author:@me archived:false sort:updated-desc";
    let found = Api::new(host, token)
        .graphql::<Value>(REVIEWED_QUERY, json!({ "q": q }))
        .await?;
    Ok(found["search"]["nodes"]
        .as_array()
        .map_or_default(|prs| prs.iter().filter_map(changed_since).collect()))
}

/// A pull request you reviewed, when its head is no longer the commit you reviewed. A reviewed
/// commit GitHub no longer has was pushed over, which is a change too.
fn changed_since(pr: &Value) -> Option<Value> {
    let review = &pr["viewerLatestReview"];
    if review.is_null() || review["commit"]["oid"] == pr["headRefOid"] {
        return None;
    }
    Some(json!({
        "repo": pr["repository"]["nameWithOwner"],
        "number": pr["number"],
        "title": pr["title"],
        "url": pr["url"],
        "author": pr["author"]["login"],
        "updatedAt": pr["updatedAt"],
        "draft": pr["isDraft"],
        "yourReview": review["state"],
    }))
}

/// # Errors
/// When the keychain refuses.
pub fn save_token(host: &str, token: Option<&str>) -> Result<(), nit_app::keychain::KeychainError> {
    nit_app::keychain::set(&nit_app::keychain::github_token_name(host), token)
}

const PR_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
          viewer { login }
          repository(owner: $owner, name: $name) { pullRequest(number: $number) { id number title url state headRefOid } }
        }";

const THREADS_QUERY: &str =
    "query($owner: String!, $name: String!, $number: Int!, $cursor: String) {
          repository(owner: $owner, name: $name) { pullRequest(number: $number) {
            reviewThreads(first: 100, after: $cursor) { pageInfo { hasNextPage endCursor } nodes {
  id isResolved isOutdated path line startLine diffSide subjectType
  comments(first: 100) { pageInfo { hasNextPage endCursor } nodes { id body createdAt url author { login avatarUrl } } } } }
          } }
        }";

/// A thread's comments past its first hundred.
const COMMENTS_QUERY: &str = "query($id: ID!, $cursor: String) {
          node(id: $id) { ... on PullRequestReviewThread {
            comments(first: 100, after: $cursor) { pageInfo { hasNextPage endCursor } nodes {
              id body createdAt url author { login avatarUrl } } } } }
        }";

/// How many more pages of comments one thread is read to: a thousand more.
const MORE_COMMENT_PAGES: usize = 10;

const DETAILS_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $author: String!) {
        repository(owner: $owner, name: $name) { pullRequest(number: $number) {
          title state body headRefOid baseRefName isDraft createdAt author { login avatarUrl } reviewDecision
          mine: reviews(last: 1, author: $author, states: [APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED]) { nodes { state submittedAt url } }
          commits(last: 1) { nodes { commit { statusCheckRollup { contexts(first: 100) { nodes {
            __typename
            ... on CheckRun { name status conclusion detailsUrl title
              annotations(first: 50) { nodes { path title message annotationLevel location { start { line } end { line } } } } }
            ... on StatusContext { context state targetUrl description }
          } } } } } }
        } }
      }";

const PENDING_QUERY: &str =
    "query($owner: String!, $name: String!, $number: Int!, $author: String!) {
          repository(owner: $owner, name: $name) { pullRequest(number: $number) {
            reviews(first: 1, states: PENDING, author: $author) { nodes { id comments { totalCount } } }
          } }
        }";

const ADD_REVIEW: &str =
    "mutation($pr: ID!) { addPullRequestReview(input: { pullRequestId: $pr }) { pullRequestReview { id } } }";
const ADD_THREAD: &str = "mutation($input: AddPullRequestReviewThreadInput!) { addPullRequestReviewThread(input: $input) { thread { id } } }";
const REPLY: &str = "mutation($review: ID!, $thread: ID!, $body: String!) { addPullRequestReviewThreadReply(input: { pullRequestReviewId: $review, pullRequestReviewThreadId: $thread, body: $body }) { comment { id } } }";
const SUBMIT: &str = "mutation($review: ID!, $event: PullRequestReviewEvent!, $body: String) { submitPullRequestReview(input: { pullRequestReviewId: $review, event: $event, body: $body }) { pullRequestReview { url } } }";
const RESOLVE: &str =
    "mutation($id: ID!) { resolveReviewThread(input: { threadId: $id }) { thread { id } } }";
const UNRESOLVE: &str =
    "mutation($id: ID!) { unresolveReviewThread(input: { threadId: $id }) { thread { id } } }";

/// The pull request's files as you marked them, a hundred at a time.
const MARKS_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!, $cursor: String) {
      repository(owner: $owner, name: $name) { pullRequest(number: $number) { headRefOid
        files(first: 100, after: $cursor) { pageInfo { hasNextPage endCursor } nodes { path viewerViewedState } }
      } }
    }";

/// A connection's `nodes`, any of which GraphQL may give as null.
#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Option<Vec<Option<T>>>,
}

impl<T> Nodes<T> {
    fn all(self) -> impl Iterator<Item = T> {
        self.nodes.into_iter().flatten().flatten()
    }
}

#[derive(Deserialize)]
struct Repository<T> {
    repository: PullOf<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullOf<T> {
    pull_request: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrNode {
    id: String,
    number: u64,
    title: String,
    url: String,
    state: String,
    head_ref_oid: String,
}

#[derive(Deserialize)]
struct Viewed {
    viewer: Login,
    repository: PullOf<PrNode>,
}

fn vars(owner: &str, name: &str, number: u64) -> Value {
    json!({ "owner": owner, "name": name, "number": number })
}

/// The pull request for `branch`: `forced`, the one the user named, when its head is this
/// branch (or nit's `pr-<number>` for a fork's), else the branch's open one, else the one its
/// newest commit `at` went in with, merged or closed. A review is kept by folder, and a worktree
/// can move to another branch: the pull request it had is then not its.
async fn find_pr(
    api: &Api,
    owner: &str,
    name: &str,
    branch: &str,
    at: &str,
    forced: Option<u64>,
) -> Result<Option<u64>, ApiError> {
    #[derive(Deserialize)]
    struct Numbered {
        number: u64,
    }
    #[derive(Deserialize)]
    struct Head {
        #[serde(rename = "ref")]
        name: String,
    }
    #[derive(Deserialize)]
    struct Headed {
        head: Head,
    }
    if let Some(number) = forced {
        let pr: Headed = api
            .get(&format!("/repos/{owner}/{name}/pulls/{number}"), &[])
            .await?;
        if pr.head.name == branch || branch == format!("pr-{number}") {
            return Ok(forced);
        }
    }
    let head = format!("{owner}:{branch}");
    let query = [
        ("head", head.as_str()),
        ("state", "open"),
        ("per_page", "1"),
    ];
    let open: Vec<Numbered> = api
        .get(&format!("/repos/{owner}/{name}/pulls"), &query)
        .await?;
    if let Some(open) = open.first() {
        return Ok(Some(open.number));
    }
    past_pr(api, owner, name, branch, at).await
}

/// The latest pull request from `branch`, not a fork's of that name, that has the commit `at`.
/// By the commit, not the branch's name alone: a name is used again, and commits made after a
/// merge are new work that no pull request has.
async fn past_pr(
    api: &Api,
    owner: &str,
    name: &str,
    branch: &str,
    at: &str,
) -> Result<Option<u64>, ApiError> {
    #[derive(Deserialize)]
    struct Labelled {
        label: String,
    }
    #[derive(Deserialize)]
    struct Past {
        number: u64,
        head: Labelled,
    }
    if at.is_empty() {
        return Ok(None);
    }
    let url = format!("/repos/{owner}/{name}/commits/{at}/pulls");
    let past: Vec<Past> = match api.get(&url, &[]).await {
        Ok(past) => past,
        // GitHub doesn't have the commit: it was never pushed.
        Err(ApiError::Http {
            status: 404 | 422, ..
        }) => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(past
        .into_iter()
        // "owner:branch"; a remote can spell the owner in other capitals than GitHub does.
        .filter(|p| {
            p.head
                .label
                .split_once(':')
                .is_some_and(|(from, of)| from.eq_ignore_ascii_case(owner) && of == branch)
        })
        .map(|p| p.number)
        .max())
}

/// The viewer's login, the pull request's node id, and the pull request.
async fn pull_request(
    api: &Api,
    owner: &str,
    name: &str,
    number: u64,
) -> Result<(String, String, PullRequest), ApiError> {
    let r: Viewed = api.graphql(PR_QUERY, vars(owner, name, number)).await?;
    let p = r.repository.pull_request;
    let pr = PullRequest {
        number: p.number,
        title: p.title,
        url: p.url,
        state: p.state,
        head_sha: p.head_ref_oid,
    };
    Ok((r.viewer.login, p.id, pr))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Author {
    login: String,
    avatar_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentNode {
    id: String,
    body: String,
    created_at: String,
    url: String,
    author: Option<Author>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadNode {
    id: String,
    is_resolved: bool,
    is_outdated: bool,
    path: String,
    line: Option<u32>,
    start_line: Option<u32>,
    diff_side: String,
    subject_type: String,
    comments: CommentConnection,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentConnection {
    #[serde(default)]
    page_info: Option<PageInfo>,
    #[serde(flatten)]
    nodes: Nodes<CommentNode>,
}

impl CommentConnection {
    fn next(&mut self) -> Option<String> {
        let page = self.page_info.take().filter(|p| p.has_next_page)?;
        page.end_cursor
    }
}

#[derive(Deserialize)]
struct CommentsOf {
    comments: CommentConnection,
}

#[derive(Deserialize)]
struct NodeOf {
    node: Option<CommentsOf>,
}

/// Reads the rest of `t`'s comments, past the first page, up to [`MORE_COMMENT_PAGES`] more. A
/// page that can't be read ends it: the thread keeps the comments it has.
async fn more_comments(api: &Api, t: &mut ThreadNode) {
    let mut cursor = t.comments.next();
    for _ in 0..MORE_COMMENT_PAGES {
        let Some(after) = cursor else { return };
        let vars = json!({ "id": t.id, "cursor": after });
        let Ok(NodeOf {
            node: Some(mut more),
        }) = api.graphql_partial(COMMENTS_QUERY, vars).await
        else {
            return;
        };
        cursor = more.comments.next();
        let nodes = more.comments.nodes.nodes.into_iter().flatten();
        t.comments.nodes.nodes.get_or_insert_default().extend(nodes);
    }
}

fn to_thread(t: ThreadNode) -> Thread {
    Thread {
        id: t.id,
        path: t.path,
        side: if t.diff_side == "LEFT" {
            Side::Deletions
        } else {
            Side::Additions
        },
        line: t.line,
        start_line: t.start_line,
        subject: if t.subject_type == "FILE" {
            ThreadSubject::File
        } else {
            ThreadSubject::Line
        },
        resolved: t.is_resolved,
        outdated: t.is_outdated,
        comments: t
            .comments
            .nodes
            .all()
            .map(|c| ThreadComment {
                id: c.id,
                author: c
                    .author
                    .as_ref()
                    .map_or_else(|| "ghost".to_owned(), |a| a.login.clone()),
                avatar: c.author.map(|a| a.avatar_url),
                body: c.body,
                created_at: c.created_at,
                url: c.url,
            })
            .collect(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadsPage {
    review_threads: ThreadConnection,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadConnection {
    page_info: PageInfo,
    #[serde(flatten)]
    nodes: Nodes<ThreadNode>,
}

async fn fetch_threads(
    api: &Api,
    owner: &str,
    name: &str,
    number: u64,
) -> Result<Vec<Thread>, ApiError> {
    let mut threads = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut v = vars(owner, name, number);
        v["cursor"] = json!(cursor);
        let r: Repository<ThreadsPage> = api.graphql_partial(THREADS_QUERY, v).await?;
        let page = r.repository.pull_request.review_threads;
        for mut t in page.nodes.all() {
            more_comments(api, &mut t).await;
            threads.push(to_thread(t));
        }
        cursor = page
            .page_info
            .end_cursor
            .filter(|_| page.page_info.has_next_page);
        if cursor.is_none() {
            return Ok(threads);
        }
    }
}

const MERGED_QUERY: &str =
    "query($q: String!, $first: Int!) { search(query: $q, type: ISSUE, first: $first) { nodes {
      ... on PullRequest { number title url } } } }";

/// How many merged pull requests' threads are read at once.
const MERGED_AT_ONCE: usize = 6;

/// A merged pull request and its review threads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub threads: Vec<Thread>,
}

#[derive(Deserialize)]
struct MergedRef {
    number: u64,
    title: String,
    url: String,
}

#[derive(Deserialize)]
struct MergedSearch {
    search: Nodes<MergedRef>,
}

/// The `most` most recently updated pull requests merged in `root`'s GitHub repository, with
/// their review threads, most recent first. `before` (`YYYY-MM-DD`) keeps only those merged
/// earlier.
///
/// # Errors
/// Why GitHub couldn't be asked: the repository isn't on GitHub, you aren't signed in, or
/// GitHub's own words.
pub async fn merged_threads(
    root: &Path,
    most: usize,
    before: Option<&str>,
) -> Result<Vec<Merged>, String> {
    let Some(repo) = git::origin(root).await else {
        return Err("This repo has no origin remote on GitHub.".into());
    };
    let kind = git::host_kind(&repo.host);
    if kind != "github" {
        return Err(format!(
            "{} isn't GitHub: nit reads past reviews from GitHub only.",
            repo.host
        ));
    }
    let Some(token) = token(&repo.host).await else {
        return Err(format!("{NOT_SIGNED_IN} Sign in (`gh auth login`, or a token in Settings → GitHub) to read past reviews."));
    };
    merged_from(&Api::new(&repo.host, &token), &repo, most, before)
        .await
        .map_err(|e| e.to_string())
}

async fn merged_from(
    api: &Api,
    repo: &Remote,
    most: usize,
    before: Option<&str>,
) -> Result<Vec<Merged>, ApiError> {
    let mut q = format!(
        "repo:{}/{} is:pr is:merged sort:updated-desc",
        repo.owner, repo.name
    );
    if let Some(day) = before {
        let _ = write!(q, " merged:<{day}");
    }
    let found: MergedSearch = api
        .graphql_partial(MERGED_QUERY, json!({ "q": q, "first": most.min(100) }))
        .await?;
    stream::iter(found.search.all())
        .map(|pr| async move {
            let threads = fetch_threads(api, &repo.owner, &repo.name, pr.number).await?;
            Ok(Merged {
                number: pr.number,
                title: pr.title,
                url: pr.url,
                threads,
            })
        })
        .buffered(MERGED_AT_ONCE)
        .collect::<Vec<Result<Merged, ApiError>>>()
        .await
        .into_iter()
        .collect()
}

#[derive(Deserialize)]
struct Line {
    line: u32,
}

#[derive(Deserialize)]
struct Location {
    start: Line,
    end: Line,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnnotationNode {
    path: String,
    title: Option<String>,
    message: String,
    annotation_level: String,
    location: Location,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum Context {
    #[serde(rename_all = "camelCase")]
    CheckRun {
        name: String,
        status: String,
        conclusion: Option<String>,
        details_url: Option<String>,
        title: Option<String>,
        annotations: Nodes<AnnotationNode>,
    },
    #[serde(rename_all = "camelCase")]
    StatusContext {
        context: String,
        state: String,
        target_url: Option<String>,
        description: Option<String>,
    },
}

#[derive(Deserialize)]
struct Rollup {
    contexts: Nodes<Context>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct CommitNode {
    commit: Commit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailsNode {
    title: String,
    state: String,
    body: String,
    head_ref_oid: String,
    #[serde(default)]
    base_ref_name: Option<String>,
    is_draft: bool,
    created_at: String,
    author: Option<Author>,
    commits: Nodes<CommitNode>,
    #[serde(default)]
    review_decision: Option<String>,
    /// The reader's own last submitted review. Asked for by author and by state, so a review
    /// still pending (GitHub's page has one open, or a post it wouldn't submit) doesn't hide it.
    #[serde(default)]
    mine: Option<Nodes<ReviewNode>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewNode {
    state: String,
    submitted_at: Option<String>,
    url: String,
}

/// The reader's last submitted review, as the page's `MyReview`.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct MyReview {
    state: String,
    /// Milliseconds since 1970.
    at: Option<i64>,
    url: String,
}

/// A line a check flagged, as the page's `CheckAnnotation`.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Annotation {
    id: String,
    check: String,
    path: String,
    start: u32,
    end: u32,
    level: &'static str,
    title: Option<String>,
    message: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Person {
    login: String,
    avatar: String,
}

/// What changes while you review: the title and description, the head commit and its checks.
#[derive(Debug)]
struct Details {
    title: String,
    state: String,
    head_sha: String,
    base: Option<String>,
    body: String,
    author: Option<Person>,
    draft: bool,
    /// Milliseconds since 1970, `None` where `Date.parse` gave `NaN`.
    opened_at: Option<i64>,
    checks: Vec<Check>,
    annotations: Vec<Annotation>,
    /// `APPROVED`, `CHANGES_REQUESTED` or `REVIEW_REQUIRED`, where the branch's rules ask for reviews.
    decision: Option<String>,
    my_review: Option<MyReview>,
}

const FAILED: [&str; 5] = [
    "FAILURE",
    "TIMED_OUT",
    "ACTION_REQUIRED",
    "STARTUP_FAILURE",
    "ERROR",
];

fn my_review(nodes: Option<Nodes<ReviewNode>>) -> Option<MyReview> {
    nodes
        .into_iter()
        .flat_map(Nodes::all)
        .last()
        .map(|r| MyReview {
            state: r.state,
            at: r.submitted_at.as_deref().and_then(parse_time),
            url: r.url,
        })
}

fn to_details(p: DetailsNode) -> Details {
    let mut checks = Vec::new();
    let mut annotations = Vec::new();
    let contexts = p
        .commits
        .all()
        .next()
        .and_then(|c| c.commit.status_check_rollup);
    for n in contexts.into_iter().flat_map(|r| r.contexts.all()) {
        match n {
            Context::StatusContext {
                context,
                state,
                target_url,
                description,
            } => {
                let state = match state.as_str() {
                    "SUCCESS" => CheckState::Success,
                    s if FAILED.contains(&s) => CheckState::Failure,
                    _ => CheckState::Pending,
                };
                checks.push(Check {
                    name: context,
                    state,
                    url: target_url,
                    summary: description,
                });
            }
            Context::CheckRun {
                name,
                status,
                conclusion,
                details_url,
                title,
                annotations: found,
            } => {
                let state = match conclusion.as_deref() {
                    _ if status != "COMPLETED" => CheckState::Pending,
                    Some("SUCCESS") => CheckState::Success,
                    Some(c) if FAILED.contains(&c) => CheckState::Failure,
                    _ => CheckState::Neutral,
                };
                for (i, a) in found.all().enumerate() {
                    annotations.push(Annotation {
                        id: format!("{name}:{i}"),
                        check: name.clone(),
                        path: a.path,
                        start: a.location.start.line,
                        end: a.location.end.line,
                        level: match a.annotation_level.as_str() {
                            "FAILURE" => "failure",
                            "WARNING" => "warning",
                            _ => "notice",
                        },
                        title: a.title,
                        message: a.message,
                    });
                }
                checks.push(Check {
                    name,
                    state,
                    url: details_url,
                    summary: title,
                });
            }
        }
    }
    // Failures first, then what's still running, as GitHub lists them.
    let rank = |s: CheckState| match s {
        CheckState::Failure => 0,
        CheckState::Pending => 1,
        CheckState::Neutral => 2,
        CheckState::Success => 3,
    };
    checks.sort_by(|a, b| {
        rank(a.state)
            .cmp(&rank(b.state))
            .then_with(|| locale_compare(&a.name, &b.name))
    });
    Details {
        title: p.title,
        state: p.state,
        head_sha: p.head_ref_oid,
        base: p.base_ref_name,
        body: p.body,
        author: p.author.map(|a| Person {
            login: a.login,
            avatar: a.avatar_url,
        }),
        draft: p.is_draft,
        opened_at: parse_time(&p.created_at),
        checks,
        annotations,
        decision: p.review_decision,
        my_review: my_review(p.mine),
    }
}

/// Milliseconds since 1970 for GitHub's `2026-11-01T00:00:00Z`.
fn parse_time(text: &str) -> Option<i64> {
    let mut shape = text.bytes().zip("0000-00-00T00:00:00Z".bytes());
    if text.len() != 20
        || !shape.all(|(got, want)| {
            if want == b'0' {
                got.is_ascii_digit()
            } else {
                got == want
            }
        })
    {
        return None;
    }
    let num = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    // Days from the civil date (Howard Hinnant's algorithm).
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100
        + day_of_year
        - 719_468;
    Some((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000)
}

async fn fetch_details(
    api: &Api,
    owner: &str,
    name: &str,
    number: u64,
    viewer: &str,
) -> Result<Details, ApiError> {
    let mut v = vars(owner, name, number);
    v["author"] = json!(viewer);
    let r: Repository<DetailsNode> = api.graphql_partial(DETAILS_QUERY, v).await?;
    Ok(to_details(r.repository.pull_request))
}

/// What GitHub says of one file of the pull request, for you.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Mark {
    Viewed,
    Unviewed,
    /// Viewed, and changed since.
    Dismissed,
}

/// The pull request's files as you marked them on GitHub, at its commit `head`.
#[derive(Debug, Clone)]
pub struct Marks {
    /// The pull request's node id, and whose marks these are.
    pub pr: String,
    pub viewer: String,
    pub head: String,
    /// Where its own diff starts in this checkout; none when its base was never fetched.
    pub merge_base: Option<String>,
    pub files: BTreeMap<String, Mark>,
}

/// GitHub didn't give your viewed marks, or didn't take some.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarksError {
    pub message: String,
    /// GitHub answered and refused, as it does a token without the access: the same the next time.
    /// Otherwise it wasn't reached, or asked nit to slow down.
    pub refused: bool,
}

impl MarksError {
    fn moved() -> Self {
        Self {
            message: "the pull request couldn't be read".into(),
            refused: false,
        }
    }
}

impl From<ApiError> for MarksError {
    fn from(e: ApiError) -> Self {
        let refused = match &e {
            ApiError::Http { status, message } => {
                matches!(status, 401 | 403 | 404) && !message.contains("rate limit")
            }
            ApiError::Graphql(message) => !message.contains("rate limit"),
            ApiError::Shape(_) => false,
        };
        // A call's mutations each fail alike: what the first said.
        let message = e.to_string();
        let first = message.split("; ").next();
        Self {
            message: first.unwrap_or(&message).to_owned(),
            refused,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MarksPage {
    head_ref_oid: String,
    files: Option<FileConnection>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileConnection {
    page_info: PageInfo,
    #[serde(flatten)]
    nodes: Nodes<FileNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileNode {
    path: String,
    viewer_viewed_state: Mark,
}

/// The pull request's head commit and how you marked each of its files. A push while the pages
/// are read is an error: the pages would be of two versions.
async fn fetch_marks(c: &Ctx) -> Result<(String, BTreeMap<String, Mark>), ApiError> {
    let mut files = BTreeMap::new();
    let mut head: Option<String> = None;
    let mut cursor: Option<String> = None;
    loop {
        let mut v = c.vars();
        v["cursor"] = json!(cursor);
        // Writes are decided on it, so an answer with a part missing is no answer.
        let r: Repository<MarksPage> = c.api.graphql(MARKS_QUERY, v).await?;
        let page = r.repository.pull_request;
        if head.as_ref().is_some_and(|h| *h != page.head_ref_oid) {
            return Err(ApiError::Shape("the pull request moved on".into()));
        }
        head = Some(page.head_ref_oid.clone());
        let next = page.files.and_then(|f| {
            files.extend(f.nodes.all().map(|n| (n.path, n.viewer_viewed_state)));
            f.page_info.end_cursor.filter(|_| f.page_info.has_next_page)
        });
        // The same cursor again would be read for ever.
        if next.is_none() || next == cursor {
            return Ok((page.head_ref_oid, files));
        }
        cursor = next;
    }
}

/// The most files marked in one call.
pub const MARKS_AT_ONCE: usize = 40;

/// Marks `paths` viewed or not, for you: one call with a mutation for each.
async fn send_marks(c: &Ctx, paths: &[String], viewed: bool) -> Result<(), ApiError> {
    let field = if viewed {
        "markFileAsViewed"
    } else {
        "unmarkFileAsViewed"
    };
    let mut takes = String::from("$pr: ID!");
    let mut marks = String::new();
    let mut v = json!({ "pr": c.id });
    for (i, path) in paths.iter().enumerate() {
        let _ = write!(takes, ", $p{i}: String!");
        let _ = write!(
            marks,
            " m{i}: {field}(input: {{ pullRequestId: $pr, path: $p{i} }}) {{ clientMutationId }}"
        );
        v[format!("p{i}")] = json!(path);
    }
    c.api
        .graphql::<Value>(&format!("mutation({takes}) {{{marks} }}"), v)
        .await
        .map(|_| ())
}

/// A review's connection: signed in, with its pull request found.
struct Ctx {
    api: Api,
    repo: Remote,
    viewer: String,
    /// The pull request's node id, for mutations.
    id: String,
    pr: PullRequest,
}

impl Ctx {
    fn vars(&self) -> Value {
        vars(&self.repo.owner, &self.repo.name, self.pr.number)
    }
}

/// Why the pull request's page on its host isn't read, for the page and the terminal: what the
/// review does all the same, and what a sign-in adds where nit has one to offer.
fn without_api(kind: &str, host: &str) -> String {
    const WORKS: &str =
        "The diff, your notes, a pull request opened by number and its new commits work by git alone";
    const ADDS: &str = "title, description, comments, checks and posting a review";
    let name = match kind {
        "gitlab" => "GitLab",
        "bitbucket" => "Bitbucket",
        "gitea" => "Gitea",
        _ => {
            return format!(
                "{NOT_SIGNED_IN} {WORKS}. Signing in (`gh auth login`, or a token in Settings → GitHub) adds the pull request's {ADDS}."
            )
        }
    };
    format!("{host} is {name}, and nit reads a pull request's {ADDS} from GitHub only. {WORKS}.")
}

/// How the reason starts when no sign-in was found: the one case a sign-in puts right.
const NOT_SIGNED_IN: &str = "Not signed in to GitHub.";

/// `signedOut` says the reason is a missing sign-in, so the page offers one only then: not for a
/// host nit doesn't read, a pull request that isn't there, or GitHub not answering.
fn unavailable(reason: &str) -> Value {
    json!({ "status": "unavailable", "reason": reason, "signedOut": reason.starts_with(NOT_SIGNED_IN) })
}

/// `GitHubState` once connected: the pull request, its threads and checks, and the local checkout.
async fn ready_state(c: &Ctx, root: &Path) -> Result<Value, ApiError> {
    let (owner, name, number) = (&c.repo.owner, &c.repo.name, c.pr.number);
    let (threads, details, head_sha, status) = tokio::join!(
        fetch_threads(&c.api, owner, name, number),
        fetch_details(&c.api, owner, name, number, &c.viewer),
        git::head(root),
        git::out(root, ["status", "--porcelain"]),
    );
    let (threads, d) = (threads?, details?);
    // Where its own diff starts, in this checkout: what a review compared with something else
    // places the conversation's removed lines by. None when its base was never fetched.
    let base = d.base.map(|name| format!("origin/{name}"));
    let merge_base = match &base {
        Some(base) => git::merge_base(root, base).await,
        None => None,
    };
    Ok(json!({
        "status": "ready",
        "pr": { "id": c.id, "number": number, "title": d.title, "url": c.pr.url, "state": d.state, "headSha": d.head_sha, "base": base, "mergeBase": merge_base },
        "viewer": c.viewer,
        "threads": threads,
        "body": d.body,
        "author": d.author,
        "draft": d.draft,
        "openedAt": d.opened_at,
        "checks": d.checks,
        "annotations": d.annotations,
        "decision": d.decision,
        "myReview": d.my_review,
        "local": { "headSha": head_sha, "dirty": !status.is_empty() },
    }))
}

/// How long the pull request's newest commit may take to fetch, to place its threads.
const FETCH_HEAD_WITHIN: Duration = Duration::from_secs(10);

/// What changed in this checkout since the pull request's newest commit, file by file. GitHub
/// numbers a thread's lines as that commit has them; a checkout behind it, ahead of it or with
/// edits of its own has them elsewhere, and a thread would show beside another line, or a
/// comment posted from here land on one.
struct SinceHead<'a> {
    root: &'a Path,
    head: &'a str,
    /// The files whose working copy isn't the commit's.
    unlike: HashSet<String>,
    files: BTreeMap<String, Option<git::Changes>>,
}

impl<'a> SinceHead<'a> {
    /// `None` when the commit can't be had: nothing can be moved then. It is fetched first when
    /// this clone hasn't it (a push since the checkout).
    async fn of(root: &'a Path, number: u64, head: &'a str) -> Option<Self> {
        if !git::exists(root, head).await {
            let into = format!("+refs/pull/{number}/head:refs/nit/next/{number}");
            let fetch = git::run(root, ["fetch", "--quiet", "origin", &into]);
            let _ = tokio::time::timeout(FETCH_HEAD_WITHIN, fetch).await;
        }
        let unlike = git::unlike(root, head).await?;
        Some(Self {
            root,
            head,
            unlike,
            files: BTreeMap::new(),
        })
    }

    /// How `path` changed since the commit; `None` when it didn't, or can't be told.
    async fn changes(&mut self, path: &str) -> Option<&git::Changes> {
        if !self.unlike.contains(path) {
            return None;
        }
        if !self.files.contains_key(path) {
            let found = git::changes_since(self.root, self.head, path).await;
            self.files.insert(path.to_owned(), found);
        }
        self.files.get(path)?.as_ref()
    }
}

/// The threads at their lines in this checkout. One whose own lines changed here can't be
/// placed, and shows as outdated.
async fn placed_here(
    root: &Path,
    number: u64,
    head: &str,
    mut threads: Vec<Thread>,
) -> Vec<Thread> {
    let Some(mut since) = SinceHead::of(root, number, head).await else {
        return threads; // as GitHub has them
    };
    for t in &mut threads {
        if t.side != Side::Additions {
            continue;
        }
        let (Some(line), Some(changed)) = (t.line, since.changes(&t.path).await) else {
            continue;
        };
        let start = t.start_line.map(|l| git::follow_line(l, changed));
        if let (Some(line), None | Some(Some(_))) = (git::follow_line(line, changed), start) {
            t.line = Some(line);
            t.start_line = start.flatten();
        } else {
            t.line = None;
            t.start_line = None;
            t.outdated = true;
        }
    }
    threads
}

/// The comments at their lines in the pull request's newest commit, as GitHub numbers them. One
/// on a line of this checkout's own (an edit not pushed) isn't on GitHub: it goes on the file,
/// naming its line here, and is listed with the ids returned.
async fn placed_there(
    root: &Path,
    number: u64,
    head: &str,
    mut review: Review,
) -> (Review, Vec<String>) {
    let mut on_file = Vec::new();
    let Some(mut since) = SinceHead::of(root, number, head).await else {
        return (review, on_file);
    };
    for d in &mut review.comments {
        if d.reply_to.is_some() || d.side != Side::Additions {
            continue;
        }
        let (Some(line), Some(changed)) = (d.line, since.changes(&d.path).await) else {
            continue;
        };
        let start = d.start_line.map(|l| git::line_before(l, changed));
        if let (Some(there), None | Some(Some(_))) = (git::line_before(line, changed), start) {
            d.line = Some(there);
            d.start_line = start.flatten();
        } else {
            let at = d
                .start_line
                .map_or_else(|| format!("Line {line}"), |s| format!("Lines {s}–{line}"));
            d.body = format!("**{at}:** {}", d.body);
            d.line = None;
            d.start_line = None;
            on_file.push(d.id.clone());
        }
    }
    (review, on_file)
}

/// A line GitHub can't place in the pull request's diff, as opposed to a network or permission error.
static UNPLACED: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)\bline\b|diff|resolve").unwrap_or_else(|_| unreachable!())
});

/// Posts one comment into the pending review; true when it went up as a file comment instead.
async fn add_comment(c: &Ctx, review: &str, d: &ReviewComment) -> Result<bool, ApiError> {
    let add_thread = |input: Value| {
        c.api
            .graphql::<Value>(ADD_THREAD, json!({ "input": input }))
    };
    if let Some(thread) = &d.reply_to {
        c.api
            .graphql::<Value>(
                REPLY,
                json!({ "review": review, "thread": thread, "body": d.body }),
            )
            .await?;
        return Ok(false);
    }
    let Some(line) = d.line else {
        add_thread(json!({ "pullRequestReviewId": review, "path": d.path, "body": d.body, "subjectType": "FILE" }))
            .await?;
        return Ok(false);
    };
    let side = if d.side == Side::Deletions {
        "LEFT"
    } else {
        "RIGHT"
    };
    let mut input = json!({
        "pullRequestReviewId": review, "path": d.path, "body": d.body, "line": line, "side": side, "subjectType": "LINE",
    });
    if let Some(start) = d.start_line {
        input["startLine"] = json!(start);
        input["startSide"] = json!(side);
    }
    match add_thread(input).await {
        Ok(_) => Ok(false),
        Err(e) if UNPLACED.is_match(&e.to_string()) => {
            let at = d
                .start_line
                .map_or_else(|| format!("Line {line}"), |s| format!("Lines {s}–{line}"));
            let removed = if d.side == Side::Deletions {
                " (removed)"
            } else {
                ""
            };
            let body = format!("**{at}{removed}:** {}", d.body);
            add_thread(json!({ "pullRequestReviewId": review, "path": d.path, "body": body, "subjectType": "FILE" }))
                .await?;
            Ok(true)
        }
        Err(e) => Err(e),
    }
}

/// `result` with the comments `placed_there` put on their file that GitHub took listed as such.
fn with_file_comments(
    mut result: nit_providers::PostResult,
    on_file: &[String],
) -> nit_providers::PostResult {
    for id in on_file {
        if result.posted.contains(id) && !result.as_file_comments.contains(id) {
            result.as_file_comments.push(id.clone());
        }
    }
    result
}

/// Posts a review: a pending review (reused if one exists), one thread or reply per comment,
/// then submit with the verdict. A line GitHub won't accept (outside the PR's diff) is retried
/// as a file comment that names the line. Only what GitHub confirmed counts as posted.
///
/// A comment GitHub took is posted even when it then refuses the verdict (approving your own
/// pull request): it is in the pending review, and `submit_error` says why that wasn't
/// published. Posting again submits that pending review; nothing is added to it twice.
///
/// `single` posts one comment at once, as GitHub's "Add single comment" does. It refuses when you
/// already have a pending review there with comments in it: submitting would publish them too.
async fn post(
    c: &Ctx,
    review: &Review,
    single: bool,
) -> Result<nit_providers::PostResult, ApiError> {
    let mut v = c.vars();
    v["author"] = json!(c.viewer);
    let existing: Value = c.api.graphql(PENDING_QUERY, v).await?;
    let pending = existing
        .pointer("/repository/pullRequest/reviews/nodes/0/id")
        .and_then(Value::as_str);
    // Comments already waiting in it, from GitHub's own page or a post it wouldn't submit.
    let waiting = existing
        .pointer("/repository/pullRequest/reviews/nodes/0/comments/totalCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if single && waiting > 0 {
        let comments = if waiting == 1 { "comment" } else { "comments" };
        return Err(ApiError::Shape(format!(
            "You have a pending review on GitHub with {waiting} {comments}, and posting this one alone would publish them too. Add it to your review and submit them together."
        )));
    }
    let review_id = if let Some(id) = pending {
        id.to_owned()
    } else {
        let added: Value = c.api.graphql(ADD_REVIEW, json!({ "pr": c.id })).await?;
        added
            .pointer("/addPullRequestReview/pullRequestReview/id")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiError::Shape("GitHub didn't start a review".into()))?
            .to_owned()
    };
    // The futures are made up front: built inside the stream's closure they aren't provably
    // Send, which the server and the Forge trait need.
    let review_id = review_id.as_str();
    let tasks: Vec<_> = review
        .comments
        .iter()
        .map(|d| async move { (d.id.as_str(), add_comment(c, review_id, d).await) })
        .collect();
    let outcomes: Vec<(&str, Result<bool, ApiError>)> =
        stream::iter(tasks).buffer_unordered(4).collect().await;
    let mut result = nit_providers::PostResult {
        url: None,
        posted: Vec::new(),
        as_file_comments: Vec::new(),
        failed: Vec::new(),
        submit_error: None,
    };
    for (id, outcome) in outcomes {
        match outcome {
            Ok(as_file) => {
                if as_file {
                    result.as_file_comments.push(id.to_owned());
                }
                result.posted.push(id.to_owned());
            }
            Err(e) => result.failed.push(PostFailure {
                id: id.to_owned(),
                error: e.to_string(),
            }),
        }
    }
    // Submit even if some comments failed: what was added is real; failed drafts stay local.
    let summary = review.summary.trim();
    let anything = !result.posted.is_empty() || waiting > 0 || !summary.is_empty();
    if anything || review.event != ReviewEvent::Comment {
        let body = (!summary.is_empty()).then_some(summary);
        let submitted = c
            .api
            .graphql::<Value>(
                SUBMIT,
                json!({ "review": review_id, "event": review.event, "body": body }),
            )
            .await;
        match submitted {
            Ok(submitted) => {
                result.url = submitted
                    .pointer("/submitPullRequestReview/pullRequestReview/url")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            // The comments are up, in the pending review: an error here would leave them
            // drafts as well, and the next post would add each a second time.
            Err(e) => result.submit_error = Some(e.to_string()),
        }
    }
    Ok(result)
}

/// The fence for a block that holds `text`: backticks, three at least and one more than the
/// longest run of them in the text, so nothing in it closes the block early.
fn fence(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(longest.max(2) + 1)
}

/// A draft as GitHub takes it: a suggestion becomes a suggestion block in the body.
fn comment_of(d: &Draft) -> ReviewComment {
    let body = match &d.suggestion {
        None => d.body.clone(),
        Some(s) => {
            let fence = fence(s);
            format!("{}\n\n{fence}suggestion\n{s}\n{fence}", d.body.trim())
                .trim()
                .to_owned()
        }
    };
    ReviewComment {
        id: d.id.clone(),
        path: d.path.clone(),
        side: match d.side {
            types::Side::Additions => Side::Additions,
            types::Side::Deletions => Side::Deletions,
        },
        line: (d.start != 0).then_some(d.end),
        start_line: (d.start != 0 && d.start != d.end).then_some(d.start),
        body,
        reply_to: d.reply_to.clone().filter(|r| !r.is_empty()),
    }
}

/// How far a sign-in got: a connection, or the reason there is none (no remote, no token, no
/// pull request).
type Connection = Result<Arc<Ctx>, String>;

/// How long a reason stands before nit looks again: "not signed in" and "no pull request" are
/// true only until you sign in or open one.
const REASON_FOR: Duration = Duration::from_secs(30);

/// The connection kept from `epoch`, when it still stands. An open pull request's stands until
/// `reconnect`. A reason stands for [`REASON_FOR`], and not at all when the state is asked for
/// afresh; so does a merged or closed pull request, since the branch can open another.
fn standing(
    kept: Option<&(u64, Instant, String, Connection)>,
    epoch: u64,
    branch: &str,
    afresh: bool,
) -> Option<Connection> {
    let (at, when, made_for, connection) = kept?;
    // Made for the branch the worktree was on: another branch has its own pull request.
    if made_for != branch {
        return None;
    }
    let stands = match connection {
        Ok(c) if c.pr.state == "OPEN" => true,
        _ => !afresh && when.elapsed() < REASON_FOR,
    };
    (*at == epoch && stands).then(|| connection.clone())
}

struct Inner {
    root: PathBuf,
    branch: String,
    forced_pr: Option<u64>,
    /// Bumped by `reconnect`: a connection or state from before it is stale.
    epoch: AtomicU64,
    /// The connection, the epoch it was made in, when, and the branch it was made for.
    ctx: Mutex<Option<(u64, Instant, String, Connection)>>,
    cache: Mutex<Option<(u64, Instant, String, Value)>>,
}

/// GitHub for one review. Cheap to clone: clones share the connection and the cache.
#[derive(Clone)]
pub struct GitHub(Arc<Inner>);

pub struct PostResult {
    pub posted: Vec<String>,
    /// The whole result for the page.
    pub json: Value,
}

impl GitHub {
    #[must_use]
    pub fn new(root: &Path, branch: &str, forced_pr: Option<u64>) -> Self {
        Self(Arc::new(Inner {
            root: root.to_owned(),
            branch: branch.to_owned(),
            forced_pr,
            epoch: AtomicU64::new(0),
            ctx: Mutex::new(None),
            cache: Mutex::new(None),
        }))
    }

    /// The pull request the review was opened for by number, when it was.
    #[must_use]
    pub fn forced_pr(&self) -> Option<u64> {
        self.0.forced_pr
    }

    /// The branch the review's folder is on now; the one it opened on when git can't say.
    async fn branch(&self) -> String {
        let now = git::current_branch(&self.0.root).await;
        if now.is_empty() || now == "HEAD" {
            self.0.branch.clone()
        } else {
            now
        }
    }

    async fn open(&self, branch: &str) -> Result<Result<Ctx, String>, ApiError> {
        let Some(repo) = git::origin(&self.0.root).await else {
            return Ok(Err("This repo has no origin remote on GitHub.".into()));
        };
        let kind = git::host_kind(&repo.host);
        if kind != "github" {
            return Ok(Err(without_api(kind, &repo.host)));
        }
        let Some(token) = token(&repo.host).await else {
            return Ok(Err(without_api(kind, &repo.host)));
        };
        let api = Api::new(&repo.host, &token);
        let at = git::head(&self.0.root).await;
        let forced = self.0.forced_pr;
        let Some(number) = find_pr(&api, &repo.owner, &repo.name, branch, &at, forced).await?
        else {
            return Ok(Err(format!("No pull request for {branch}.")));
        };
        let (viewer, id, pr) = pull_request(&api, &repo.owner, &repo.name, number).await?;
        Ok(Ok(Ctx {
            api,
            repo,
            viewer,
            id,
            pr,
        }))
    }

    /// Callers at the same time share one sign-in, as they shared one promise in the Bun server.
    async fn connect(&self) -> Connection {
        self.connect_or_look(false).await
    }

    /// `connect`; `afresh` looks again where the last look found no sign-in or pull request.
    async fn connect_or_look(&self, afresh: bool) -> Connection {
        // A failed sign-in or network error is tried again next time.
        self.look(afresh)
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
    }

    /// The connection, or why there is none; an error is GitHub not answering, which is neither.
    async fn look(&self, afresh: bool) -> Result<Connection, ApiError> {
        let mut slot = self.0.ctx.lock().await;
        let epoch = self.0.epoch.load(Ordering::SeqCst);
        let branch = self.branch().await;
        if let Some(kept) = standing(slot.as_ref(), epoch, &branch, afresh) {
            return Ok(kept);
        }
        let c = self.open(&branch).await?.map(Arc::new);
        *slot = Some((epoch, Instant::now(), branch, c.clone()));
        Ok(c)
    }

    /// `GitHubState` as the page reads it, cached for 30 seconds. `fresh` skips the cache.
    pub async fn state(&self, fresh: bool) -> Value {
        let mut cache = self.0.cache.lock().await;
        let epoch = self.0.epoch.load(Ordering::SeqCst);
        let branch = self.branch().await;
        if let Some((at, when, made_for, state)) = &*cache {
            let recent = when.elapsed() <= Duration::from_secs(30);
            if !fresh && *at == epoch && *made_for == branch && recent {
                let state = state.clone();
                drop(cache);
                return self.placed(state).await;
            }
        }
        let state = match self.connect_or_look(fresh).await {
            Err(reason) => unavailable(&reason),
            Ok(c) => ready_state(&c, &self.0.root)
                .await
                .unwrap_or_else(|e| unavailable(&e.named())),
        };
        *cache = Some((epoch, Instant::now(), branch, state.clone()));
        drop(cache);
        self.placed(state).await
    }

    /// `state` with its threads at their lines in the checkout as it is now: kept for a while,
    /// GitHub's answer outlives edits made here since.
    async fn placed(&self, mut state: Value) -> Value {
        let (Some(number), Some(head)) = (
            state["pr"]["number"].as_u64(),
            state["pr"]["headSha"].as_str().map(str::to_owned),
        ) else {
            return state;
        };
        let Ok(threads) = serde_json::from_value::<Vec<Thread>>(state["threads"].clone()) else {
            return state;
        };
        let threads = placed_here(&self.0.root, number, &head, threads).await;
        state["threads"] = json!(threads);
        state
    }

    /// `review`'s comments at their lines on the pull request as it is now: its newest commit is
    /// asked for, since it may have moved since this review connected.
    async fn placed_there(&self, c: &Ctx, review: Review) -> (Review, Vec<String>) {
        let (owner, name, number) = (&c.repo.owner, &c.repo.name, c.pr.number);
        let head = pull_request(&c.api, owner, name, number)
            .await
            .map_or_else(|_| c.pr.head_sha.clone(), |(_, _, pr)| pr.head_sha);
        placed_there(&self.0.root, number, &head, review).await
    }

    /// Signs in, finds the PR and loads its threads while the page loads.
    pub fn warm(&self) {
        let me = self.clone();
        tokio::spawn(async move { me.state(false).await });
    }

    /// One look at whether the pull request changed, for the poller (`repo/poll.rs`). With no
    /// API to ask (not signed in, a host that isn't GitHub), a review opened for a pull request
    /// asks the origin by git whether its head moved. No pull request at all: nothing changed,
    /// and the next look is in five minutes.
    pub async fn watch(&self, w: &mut super::poll::Watch) -> super::poll::Tick {
        let Ok(c) = self.connect().await else {
            return match self.0.forced_pr {
                Some(number) => super::poll::git_tick(&self.0.root, number, w).await,
                None => super::poll::Tick::idle(Duration::from_secs(300)),
            };
        };
        let tick = super::poll::tick(&c.api, &c.repo.owner, &c.repo.name, c.pr.number, w).await;
        // Merged, closed or back to draft: the next state signs in again to see it.
        if tick.state_changed {
            self.reconnect();
        }
        tick
    }

    /// The state read afresh from GitHub, for the poller to send to the pages.
    pub async fn refreshed(&self) -> Value {
        self.forget_state().await;
        self.state(true).await
    }

    /// Forgets the sign-in and the PR (a token was saved).
    pub fn reconnect(&self) {
        self.0.epoch.fetch_add(1, Ordering::SeqCst);
    }

    async fn forget_state(&self) {
        *self.0.cache.lock().await = None;
    }

    /// # Errors
    /// With GitHub's message.
    pub async fn set_resolved(&self, thread: &str, resolved: bool) -> Result<(), String> {
        let c = self.connect().await?;
        let mutation = if resolved { RESOLVE } else { UNRESOLVE };
        c.api
            .graphql::<Value>(mutation, json!({ "id": thread }))
            .await
            .map_err(|e| e.to_string())?;
        self.forget_state().await;
        Ok(())
    }

    /// Your viewed marks on the pull request; `None` without a sign-in or a pull request.
    ///
    /// # Errors
    /// When GitHub wasn't reached or didn't answer whole.
    pub async fn marks(&self) -> Result<Option<Marks>, MarksError> {
        let Ok(c) = self.look(false).await? else {
            return Ok(None);
        };
        let state = self.state(false).await;
        // GitHub stopped answering, or the branch changed meanwhile.
        if state["pr"]["id"] != c.id.as_str() {
            return Err(MarksError::moved());
        }
        let (head, files) = fetch_marks(&c).await?;
        Ok(Some(Marks {
            pr: c.id.clone(),
            viewer: c.viewer.clone(),
            head,
            merge_base: state["pr"]["mergeBase"].as_str().map(str::to_owned),
            files,
        }))
    }

    /// Marks at most [`MARKS_AT_ONCE`] files of the pull request `pr` viewed or not, for you.
    ///
    /// # Errors
    /// When GitHub wasn't reached, or refused one of them (the others may be marked).
    pub async fn set_marks(
        &self,
        pr: &str,
        paths: &[String],
        viewed: bool,
    ) -> Result<(), MarksError> {
        let Ok(c) = self.look(false).await? else {
            return Err(MarksError::moved());
        };
        if c.id != pr {
            return Err(MarksError::moved());
        }
        Ok(send_marks(&c, paths, viewed).await?)
    }

    /// `PostResult` as the page reads it; `posted` holds the ids of the drafts that were posted.
    ///
    /// # Errors
    /// With GitHub's message.
    pub async fn post_review(
        &self,
        drafts: &[Draft],
        event: &str,
        summary: &str,
        single: bool,
    ) -> Result<PostResult, String> {
        let c = self.connect().await?;
        let event = match event {
            "APPROVE" => ReviewEvent::Approve,
            "REQUEST_CHANGES" => ReviewEvent::RequestChanges,
            _ => ReviewEvent::Comment,
        };
        let review = Review {
            event,
            summary: summary.to_owned(),
            comments: drafts.iter().map(comment_of).collect(),
        };
        let (review, on_file) = self.placed_there(&c, review).await;
        let result = post(&c, &review, single).await.map_err(|e| e.to_string());
        self.forget_state().await;
        let result = with_file_comments(result?, &on_file);
        let json = serde_json::to_value(&result).map_err(|e| e.to_string())?;
        Ok(PostResult {
            posted: result.posted,
            json,
        })
    }
}

impl From<ApiError> for ForgeError {
    fn from(e: ApiError) -> Self {
        Self::Other(e.to_string())
    }
}

/// The trait carries less than the page shows (no description, author or annotations), so the
/// server calls `GitHub` directly; this is the same GitHub behind nit's provider seam.
#[async_trait]
impl Forge for GitHub {
    fn id(&self) -> &'static str {
        "github"
    }

    async fn probe(&self, host: &str) -> ForgeAccount {
        probe(host).await
    }

    async fn pull_request(
        &self,
        repo: &RepoRef,
        branch: &str,
        forced: Option<u64>,
    ) -> Result<Option<PullRequest>, ForgeError> {
        let token = token(&repo.host)
            .await
            .ok_or_else(|| ForgeError::SignedOut(repo.host.clone()))?;
        let api = Api::new(&repo.host, &token);
        let at = git::head(&self.0.root).await;
        let Some(number) = find_pr(&api, &repo.owner, &repo.name, branch, &at, forced).await?
        else {
            return Ok(None);
        };
        Ok(Some(
            pull_request(&api, &repo.owner, &repo.name, number).await?.2,
        ))
    }

    async fn threads(&self, pr: &PullRequest) -> Result<Vec<Thread>, ForgeError> {
        let c = self.connect().await.map_err(ForgeError::Other)?;
        fetch_threads(&c.api, &c.repo.owner, &c.repo.name, pr.number)
            .await
            .map_err(ForgeError::from)
    }

    async fn checks(&self, pr: &PullRequest) -> Result<Vec<Check>, ForgeError> {
        let c = self.connect().await.map_err(ForgeError::Other)?;
        Ok(
            fetch_details(&c.api, &c.repo.owner, &c.repo.name, pr.number, &c.viewer)
                .await?
                .checks,
        )
    }

    /// Posts to the pull request this review is connected to.
    async fn post_review(
        &self,
        _pr: &PullRequest,
        review: Review,
    ) -> Result<nit_providers::PostResult, ForgeError> {
        let c = self.connect().await.map_err(ForgeError::Other)?;
        let (review, on_file) = self.placed_there(&c, review).await;
        let result = post(&c, &review, false).await.map_err(ForgeError::from);
        self.forget_state().await;
        result.map(|r| with_file_comments(r, &on_file))
    }

    async fn set_resolved(
        &self,
        thread: &nit_providers::ThreadId,
        resolved: bool,
    ) -> Result<(), ForgeError> {
        GitHub::set_resolved(self, thread, resolved)
            .await
            .map_err(ForgeError::Other)
    }
}

/// `a.localeCompare(b)`, as the Bun server sorted check names: JavaScript's default is ICU's root
/// collation, and this is the same collation.
fn locale_compare(a: &str, b: &str) -> std::cmp::Ordering {
    use icu_collator::{options::CollatorOptions, Collator, CollatorBorrowed, CollatorPreferences};
    static ROOT: std::sync::LazyLock<Option<CollatorBorrowed<'static>>> =
        std::sync::LazyLock::new(|| {
            Collator::try_new(CollatorPreferences::default(), CollatorOptions::default()).ok()
        });
    // The collation data is compiled in, so there is always one; plain order is only a fallback.
    ROOT.as_ref()
        .map_or_else(|| a.cmp(b), |root| root.compare(a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reviewed_pull_request_is_listed_once_its_head_is_past_the_commit_you_reviewed() {
        let pr = |reviewed: Value| {
            json!({
                "number": 7, "title": "Rates", "url": "https://github.com/acme/shop/pull/7",
                "isDraft": false, "updatedAt": "2026-11-26T10:00:00Z", "headRefOid": "new",
                "author": { "login": "ada" }, "repository": { "nameWithOwner": "acme/shop" },
                "viewerLatestReview": reviewed,
            })
        };
        let approved = |commit: Value| json!({ "state": "APPROVED", "commit": commit });
        // Still at what you reviewed: nothing to look at again.
        assert_eq!(changed_since(&pr(approved(json!({ "oid": "new" })))), None);
        // No review of yours at all (the search matched by one GitHub no longer returns).
        assert_eq!(changed_since(&pr(Value::Null)), None);
        let moved = changed_since(&pr(approved(json!({ "oid": "old" })))).expect("listed");
        assert_eq!(moved["repo"], "acme/shop");
        assert_eq!(moved["author"], "ada");
        assert_eq!(moved["yourReview"], "APPROVED");
        // The commit you reviewed was pushed over and is gone.
        assert!(changed_since(&pr(approved(Value::Null))).is_some());
    }

    #[test]
    fn checks_with_dashes_symbols_and_accents_sort_as_locale_compare() {
        // Bun's `localeCompare` order of these: six deploy checks, then one name per kind
        // of character (dashes, a no-break space, symbols, accents, ß).
        let deploys = [
            "Deploy – admin",
            "Deploy – blog",
            "Deploy – blog-us",
            "Deploy – docs",
            "Deploy – shop",
            "Deploy Preview Comments",
        ];
        let more = [
            "a - b", "a – b", "a — b", "a b", "a\u{a0}b", "a_b", "a…b", "a·b", "a’b", "a•b", "a→b",
            "a×b", "a~b", "a$b", "a€b", "a1", "ab", "aB", "aé", "aß", "aZ",
        ];
        for sorted in [&deploys[..], &more[..]] {
            let mut names: Vec<&str> = sorted.iter().rev().copied().collect();
            names.sort_by(|a, b| locale_compare(a, b));
            assert_eq!(names, sorted);
        }
    }

    #[test]
    fn check_names_sort_as_javascripts_locale_compare() {
        // Bun's own `[...names].sort((a, b) => a.localeCompare(b))` of these names.
        let sorted = [
            "_meta",
            "build",
            "Build",
            "build docs",
            "build_docs",
            "build-docs",
            "build.docs",
            "CI / build (macos-latest)",
            "CI / build (ubuntu-latest)",
            "CI / test",
            "ci-lint",
            "codecov/patch",
            "codecov/project",
            "deploy; prod",
            "deploy: prod",
            "e2e",
            "E2E tests",
            "lint",
            "Lint",
            "test (18.x)",
            "test (20.x)",
            "test 2",
            "test10",
            "test2",
            "Website - app",
            "Website – app",
        ];
        let mut names: Vec<&str> = sorted.iter().rev().copied().collect();
        names.sort_by(|a, b| locale_compare(a, b));
        assert_eq!(names, sorted);
    }

    type Seen = Arc<std::sync::Mutex<Vec<String>>>;

    /// A stand-in GitHub: each request gets the first reply whose needle its URL and body
    /// contain. Returns the API pointed at it and every request it saw.
    async fn github(replies: Vec<(&'static str, u16, Value)>) -> (Api, Seen) {
        let seen: Seen = Arc::default();
        let log = Arc::clone(&seen);
        let replies = Arc::new(replies);
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri, body: String| {
            let (log, replies) = (Arc::clone(&log), Arc::clone(&replies));
            async move {
                let request = format!("{uri} {body}");
                log.lock().unwrap().push(request.clone());
                let (_, status, reply) = replies
                    .iter()
                    .find(|(needle, ..)| request.contains(needle))
                    .unwrap();
                (
                    axum::http::StatusCode::from_u16(*status).unwrap(),
                    axum::Json(reply.clone()),
                )
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (Api::at(&url, &format!("{url}/graphql"), "t"), seen)
    }

    fn ctx(api: Api) -> Ctx {
        Ctx {
            api,
            repo: Remote {
                host: "github.com".into(),
                owner: "o".into(),
                name: "r".into(),
            },
            viewer: "me".into(),
            id: "PR_1".into(),
            pr: PullRequest {
                number: 7,
                title: "t".into(),
                url: "https://github.com/o/r/pull/7".into(),
                state: "OPEN".into(),
                head_sha: "abc".into(),
            },
        }
    }

    fn run(name: &str, status: &str, conclusion: Option<&str>, annotations: &Value) -> Value {
        json!({ "__typename": "CheckRun", "name": name, "status": status, "conclusion": conclusion,
                "detailsUrl": null, "title": null, "annotations": { "nodes": annotations } })
    }

    fn details(contexts: Option<Value>) -> Value {
        let rollup = contexts.map(|nodes| json!({ "contexts": { "nodes": nodes } }));
        json!({ "title": "t", "state": "OPEN", "body": "b", "headRefOid": "abc", "baseRefName": "main", "isDraft": false,
                "createdAt": "2026-11-01T00:00:00Z", "author": null,
                "commits": { "nodes": [{ "commit": { "statusCheckRollup": rollup } }] } })
    }

    #[test]
    fn checks_failures_first_running_next_annotations_keep_their_lines() {
        let lint = json!([{ "path": "src/a.ts", "title": "noUnused", "message": "b is unused", "annotationLevel": "FAILURE",
                            "location": { "start": { "line": 2 }, "end": { "line": 3 } } }]);
        let d = to_details(
            serde_json::from_value(details(Some(json!([
                run("Test", "COMPLETED", Some("SUCCESS"), &json!([])),
                run("Deploy", "COMPLETED", Some("SKIPPED"), &json!([])),
                run("Build", "IN_PROGRESS", None, &json!([])),
                run("Lint", "COMPLETED", Some("FAILURE"), &lint),
                { "__typename": "StatusContext", "context": "ci/legacy", "state": "ERROR", "targetUrl": null, "description": "x" },
            ]))))
            .unwrap(),
        );
        let names: Vec<String> = d
            .checks
            .iter()
            .map(|c| format!("{}:{}", c.name, json!(c.state).as_str().unwrap()))
            .collect();
        assert_eq!(
            names,
            [
                "ci/legacy:failure",
                "Lint:failure",
                "Build:pending",
                "Deploy:neutral",
                "Test:success"
            ]
        );
        assert_eq!(
            json!(d.annotations),
            json!([{ "id": "Lint:0", "check": "Lint", "path": "src/a.ts", "start": 2, "end": 3, "level": "failure",
                     "title": "noUnused", "message": "b is unused" }])
        );
        assert_eq!(d.head_sha, "abc");
        assert_eq!(d.opened_at, Some(1_793_491_200_000));
    }

    #[test]
    fn checks_a_commit_with_no_checks() {
        let d = to_details(serde_json::from_value(details(None)).unwrap());
        assert_eq!(d.checks.len(), 0);
    }

    #[test]
    fn times_read_as_date_parse_does() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2000-03-01T12:30:15Z"), Some(951_913_815_000));
        assert_eq!(parse_time("not a time"), None);
    }

    #[test]
    fn only_the_basics_a_cli_needs_reach_gh() {
        for k in ["PATH", "HOME", "LC_ALL", "HTTPS_PROXY", "SSH_AUTH_SOCK"] {
            assert!(kept(k), "{k}");
        }
        for k in [
            "GITHUB_TOKEN",
            "GH_TOKEN",
            "GH_CONFIG_DIR",
            "ANTHROPIC_BASE_URL",
            "NODE_TLS_REJECT_UNAUTHORIZED",
        ] {
            assert!(!kept(k), "{k}");
        }
    }

    #[test]
    fn a_querys_data_beside_errors_is_kept_and_a_mutations_is_not() {
        #[derive(Deserialize)]
        struct Shape {
            title: String,
            checks: Option<u8>,
        }
        let response = json!({ "data": { "title": "t", "checks": null },
                               "errors": [{ "message": "no checks", "path": ["checks"] }] });
        let kept = graphql_data::<Shape>(response.clone(), true).unwrap();
        assert_eq!((kept.title.as_str(), kept.checks), ("t", None));
        assert!(graphql_data::<Value>(response, false).is_err());
        let unreadable = json!({ "data": { "title": null }, "errors": [{ "message": "x" }] });
        assert!(graphql_data::<Shape>(unreadable, true).is_err());
    }

    #[test]
    fn errors_are_in_githubs_own_words() {
        let e = graphql_data::<Value>(
            json!({ "errors": [{ "message": "a" }, { "message": "b" }] }),
            true,
        )
        .unwrap_err();
        assert_eq!(e.to_string(), "a; b");
        assert_eq!(e.named(), "GraphqlResponseError: a; b");
        assert_eq!(
            error_message(
                r#"{"message":"Not Found","documentation_url":"https://docs.github.com/rest"}"#
            ),
            "Not Found - https://docs.github.com/rest"
        );
        assert_eq!(
            error_message(r#"{"message":"Validation Failed","errors":[{"code":"invalid"}]}"#),
            r#"Validation Failed: {"code":"invalid"}"#
        );
        assert_eq!(error_message("Bad Gateway"), "Bad Gateway");
    }

    #[test]
    fn drafts_become_comments_with_suggestions_and_ranges() {
        let draft: Draft = serde_json::from_value(json!({
            "id": "d", "path": "a.ts", "side": "additions", "start": 3, "end": 5, "body": " fix ",
            "suggestion": "x", "anchor": [], "replyTo": ""
        }))
        .unwrap();
        let c = comment_of(&draft);
        assert_eq!((c.line, c.start_line, c.reply_to), (Some(5), Some(3), None));
        assert_eq!(c.body, "fix\n\n```suggestion\nx\n```");
        // A suggestion with a fence of its own (the lines are Markdown) gets a longer one, so
        // its own doesn't close the block.
        let fenced = comment_of(&Draft {
            replies: Vec::new(),
            suggestion: Some("```sh\nnit\n```".into()),
            ..draft.clone()
        });
        assert_eq!(fenced.body, "fix\n\n````suggestion\n```sh\nnit\n```\n````");
        let file = comment_of(&Draft {
            replies: Vec::new(),
            start: 0,
            end: 0,
            suggestion: None,
            ..draft
        });
        assert_eq!(
            (file.line, file.start_line, file.body.as_str()),
            (None, None, " fix ")
        );
    }

    #[tokio::test]
    async fn finds_the_open_pull_request_for_a_branch() {
        let (api, seen) = github(vec![
            ("head=o%3Afeature", 200, json!([{ "number": 12 }])),
            ("pulls", 200, json!([])),
        ])
        .await;
        assert_eq!(
            find_pr(&api, "o", "r", "feature", "abc", None)
                .await
                .unwrap(),
            Some(12)
        );
        assert_eq!(
            find_pr(&api, "o", "r", "other", "abc", None).await.unwrap(),
            None
        );
        assert!(seen.lock().unwrap()[0]
            .starts_with("/repos/o/r/pulls?head=o%3Afeature&state=open&per_page=1"));
        let (api, _) = github(vec![("", 404, json!({ "message": "Not Found" }))]).await;
        match find_pr(&api, "o", "r", "feature", "abc", None).await {
            Err(ApiError::Http {
                status: 404,
                message,
            }) => assert_eq!(message, "Not Found"),
            other => panic!("{other:?}"),
        }
    }

    /// A merged pull request's review said what merging main into it would break.
    #[tokio::test]
    async fn a_merged_pull_request_is_still_its_branchs_until_the_branch_has_new_commits() {
        let past = json!([
            { "number": 3, "head": { "label": "o:feat" } },
            { "number": 9, "head": { "label": "O:feat" } },
            { "number": 11, "head": { "label": "fork:feat" } },
            { "number": 12, "head": { "label": "o:other" } },
        ]);
        let unknown = json!({ "message": "No commit found for SHA: new" });
        let (api, _) = github(vec![
            ("/pulls?head=", 200, json!([])),
            ("/commits/merged/pulls", 200, past),
            ("/commits/new/pulls", 422, unknown),
            ("/commits/broken/pulls", 500, json!({ "message": "Oops" })),
        ])
        .await;
        let find = |at| find_pr(&api, "o", "r", "feat", at, None);
        // The latest from this branch, not a fork's of the same name.
        assert_eq!(find("merged").await.unwrap(), Some(9));
        assert_eq!(find("new").await.unwrap(), None);
        assert_eq!(find("").await.unwrap(), None);
        assert!(find("broken").await.is_err());
    }

    /// A review's saved pull request (#2319, merged) attached to its worktree after the worktree
    /// moved to another branch: a pull request whose head isn't the branch is never the review's.
    #[tokio::test]
    async fn a_named_pull_request_attaches_only_to_its_own_branch() {
        let (api, _) = github(vec![
            (
                "/pulls/2319",
                200,
                json!({ "number": 2319, "state": "closed", "head": { "ref": "fix/old" } }),
            ),
            (
                "/pulls/7",
                200,
                json!({ "number": 7, "state": "open", "head": { "ref": "fork-branch" } }),
            ),
            (
                "head=o%3Aada%2Frate-limit",
                200,
                json!([{ "number": 2330 }]),
            ),
            ("head=o%3Afix%2Fold", 200, json!([])),
            ("pulls", 200, json!([])),
        ])
        .await;
        // Its own branch: the one named.
        assert_eq!(
            find_pr(&api, "o", "r", "fix/old", "abc", Some(2319))
                .await
                .unwrap(),
            Some(2319)
        );
        // The worktree moved on: the branch's own open pull request, or none.
        assert_eq!(
            find_pr(&api, "o", "r", "ada/rate-limit", "abc", Some(2319))
                .await
                .unwrap(),
            Some(2330)
        );
        assert_eq!(
            find_pr(&api, "o", "r", "other", "abc", Some(2319))
                .await
                .unwrap(),
            None
        );
        // A fork's pull request is checked out as pr-<number>.
        assert_eq!(
            find_pr(&api, "o", "r", "pr-7", "abc", Some(7))
                .await
                .unwrap(),
            Some(7)
        );
    }

    #[test]
    fn a_connection_made_for_another_branch_does_not_stand() {
        let now = Instant::now();
        let no_pr: Connection = Err("No pull request for feat.".into());
        let kept = (0, now, "fix/old".to_owned(), no_pr);
        assert!(standing(Some(&kept), 0, "fix/old", false).is_some());
        assert!(standing(Some(&kept), 0, "ada/rate-limit", false).is_none());
    }

    #[tokio::test]
    async fn a_thread_with_more_than_a_page_of_comments_has_them_all() {
        let comment = |id: &str| json!({ "id": id, "body": "b", "createdAt": "2026-11-01T00:00:00Z", "url": "u", "author": null });
        let comments = |next: bool, cursor: &str, id: &str| json!({ "pageInfo": { "hasNextPage": next, "endCursor": cursor }, "nodes": [comment(id)] });
        let thread = json!({ "id": "T1", "isResolved": false, "isOutdated": false, "path": "a.ts",
            "line": 1, "startLine": null, "diffSide": "RIGHT", "subjectType": "LINE",
            "comments": comments(true, "k1", "c1") });
        let (api, _) = github(vec![
            (
                r#""cursor":"k2""#,
                200,
                json!({ "data": { "node": { "comments": comments(false, "k3", "c3") } } }),
            ),
            (
                r#""cursor":"k1""#,
                200,
                json!({ "data": { "node": { "comments": comments(true, "k2", "c2") } } }),
            ),
            (
                "reviewThreads",
                200,
                json!({ "data": { "repository": { "pullRequest": { "reviewThreads": {
                    "pageInfo": { "hasNextPage": false, "endCursor": null }, "nodes": [thread] } } } } }),
            ),
        ])
        .await;
        let threads = fetch_threads(&api, "o", "r", 7).await.unwrap();
        let ids: Vec<_> = threads[0].comments.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["c1", "c2", "c3"]);
    }

    #[tokio::test]
    async fn your_viewed_marks_are_read_across_pages_and_set_in_one_call() {
        let page = |head: &str, next: bool, cursor: &str, files: Value| {
            json!({ "data": { "repository": { "pullRequest": { "headRefOid": head, "files": {
                "pageInfo": { "hasNextPage": next, "endCursor": cursor }, "nodes": files } } } } })
        };
        let file = |path: &str, state: &str| json!({ "path": path, "viewerViewedState": state });
        let (api, seen) = github(vec![
            ("markFileAsViewed", 200, json!({ "data": { "m0": {} } })),
            (
                r#""cursor":"k1""#,
                200,
                page("abc", false, "k2", json!([file("c.ts", "DISMISSED")])),
            ),
            (
                "viewerViewedState",
                200,
                page(
                    "abc",
                    true,
                    "k1",
                    json!([file("a.ts", "VIEWED"), file("b.ts", "UNVIEWED"), null]),
                ),
            ),
        ])
        .await;
        let c = ctx(api);
        let (head, files) = fetch_marks(&c).await.unwrap();
        assert_eq!(head, "abc");
        let files: Vec<_> = files.iter().map(|(p, m)| (p.as_str(), *m)).collect();
        assert_eq!(
            files,
            [
                ("a.ts", Mark::Viewed),
                ("b.ts", Mark::Unviewed),
                ("c.ts", Mark::Dismissed)
            ]
        );
        let paths = ["a.ts".to_owned(), "dir/\"b\".ts".to_owned()];
        send_marks(&c, &paths, true).await.unwrap();
        send_marks(&c, &paths[..1], false).await.unwrap();
        let seen = seen.lock().unwrap();
        let [on, off] = &seen[2..] else { panic!() };
        // The paths go as variables, never into the query.
        assert!(on.contains(r"m1: markFileAsViewed(input: { pullRequestId: $pr, path: $p1 })"));
        assert!(on.contains(r#""p1":"dir/\"b\".ts""#) && on.contains(r#""pr":"PR_1""#));
        assert!(off.contains("m0: unmarkFileAsViewed(") && !off.contains("p1"));
    }

    #[tokio::test]
    async fn marks_read_while_the_pull_request_moved_are_no_answer() {
        let page = |head: &str| {
            json!({ "data": { "repository": { "pullRequest": { "headRefOid": head, "files": {
                "pageInfo": { "hasNextPage": true, "endCursor": "k1" }, "nodes": [] } } } } })
        };
        let (api, _) = github(vec![
            (r#""cursor":"k1""#, 200, page("def")),
            ("viewerViewedState", 200, page("abc")),
        ])
        .await;
        let failed = MarksError::from(fetch_marks(&ctx(api)).await.unwrap_err());
        assert!(!failed.refused, "{failed:?}");
        let refused = |e: ApiError| MarksError::from(e).refused;
        let http = |status, message: &str| ApiError::Http {
            status,
            message: message.into(),
        };
        assert!(refused(http(403, "Resource not accessible")));
        assert!(refused(ApiError::Graphql("not accessible".into())));
        let each_alike: Result<Value, _> = graphql_data(
            json!({ "errors": [{ "message": "no access" }, { "message": "no access" }] }),
            false,
        );
        assert_eq!(
            MarksError::from(each_alike.unwrap_err()).message,
            "no access"
        );
        assert!(!refused(http(
            403,
            "You have exceeded a secondary rate limit"
        )));
        assert!(!refused(http(500, "error sending request")));
    }

    #[tokio::test]
    async fn state_has_threads_across_pages_details_and_the_checkout() {
        let thread = |id: &str, side: &str, subject: &str| {
            json!({ "id": id, "isResolved": false, "isOutdated": true, "path": "a.ts", "line": null, "startLine": null,
                    "diffSide": side, "subjectType": subject, "comments": { "nodes": [null,
                    { "id": "c", "body": "hm", "createdAt": "2026-11-01T00:00:00Z", "url": "u", "author": null }] } })
        };
        let page = |next: bool, cursor: Option<&str>, t: Value| {
            json!({ "data": { "repository": { "pullRequest": { "reviewThreads": {
                "pageInfo": { "hasNextPage": next, "endCursor": cursor }, "nodes": [t] } } } } })
        };
        let (api, seen) = github(vec![
            (
                r#""cursor":"c1""#,
                200,
                page(false, Some("c2"), thread("T2", "RIGHT", "LINE")),
            ),
            (
                "reviewThreads",
                200,
                page(true, Some("c1"), thread("T1", "LEFT", "FILE")),
            ),
            (
                "statusCheckRollup",
                200,
                json!({ "data": { "repository": { "pullRequest": details(None) } } }),
            ),
        ])
        .await;
        let repo = crate::git::tests::repo();
        let state = ready_state(&ctx(api), repo.path()).await.unwrap();
        assert_eq!(state["status"], "ready");
        assert_eq!(
            state["pr"],
            json!({ "id": "PR_1", "number": 7, "title": "t", "url": "https://github.com/o/r/pull/7", "state": "OPEN", "headSha": "abc",
                    "base": "origin/main", "mergeBase": null })
        );
        assert_eq!(
            state["threads"][0],
            json!({ "id": "T1", "path": "a.ts", "side": "deletions", "line": null, "startLine": null, "subject": "file",
                    "resolved": false, "outdated": true,
                    "comments": [{ "id": "c", "author": "ghost", "avatar": null, "body": "hm", "createdAt": "2026-11-01T00:00:00Z", "url": "u" }] })
        );
        assert_eq!(
            (
                state["threads"][1]["side"].as_str(),
                state["threads"][1]["subject"].as_str()
            ),
            (Some("additions"), Some("line"))
        );
        assert_eq!(state["threads"].as_array().unwrap().len(), 2);
        assert_eq!(
            (
                state["viewer"].as_str(),
                state["body"].as_str(),
                state["openedAt"].as_i64()
            ),
            (Some("me"), Some("b"), Some(1_793_491_200_000))
        );
        assert_eq!(
            state["local"]["headSha"],
            crate::git::tests::git(repo.path(), &["rev-parse", "HEAD"]).trim()
        );
        assert_eq!(state["local"]["dirty"], false);
        assert_eq!(seen.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn merged_pull_requests_come_with_their_threads_most_recent_first() {
        let threads = |id: &str| {
            json!({ "data": { "repository": { "pullRequest": { "reviewThreads": {
                "pageInfo": { "hasNextPage": false, "endCursor": null }, "nodes": [
                { "id": id, "isResolved": true, "isOutdated": true, "path": "a.ts", "line": 3, "startLine": null,
                  "diffSide": "RIGHT", "subjectType": "LINE", "comments": { "nodes": [
                  { "id": "c", "body": "Page this read.", "createdAt": "2026-11-01T00:00:00Z", "url": "u",
                    "author": { "login": "bot", "avatarUrl": "a" } }] } }] } } } } })
        };
        let (api, seen) = github(vec![
            (
                "search",
                200,
                json!({ "data": { "search": { "nodes": [
                    { "number": 9, "title": "b", "url": "https://github.com/o/r/pull/9" },
                    { "number": 8, "title": "a", "url": "https://github.com/o/r/pull/8" }] } } }),
            ),
            (r#""number":9"#, 200, threads("T9")),
            (r#""number":8"#, 200, threads("T8")),
        ])
        .await;
        let repo = Remote {
            host: "github.com".into(),
            owner: "o".into(),
            name: "r".into(),
        };
        let merged = merged_from(&api, &repo, 50, Some("2026-11-01"))
            .await
            .unwrap();
        let got: Vec<(u64, &str, &str)> = merged
            .iter()
            .map(|m| {
                (
                    m.number,
                    m.threads[0].id.as_str(),
                    m.threads[0].comments[0].body.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [(9, "T9", "Page this read."), (8, "T8", "Page this read.")]
        );
        assert!(seen.lock().unwrap()[0].contains("is:merged sort:updated-desc merged:<2026-11-01"));
    }

    #[tokio::test]
    async fn a_pending_review_github_errors_on_is_not_taken_as_none() {
        let (api, seen) = github(vec![
            (
                "reviews(first: 1",
                200,
                json!({ "data": { "repository": { "pullRequest": { "reviews": null } } },
                        "errors": [{ "message": "Something went wrong", "path": ["repository", "pullRequest", "reviews"] }] }),
            ),
            ("", 200, json!({ "data": {} })),
        ])
        .await;
        let review = Review {
            event: ReviewEvent::Comment,
            summary: "s".into(),
            comments: vec![],
        };
        let r = post(&ctx(api), &review, false).await;
        assert!(matches!(r, Err(ApiError::Graphql(_))), "{r:?}");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1, "nothing written after it: {seen:?}");
    }

    #[tokio::test]
    async fn a_review_posts_what_github_takes_and_says_what_it_did_not() {
        let ok = |data: Value| (200, json!({ "data": data }));
        let fails = |message: &str| (200, json!({ "errors": [{ "message": message }] }));
        let reply = |needle: &'static str, (status, body): (u16, Value)| (needle, status, body);
        let (api, seen) = github(vec![
            reply("reviews(first: 1", ok(json!({ "repository": { "pullRequest": { "reviews": { "nodes": [] } } } }))),
            reply("addPullRequestReview(input", ok(json!({ "addPullRequestReview": { "pullRequestReview": { "id": "PRR_1" } } }))),
            reply(r#""path":"c.ts""#, fails("Something went wrong")),
            reply(r#""subjectType":"LINE""#, fails("Pull request review thread line must be part of the diff")),
            reply("addPullRequestReviewThreadReply", ok(json!({ "addPullRequestReviewThreadReply": { "comment": { "id": "C" } } }))),
            reply("addPullRequestReviewThread(input", ok(json!({ "addPullRequestReviewThread": { "thread": { "id": "T" } } }))),
            reply("submitPullRequestReview", ok(json!({ "submitPullRequestReview": { "pullRequestReview": { "url": "https://github.com/o/r/pull/7#r" } } }))),
        ])
        .await;
        let comment = |id: &str,
                       path: &str,
                       line: Option<u32>,
                       start_line: Option<u32>,
                       reply_to: Option<&str>| ReviewComment {
            id: id.into(),
            path: path.into(),
            side: Side::Additions,
            line,
            start_line,
            body: "b".into(),
            reply_to: reply_to.map(Into::into),
        };
        let review = Review {
            event: ReviewEvent::Approve,
            summary: "  Looks good ".into(),
            comments: vec![
                comment("lines", "a.ts", Some(5), Some(3), None),
                comment("file", "b.ts", None, None, None),
                comment("reply", "a.ts", Some(1), None, Some("PRRT_1")),
                comment("broken", "c.ts", Some(2), None, None),
            ],
        };
        let mut r = post(&ctx(api), &review, false).await.unwrap();
        r.posted.sort();
        assert_eq!(r.posted, ["file", "lines", "reply"]);
        assert_eq!(r.as_file_comments, ["lines"]);
        assert_eq!(
            json!(r.failed),
            json!([{ "id": "broken", "error": "Something went wrong" }])
        );
        assert_eq!(r.url.as_deref(), Some("https://github.com/o/r/pull/7#r"));
        let seen = seen.lock().unwrap();
        let sent = |needle: &str| {
            seen.iter()
                .find(|s| s.contains(needle))
                .unwrap()
                .split_once(' ')
                .unwrap()
                .1
                .to_owned()
        };
        let body = |s: String| serde_json::from_str::<Value>(&s).unwrap()["variables"].clone();
        assert_eq!(body(sent("reviews(first: 1"))["author"], "me");
        assert_eq!(
            body(sent("addPullRequestReview(input")),
            json!({ "pr": "PR_1" })
        );
        assert_eq!(
            body(sent(r#""startLine":3"#))["input"],
            json!({ "pullRequestReviewId": "PRR_1", "path": "a.ts", "body": "b", "line": 5, "side": "RIGHT",
                    "startLine": 3, "startSide": "RIGHT", "subjectType": "LINE" })
        );
        assert!(seen.iter().any(|s| s.contains("**Lines 3–5:** b")));
        assert_eq!(
            body(sent("submitPullRequestReview")),
            json!({ "review": "PRR_1", "event": "APPROVE", "body": "Looks good" })
        );
    }

    #[tokio::test]
    async fn a_reason_for_no_connection_stands_for_a_while_and_a_sign_in_until_told() {
        let (api, _) = github(Vec::new()).await;
        let now = Instant::now();
        let signed_in: Connection = Ok(Arc::new(ctx(api)));
        let no_pr: Connection = Err("No pull request for feat.".into());
        let stands = |kept: &(u64, Instant, Connection), epoch, afresh| {
            let (at, when, connection) = kept.clone();
            standing(
                Some(&(at, when, "feat".to_owned(), connection)),
                epoch,
                "feat",
                afresh,
            )
            .is_some()
        };
        // "No pull request" is true until one is opened: looked at again after a while, and at
        // once when the page asks afresh.
        assert!(stands(&(0, now, no_pr.clone()), 0, false));
        assert!(!stands(&(0, now, no_pr.clone()), 0, true));
        let long_ago = now.checked_sub(REASON_FOR * 2).unwrap();
        assert!(!stands(&(0, long_ago, no_pr), 0, false));
        // A sign-in stands however old, until `reconnect` starts a new epoch.
        assert!(stands(&(0, long_ago, signed_in.clone()), 0, true));
        assert!(!stands(&(0, now, signed_in), 1, false));
        // A merged one stands only a while: the branch can open another.
        let (api, _) = github(Vec::new()).await;
        let mut merged = ctx(api);
        merged.pr.state = "MERGED".into();
        let merged: Connection = Ok(Arc::new(merged));
        assert!(stands(&(0, now, merged.clone()), 0, false));
        assert!(!stands(&(0, now, merged.clone()), 0, true));
        assert!(!stands(&(0, long_ago, merged), 0, false));
        assert!(standing(None, 0, "feat", false).is_none());
    }

    #[tokio::test]
    async fn a_call_github_never_answers_fails_and_does_not_wait_for_ever() {
        // Takes the connection and says nothing, as a line gone quiet does.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        let wait = Duration::from_millis(200);
        let api = Api::within(&url, &format!("{url}/graphql"), "t", wait);
        let asked = Instant::now();
        assert!(api.get::<Value>("/user", &[]).await.is_err());
        assert!(api.poll("/repos/o/r/pulls/7", None).await.is_err());
        assert!(asked.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_review_github_would_not_submit_keeps_its_comments_and_is_not_added_twice() {
        let ok = |data: Value| (200, json!({ "data": data }));
        let reply = |needle: &'static str, (status, body): (u16, Value)| (needle, status, body);
        let thread = || {
            reply(
                "addPullRequestReviewThread(input",
                ok(json!({ "addPullRequestReviewThread": { "thread": { "id": "T" } } })),
            )
        };
        let comment = ReviewComment {
            id: "a".into(),
            path: "a.ts".into(),
            side: Side::Additions,
            line: Some(5),
            start_line: None,
            body: "b".into(),
            reply_to: None,
        };
        // Approving your own pull request: the comment goes up, the verdict is refused.
        let (api, _) = github(vec![
            reply(
                "reviews(first: 1",
                ok(json!({ "repository": { "pullRequest": { "reviews": { "nodes": [] } } } })),
            ),
            reply(
                "addPullRequestReview(input",
                ok(json!({ "addPullRequestReview": { "pullRequestReview": { "id": "PRR_1" } } })),
            ),
            thread(),
            reply(
                "submitPullRequestReview",
                (
                    200,
                    json!({ "errors": [{ "message": "Can not approve your own pull request" }] }),
                ),
            ),
        ])
        .await;
        let review = Review {
            event: ReviewEvent::Approve,
            summary: String::new(),
            comments: vec![comment],
        };
        let r = post(&ctx(api), &review, false).await.unwrap();
        assert_eq!(
            r.posted,
            ["a"],
            "it is in the pending review: not a draft any more"
        );
        assert!(r
            .submit_error
            .as_deref()
            .is_some_and(|e| e.contains("Can not approve")));
        assert_eq!(r.url, None);

        // Posting again with another verdict submits that pending review, and adds nothing.
        let (api, seen) = github(vec![
            reply("reviews(first: 1", ok(json!({ "repository": { "pullRequest": { "reviews": { "nodes": [
                { "id": "PRR_1", "comments": { "totalCount": 1 } }
            ] } } } }))),
            thread(),
            reply("submitPullRequestReview", ok(json!({ "submitPullRequestReview": { "pullRequestReview": { "url": "https://github.com/o/r/pull/7#r" } } }))),
        ])
        .await;
        let again = Review {
            event: ReviewEvent::Comment,
            summary: String::new(),
            comments: Vec::new(),
        };
        let r = post(&ctx(api), &again, false).await.unwrap();
        assert_eq!(r.url.as_deref(), Some("https://github.com/o/r/pull/7#r"));
        assert_eq!(r.submit_error, None);
        let seen = seen.lock().unwrap();
        assert!(!seen
            .iter()
            .any(|s| s.contains("addPullRequestReviewThread(input")));
        assert!(seen.iter().any(|s| s.contains(r#""review":"PRR_1""#)));
    }

    #[tokio::test]
    async fn a_single_comment_posts_at_once_and_never_publishes_a_pending_review_with_it() {
        let ok = |data: Value| (200, json!({ "data": data }));
        let reply = |needle: &'static str, (status, body): (u16, Value)| (needle, status, body);
        let pending = |count: u64| {
            let nodes = if count == 0 {
                json!([])
            } else {
                json!([{ "id": "PRR_9", "comments": { "totalCount": count } }])
            };
            reply(
                "reviews(first: 1",
                ok(json!({ "repository": { "pullRequest": { "reviews": { "nodes": nodes } } } })),
            )
        };
        let one = Review {
            event: ReviewEvent::Comment,
            summary: String::new(),
            comments: vec![ReviewComment {
                id: "a".into(),
                path: "a.ts".into(),
                side: Side::Additions,
                line: Some(5),
                start_line: None,
                body: "b".into(),
                reply_to: None,
            }],
        };
        let (api, seen) = github(vec![
            pending(0),
            reply("addPullRequestReview(input", ok(json!({ "addPullRequestReview": { "pullRequestReview": { "id": "PRR_1" } } }))),
            reply("addPullRequestReviewThread(input", ok(json!({ "addPullRequestReviewThread": { "thread": { "id": "T" } } }))),
            reply("submitPullRequestReview", ok(json!({ "submitPullRequestReview": { "pullRequestReview": { "url": "https://github.com/o/r/pull/7#c" } } }))),
        ])
        .await;
        let r = post(&ctx(api), &one, true).await.unwrap();
        assert_eq!(r.posted, ["a"]);
        assert_eq!(r.url.as_deref(), Some("https://github.com/o/r/pull/7#c"));
        assert!(seen
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.contains(r#""event":"COMMENT""#)));

        // Comments wait in a pending review (from GitHub's page): submitting would publish them.
        let (api, seen) = github(vec![pending(2), ("", 200, json!({ "data": {} }))]).await;
        let r = post(&ctx(api), &one, true).await;
        assert!(
            matches!(&r, Err(e) if e.to_string().contains("pending review on GitHub with 2 comments")),
            "{r:?}"
        );
        assert_eq!(seen.lock().unwrap().len(), 1, "nothing written");
    }

    #[test]
    fn your_last_submitted_review_and_the_decision_are_read() {
        // The query asks for the reader's own submitted reviews, the last one: a pending review
        // is never among them, so it can't stand in for the approval before it.
        assert!(DETAILS_QUERY.contains(
            "mine: reviews(last: 1, author: $author, states: [APPROVED, CHANGES_REQUESTED, COMMENTED, DISMISSED])"
        ));
        let mut d = details(None);
        d["reviewDecision"] = json!("CHANGES_REQUESTED");
        d["mine"] = json!({ "nodes": [
            null,
            { "state": "APPROVED", "submittedAt": "2026-11-01T00:00:00Z", "url": "u" },
        ] });
        let d = to_details(serde_json::from_value(d).unwrap());
        assert_eq!(d.decision.as_deref(), Some("CHANGES_REQUESTED"));
        assert_eq!(
            json!(d.my_review),
            json!({ "state": "APPROVED", "at": 1_793_491_200_000_i64, "url": "u" })
        );
        // No review of yours, and a reply from before these fields existed: neither is there.
        let mut none = details(None);
        none["mine"] = json!({ "nodes": [] });
        assert!(to_details(serde_json::from_value(none).unwrap())
            .my_review
            .is_none());
        let old = to_details(serde_json::from_value(details(None)).unwrap());
        assert!(old.decision.is_none() && old.my_review.is_none());
    }

    #[test]
    fn only_a_missing_sign_in_is_said_to_need_one() {
        assert_eq!(
            unavailable(&without_api("github", "github.com"))["signedOut"],
            true
        );
        // GitLab has no sign-in nit could use, and a pull request that isn't there needs none.
        assert_eq!(
            unavailable(&without_api("gitlab", "gitlab.com"))["signedOut"],
            false
        );
        assert_eq!(unavailable("No pull request for main.")["signedOut"], false);
        assert_eq!(
            unavailable("HttpError: rate limit exceeded")["signedOut"],
            false
        );
    }

    /// Reads a real, public pull request with your `gh` token, to check the queries against
    /// GitHub's schema. Read-only. `cargo test -p nit -- --ignored real_github`
    #[tokio::test]
    #[ignore = "calls github.com"]
    async fn real_github_reads_a_pull_request() {
        // Straight from gh: the keychain is not ours to read in a test.
        let gh = std::process::Command::new("gh")
            .args(["auth", "token"])
            .output()
            .unwrap();
        let token = String::from_utf8(gh.stdout).unwrap().trim().to_owned();
        let api = Api::new("github.com", &token);
        let (viewer, id, pr) = pull_request(&api, "octocat", "Hello-World", 1)
            .await
            .unwrap();
        assert_ne!(viewer.len(), 0);
        assert_ne!(id.len(), 0);
        assert_eq!(pr.number, 1);
        fetch_threads(&api, "octocat", "Hello-World", 1)
            .await
            .unwrap();
        let d = fetch_details(&api, "octocat", "Hello-World", 1, &viewer)
            .await
            .unwrap();
        assert!(d.opened_at.is_some());
        assert_ne!(api.get::<Login>("/user", &[]).await.unwrap().login.len(), 0);
    }
}
