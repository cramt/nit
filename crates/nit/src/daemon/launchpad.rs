//! The Launchpad at `/`: the reviews that are open or remembered, and opening one from the page.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{Path as UrlPath, Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::spec::{resolve, specs, Spec};
use super::{folder, Daemon, Open};
use crate::app::VERSION;
use crate::server::{self, fail};
use nit_app::sync::lock;
use nit_app::term;
use nit_repo::{checkout, git, github};

pub(super) async fn launchpad_page(State(d): State<Arc<Daemon>>) -> Response {
    server::index(&d.settings).into_response()
}

pub(super) async fn panel_page(State(d): State<Arc<Daemon>>) -> Response {
    server::panel(&d.settings).into_response()
}

/// The reviews nit remembers, newest first: where each is, how many comments wait to be posted,
/// and the AI work running in it now.
pub(super) async fn launchpad(State(d): State<Arc<Daemon>>) -> Json<Value> {
    let unposted = d.settings.unposted().unwrap_or_default();
    let open: HashMap<String, Open> = lock(&d.reviews).clone();
    let reviews: Vec<Value> = specs()
        .into_iter()
        .map(|spec| {
            let running = open.get(&spec.id).and_then(|o| {
                let job = o.state.agent.job().filter(|j| j.state == "running");
                let run = o.state.agent.state().filter(|r| r.state == "running");
                match (job, run) {
                    (Some(job), _) => Some(json!(job.kind)),
                    (None, Some(_)) => Some(json!("apply")),
                    _ => None,
                }
            });
            let (branch, base) = spec.shown();
            json!({
                "id": spec.id,
                "repo": spec.repo,
                "folder": folder(&spec.clone),
                "root": term::tilde(&spec.root),
                "branch": branch,
                "base": base,
                "title": spec.title,
                "pr": spec.pr,
                "drafts": unposted.get(&spec.key).copied().unwrap_or(0),
                "open": open.contains_key(&spec.id),
                "running": running,
                "openedAt": spec.opened_at,
                "archived": spec.archived_at.is_some(),
                "rating": server::kept_rating(&d.settings, &spec.key),
            })
        })
        .collect();
    Json(json!({ "reviews": reviews, "version": VERSION }))
}

/// Pull requests that ask for your review (`pullRequests`) and those you reviewed that changed
/// since (`changed`), on each forge of the repositories nit knows. Each says which clone it can be
/// opened in (`clone`), and the review already open for it (`review`). A forge you aren't signed in
/// to is in `signedOut`; one that didn't answer is in `failed`, with why, and its pull requests
/// are the ones it last gave.
pub(super) async fn waiting(
    State(d): State<Arc<Daemon>>,
    Query(asked): Query<WaitingQuery>,
) -> Json<Value> {
    Json(find_waiting(&d, asked.fresh).await)
}

#[derive(Deserialize)]
pub(super) struct WaitingQuery {
    /// Asked by hand: GitHub is asked now, however new the kept answer is.
    #[serde(default)]
    fresh: bool,
}

/// How long an answer from GitHub stands for every page and the background look: its search is
/// slow and limited to thirty a minute. Half the minute they each ask at, so none of them is
/// handed an answer from before its last ask.
const WAITING_KEPT: Duration = Duration::from_secs(30);

/// The pull requests that wait for you, as the Launchpad lists them.
async fn find_waiting(d: &Daemon, fresh: bool) -> Value {
    let mut cache = d.waiting.lock().await;
    if let Some((at, found)) = cache.as_ref().filter(|_| !fresh) {
        if at.elapsed() < WAITING_KEPT {
            return found.clone();
        }
    }
    let last = cache.as_ref().map_or_default(|(_, found)| found.clone());
    let specs = specs();
    let mut hosts: Vec<String> = specs.iter().filter_map(|s| s.host.clone()).collect();
    hosts.sort();
    hosts.dedup();
    let mut prs = Vec::new();
    let mut changed = Vec::new();
    let (mut signed_out, mut failed) = (Vec::new(), Vec::new());
    for host in &hosts {
        let (requested, reviewed) = match github::for_you(host).await {
            Ok(Some(found)) => (found.requested, found.changed),
            Ok(None) => {
                signed_out.push(host);
                continue;
            }
            Err(why) => {
                failed.push(json!({ "host": host, "why": why }));
                (
                    of_host(&last["pullRequests"], host),
                    of_host(&last["changed"], host),
                )
            }
        };
        // One you reviewed and are asked to review again is a request: said once, there.
        let asked: Vec<Value> = requested.iter().map(|pr| pr["url"].clone()).collect();
        prs.extend(requested.into_iter().map(|pr| placed(pr, host, &specs)));
        changed.extend(
            reviewed
                .into_iter()
                .filter(|pr| !asked.contains(&pr["url"]))
                .map(|pr| placed(pr, host, &specs)),
        );
    }
    let found = json!({
        "pullRequests": prs,
        "changed": changed,
        "hosts": hosts,
        "signedOut": signed_out,
        "failed": failed,
    });
    *cache = Some((Instant::now(), found.clone()));
    found
}

