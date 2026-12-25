//! Noticing that a pull request changed while it is being read: new commits, a force-push, a base
//! that moved, a merge or close, new comments, replies, resolves and reviews, and checks.
//!
//! Each tick costs as little as GitHub allows:
//! - "Did anything change" is one conditional GET of the pull request (REST, with the `ETag` of the
//!   last answer). Unchanged is a 304, which doesn't count against the rate limit. A change
//!   carries the head, base, state and the comment and commit counts.
//! - Only a moved head costs a compare (new commits, or a rewrite).
//! - Checks are polled the same way, conditionally, only while one is still running.
//! - Resolving a thread changes nothing the REST pull request shows, so every fourth tick also
//!   refreshes the threads (GraphQL: no free 304, but one call for threads, replies and resolved
//!   state where REST would take several and has no resolved state at all).
//! - GitHub's pacing headers win: X-Poll-Interval, Retry-After, and an exhausted rate limit's
//!   reset time.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;

use super::github::{Api, ApiError, Polled};
use nit_app::types::CodeChange;

/// How often the threads are refreshed even when nothing else changed: every this many ticks.
const THREADS_EVERY: u32 = 4;

/// Check runs come a hundred to a page; nit reads up to this many pages of them.
const CHECK_PAGES: u64 = 10;

/// What the watcher remembers between ticks.
#[derive(Default, Clone)]
pub struct Watch {
    /// The last `ETag` of each URL polled.
    etags: HashMap<String, String>,
    seen: Option<Seen>,
    /// Some check was still running at the last look (or nit hasn't looked yet).
    checks_running: Option<bool>,
    /// Whether each checks URL's last answer had something running, for when it answers 304.
    running: HashMap<String, bool>,
    /// How many pages of check runs the head has, by the first page's last count.
    check_pages: u64,
    ticks: u32,
    /// The pull request's head as the origin last answered it by git, when the API wasn't asked.
    git_head: Option<String>,
}

/// The pull request as the last 200 showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    head: String,
    base: String,
    state: (String, bool, bool),
    updated: String,
    counts: (u64, u64, u64),
}

impl Seen {
    fn of(pr: &Value) -> Self {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let count = |k: &str| pr[k].as_u64().unwrap_or(0);
        Self {
            head: text(&pr["head"]["sha"]),
            base: text(&pr["base"]["sha"]),
            state: (
                text(&pr["state"]),
                pr["merged"].as_bool().unwrap_or(false),
                pr["draft"].as_bool().unwrap_or(false),
            ),
            updated: text(&pr["updated_at"]),
            counts: (
                count("comments"),
                count("review_comments"),
                count("commits"),
            ),
        }
    }
}

/// What one tick found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tick {
    /// The code changed: new commits, a rewrite, a moved base.
    pub code: Option<CodeChange>,
    /// The conversation, state or checks changed: the page's GitHub state is read again.
    pub refresh: bool,
    /// Merged, closed, reopened or a draft flag flipped.
    pub state_changed: bool,
    /// How long GitHub asked nit to wait, or how long to back off.
    pub wait: Option<Duration>,
    /// GitHub couldn't be asked or said no: back off.
    pub failed: bool,
}

impl Tick {
    /// Nothing to do, and the next look after `wait`.
    #[must_use]
    pub fn idle(wait: Duration) -> Self {
        Self {
            wait: Some(wait),
            ..Self::default()
        }
    }

    /// The origin couldn't be asked: nothing known, and no sooner than `wait` again.
    fn unreachable(wait: Duration) -> Self {
        Self {
            failed: true,
            ..Self::idle(wait)
        }
    }
}

/// How long the origin gets to answer one `git ls-remote`.
const GIT_ANSWER: Duration = Duration::from_secs(15);

/// After the origin couldn't be asked by git, it isn't asked again sooner than this.
const GIT_RETRY: Duration = Duration::from_mins(1);

