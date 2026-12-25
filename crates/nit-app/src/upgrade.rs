//! The update offer and how an update is going, for every open page of every review: one
//! channel for the whole daemon, beside each review's own (`server::follow` listens to both).

use std::sync::{LazyLock, Mutex};

use tokio::sync::broadcast;

use crate::sync::lock;
use crate::types::LiveEvent;

static EVENTS: LazyLock<broadcast::Sender<String>> = LazyLock::new(|| broadcast::channel(64).0);
/// What a page that connects now should hear first: the offer, or the update in progress.
static CURRENT: Mutex<Option<String>> = Mutex::new(None);

/// Tells every open page; `keep` makes it what pages connecting later hear too.
pub fn publish(event: &LiveEvent, keep: bool) {
    let Ok(line) = serde_json::to_string(event) else {
        return;
    };
    if keep {
        *lock(&CURRENT) = Some(line.clone());
    }
    // No page open is fine: nobody to tell.
    let _ = EVENTS.send(line);
}

/// Makes `event` what pages connecting later hear first, without telling the open ones.
pub fn remember(event: &LiveEvent) {
    if let Ok(line) = serde_json::to_string(event) {
        *lock(&CURRENT) = Some(line);
    }
}

/// What a page connecting now should hear first, and everything after.
pub fn listen() -> (Option<String>, broadcast::Receiver<String>) {
    (lock(&CURRENT).clone(), EVENTS.subscribe())
}
