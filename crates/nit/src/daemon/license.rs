//! The licence, as the page shows and changes it, and the daily check that it still stands.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::Daemon;
use crate::server::fail;
use nit_app::term;

/// The licence as the page shows it: the edition and why, the key's last four characters and
/// product, this device's label, and where Buy goes. The key itself never leaves nit.
fn license_json(d: &Daemon) -> Value {
    use nit_app::license;
    let key = d
        .license
        .activation()
        .map(|a| json!({"last4": license::last4(&a.key), "product": a.product, "plan": a.plan}));
    json!({
        "edition": d.license.edition(),
        // The keychain hasn't answered (a system prompt is open): the edition above is not yet
        // known, and the page asks again.
        "keychainWaiting": nit_app::keychain::waiting(),
        "key": key,
        "device": license::device_label(),
        "buy": license::BUY,
    })
}

/// `license_json` off the async threads: its first keychain read can wait on a system prompt.
async fn license_reply(d: Arc<Daemon>) -> Response {
    match tokio::task::spawn_blocking(move || license_json(&d)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => fail(500, e.to_string()).into_response(),
    }
}

/// Which edition this nit is. `?check` asks Dodo about the key now, not at the next daily check:
/// Settings' Check again, so a subscription renewed a minute ago turns Pro back on at once.
pub(super) async fn license_status(
    State(d): State<Arc<Daemon>>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if query.contains_key("check") {
        d.license.validate(true).await;
    }
    license_reply(d).await
}

#[derive(Deserialize)]
pub(super) struct KeyBody {
    key: String,
}

/// Activates a key from Settings; Dodo's reason when it can't.
pub(super) async fn license_activate(
    State(d): State<Arc<Daemon>>,
    Json(body): Json<KeyBody>,
) -> Response {
    match d.license.activate(&body.key).await {
        Ok(_) => license_reply(d).await,
        Err(e) => fail(400, e.to_string()).into_response(),
    }
}

/// Frees this device's activation from Settings.
pub(super) async fn license_deactivate(State(d): State<Arc<Daemon>>) -> Response {
    match d.license.deactivate().await {
        Ok(()) => license_reply(d).await,
        Err(e) => fail(502, e).into_response(),
    }
}

/// Asks Dodo whether the licence key is still valid when the daemon starts and then each hour,
/// which `validate` turns into at most once a day. Without a key nothing is sent.
pub(super) async fn check_license(license: Arc<nit_app::license::License>) {
    // The first look at the keychain, where waiting on it blocks nothing else; it is cached after.
    let first = Arc::clone(&license);
    let _ = tokio::task::spawn_blocking(move || {
        let _ = first.activation();
        let _ = first.edition();
    })
    .await;
    let mut tick = tokio::time::interval(Duration::from_hours(1));
    loop {
        tick.tick().await;
        if license.validate(false).await == Some(false) {
            term::log(
                &format!(
                    "{} Your nit Pro key is no longer valid, so AI features are off",
                    term::color::yellow("!")
                ),
                &[],
            );
        }
    }
}
