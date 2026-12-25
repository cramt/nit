//! nit's own settings at nit's own address, so Settings opens with no review: config.toml, your
//! preferences, keys and commands, and what this machine has signed in. What one repository
//! decides (its language servers, its own commands, what co-review learned there) is still asked
//! of a review of it, at `/r/<id>/api/…`.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde_json::{json, Value};

use super::spec::specs;
use super::Daemon;
use crate::server::settings::{self as each, ConfigSet};
use crate::server::{agent, intel, ok, ApiResult};
use nit_app::conf::{self, ConfigFile};
use nit_app::store::home;
use nit_app::sync::lock;
use nit_repo::git;

/// GitHub's own host, for an account asked of with no repository to say which.
const GITHUB: &str = "github.com";

pub(super) fn routes() -> Router<Arc<Daemon>> {
    Router::new()
        .route(
            "/api/config",
            get(|| async { ok(conf::listing(ConfigFile::shared(), None)) }).put(config_set),
        )
        .route(
            "/api/config/open",
            post(|| async { each::open_config(&home()).await }),
        )
        .route("/api/config/schema", get(each::config_schema))
        .route("/api/settings/prefs", put(save_prefs))
        .route("/api/settings/codex-key", put(each::save_codex_key))
        .route("/api/settings/claude-key", put(each::save_claude_key))
        .route(
            "/api/settings/compatible-key",
            get(each::compatible_key).put(each::save_compatible_key),
        )
        .route(
            "/api/settings/github",
            get(github_account).put(save_github_token),
        )
        .route(
            "/api/settings/commands",
            get(|| async { ok(nit_repo::config::command_settings(None)) }).put(save_commands),
        )
        .route("/api/agents/choices", get(agent_choices))
        // How AI runs now, or what is missing: the page says it before you ask, not after.
        .route("/api/ai/runs", get(each::ai_runs))
        // No repository to run a language server for: nit's own reading alone.
        .route(
            "/api/intel/status",
            get(|| async { ok(json!({"providers": [intel::own_reading()], "file": null})) }),
        )
        .merge(agent::sign_in_routes())
}

async fn config_set(State(d): State<Arc<Daemon>>, Json(body): Json<ConfigSet>) -> ApiResult {
    each::set_config(&d.settings, None, &body)
}

async fn save_prefs(State(d): State<Arc<Daemon>>, Json(body): Json<Value>) -> ApiResult {
    each::set_prefs(&d.settings, &body)
}

async fn save_commands(State(d): State<Arc<Daemon>>, Json(body): Json<Value>) -> ApiResult {
    each::set_commands(&d.settings, None, &body)
}

/// The GitHub host an account is asked of: `?repo=`'s (a review's id) when given, else that of
/// the latest review on a forge, else GitHub's own.
async fn host(q: &HashMap<String, String>) -> Option<String> {
    let specs = specs();
    if let Some(spec) = q
        .get("repo")
        .and_then(|id| specs.iter().find(|s| &s.id == id))
    {
        return git::origin(&spec.root).await.map(|r| r.host);
    }
    Some(
        specs
            .iter()
            .find_map(|s| s.host.clone())
            .unwrap_or_else(|| GITHUB.to_owned()),
    )
}

async fn github_account(Query(q): Query<HashMap<String, String>>) -> ApiResult {
    each::account_at(host(&q).await.as_deref()).await
}

async fn save_github_token(
    State(d): State<Arc<Daemon>>,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    let account = each::save_token_at(host(&q).await.as_deref(), &body).await?;
    // The reviews open now read pull requests with the new token at once.
    let open: Vec<_> = lock(&d.reviews)
        .values()
        .map(|o| Arc::clone(&o.state))
        .collect();
    for state in open {
        state.github.reconnect();
    }
    Ok(account)
}

async fn agent_choices(
    State(d): State<Arc<Daemon>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    agent::choices_outside(&d.license, &home(), &q).await
}
