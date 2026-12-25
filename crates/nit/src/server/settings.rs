//! Settings: config.toml, the keys in the keychain, the editor and checkout commands, and the
//! theme and layout every review shares.

use std::sync::atomic::Ordering;
use std::sync::Weak;
use std::time::Duration;

use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::api::{fail, internal, ok, ApiResult};
use super::state::{AppState, Shared};
use nit_app::conf::{self, ConfigFile};
use nit_app::store::Store;
use nit_app::types::LiveEvent;
use nit_app::{keychain, prefs, term};
use nit_repo::config;
use nit_repo::{git, github};

/// Every setting, as config.toml holds it, for the page's settings list.
pub(super) async fn config_list(State(s): State<Shared>) -> ApiResult {
    ok(conf::listing(
        ConfigFile::shared(),
        s.repo.get().map(String::as_str),
    ))
}

// What the handlers below do, for a review and for nit itself (`daemon/settings.rs`), which
// has no repository: `repo` and `root` are `None` there.

#[derive(Deserialize)]
pub struct ConfigSet {
    key: String,
    value: Value,
}

/// Sets one key in config.toml (null or its default removes it) and answers with its entry.
pub(super) async fn config_set(State(s): State<Shared>, Json(body): Json<ConfigSet>) -> ApiResult {
    let entry = set_config(&s.store, s.repo.get().map(String::as_str), &body)?;
    s.push_settings();
    Ok(entry)
}

/// Sets one key in config.toml and answers with its entry, as `repo` sees it.
///
/// # Errors
/// A key or value config.toml refuses.
pub fn set_config(store: &Store, repo: Option<&str>, body: &ConfigSet) -> ApiResult {
    let file = ConfigFile::shared();
    file.set(store, &body.key, &body.value)
        .map_err(|e| fail(400, e))?;
    conf::entry(file, repo, &body.key)
        .map_or_else(|| ok(json!({"key": body.key, "value": Value::Null})), ok)
}

/// Opens config.toml in your editor, creating it first when there's none.
pub(super) async fn config_open(State(s): State<Shared>) -> ApiResult {
    open_config(&s.root).await
}

/// Opens config.toml in your editor from `cwd`, creating it first when there's none.
///
/// # Errors
/// The file can't be made, or the editor didn't start.
pub async fn open_config(cwd: &std::path::Path) -> ApiResult {
    let file = ConfigFile::shared();
    file.ensure().map_err(|e| fail(500, e))?;
    config::open_in_editor(cwd, file.path(), 1)
        .await
        .map_err(|e| fail(502, e))?;
    ok(json!({"ok": true, "file": term::tilde(file.path())}))
}

/// config.toml's JSON schema.
pub async fn config_schema() -> Json<Value> {
    Json(conf::schema().clone())
}

pub(super) async fn save_prefs(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    let saved = set_prefs(&s.store, &body)?;
    s.push_settings();
    Ok(saved)
}

/// Saves the page's preferences into config.toml and answers with them all.
///
/// # Errors
/// A body that isn't preferences, or one config.toml refuses.
pub fn set_prefs(store: &Store, body: &Value) -> ApiResult {
    if !body.is_object() {
        return Err(fail(400, "invalid preferences"));
    }
    conf::set_all(ConfigFile::shared(), store, &conf::prefs_patch(body))
        .map_err(|e| fail(400, e))?;
    ok(prefs::now())
}

/// A secret from a settings request: trimmed, `None` to remove it, `Err` when it is not the right shape.
fn secret_in(body: &Value, field: &str, shape: &str) -> Result<Option<String>, ()> {
    match &body[field] {
        Value::Null => Ok(None),
        Value::String(v) => {
            let v = v.trim();
            let re = regex::Regex::new(shape).map_err(|_| ())?;
            if re.is_match(v) {
                Ok(Some(v.to_owned()))
            } else {
                Err(())
            }
        }
        _ => Err(()),
    }
}

fn put_key(body: &Value, shape: &str, wrong: &str, name: &str) -> ApiResult {
    let key = secret_in(body, "key", shape).map_err(|()| fail(400, wrong))?;
    keychain::set(name, key.as_deref())
        .map_err(|e| fail(500, format!("Couldn't reach your keychain: {e}")))?;
    ok(json!({"hasKey": key.is_some()}))
}

