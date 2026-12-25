//! The page's requests about the agent: `/api/agent*`, `/api/guide`, `/api/coreview`,
//! `/api/learn`, `/api/ask`, `/api/auth*`, `/api/agents`, and an agent's own tools under `/mcp/*`.
//! The work behind them is `nit-ai`; here is what it reads from this review ([`Engine`]) and how
//! the page hears a refusal.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;

use axum::body::Body;
use axum::extract::{Path as UrlPath, Query, Request, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::{any, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::server::{coreview_key, fail, guide_key, internal, ok, ApiResult, AppState};
use nit_ai::coreview::{
    ask_prompt, file_diff, findings_schema, guide_prompt, guide_schema, lens, part_prompts, parts,
    review_block, test_gaps, AskAt, Asked, Tested, ASK_INSTRUCTIONS, GUIDE_INSTRUCTIONS,
    REVIEW_INSTRUCTIONS,
};
use nit_ai::guidelines::{changed_paths, guidelines_block, is_guideline_file, load_guidelines};
use nit_ai::history;
use nit_ai::jobs::{auth_status, schema_of, setup, Finish, JobRequest, NotStarted, ReviewDone};
use nit_ai::tools::Engine;
use nit_ai::tools::{self, Toolset};
use nit_app::prefs;
use nit_app::sync::lock;
use nit_app::types::{CoReview, Draft, JobKind, LiveEvent, Place, Side};
use nit_repo::git;

#[async_trait]
impl Engine for AppState {
    async fn intel(
        self: Arc<Self>,
        what: &str,
        query: HashMap<String, String>,
    ) -> Result<Value, String> {
        super::intel(&self, what, query).await
    }

    async fn patch(&self) -> Arc<String> {
        AppState::patch(self, false).await
    }

    async fn github(&self) -> Value {
        self.github.state(false).await
    }

    async fn introduced(&self) -> Value {
        super::intel::introduced(self).await
    }

    fn scope(&self) -> (String, String) {
        (self.branch.clone(), self.base.clone())
    }

    async fn grep(&self, query: &str, regex: bool) -> String {
        self.nav
            .grep_for_agent(query, regex, is_guideline_file)
            .await
    }

    async fn multi_grep(&self, patterns: &[String], constraints: Option<&str>) -> String {
        self.nav
            .multi_grep_for_agent(patterns, constraints, is_guideline_file)
            .await
    }

    async fn find(&self, query: &str) -> String {
        self.nav.find_for_agent(query, is_guideline_file).await
    }

    fn root(&self) -> &std::path::Path {
        &self.root
    }

    async fn comment(&self, comments: &[nit_ai::comments::Comment]) -> Result<String, String> {
        let patch = AppState::patch(self, false).await;
        let existing = self.store.drafts().map_err(|e| e.to_string())?;
        let placed =
            nit_ai::comments::place(comments, &patch, &existing, &self.root, &self.merge_base())
                .await;
        for draft in &placed.drafts {
            self.store.save_draft(draft).map_err(|e| e.to_string())?;
        }
        if !placed.drafts.is_empty() {
            self.publish(&LiveEvent::Drafts {
                drafts: placed.drafts.clone(),
            });
        }
        Ok(nit_ai::comments::answered(&placed))
    }

    async fn open_comments(&self, wait: bool) -> Result<String, String> {
        self.desk_comments(wait).await
    }

    async fn reply(&self, id: &str, body: &str) -> Result<String, String> {
        self.desk_reply(id, body).await
    }
}

/// A pass or job that didn't start, as the page reads it. Locked is 402 with the reason's code
/// (`locked`) beside the message, so the page can show the Pro state rather than an error.
fn not_started(e: NotStarted) -> ApiResult {
    match e {
        NotStarted::Locked(locked) => Ok((
            axum::http::StatusCode::PAYMENT_REQUIRED,
            Json(json!({"error": locked.to_string(), "locked": locked})),
        )
            .into_response()),
        NotStarted::Other(e) => Err(fail(409, e)),
    }
}

/// `/api/agent`, `/api/agent/apply`, `/api/agent/job`, `/api/agent/stop`, `/api/agent/undo`,
/// `/api/agent/changes`, `/api/guide`, `/api/coreview`, `/api/learn`, `/api/ask`, `/api/auth`,
/// `/api/auth/codex`, `/api/agents` and `/mcp/{token}`.
pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/agent",
            get(
                |State(s): State<Arc<AppState>>| async move { ok(json!({"run": s.agent.state()})) },
            ),
        )
        .route("/api/agent/apply", post(apply))
        .route(
            "/api/agent/job",
            get(|State(s): State<Arc<AppState>>| async move { ok(json!({"job": s.agent.job()})) }),
        )
        .route("/api/agent/stop", post(stop))
        .route("/api/agent/undo", post(undo))
        .route("/api/agent/changes", get(changes))
        .route("/api/guide", post(guide))
        .route("/api/coreview", post(coreview))
        .route("/api/learn", post(learn))
        .route("/api/ask", post(ask))
        .route("/api/agents/choices", get(agent_choices))
        .route("/api/ai/models", get(models))
        .merge(sign_in_routes())
        .route("/mcp/{token}", any(mcp))
}