/// One look at pull request `number` by git alone, for a review nit can't ask the host's API
/// about: one `git ls-remote` of the ref the host keeps its head at. A head that moved is
/// fetched into nit's own ref to count what is new; the worktree moves only on a refresh.
pub(crate) async fn git_tick(root: &std::path::Path, number: u64, w: &mut Watch) -> Tick {
    use crate::git;
    let host = git::origin(root).await.map_or_default(|r| r.host);
    let Some(from) = crate::checkout::pull_ref(git::host_kind(&host), number) else {
        return Tick::idle(Duration::from_mins(5));
    };
    // Never a question on a terminal nobody is at: no answer is a failure.
    let mut ask = git::command(root);
    ask.args(["ls-remote", "origin", &from])
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true);
    let answer = tokio::time::timeout(GIT_ANSWER, ask.output()).await;
    let Ok(Ok(answer)) = answer else {
        return Tick::unreachable(GIT_RETRY);
    };
    if !answer.status.success() {
        return Tick::unreachable(GIT_RETRY);
    }
    let text = String::from_utf8_lossy(&answer.stdout);
    let Some(now) = text.split_whitespace().next().map(str::to_owned) else {
        // The origin has no such ref (any more): nothing to follow.
        return Tick::idle(Duration::from_mins(5));
    };
    // Remembered only once the look is done: one cut short is taken again.
    let Some(old) = w.git_head.clone().filter(|old| *old != now) else {
        w.git_head = Some(now);
        return Tick::default();
    };
    let next = format!("+{from}:refs/nit/next/{number}");
    let _ = git::run(root, ["fetch", "--quiet", "origin", &next]).await;
    let grew = git::run(root, ["merge-base", "--is-ancestor", &old, &now])
        .await
        .is_some_and(|o| o.status.success());
    let new = format!("{old}..{now}");
    let commits = git::out(root, ["rev-list", "--count", &new]).await;
    w.git_head = Some(now);
    Tick {
        code: Some(CodeChange {
            // Not fetched: a move it couldn't count is still one.
            commits: commits.parse().unwrap_or(0).max(u64::from(grew)),
            force_pushed: !grew,
            ..CodeChange::default()
        }),
        ..Tick::default()
    }
}

/// One look at pull request `number` in `owner/name`. What it learns is remembered only once
/// the whole look is done: the poller is stopped when the last page is hidden, wherever it is
/// in a look, and a look cut short is then taken again, not answered "unchanged".
pub(crate) async fn tick(api: &Api, owner: &str, name: &str, number: u64, w: &mut Watch) -> Tick {
    let mut next = w.clone();
    let out = look(api, owner, name, number, &mut next).await;
    *w = next;
    out
}

async fn look(api: &Api, owner: &str, name: &str, number: u64, w: &mut Watch) -> Tick {
    let repo = format!("/repos/{owner}/{name}");
    let pr_path = format!("{repo}/pulls/{number}");
    let mut out = Tick::default();
    let Ok(polled) = api
        .poll(&pr_path, w.etags.get(&pr_path).map(String::as_str))
        .await
    else {
        out.failed = true;
        return out;
    };
    out.wait = polled.wait;
    if polled.limited {
        out.failed = true;
        return out;
    }
    if let Some(pr) = polled.body {
        let now = Seen::of(&pr);
        if let Some(old) = w.seen.as_ref() {
            let mut code = CodeChange::default();
            if old.head != now.head && !now.head.is_empty() {
                let compare = format!("{repo}/compare/{}...{}", old.head, now.head);
                match api.poll(&compare, None).await {
                    Ok(Polled { body: Some(c), .. }) => {
                        code.force_pushed = c["status"] != "ahead";
                        code.commits = c["ahead_by"].as_u64().unwrap_or(0);
                    }
                    // The old head is gone from GitHub: rewritten.
                    Err(ApiError::Http { status: 404, .. }) => code.force_pushed = true,
                    // Not known: neither the new head nor its ETag is kept, so the next look
                    // compares again.
                    failed => {
                        if let Ok(p) = failed {
                            out.wait = p.wait.or(out.wait);
                        }
                        out.failed = true;
                        return out;
                    }
                }
                w.checks_running = None;
                w.running.clear();
            }
            code.base_moved = old.base != now.base;
            out.state_changed = old.state != now.state;
            out.refresh = code.any()
                || out.state_changed
                || old.updated != now.updated
                || old.counts != now.counts;
            out.code = code.any().then_some(code);
        }
        w.seen = Some(now);
    }
    if let Some(etag) = polled.etag {
        w.etags.insert(pr_path, etag);
    }
    // Checks: only while one is running, or not yet known.
    if let Some(head) = w.seen.as_ref().map(|s| s.head.clone()) {
        if w.checks_running != Some(false) {
            let runs =
                |page: u64| format!("{repo}/commits/{head}/check-runs?per_page=100&page={page}");
            let mut running = false;
            let mut page = 1;
            while page <= w.check_pages.clamp(1, CHECK_PAGES) {
                let (here, total) = checks_at(api, runs(page), w, &mut out).await;
                if let (1, Some(total)) = (page, total) {
                    w.check_pages = total.div_ceil(100);
                }
                running |= here;
                page += 1;
            }
            let status = format!("{repo}/commits/{head}/status");
            running |= checks_at(api, status, w, &mut out).await.0;
            w.checks_running = Some(running);
        }
    }
    w.ticks += 1;
    if w.ticks.is_multiple_of(THREADS_EVERY) {
        out.refresh = true;
    }
    out
}