pub async fn save_codex_key(Json(body): Json<Value>) -> ApiResult {
    put_key(
        &body,
        r"^sk-[\w-]{20,}$",
        "That isn't an OpenAI API key (they start with sk-).",
        keychain::OPENAI,
    )
}

/// How AI runs now, or what is missing (`nit_ai::jobs::decided`): the page says it before you
/// ask, rather than after a job fails to start.
pub async fn ai_runs() -> ApiResult {
    ok(nit_ai::jobs::decided().await)
}

/// The key for the model server nit's own engine calls at its own address (`ai.nit.url`).
pub async fn compatible_key() -> ApiResult {
    ok(json!({"hasKey": keychain::get(keychain::COMPATIBLE).is_some()}))
}

pub async fn save_compatible_key(Json(body): Json<Value>) -> ApiResult {
    put_key(
        &body,
        r"^\S{8,}$",
        "That isn't an API key: at least 8 characters, no spaces.",
        keychain::COMPATIBLE,
    )
}

pub async fn save_claude_key(Json(body): Json<Value>) -> ApiResult {
    put_key(
        &body,
        r"^sk-ant-[\w-]{20,}$",
        "That isn't an Anthropic API key (they start with sk-ant-).",
        keychain::ANTHROPIC,
    )
}

pub(super) async fn github_account(State(s): State<Shared>) -> ApiResult {
    let host = git::origin(&s.root).await.map(|r| r.host);
    account_at(host.as_deref()).await
}

/// The GitHub account nit uses at `host`; null with no host (a repository with no GitHub remote).
///
/// # Errors
/// None: an account that can't be read says so in its fields.
pub async fn account_at(host: Option<&str>) -> ApiResult {
    match host {
        Some(host) => ok(github::account(host).await),
        None => ok(Value::Null),
    }
}

pub(super) async fn save_github_token(
    State(s): State<Shared>,
    Json(body): Json<Value>,
) -> ApiResult {
    let host = git::origin(&s.root).await.map(|r| r.host);
    let account = save_token_at(host.as_deref(), &body).await?;
    s.github.reconnect();
    Ok(account)
}

/// Saves (or, with null, removes) the GitHub token nit uses at `host`, and answers with the account.
///
/// # Errors
/// No host, a token of the wrong shape, or a keychain nit can't reach.
pub async fn save_token_at(host: Option<&str>, body: &Value) -> ApiResult {
    let host = host.ok_or_else(|| fail(400, "This repo has no origin remote on GitHub."))?;
    let token =
        secret_in(body, "token", r"^(ghp_|github_pat_|gho_|ghu_)\w{20,}$").map_err(|()| {
            fail(
                400,
                "That isn't a GitHub token (they start with ghp_ or github_pat_).",
            )
        })?;
    github::save_token(host, token.as_deref())
        .map_err(|e| fail(500, format!("Couldn't reach your keychain: {e}")))?;
    ok(github::account(host).await)
}

pub(super) async fn commands(State(s): State<Shared>) -> ApiResult {
    ok(config::command_settings(Some(&s.root)))
}

pub(super) async fn save_commands(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    set_commands(&s.store, Some(&s.root), &body)
}

/// Saves your editor and checkout commands into config.toml, and answers with them as `root`'s
/// repository sees them (yours alone without one).
///
/// # Errors
/// A command that isn't text, or a config.toml nit can't write.
pub fn set_commands(store: &Store, root: Option<&std::path::Path>, body: &Value) -> ApiResult {
    let mut patch = serde_json::Map::new();
    for k in ["checkout", "editor"] {
        if let Some(v) = body.get(k) {
            let fine = v.is_null() || v.as_str().is_some_and(|v| v.len() <= 2000);
            if !fine {
                return Err(fail(400, format!("invalid {k}")));
            }
            patch.insert(k.into(), v.clone());
        }
    }
    config::save_user_commands(ConfigFile::shared(), store, &patch).map_err(|e| fail(400, e))?;
    ok(config::command_settings(root))
}

