//! A merge, rebase, cherry-pick or revert stopped on conflicts (`repo/resolve.rs`): what is
//! unmerged, one path's three sides, and the writes that resolve a path or put it back.

use std::collections::HashSet;

use axum::extract::{Query, State};
use axum::Json;
use nit_core::Chunk;
use serde_json::{json, Value};

use super::api::{fail, ok, q, ApiResult, Q};
use super::state::Shared;
use nit_app::conf::ConfigFile;
use nit_app::types::FileCategory;
use nit_repo::categories;
use nit_repo::resolve::{self, Take, Unmerged};

fn regions(chunks: &[Chunk]) -> usize {
    chunks
        .iter()
        .filter(|c| matches!(c, Chunk::Conflict { .. }))
        .count()
}

/// Which of `paths` a tool writes, by the review's own answer: .gitattributes, the reader's
/// `files.*` patterns, the conventions and a file's own header. Such a file is made again,
/// never merged.
async fn generated(s: &Shared, paths: &[String]) -> HashSet<String> {
    let yours = ConfigFile::shared().get().config.files.clone();
    categories::categorize(&s.root, paths, &yours)
        .await
        .into_iter()
        .filter(|(path, kind)| *kind == FileCategory::Generated && resolve::made_again(path))
        .map(|(path, _)| path)
        .collect()
}

/// What git is in the middle of and every path it left unmerged, with the ones nit resolved;
/// `operation` is null when the repository is in none.
pub(super) async fn conflicts(State(s): State<Shared>) -> ApiResult {
    let operation = resolve::operation(&s.root).await;
    let resolved = resolve::resolved(&s.root, operation.as_ref()).await;
    if operation.is_none() {
        return ok(json!({"operation": null, "files": []}));
    }
    let paths = resolve::unmerged(&s.root).await;
    // A path nit resolved that is in conflict again (put back outside nit) is listed once.
    let resolved: Vec<_> = resolved
        .into_iter()
        .filter(|r| !paths.iter().any(|p| p.path == r.path))
        .collect();
    let mut named: Vec<String> = paths.iter().map(|p| p.path.clone()).collect();
    named.extend(resolved.iter().map(|r| r.path.clone()));
    let generated = generated(&s, &named).await;
    // Every path merged at once, each kept by its blobs: asking again costs nothing. A
    // generated one is not merged at all.
    let merges: Vec<_> = paths
        .iter()
        .map(|path| {
            let (root, path, skip) = (s.root.clone(), path.clone(), generated.contains(&path.path));
            tokio::spawn(async move {
                if skip {
                    None
                } else {
                    resolve::merged(&root, &path).await
                }
            })
        })
        .collect();
    let mut files = Vec::with_capacity(named.len());
    for (p, merge) in paths.iter().zip(merges) {
        let regions = merge.await.ok().flatten().map(|c| regions(&c));
        files.push(json!({
            "path": p.path,
            "kind": p.kind(),
            "regions": regions,
            "resolved": false,
            "generated": generated.contains(&p.path),
            "made": null,
        }));
    }
    files.extend(resolved.into_iter().map(|r| {
        json!({
            "path": r.path,
            "kind": "",
            "regions": null,
            "resolved": true,
            "generated": generated.contains(&r.path) || r.made.is_some(),
            "made": r.made,
        })
    }));
    // What a tool writes comes last: it is made from the rest.
    files.sort_by_key(|f| f["generated"] == true);
    ok(json!({"operation": operation, "files": files}))
}

async fn unmerged(s: &Shared, path: &str) -> Result<Unmerged, super::api::ApiError> {
    resolve::unmerged(&s.root)
        .await
        .into_iter()
        .find(|p| p.path == path)
        .ok_or_else(|| fail(409, "This file is no longer in conflict."))
}