/// One checks URL, asked with its `ETag`: whether something there is running, and the
/// `total_count` it gave when it answered with a body.
async fn checks_at(api: &Api, path: String, w: &mut Watch, out: &mut Tick) -> (bool, Option<u64>) {
    let Ok(p) = api
        .poll(&path, w.etags.get(&path).map(String::as_str))
        .await
    else {
        return (false, None);
    };
    if let Some(etag) = p.etag {
        w.etags.insert(path.clone(), etag);
    }
    let Some(b) = p.body else {
        // Unchanged: as running as this URL last said.
        return (w.running.get(&path).copied().unwrap_or(false), None);
    };
    // Changed since the last look (the first look tells nobody).
    out.refresh |= w.checks_running.is_some();
    let here = b["check_runs"]
        .as_array()
        .is_some_and(|runs| runs.iter().any(|r| r["status"] != "completed"))
        || b["state"] == "pending" && b["total_count"].as_u64().unwrap_or(0) > 0;
    w.running.insert(path, here);
    (here, b["total_count"].as_u64())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};
    use axum::Router;
    use serde_json::json;

    use super::*;

    /// With no API to ask, a push to the pull request's ref is noticed by git alone, a rewrite
    /// is told from new commits, and an origin that can't be reached isn't asked again at once.
    #[tokio::test]
    async fn a_moved_head_is_noticed_by_git_alone() {
        use crate::git::tests::git;
        let dir = tempfile::tempdir().unwrap();
        let (origin, app) = (dir.path().join("origin"), dir.path().join("app"));
        std::fs::create_dir(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        let push = |text: &str, how: &[&str]| {
            std::fs::write(origin.join("a.txt"), text).unwrap();
            git(&origin, &["add", "."]);
            git(&origin, how);
            git(&origin, &["update-ref", "refs/pull/7/head", "HEAD"]);
        };
        push("one\n", &["commit", "-qm", "base"]);
        git(
            dir.path(),
            &[
                "clone",
                "-q",
                origin.to_str().unwrap(),
                app.to_str().unwrap(),
            ],
        );

        let mut w = Watch::default();
        // The first look is what the next is compared with; an unmoved head is no change.
        assert_eq!(git_tick(&app, 7, &mut w).await, Tick::default());
        assert_eq!(git_tick(&app, 7, &mut w).await, Tick::default());
        push("two\n", &["commit", "-qm", "more"]);
        push("three\n", &["commit", "-qm", "more"]);
        let grew = git_tick(&app, 7, &mut w).await.code.unwrap();
        assert_eq!((grew.commits, grew.force_pushed), (2, false));
        assert_eq!(git_tick(&app, 7, &mut w).await, Tick::default());
        push(
            "rewritten\n",
            &["commit", "-q", "--amend", "-m", "rewritten"],
        );
        let rewritten = git_tick(&app, 7, &mut w).await.code.unwrap();
        assert!(rewritten.force_pushed);
        // The worktree itself is never moved by a look.
        assert_eq!(std::fs::read_to_string(app.join("a.txt")).unwrap(), "one\n");

        git(
            &app,
            &[
                "remote",
                "set-url",
                "origin",
                dir.path().join("gone").to_str().unwrap(),
            ],
        );
        let down = git_tick(&app, 7, &mut w).await;
        assert!(down.failed && down.code.is_none());
        assert!(down.wait.unwrap() >= Duration::from_mins(1));
    }

    /// A stand-in for GitHub's REST API answering from a script, recording what it was asked.
    #[derive(Default)]
    struct Script {
        pr: Mutex<(String, Value)>,
        compare: Mutex<Value>,
        /// The comparison of two heads fails with this status.
        compare_fails: Mutex<Option<u16>>,
        runs: Mutex<(String, Value)>,
        /// The second page of check runs.
        runs2: Mutex<(String, Value)>,
        limited: Mutex<bool>,
        /// The comparison of two heads never answers.
        stalled: Mutex<bool>,
        asked: Mutex<Vec<(String, Option<String>)>>,
    }

    async fn answer(State(s): State<Arc<Script>>, uri: Uri, headers: HeaderMap) -> Response {
        let path = uri
            .path_and_query()
            .map_or(uri.path(), |p| p.as_str())
            .to_owned();
        let sent = headers
            .get("if-none-match")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        s.asked.lock().unwrap().push((path.clone(), sent.clone()));
        if *s.limited.lock().unwrap() {
            return (
                StatusCode::FORBIDDEN,
                [("retry-after", "120")],
                "secondary rate limit",
            )
                .into_response();
        }
        let stalled = *s.stalled.lock().unwrap();
        let (etag, body) = if path.ends_with("/pulls/7") {
            s.pr.lock().unwrap().clone()
        } else if path.contains("/compare/") {
            if stalled {
                std::future::pending::<()>().await;
            }
            if let Some(status) = *s.compare_fails.lock().unwrap() {
                let status = StatusCode::from_u16(status).unwrap();
                return (status, "{\"message\": \"no\"}").into_response();
            }
            ("c".into(), s.compare.lock().unwrap().clone())
        } else if path.contains("/check-runs") && path.contains("page=2") {
            s.runs2.lock().unwrap().clone()
        } else if path.contains("/check-runs") {
            s.runs.lock().unwrap().clone()
        } else {
            ("s".into(), json!({"state": "success", "total_count": 0}))
        };
        if sent.as_deref() == Some(etag.as_str()) {
            return (StatusCode::NOT_MODIFIED, [("etag", etag)]).into_response();
        }
        (
            [("etag", etag), ("x-poll-interval", "60".to_owned())],
            axum::Json(body),
        )
            .into_response()
    }

    async fn fake() -> (Api, Arc<Script>) {
        let s = Arc::new(Script::default());
        let app = Router::new().fallback(answer).with_state(Arc::clone(&s));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move { axum::serve(listener, app).await });
        (Api::at(&base, &format!("{base}/graphql"), "t"), s)
    }

    fn pr(head: &str, updated: &str, comments: u64) -> Value {
        json!({"head": {"sha": head}, "base": {"sha": "b1"}, "state": "open", "merged": false,
               "draft": false, "updated_at": updated, "comments": comments, "review_comments": 0,
               "commits": 1})
    }

    /// The poller is stopped when no page is visible, wherever it is in a look, and goes on
    /// later from what it remembers: a look cut short must not count as taken.
    #[tokio::test]
    async fn a_look_cut_short_is_taken_again_and_still_says_what_changed() {
        let (api, s) = fake().await;
        *s.pr.lock().unwrap() = ("e1".into(), pr("h1", "t1", 0));
        *s.runs.lock().unwrap() = (
            "r1".into(),
            json!({"check_runs": [{"status": "completed"}]}),
        );
        let mut w = Watch::default();
        tick(&api, "o", "n", 7, &mut w).await;
        // Two commits are pushed; the look that would say so is stopped while it compares.
        *s.pr.lock().unwrap() = ("e2".into(), pr("h2", "t2", 0));
        *s.compare.lock().unwrap() = json!({"status": "ahead", "ahead_by": 2});
        *s.stalled.lock().unwrap() = true;
        let cut = Duration::from_millis(200);
        assert!(tokio::time::timeout(cut, tick(&api, "o", "n", 7, &mut w))
            .await
            .is_err());
        *s.stalled.lock().unwrap() = false;
        let again = tick(&api, "o", "n", 7, &mut w).await;
        assert_eq!(again.code.map(|c| c.commits), Some(2));
    }

    #[tokio::test]
    async fn an_unchanged_pull_request_is_a_304_and_a_change_says_what() {
        let (api, s) = fake().await;
        *s.pr.lock().unwrap() = ("e1".into(), pr("h1", "t1", 0));
        *s.runs.lock().unwrap() = (
            "r1".into(),
            json!({"check_runs": [{"status": "completed"}]}),
        );
        let mut w = Watch::default();
        // The first look learns the pull request and tells nobody.
        let first = tick(&api, "o", "n", 7, &mut w).await;
        assert_eq!((first.code.clone(), first.refresh), (None, false));
        assert_eq!(
            first.wait,
            Some(Duration::from_secs(60)),
            "X-Poll-Interval is kept"
        );
        // Unchanged: sent with its ETag, answered 304; checks are done, so not asked again.
        s.asked.lock().unwrap().clear();
        let same = tick(&api, "o", "n", 7, &mut w).await;
        assert_eq!((same.code, same.refresh), (None, false));
        let asked = s.asked.lock().unwrap().clone();
        assert_eq!(
            asked,
            vec![("/repos/o/n/pulls/7".to_owned(), Some("e1".to_owned()))]
        );
        // A new comment: refresh, no code change.
        *s.pr.lock().unwrap() = ("e2".into(), pr("h1", "t2", 1));
        let talk = tick(&api, "o", "n", 7, &mut w).await;
        assert_eq!((talk.code, talk.refresh), (None, true));
        // Two new commits.
        *s.pr.lock().unwrap() = ("e3".into(), pr("h2", "t3", 1));
        *s.compare.lock().unwrap() = json!({"status": "ahead", "ahead_by": 2});
        let pushed = tick(&api, "o", "n", 7, &mut w).await;
        assert_eq!(
            pushed.code,
            Some(CodeChange {
                commits: 2,
                ..CodeChange::default()
            })
        );
        assert!(pushed.refresh);
        // A force-push.
        *s.pr.lock().unwrap() = ("e4".into(), pr("h3", "t4", 1));
        *s.compare.lock().unwrap() = json!({"status": "diverged", "ahead_by": 1, "behind_by": 3});
        let forced = tick(&api, "o", "n", 7, &mut w).await;
        assert_eq!(
            forced.code,
            Some(CodeChange {
                commits: 1,
                force_pushed: true,
                ..CodeChange::default()
            })
        );
    }

    #[tokio::test]
    async fn only_a_missing_old_head_is_a_rewrite_and_a_failed_compare_is_asked_again() {
        let (api, s) = fake().await;
        *s.pr.lock().unwrap() = ("e1".into(), pr("h1", "t1", 0));
        let mut w = Watch::default();
        tick(&api, "o", "n", 7, &mut w).await;
        *s.pr.lock().unwrap() = ("e2".into(), pr("h2", "t2", 0));
        *s.compare_fails.lock().unwrap() = Some(502);
        let failed = tick(&api, "o", "n", 7, &mut w).await;
        assert!(failed.failed && failed.code.is_none());
        *s.compare_fails.lock().unwrap() = None;
        *s.compare.lock().unwrap() = json!({"status": "ahead", "ahead_by": 2});
        let again = tick(&api, "o", "n", 7, &mut w).await;
        assert_eq!(
            again.code,
            Some(CodeChange {
                commits: 2,
                ..CodeChange::default()
            })
        );
        *s.pr.lock().unwrap() = ("e3".into(), pr("h3", "t3", 0));
        *s.compare_fails.lock().unwrap() = Some(404);
        let gone = tick(&api, "o", "n", 7, &mut w).await;
        assert!(gone.code.is_some_and(|c| c.force_pushed));
    }

    #[tokio::test]
    async fn a_moved_base_is_a_code_change_and_merged_or_closed_is_a_state_change() {
        let (api, s) = fake().await;
        *s.pr.lock().unwrap() = ("e1".into(), pr("h1", "t1", 0));
        let mut w = Watch::default();
        tick(&api, "o", "n", 7, &mut w).await;
        // The base branch moved under the pull request.
        let mut moved = pr("h1", "t2", 0);
        moved["base"]["sha"] = json!("b2");
        *s.pr.lock().unwrap() = ("e2".into(), moved.clone());
        let t = tick(&api, "o", "n", 7, &mut w).await;
        assert_eq!(
            t.code,
            Some(CodeChange {
                base_moved: true,
                ..CodeChange::default()
            })
        );
        assert!(t.refresh && !t.state_changed);
        // Merged: no code change, a new state the page shows.
        let mut merged = moved.clone();
        merged["state"] = json!("closed");
        merged["merged"] = json!(true);
        merged["updated_at"] = json!("t3");
        *s.pr.lock().unwrap() = ("e3".into(), merged);
        let t = tick(&api, "o", "n", 7, &mut w).await;
        assert_eq!(t.code, None);
        assert!(t.state_changed && t.refresh);
        // Reopened, then closed without merging: each a state change.
        *s.pr.lock().unwrap() = ("e4".into(), moved.clone());
        assert!(tick(&api, "o", "n", 7, &mut w).await.state_changed);
        let mut closed = moved;
        closed["state"] = json!("closed");
        *s.pr.lock().unwrap() = ("e5".into(), closed);
        let t = tick(&api, "o", "n", 7, &mut w).await;
        assert!(t.state_changed && t.code.is_none());
    }

    #[tokio::test]
    async fn running_checks_are_watched_until_they_finish() {
        let (api, s) = fake().await;
        *s.pr.lock().unwrap() = ("e1".into(), pr("h1", "t1", 0));
        *s.runs.lock().unwrap() = (
            "r1".into(),
            json!({"check_runs": [{"status": "in_progress"}]}),
        );
        let mut w = Watch::default();
        tick(&api, "o", "n", 7, &mut w).await;
        // Still running and unchanged: a 304, no refresh.
        let still = tick(&api, "o", "n", 7, &mut w).await;
        assert!(!still.refresh);
        // Finished: refresh, and checks aren't asked about any more.
        *s.runs.lock().unwrap() = (
            "r2".into(),
            json!({"check_runs": [{"status": "completed"}]}),
        );
        let done = tick(&api, "o", "n", 7, &mut w).await;
        assert!(done.refresh);
        s.asked.lock().unwrap().clear();
        tick(&api, "o", "n", 7, &mut w).await;
        assert!(!s
            .asked
            .lock()
            .unwrap()
            .iter()
            .any(|(p, _)| p.contains("check-runs")));
    }

    #[tokio::test]
    async fn a_check_running_past_the_first_hundred_keeps_checks_watched() {
        let (api, s) = fake().await;
        *s.pr.lock().unwrap() = ("e1".into(), pr("h1", "t1", 0));
        let done: Vec<Value> = (0..100).map(|_| json!({"status": "completed"})).collect();
        *s.runs.lock().unwrap() = ("r1".into(), json!({"total_count": 101, "check_runs": done}));
        *s.runs2.lock().unwrap() = (
            "p1".into(),
            json!({"total_count": 101, "check_runs": [{"status": "queued"}]}),
        );
        let mut w = Watch::default();
        tick(&api, "o", "n", 7, &mut w).await;
        // The run on page two finishes: that is a change, and then checks are done.
        *s.runs2.lock().unwrap() = (
            "p2".into(),
            json!({"total_count": 101, "check_runs": [{"status": "completed"}]}),
        );
        assert!(tick(&api, "o", "n", 7, &mut w).await.refresh);
        assert_eq!(w.checks_running, Some(false));
    }

    #[tokio::test]
    async fn rate_limited_means_wait_as_told_and_the_threads_refresh_every_fourth_tick() {
        let (api, s) = fake().await;
        *s.pr.lock().unwrap() = ("e1".into(), pr("h1", "t1", 0));
        *s.runs.lock().unwrap() = ("r1".into(), json!({"check_runs": []}));
        let mut w = Watch::default();
        let refreshes: Vec<bool> = {
            let mut out = Vec::new();
            for _ in 0..8 {
                out.push(tick(&api, "o", "n", 7, &mut w).await.refresh);
            }
            out
        };
        // Resolves don't show in REST, so the threads are read again every fourth tick.
        assert_eq!(
            refreshes,
            [false, false, false, true, false, false, false, true]
        );
        *s.limited.lock().unwrap() = true;
        let limited = tick(&api, "o", "n", 7, &mut w).await;
        assert!(limited.failed);
        assert_eq!(limited.wait, Some(Duration::from_secs(120)));
    }
}