pub(super) async fn open_in_editor(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    let Some(path) = body["path"].as_str().filter(|p| s.valid_path(p)) else {
        return Err(fail(400, "invalid path"));
    };
    let line = body["line"]
        .as_u64()
        .filter(|l| *l > 0)
        .and_then(|l| u32::try_from(l).ok())
        .unwrap_or(1);
    let file = git::safe_path(&s.root, path).map_err(|e| fail(400, e.to_string()))?;
    let ran = config::open_in_editor(&s.root, &file, line)
        .await
        .map_err(|e| fail(500, e))?;
    ok(json!({"ran": ran}))
}

/// Shows a file or folder of the review in the system's file manager: selected in Finder on a
/// Mac, its folder opened elsewhere. One the change removed shows the nearest folder that exists.
pub(super) async fn reveal(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    let Some(path) = body["path"].as_str().filter(|p| s.valid_path(p)) else {
        return Err(fail(400, "invalid path"));
    };
    let asked = git::safe_path(&s.root, path).map_err(|e| fail(400, e.to_string()))?;
    let there = asked
        .ancestors()
        .find(|p| p.exists())
        .unwrap_or(&s.root)
        .to_path_buf();
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        // -R selects the item in its folder; a folder asked for by name is opened itself.
        if there.is_file() {
            c.arg("-R");
        }
        c.arg(&there);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(if there.is_file() {
            there.parent().unwrap_or(&s.root)
        } else {
            &there
        });
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| fail(500, format!("Couldn't open the file manager: {e}")))?;
    ok(json!({"ok": true}))
}

pub(super) async fn save_settings(State(s): State<Shared>, Json(body): Json<Value>) -> ApiResult {
    save_shared(&s.store, &body)?;
    s.push_settings();
    ok(json!({"ok": true}))
}

/// Saves the settings every review shares (the theme, the layout), from a review or from the
/// Launchpad, which has no review: each review sees the change within a second
/// (`watch_settings`).
///
/// # Errors
/// A body that isn't settings, or one that can't be saved.
pub fn save_shared(store: &Store, body: &Value) -> ApiResult {
    // User settings shared by every review: the theme and the panel layout.
    let keys: Vec<&str> = ["theme", "layout"]
        .into_iter()
        .filter(|k| body.get(k).is_some())
        .collect();
    if keys.is_empty()
        || keys
            .iter()
            .any(|k| !body[k].is_object() && !body[k].is_array())
    {
        return Err(fail(400, "invalid body"));
    }
    if body.to_string().len() > 64_000 {
        return Err(fail(413, "too large"));
    }
    // The theme's mode and names and the diff's layout are settings, in config.toml; the rest
    // (the theme's computed colours, panel widths) stays in the database.
    let mut pairs = conf::theme_patch(&body["theme"]);
    if let Some(style) = body["layout"].get("style").filter(|v| v.is_string()) {
        pairs.push(("diff.layout", style.clone()));
    }
    conf::set_all(ConfigFile::shared(), store, &pairs).map_err(|e| fail(400, e))?;
    for k in keys {
        let mut value = body[k].clone();
        // A tab sends only the layout it changed: what it leaves out stays as another tab saved it.
        if let (Value::Object(saved), Value::Object(changed)) = (store.setting(k), &value) {
            if k == "layout" {
                let mut merged = saved;
                merged.extend(changed.clone());
                value = Value::Object(merged);
            }
        }
        store.set_setting(k, &value).map_err(internal)?;
    }
    ok(json!({"ok": true}))
}

/// Checks the shared settings and config.toml once a second for a change made elsewhere (another
/// review, another nit, your editor), until the review closes.
pub fn watch_settings(s: Weak<AppState>) {
    tokio::spawn(async move {
        let Some(mut version) = s.upgrade().map(|s| s.store.data_version()) else {
            return;
        };
        let file = ConfigFile::shared();
        let mut read = file.generation();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        loop {
            tick.tick().await;
            let Some(s) = s.upgrade() else { return };
            file.refresh();
            let (now, now_read) = (s.store.data_version(), file.generation());
            if now_read != read {
                s.publish(&LiveEvent::Config);
                // Viewed files may be synced from now on.
                if s.visible.load(Ordering::SeqCst) > 0 {
                    super::marks::sync(&s, true);
                }
            }
            if now != version || now_read != read {
                (version, read) = (now, now_read);
                s.push_settings();
            }
        }
    });
}