/// The pull requests in `list` that are on `host`.
fn of_host(list: &Value, host: &str) -> Vec<Value> {
    let start = format!("https://{host}/");
    list.as_array().map_or_default(|prs| {
        prs.iter()
            .filter(|pr| pr["url"].as_str().is_some_and(|u| u.starts_with(&start)))
            .cloned()
            .collect()
    })
}

/// A pull request on `host` with the clone it can be opened in (`clone`) and the review already
/// open for it (`review`), from the reviews nit remembers.
fn placed(mut pr: Value, host: &str, specs: &[Spec]) -> Value {
    let repo = pr["repo"].as_str().unwrap_or_default();
    let known = |s: &&Spec| reviews(s, host, repo);
    let clone = specs
        .iter()
        .find(known)
        .map(|s| s.clone.display().to_string());
    let review = specs
        .iter()
        .filter(known)
        .filter(|s| s.pr == pr["number"].as_u64() && s.title.is_some())
        // The one against its own base, before one compared with another.
        .min_by_key(|s| s.pr_base.is_some())
        .map(|s| s.id.clone());
    pr["clone"] = json!(clone);
    pr["review"] = json!(review);
    pr
}

/// How often nit looks for new review requests in the background, to notify you of them. A
/// request is news the minute it is made: one search a minute is well inside GitHub's limit.
const LOOK_FOR_REQUESTS: Duration = Duration::from_mins(1);

/// Looks for pull requests that ask for your review every minute while the server runs, and
/// notifies you of each new one. The first look says what came while nit wasn't running as one.
pub(super) async fn notify_review_requests(d: Arc<Daemon>) {
    let mut after_start = true;
    let mut stopping = d.stopping.subscribe();
    let mut tick = tokio::time::interval(LOOK_FOR_REQUESTS);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = stopping.wait_for(|stop| *stop) => return,
        }
        let settings = nit_app::conf::ConfigFile::shared()
            .get()
            .config
            .notifications
            .clone();
        if !super::notify::allowed(&settings, super::notify::Kind::ReviewRequest) {
            continue;
        }
        let found = find_waiting(&d, false).await;
        let prs = found["pullRequests"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for (note, keys) in super::notify::waiting_notes(&prs, |k| d.notifier.said(k), after_start)
        {
            if d.notify(&note) {
                d.notifier.mark_said(&keys);
            }
        }
        after_start = false;
    }
}

#[derive(Deserialize)]
pub(super) struct ArchiveBody {
    archived: bool,
}

/// Archives a review, or brings it back: its drafts and viewed marks stay, and opening it again
/// brings it back too.
pub(super) async fn archive_review(
    UrlPath(id): UrlPath<String>,
    Json(body): Json<ArchiveBody>,
) -> Response {
    if super::spec::archive(&id, body.archived) {
        Json(json!({"ok": true})).into_response()
    } else {
        fail(404, "There's no such review.").into_response()
    }
}

#[derive(Deserialize)]
pub(super) struct OpenBody {
    clone: PathBuf,
    target: Option<String>,
}

/// Whether `spec` is a review of `repo` (`acme/shop`) on `host`.
fn reviews(spec: &Spec, host: &str, repo: &str) -> bool {
    spec.host.as_deref() == Some(host)
        && spec
            .repo
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case(repo))
}

/// Opens a pull request a link names (`nit://github.com/acme/shop/pull/7`), in the folder nit
/// last reviewed its repository in, as the Launchpad's Review does.
pub(super) async fn open_pull(
    State(d): State<Arc<Daemon>>,
    Json(pr): Json<PullLinkBody>,
) -> Response {
    let specs = specs();
    let Some(spec) = specs.iter().find(|s| reviews(s, &pr.host, &pr.repo)) else {
        return fail(
            404,
            format!(
                "nit hasn't reviewed {} on this computer yet. Run nit {} in its folder once: its links open there after that.",
                pr.repo, pr.number
            ),
        )
        .into_response();
    };
    open_in(&d, &spec.clone, Some(&pr.number.to_string())).await
}

#[derive(Deserialize)]
pub(super) struct PullLinkBody {
    host: String,
    repo: String,
    number: u64,
}

/// Opens a review from the Launchpad, in a clone nit has reviewed before.
pub(super) async fn open_here(
    State(d): State<Arc<Daemon>>,
    Json(body): Json<OpenBody>,
) -> Response {
    if !specs().iter().any(|s| s.clone == body.clone) {
        return fail(400, "nit hasn't reviewed in that folder").into_response();
    }
    open_in(&d, &body.clone, body.target.as_deref()).await
}

