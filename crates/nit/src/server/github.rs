//! The pull request on GitHub: its state, sending the review, resolving a thread.

use axum::extract::{Path as UrlPath, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::api::{fail, ok, valid_node_id, ApiResult, Q};
use super::state::Shared;
use nit_app::term;

pub(super) async fn github_state(State(s): State<Shared>, Query(query): Q) -> ApiResult {
    ok(s.github.state(query.contains_key("fresh")).await)
}

#[derive(Deserialize)]
pub(super) struct ReviewBody {
    event: Option<String>,
    summary: Option<Value>,
    ids: Option<Value>,
    /// One comment posted at once rather than with a review.
    #[serde(default)]
    single: bool,
}

pub(super) async fn github_review(
    State(s): State<Shared>,
    Json(body): Json<ReviewBody>,
) -> ApiResult {
    let event = body
        .event
        .filter(|e| matches!(e.as_str(), "COMMENT" | "APPROVE" | "REQUEST_CHANGES"));
    let Some(event) = event else {
        return Err(fail(400, "invalid review"));
    };
    let drafts = s.drafts_to_send(body.ids.as_ref());
    // A single comment is one draft and no verdict.
    if body.single && (drafts.len() != 1 || event != "COMMENT") {
        return Err(fail(
            400,
            "a single comment is one comment, with no verdict",
        ));
    }
    let drafts = s.on_pull_request(drafts).await;
    let summary = body
        .summary
        .as_ref()
        .and_then(Value::as_str)
        .unwrap_or_default();
    match s
        .github
        .post_review(&drafts, &event, summary, body.single)
        .await
    {
        Ok(result) => {
            // Each posted draft goes, whatever becomes of the others: stopping at one that
            // won't would answer "failed" for a review that is up, and leave the rest to be
            // posted a second time.
            for id in &result.posted {
                if let Err(e) = s.store.delete_draft(id) {
                    term::error(&anyhow::anyhow!(
                        "a comment was posted but its draft couldn't be removed: {e}"
                    ));
                }
            }
            let n = result.posted.len();
            let comments = if n == 1 { "comment" } else { "comments" };
            let line = match result.json["submitError"].as_str() {
                // The comments are in the pending review on GitHub; the verdict was refused.
                Some(why) => format!(
                    "{} GitHub took {n} {comments} into a pending review and didn't publish it: {why}",
                    term::color::yellow("!")
                ),
                None => format!(
                    "{} posted to GitHub: {n} {comments}",
                    term::color::green("✓")
                ),
            };
            term::log(&line, &[]);
            ok(result.json)
        }
        Err(e) => {
            term::log(
                &format!(
                    "{} GitHub didn't take the review: {e}",
                    term::color::red("✕")
                ),
                &[],
            );
            Err(fail(502, e))
        }
    }
}

pub(super) async fn github_resolve(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<Value>,
) -> ApiResult {
    let Some(resolved) = body["resolved"].as_bool().filter(|_| valid_node_id(&id)) else {
        return Err(fail(400, "invalid request"));
    };
    s.github
        .set_resolved(&id, resolved)
        .await
        .map_err(|e| fail(502, e))?;
    ok(json!({"ok": true}))
}