/// One unmerged path: its sides merged by lines, and who last changed it on each.
pub(super) async fn file(State(s): State<Shared>, Query(query): Q) -> ApiResult {
    let operation = resolve::operation(&s.root)
        .await
        .ok_or_else(|| fail(409, "The merge ended outside nit."))?;
    let path = unmerged(&s, q(&query, "path")).await?;
    let made_by_tool = generated(&s, std::slice::from_ref(&path.path)).await;
    let made_by_tool = made_by_tool.contains(&path.path);
    let file = resolve::file(&s.root, &operation, &path, made_by_tool).await;
    // Each conflict carries what a rule makes of it, if one applies.
    let mut rules = file.rules.iter();
    let chunks = file.chunks.map(|chunks| {
        chunks
            .iter()
            .map(|c| match c {
                Chunk::Same(same) => json!({"same": same}),
                Chunk::Conflict {
                    base,
                    ours,
                    theirs,
                    lines,
                } => {
                    let rule = rules.next().and_then(Option::as_ref);
                    let rule = rule.map(|p| json!({"name": p.rule, "text": p.text}));
                    json!({"base": base, "ours": ours, "theirs": theirs, "lines": lines, "rule": rule})
                }
            })
            .collect::<Vec<_>>()
    });
    // A file nobody calls generated, whose merges have never been its two sides put together.
    let remade = match chunks {
        Some(_) if !made_by_tool => resolve::remade(&s.root, &path.path).await,
        _ => None,
    };
    ok(json!({
        "path": path.path,
        "kind": path.kind(),
        "chunks": chunks,
        "generated": made_by_tool,
        "remade": remade,
        "seen": file.seen,
        "last": file.last,
    }))
}

/// Says an unmerged file is one a tool writes, in the repository's own `.nit/config.toml`, so
/// the answer is the team's once that file is committed.
pub(super) async fn generated_file(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    let path = unmerged(&s, body["path"].as_str().unwrap_or_default()).await?;
    s.own_write(async { nit_repo::project::add_generated(&s.root, &path.path) })
        .await
        .map_err(|why| fail(409, why))?;
    ok(json!({"ok": true, "file": nit_repo::project::FILE}))
}

/// Writes a path's result (`text`), or takes a side or deletes it (`take`), and stages it.
pub(super) async fn resolve(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    let path = body["path"].as_str().unwrap_or_default();
    let take = match (body["text"].as_str(), body["take"].as_str()) {
        (Some(text), _) => Take::Text(text.to_owned()),
        (None, Some("ours")) => Take::Ours,
        (None, Some("theirs")) => Take::Theirs,
        (None, Some("delete")) => Take::Delete,
        _ => return Err(fail(400, "nothing to write")),
    };
    let made_by_tool = generated(&s, &[path.to_owned()]).await.contains(path);
    let seen = body["seen"].as_str().unwrap_or_default();
    // nit's own write: not a change underneath the review.
    s.own_write(resolve::resolve(&s.root, path, take, seen, made_by_tool))
        .await
        .map_err(|why| fail(409, why))?;
    ok(json!({"ok": true}))
}

/// Stages a file nit resolved as it is now: a generated one, after the tool made it again.
pub(super) async fn stage(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    // A file staged can read differently in the patch (one that was untracked).
    s.own_write(resolve::stage(
        &s.root,
        body["path"].as_str().unwrap_or_default(),
    ))
    .await
    .map_err(|why| fail(409, why))?;
    ok(json!({"ok": true}))
}

/// Starts merging the review's base into its branch, stopped before the commit.
pub(super) async fn start_merge(State(s): State<Shared>) -> ApiResult {
    resolve::start_merge(&s.root, &s.base)
        .await
        .map_err(|why| fail(409, why))?;
    ok(json!({"ok": true}))
}

/// Ends the merge under way, the checkout back as it was before it.
pub(super) async fn abort_merge(State(s): State<Shared>) -> ApiResult {
    resolve::abort_merge(&s.root)
        .await
        .map_err(|why| fail(409, why))?;
    ok(json!({"ok": true}))
}

/// Puts a path nit resolved back in conflict, as it was.
pub(super) async fn start_over(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    s.own_write(resolve::start_over(
        &s.root,
        body["path"].as_str().unwrap_or_default(),
    ))
    .await
    .map_err(|why| fail(409, why))?;
    ok(json!({"ok": true}))
}

/// What code can tell is wrong with a result before it is written.
pub(super) async fn check(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    let path = unmerged(&s, body["path"].as_str().unwrap_or_default()).await?;
    let (root, text) = (
        s.root.clone(),
        body["text"].as_str().unwrap_or_default().to_owned(),
    );
    let checks = tokio::task::spawn_blocking(move || resolve::check(&root, &path, &text))
        .await
        .unwrap_or_default();
    ok(checks)
}