#[derive(Deserialize)]
pub(super) struct OtherBody {
    target: String,
}

/// Opens another review in the folder of the review a page is on: a branch, a commit or a pull
/// request, as `nit <target>` there would. What a review with nothing in it offers.
pub(super) async fn open_other(
    State(d): State<Arc<Daemon>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<OtherBody>,
) -> Response {
    let Some(Ok(open)) = d.review(&id).await else {
        return fail(404, "There's no such review.").into_response();
    };
    let target = body.target.trim();
    if target.is_empty() {
        return fail(400, "Name a branch, a commit or a pull request.").into_response();
    }
    open_in(&d, &open.spec.clone, Some(target)).await
}

/// What a review can be compared with: what it is now (`base`), its pull request's own base, the
/// origin's default branch, what this folder was compared with before, and the branches.
pub(super) async fn bases(State(d): State<Arc<Daemon>>, UrlPath(id): UrlPath<String>) -> Response {
    let Some(Ok(open)) = d.review(&id).await else {
        return fail(404, "There's no such review.").into_response();
    };
    let root = &open.spec.root;
    let (default, branches) = tokio::join!(git::resolve_base(root, None), git::branches(root));
    let mut used: Vec<String> = Vec::new();
    for spec in specs().into_iter().filter(|s| s.root == *root) {
        if !used.contains(&spec.base) {
            used.push(spec.base);
        }
    }
    Json(json!({
        "base": open.spec.base,
        "pullRequest": open.spec.own_base(),
        "default": default.ok(),
        "used": used,
        "branches": branches,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub(super) struct BaseBody {
    base: String,
}

/// Opens the review of the same folder compared with another base: a branch or a commit.
pub(super) async fn change_base(
    State(d): State<Arc<Daemon>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<BaseBody>,
) -> Response {
    let Some(Ok(open)) = d.review(&id).await else {
        return fail(404, "There's no such review.").into_response();
    };
    let named = body.base.trim();
    if named.is_empty() {
        return fail(400, "Name a branch or a commit.").into_response();
    }
    let opened = async {
        let base = git::resolve_base(&open.spec.root, Some(named)).await?;
        d.open(open.spec.against(base)).await
    }
    .await;
    match opened {
        Ok(open) => Json(json!({"id": open.spec.id})).into_response(),
        Err(e) => fail(400, super::update::reason(&e)).into_response(),
    }
}

/// The review of `target` in `clone`, opened: its id, or why it couldn't be, in one line.
async fn open_in(d: &Arc<Daemon>, clone: &std::path::Path, target: Option<&str>) -> Response {
    let opened = async {
        let spec = resolve(clone, target, None, None).await?;
        d.open(spec).await
    }
    .await;
    match opened {
        Ok(open) => Json(json!({"id": open.spec.id})).into_response(),
        Err(e) => fail(400, super::update::reason(&e)).into_response(),
    }
}

/// The page's refresh after the code changed underneath it: a pull request's worktree is brought
/// up to its head first, then the review opens again, with its HEAD and merge base read afresh.
/// Its pages reconnect on their own; drafts and viewed marks are in the store and stay.
pub(super) async fn refresh_review(
    State(d): State<Arc<Daemon>>,
    UrlPath(id): UrlPath<String>,
) -> Response {
    let Some(Ok(open)) = d.review(&id).await else {
        return fail(404, "There's no such review.").into_response();
    };
    // A refresh opens the review anew and lets this one go. A pass or job still running in
    // it would go on unseen, and a second could start beside it in the same checkout.
    let busy = || {
        fail(
            409,
            "AI is still working on this review. Refresh once it has finished, or stop it first.",
        )
        .into_response()
    };
    if open.state.agent.busy() {
        return busy();
    }
    // Why the checkout is still behind its pull request, when nit left it there.
    let mut behind = None;
    if let (Some(_), Some(number)) = (&open.spec.title, open.spec.pr) {
        let pr = checkout::PrRef {
            owner: None,
            name: None,
            number,
        };
        match checkout::checkout_pr(&open.spec.clone, &pr, None).await {
            Ok(opened) => behind = opened.behind,
            Err(e) => {
                term::error(&e);
                return fail(
                    502,
                    format!("Couldn't update the pull request's checkout: {e}"),
                )
                .into_response();
            }
        }
    }
    // One may have started while the checkout was brought up to date.
    if open.state.agent.busy() {
        return busy();
    }
    lock(&d.reviews).remove(&id);
    let _ = open.state.stopping.send(true);
    drop(open);
    match d.review(&id).await {
        Some(Ok(_)) => Json(json!({"ok": true, "behind": behind})).into_response(),
        Some(Err(e)) => fail(410, e.to_string()).into_response(),
        None => fail(404, "There's no such review.").into_response(),
    }
}
