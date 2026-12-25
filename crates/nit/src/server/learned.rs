//! What co-review has learned from the proposals the reviewer dismissed in this repository, for
//! Settings to show and forget. It stays in nit's store on this machine.

use axum::extract::State;
use serde_json::json;

use super::api::{internal, ok, ApiResult};
use super::state::{AppState, Shared};

/// What dismissals are remembered by: the repository as config.toml names it, else its path,
/// so every branch and worktree of one repository learns together.
pub(super) fn repo_key(s: &AppState) -> String {
    s.repo
        .get()
        .cloned()
        .unwrap_or_else(|| s.root.to_string_lossy().into_owned())
}

/// The summary of this repository's dismissals: what the co-review prompt carries, through
/// `nit_ai::learned::prompt_block`.
pub(super) fn summary(s: &AppState) -> Result<(Vec<String>, usize), nit_app::store::StoreError> {
    let all = s.store.dismissals(&repo_key(s))?;
    Ok((nit_ai::learned::summary(&all), all.len()))
}

pub(super) async fn learned(State(s): State<Shared>) -> ApiResult {
    let (lines, count) = summary(&s).map_err(internal)?;
    ok(json!({"lines": lines, "count": count}))
}

pub(super) async fn forget(State(s): State<Shared>) -> ApiResult {
    s.store.forget_dismissals(&repo_key(&s)).map_err(internal)?;
    ok(json!({"ok": true}))
}