/// `/api/auth`, `/api/auth/codex` and `/api/agents`: what this machine has signed in and installed,
/// the same for every review, so nit's own Settings asks them too (`daemon/settings.rs`).
pub fn sign_in_routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/api/auth", get(|| async { ok(auth_status(false).await) }))
        .route("/api/agents", get(|| async { ok(agents()) }))
        .route(
            "/api/auth/codex",
            get(|| async { ok(auth_status(true).await) }),
        )
}

/// What another agent lets you choose, asked with no review open: started in `root` (your home).
///
/// # Errors
/// AI is locked (402), or the agent didn't answer (its words, not a failure).
pub async fn choices_outside(
    license: &nit_app::license::License,
    root: &std::path::Path,
    q: &HashMap<String, String>,
) -> ApiResult {
    if let Err(locked) = license.use_ai() {
        return not_started(NotStarted::Locked(locked));
    }
    let shown = q
        .get("agent")
        .map(|agent| (agent.as_str(), q.get("command").map_or("", String::as_str)));
    choices_reply(
        nit_ai::jobs::acp_choices(root, shown)
            .await
            .map_err(NotStarted::Other),
    )
}

/// The other agents found on this machine, for Settings to offer by name: each one's id, name
/// and the command nit starts it with.
fn agents() -> Value {
    let found = nit_agents::catalog::installed();
    json!(found
        .iter()
        .map(|k| json!({"id": k.id, "name": k.name, "command": k.command().join(" ")}))
        .collect::<Vec<_>>())
}

/// What Settings' other agent lets you choose (its models, how hard it thinks), asked of the
/// agent itself, started in this review's checkout. `error` instead when it didn't answer: it
/// is the agent's state, not a failed request. Locked is 402, as for a job. `?agent=&command=`
/// names the agent Settings shows, which can be ahead of its save.
async fn agent_choices(State(s): State<Arc<AppState>>, Query(q): super::api::Q) -> ApiResult {
    let shown = q
        .get("agent")
        .map(|agent| (agent.as_str(), q.get("command").map_or("", String::as_str)));
    choices_reply(s.agent.acp_choices(shown).await)
}

/// The models Settings → AI lists for `?source=`: a provider's own list on its saved key, or
/// what an agent says it offers. An answer it couldn't get is said in `error`, with no list.
async fn models(State(s): State<Arc<AppState>>, Query(q): super::api::Q) -> ApiResult {
    let source = q.get("source").map_or("", String::as_str);
    match s.agent.models(source).await {
        Ok(models) => ok(json!({"models": models})),
        Err(NotStarted::Other(error)) => ok(json!({"error": error})),
        Err(locked @ NotStarted::Locked(_)) => not_started(locked),
    }
}

fn choices_reply(asked: Result<Vec<nit_agents::acp::Choice>, NotStarted>) -> ApiResult {
    match asked {
        Ok(choices) => ok(json!({"choices": choices})),
        Err(NotStarted::Other(error)) => ok(json!({"error": error})),
        Err(locked @ NotStarted::Locked(_)) => not_started(locked),
    }
}

/// Where agents reach nit's tools: this review's address on the daemon.
fn base_url(s: &AppState) -> String {
    format!(
        "http://127.0.0.1:{}/r/{}",
        s.port.get().copied().unwrap_or(0),
        s.id
    )
}

/// The open pull request's title and description, when there is one.
async fn open_pr(s: &AppState) -> (Option<String>, Option<String>) {
    let gh = s.github.state(false).await;
    if gh["status"] != "ready" {
        return (None, None);
    }
    let text = |v: &Value| v.as_str().map(str::to_owned);
    (text(&gh["pr"]["title"]), text(&gh["body"]))
}

pub(super) async fn apply(State(s): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    // Replies to GitHub threads are conversation, not code.
    let drafts: Vec<Draft> = s
        .drafts_to_send(body.get("ids"))
        .into_iter()
        .filter(|d| d.reply_to.is_none())
        .collect();
    if drafts.is_empty() {
        return Err(fail(400, "no comments to apply"));
    }
    let mut paths: Vec<String> = Vec::new();
    for d in &drafts {
        if !paths.contains(&d.path) {
            paths.push(d.path.clone());
        }
    }
    let guidelines = load_guidelines(&s.root, &s.base, &paths).await;
    let patch = s.patch(false).await;
    // What the pass leaves is nit's own change, once it is over (`watch.rs`).
    *lock(&s.pass_from) = Some(crate::watch::patch_hash(&patch));
    let tools = Toolset {
        patch: Some(patch),
        guidelines: Some(guidelines.clone()),
    };
    let setup = setup(None).await;
    match s
        .agent
        .start(
            drafts,
            guidelines_block(&guidelines),
            Some((base_url(&s), tools)),
            setup,
        )
        .await
    {
        Ok(run) => ok(json!({"run": run})),
        Err(e) => {
            *lock(&s.pass_from) = None;
            not_started(e)
        }
    }
}

pub(super) async fn stop(State(s): State<Arc<AppState>>) -> ApiResult {
    s.agent.stop();
    ok(json!({"ok": true}))
}

pub(super) async fn undo(State(s): State<Arc<AppState>>) -> ApiResult {
    s.own_write(s.agent.undo())
        .await
        .map_err(|e| fail(409, e))
        .and_then(ok)
}

pub(super) async fn changes(State(s): State<Arc<AppState>>) -> ApiResult {
    let patch = s.agent.changes().await.map_err(internal)?;
    Ok(([(header::CONTENT_TYPE, "text/plain")], patch).into_response())
}

async fn launch(s: &AppState, request: JobRequest) -> ApiResult {
    let setup = setup(Some(request.kind)).await;
    match s.agent.run_job(request, setup) {
        Ok(job) => ok(json!({"job": job})),
        Err(e) => not_started(e),
    }
}

/// The agent reads the review threads of the repository's recently merged pull requests whose
/// lines changed after them, and adds the problems raised in more than one to REVIEW.md, where
/// the change waits in the diff to be kept or not. `before` (`YYYY-MM-DD`) reads only pull
/// requests merged earlier: for measuring it on ones it hasn't read.
pub(super) async fn learn(State(s): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let before = body.get("before").and_then(Value::as_str);
    if before.is_some_and(|day| !is_day(day)) {
        return Err(fail(400, "before is a day: YYYY-MM-DD"));
    }
    // Said before reading GitHub, which takes a while.
    if let Err(e) = s.agent.startable() {
        return not_started(e);
    }
    let merged = nit_repo::github::merged_threads(&s.root, history::PULL_REQUESTS, before)
        .await
        .map_err(|e| fail(409, e))?;
    let path = s.root.join("REVIEW.md");
    let now = history::read(&path).await.map_err(|e| fail(409, e))?;
    let (prompt, threads) = history::prompt(&merged, &now);
    if threads == 0 {
        return Err(fail(
            409,
            format!(
                "None of the last {} merged pull requests has a review comment its author changed the lines of.",
                merged.len()
            ),
        ));
    }
    let request = JobRequest {
        kind: JobKind::Learn,
        prompt,
        instructions: history::INSTRUCTIONS,
        guidelines: None,
        tools: None,
        output: Some(schema_of(history::schema())),
        at: None,
        question: None,
        resume: None,
        finish: Finish::Learn {
            path,
            links: merged.into_iter().map(|m| (m.number, m.url)).collect(),
        },
    };
    launch(&s, request).await
}

/// `YYYY-MM-DD`, and nothing more to reach GitHub's search with it.
fn is_day(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// The agent arranges the files into chapters to read in order.
pub(super) async fn guide(State(s): State<Arc<AppState>>) -> ApiResult {
    let patch = s.patch(false).await;
    if patch.trim().is_empty() {
        return Err(fail(400, "nothing to review"));
    }
    let (title, body) = open_pr(&s).await;
    let request = JobRequest {
        kind: JobKind::Guide,
        prompt: guide_prompt(&patch, title.as_deref(), body.as_deref()),
        instructions: GUIDE_INSTRUCTIONS,
        guidelines: None,
        tools: Some((
            base_url(&s),
            Toolset {
                patch: Some(Arc::clone(&patch)),
                guidelines: None,
            },
        )),
        output: Some(schema_of(guide_schema())),
        at: None,
        question: None,
        resume: None,
        finish: Finish::Guide {
            patch,
            key: guide_key(&s),
        },
    };
    launch(&s, request).await
}

/// The most changed declarations whose tests are looked for: each is one search of the repo.
const MOST_TESTED: usize = 20;

/// The declarations in code (not tests, generated files or docs) the change alters, with the
/// test files that use them, in the change and outside it: by nit's own reading of the code
/// (the blast radius, then each name's uses) and its file categories.
pub(super) async fn tested(
    s: &AppState,
    diff: &str,
    categories: &std::collections::BTreeMap<String, nit_app::types::FileCategory>,
) -> Vec<Tested> {
    use nit_app::types::FileCategory;
    let impact = s.nav.impact(diff).await;
    // Read out before the searches: what the loop holds across them must be its own.
    let declared: Vec<(String, String, u32)> = impact["symbols"]
        .as_array()
        .into_iter()
        .chain(impact["quiet"].as_array())
        .flatten()
        .filter(|d| d["removed"] != true)
        .filter_map(|d| {
            let file = d["path"]
                .as_str()
                .filter(|p| !categories.contains_key(*p))?;
            let line = d["line"].as_u64().and_then(|l| u32::try_from(l).ok());
            Some((
                file.to_owned(),
                d["name"].as_str()?.to_owned(),
                line.unwrap_or(0),
            ))
        })
        .take(MOST_TESTED)
        .collect();
    let is_test = |file: &str| {
        categories
            .get(file)
            .copied()
            .or_else(|| nit_repo::categories::category_by_path(file))
            == Some(FileCategory::Test)
    };
    let mut out = Vec::new();
    for (file, name, line) in declared {
        let uses = s.nav.references(&name, diff).await;
        let (mut in_change, mut elsewhere): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for key in ["changed", "untouched"] {
            for place in uses[key].as_array().map_or(&[][..], Vec::as_slice) {
                let Some(test) = place["path"].as_str().filter(|f| is_test(f)) else {
                    continue;
                };
                let list = if place["inDiff"] == true {
                    &mut in_change
                } else {
                    &mut elsewhere
                };
                if !list.iter().any(|f| f == test) {
                    list.push(test.to_owned());
                }
            }
        }
        out.push(Tested {
            path: file,
            name,
            line,
            in_change,
            elsewhere,
        });
    }
    out
}

/// What changed since the last co-review, when this review was co-reviewed before at a commit
/// the branch still has and has moved on from: that commit and the diff from it. A rewritten
/// history (a force-push) or no commit since gives `None`: the whole change is reviewed.
async fn since_last(s: &AppState, head: &str) -> Option<(String, Arc<String>)> {
    let last: CoReview = serde_json::from_value(s.store.setting(&coreview_key(s))).ok()?;
    let then = last.head;
    if then.is_empty() || then == head {
        return None;
    }
    let ancestor = git::run(&s.root, ["merge-base", "--is-ancestor", &then, "HEAD"])
        .await
        .is_some_and(|o| o.status.success());
    if !ancestor {
        return None;
    }
    let patch = git::diff(&s.root, &then, false).await;
    (!patch.trim().is_empty()).then(|| (then, Arc::new(patch)))
}

/// What review answers an agent first, for this change: nit's own findings, what it can break
/// and its CI. The whole change it ends with when small is in the co-review's diff already.
async fn found(s: &Arc<AppState>) -> String {
    let engine: Arc<dyn Engine> = Arc::clone(s) as Arc<dyn Engine>;
    let answer = tools::brief(&engine).await;
    review_block(answer.split(tools::WHOLE_CHANGE).next().unwrap_or_default())
}

/// The agent reviews the diff; what survives nit's checks becomes proposed drafts. `{lens}`
/// names a focus (security, data, api, performance); anything else is general. Reviewed before
/// at a commit the branch has moved on from, only what changed since is reviewed, and the
/// earlier proposals it resolved are taken off, unless `{scope: "all"}` asks for all of it.
pub(super) async fn coreview(
    State(s): State<Arc<AppState>>,
    body: Option<Json<Value>>,
) -> ApiResult {
    let body = body.map_or_default(|Json(b)| b);
    let lens = lens(body["lens"].as_str());
    let patch = s.patch(false).await;
    if patch.trim().is_empty() {
        return Err(fail(400, "nothing to review"));
    }
    let paths = changed_paths(&patch);
    let guidelines = load_guidelines(&s.root, &s.base, &paths).await;
    let categories = super::review::categorized(&s.root, &paths).await;
    let (title, description) = open_pr(&s).await;
    let nits = prefs::now().nits;
    let gaps = test_gaps(&tested(&s, &patch, &categories).await);
    // What this reviewer dismissed before here, for the agent to raise less of.
    let dismissed = super::learned::summary(&s)
        .map_or_default(|(lines, _)| nit_ai::learned::prompt_block(&lines));
    let head = git::head(&s.root).await;
    let since = if body["scope"] == "all" {
        None
    } else {
        since_last(&s, &head).await
    };
    // The last co-review's proposals still waiting: the new one says which the commits fixed.
    let earlier: Vec<Draft> = match since {
        Some(_) => s
            .store
            .drafts()
            .unwrap_or_default()
            .into_iter()
            .filter(|d| d.proposal.is_some())
            .collect(),
        None => Vec::new(),
    };
    // A hunk that only reflows code or adds a trailing comma can't hide a bug: the agent isn't
    // sent it, and can still read it with file_diff. Reordered imports stay: order can matter.
    let reformatted = s.nav.noise_hunks(&patch, &["layout", "commas"]).await;
    let sent = match &since {
        // Its old side is the last co-review's commit, which the noise was not read against.
        Some((_, new)) => Arc::clone(new),
        None if reformatted.is_empty() => Arc::clone(&patch),
        None => Arc::new(nit_code::tokendiff::without_hunks(&patch, &reformatted)),
    };
    let found = found(&s).await;
    // A change too large for one prompt is reviewed in parts, each with its part's diff whole,
    // and each part by one reviewer per angle.
    let parts = parts(&sent, &categories);
    let reformatted_in = |files: &[String]| -> usize {
        if since.is_some() {
            return 0;
        }
        files
            .iter()
            .filter_map(|f| reformatted.get(f))
            .map(std::collections::BTreeSet::len)
            .sum()
    };
    let asked = Asked {
        title: title.as_deref(),
        description: description.as_deref(),
        lens,
        nits,
        since: since.as_ref().map(|(commit, _)| commit.as_str()),
        earlier: &earlier,
        dismissed: &dismissed,
    };
    let (parts, mut prompts): (Vec<_>, Vec<_>) =
        part_prompts(&sent, &parts, &reformatted_in, &found, &asked, &guidelines)
            .into_iter()
            .unzip();
    let first = prompts.remove(0);
    let request = JobRequest {
        kind: JobKind::Review,
        prompt: first,
        instructions: REVIEW_INSTRUCTIONS.as_str(),
        guidelines: Some(guidelines.clone()),
        tools: Some((
            base_url(&s),
            Toolset {
                patch: Some(Arc::clone(&patch)),
                guidelines: Some(guidelines.clone()),
            },
        )),
        output: Some(schema_of(findings_schema())),
        at: None,
        question: None,
        resume: None,
        finish: Finish::Review(Box::new(ReviewDone {
            guidelines,
            nits,
            merge_base: s.merge_base().to_string(),
            key: coreview_key(&s),
            categories,
            lens,
            head,
            since: since.map(|(commit, _)| commit),
            earlier,
            gaps,
            parts,
            more: prompts,
        })),
    };
    launch(&s, request).await
}

/// A question about lines, answered in place; `followUp` continues the last answer's session.
pub(super) async fn ask(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> ApiResult {
    let side = if b["side"] == "deletions" {
        Side::Deletions
    } else {
        Side::Additions
    };
    let line = |key: &str| b[key].as_u64().and_then(|n| u32::try_from(n).ok());
    let question = b["question"]
        .as_str()
        .filter(|q| !q.trim().is_empty() && q.encode_utf16().count() <= 4000);
    let (Some(path), Some(start), Some(end), Some(question)) = (
        b["path"].as_str().filter(|p| s.valid_path(p)),
        line("start"),
        line("end"),
        question,
    ) else {
        return Err(fail(400, "invalid question"));
    };
    if start < 1 || end < start {
        return Err(fail(400, "invalid question"));
    }
    let whole = s.patch(false).await;
    let text = match side {
        Side::Additions => git::read_working(&s.root, path).await,
        Side::Deletions => {
            // A renamed file's removed lines are at its old path.
            let files = nit_code::patch::parse(&whole);
            let old = files
                .iter()
                .find(|f| f.name == path)
                .and_then(|f| f.prev_name.as_deref())
                .unwrap_or(path);
            git::read_at_ref(&s.root, &s.merge_base(), old)
                .await
                .map_err(|e| fail(400, e.to_string()))?
        }
    };
    let Some(text) = text else {
        return Err(fail(404, "file not found"));
    };
    let guidelines = load_guidelines(&s.root, &s.base, &[path.to_owned()]).await;
    let at = Place {
        path: path.to_owned(),
        side,
        start,
        end,
    };
    let selected: Vec<String> = text
        .split('\n')
        .skip(start as usize - 1)
        .take((end - start + 1) as usize)
        .map(str::to_owned)
        .collect();
    let prompt = ask_prompt(&AskAt {
        question,
        path,
        side,
        start,
        end,
        lines: &selected,
        file_diff: &file_diff(&whole, path),
        guidelines: &guidelines,
    });
    let follow_up = b["followUp"].as_str().filter(|id| {
        (8..=64).contains(&id.len())
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    });
    let request = JobRequest {
        kind: JobKind::Ask,
        prompt,
        instructions: ASK_INSTRUCTIONS,
        guidelines: Some(guidelines.clone()),
        tools: Some((
            base_url(&s),
            Toolset {
                patch: Some(whole),
                guidelines: Some(guidelines),
            },
        )),
        output: None,
        at: Some(at.clone()),
        question: Some(question.to_owned()),
        resume: follow_up.map(str::to_owned),
        finish: Finish::Ask {
            at,
            anchor: selected,
            question: question.to_owned(),
        },
    };
    launch(&s, request).await
}

/// nit's tools for an agent's run: the token in the path is the run's. Those of `nit mcp` are
/// part of nit Pro: on Community every call is answered with why, for the agent to pass on.
pub(super) async fn mcp(
    State(s): State<Arc<AppState>>,
    UrlPath(token): UrlPath<String>,
    req: Request<Body>,
) -> axum::response::Response {
    let tools = s.agent.runs().clone();
    let locked = s.agent.tools_locked(&token).map(|why| {
        format!(
            "nit mcp is part of nit Pro, and this nit is Community, so nit's tools answer \
             nothing here. Tell the person this: {why} nit license shows where things stand."
        )
    });
    tools::serve(&tools, &token, s, crate::app::VERSION, locked, req).await
}

#[cfg(test)]
mod tests {
    use nit_app::license::Locked;

    use super::*;

    #[tokio::test]
    async fn a_locked_job_is_402_with_the_reasons_code_not_an_error() {
        let Ok(response) = not_started(NotStarted::Locked(Locked::NoKey)) else {
            panic!("a locked job is an answer, not an error")
        };
        assert_eq!(response.status(), axum::http::StatusCode::PAYMENT_REQUIRED);
        let body = axum::body::to_bytes(response.into_body(), 10_000)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["locked"]["locked"], "no-key");
        assert!(not_started(NotStarted::Other("busy".into())).is_err());
    }

    #[tokio::test]
    async fn locked_agent_choices_are_402_like_a_job_and_an_agent_that_failed_is_200() {
        let Ok(locked) = choices_reply(Err(NotStarted::Locked(Locked::KeyInvalid))) else {
            panic!("a locked ask is an answer")
        };
        assert_eq!(locked.status(), axum::http::StatusCode::PAYMENT_REQUIRED);
        let body = axum::body::to_bytes(locked.into_body(), 10_000)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["locked"]["locked"], "key-invalid");
        let Ok(failed) = choices_reply(Err(NotStarted::Other("no agent chosen".into()))) else {
            panic!("an agent that didn't answer is its state")
        };
        assert_eq!(failed.status(), axum::http::StatusCode::OK);
    }
}
