//! A page's live connection: what the agent, the working tree and the settings do, as it happens,
//! and the answers to what the page asks over it.
//!
//! The page's questions about its review come here, not each as a request: a browser sends six
//! requests at once to one address, shared by every tab, so a few slow answers (what a big change
//! can break) held up everything else. Here each is answered as soon as it is ready, and one the
//! page no longer wants is dropped.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Request, State};
use axum::http::header;
use axum::response::Response;
use axum::Router;
use futures_util::FutureExt;
use serde::Deserialize;
use tokio::sync::{broadcast, mpsc};
use tokio::task::{AbortHandle, JoinSet};
use tower::ServiceExt;

use super::state::Shared;
use nit_app::sync::lock;
use nit_app::types::LiveEvent;

/// A page's live connection: what already happened in the current agent run, then everything as
/// it happens.
pub(super) async fn live(State(s): State<Shared>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| follow(s, socket))
}

/// What a page says over its connection.
#[derive(Deserialize)]
#[serde(untagged)]
enum Said {
    /// It is visible, or hidden.
    Visible { visible: bool },
    /// The comments being written in it, all of them: your coding agent isn't handed those.
    Writing { writing: Vec<String> },
    /// It asks what a GET of `get` (a path under the review, `/api/…`) would answer.
    Ask { ask: u64, get: String },
    /// It no longer wants the answer to an earlier question.
    Drop { drop: u64 },
}

/// A page's questions being answered. Dropped with the connection, they stop.
struct Questions {
    router: Router,
    running: JoinSet<()>,
    by_id: HashMap<u64, AbortHandle>,
    answers: mpsc::UnboundedSender<(u64, String)>,
}

impl Questions {
    fn ask(&mut self, id: u64, get: String) {
        let (router, answers) = (self.router.clone(), self.answers.clone());
        let task = self.running.spawn(async move {
            // A question that broke nit's reading is answered too: the page would wait for good.
            let answer = std::panic::AssertUnwindSafe(answer(router, id, &get))
                .catch_unwind()
                .await
                .unwrap_or_else(|_| refused(id, 500, "Something went wrong in nit."));
            // The connection closed: nobody to tell.
            let _ = answers.send((id, answer));
        });
        self.by_id.insert(id, task);
    }

    fn drop(&mut self, id: u64) {
        if let Some(task) = self.by_id.remove(&id) {
            task.abort();
        }
    }

    /// Lets go of what ended, so a page open all day doesn't pile them up.
    fn ended(&mut self, id: u64) {
        self.by_id.remove(&id);
        while self.running.try_join_next().is_some() {}
    }
}

/// A question's answer as the page reads it.
fn said(id: u64, status: u16, body: &str) -> String {
    format!(r#"{{"type":"answer","ask":{id},"status":{status},"body":{body}}}"#)
}

fn refused(id: u64, status: u16, why: &str) -> String {
    said(id, status, &serde_json::json!({ "error": why }).to_string())
}

/// What `get` answers. The body is the route's own JSON, passed on as it is.
async fn answer(router: Router, id: u64, get: &str) -> String {
    let refused = |status, why: &str| refused(id, status, why);
    if !get.starts_with("/api/") {
        return refused(400, "Only the review's own questions are answered here.");
    }
    let Ok(request) = Request::get(get).body(axum::body::Body::empty()) else {
        return refused(400, "bad path");
    };
    let path = get.split('?').next().unwrap_or(get);
    let response = super::timed(path, router.oneshot(request)).await;
    let Ok(response) = response;
    let status = response.status().as_u16();
    let json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|t| t.as_bytes().starts_with(b"application/json"));
    if !json {
        return refused(415, "That isn't answered as JSON.");
    }
    match axum::body::to_bytes(response.into_body(), usize::MAX).await {
        Ok(body) => said(id, status, &String::from_utf8_lossy(&body)),
        Err(e) => refused(500, &e.to_string()),
    }
}

/// Counts a connected page, whether it is visible and what is being written in it, for as long as
/// it is held.
struct Connected {
    review: Shared,
    visible: bool,
    page: u64,
}

impl Connected {
    /// The page said it is visible or hidden (`{"visible": …}`).
    fn set_visible(&mut self, visible: bool) {
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.review.visible.fetch_add(1, Ordering::SeqCst);
        } else {
            self.review.visible.fetch_sub(1, Ordering::SeqCst);
        }
        crate::watch::on_visibility(&self.review);
    }
}

impl Drop for Connected {
    fn drop(&mut self) {
        self.set_visible(false);
        lock(&self.review.desk)
            .writing
            .left(self.page, Instant::now());
        self.review.sockets.fetch_sub(1, Ordering::SeqCst);
        *lock(&self.review.last_used) = Instant::now();
    }
}

pub(super) async fn follow(s: Shared, mut socket: WebSocket) {
    s.sockets.fetch_add(1, Ordering::SeqCst);
    let mut connected = Connected {
        review: Arc::clone(&s),
        visible: false,
        page: lock(&s.desk).writing.page(),
    };
    // A page counts as visible until it says otherwise.
    connected.set_visible(true);
    let mut events = s.live.subscribe();
    let mut stopping = s.stopping.subscribe();
    // Closed between this request finding the review and getting here (it was idle, or
    // refreshed): nothing will ever be said on it, and `changed` below only hears a stop that
    // comes later. Closing makes the page connect again, to the review as it is opened next.
    if *stopping.borrow() {
        return;
    }
    let (offer, mut updates) = nit_app::upgrade::listen();
    let hello = LiveEvent::Hello {
        version: crate::app::VERSION.to_owned(),
        build: crate::daemon::build(),
    };
    let first = std::iter::once(hello)
        .chain(s.agent.replay())
        .filter_map(|e| serde_json::to_string(&e).ok())
        .chain(offer);
    for line in first {
        if socket.send(Message::Text(line.into())).await.is_err() {
            return;
        }
    }
    let (answers, mut answered) = mpsc::unbounded_channel();
    let mut questions = Questions {
        router: super::router(Arc::clone(&s)),
        running: JoinSet::new(),
        by_id: HashMap::new(),
        answers,
    };
    let mut ping = tokio::time::interval(Duration::from_secs(20));
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(line) => if socket.send(Message::Text(line.into())).await.is_err() { return },
                // A page that fell behind has lost events, perhaps a job's end: closing makes it
                // reconnect and hear the current run replayed.
                Err(broadcast::error::RecvError::Lagged(_) | broadcast::error::RecvError::Closed) => return,
            },
            update = updates.recv() => match update {
                Ok(line) => if socket.send(Message::Text(line.into())).await.is_err() { return },
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            },
            _ = stopping.changed() => return,
            Some((id, answer)) = answered.recv() => {
                questions.ended(id);
                if socket.send(Message::Text(answer.into())).await.is_err() { return }
            }
            // Anything the page isn't known to say is ignored, and a close ends the connection.
            message = socket.recv() => match message {
                Some(Ok(Message::Text(text))) => {
                    match serde_json::from_str(&text) {
                        Ok(Said::Visible { visible }) => connected.set_visible(visible),
                        Ok(Said::Writing { writing }) => lock(&s.desk).writing.says(connected.page, writing),
                        Ok(Said::Ask { ask, get }) => questions.ask(ask, get),
                        Ok(Said::Drop { drop }) => questions.drop(drop),
                        Err(_) => {}
                    }
                }
                Some(Ok(_)) => {}
                _ => return,
            },
            _ = ping.tick() => if socket.send(Message::Ping(Vec::new().into())).await.is_err() { return },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;

    #[tokio::test]
    async fn a_question_is_answered_with_what_its_route_says() {
        let router = Router::new()
            .route("/api/a", get(|| async { axum::Json([1, 2]) }))
            .route("/api/no", get(|| async { super::super::fail(404, "none") }))
            .route("/api/text", get(|| async { "plain" }));
        let ask = |path: &'static str| {
            let router = router.clone();
            async move {
                serde_json::from_str::<serde_json::Value>(&answer(router, 7, path).await).unwrap()
            }
        };
        assert_eq!(
            ask("/api/a?x=1").await,
            serde_json::json!({"type": "answer", "ask": 7, "status": 200, "body": [1, 2]})
        );
        assert_eq!(ask("/api/no").await["body"]["error"], "none");
        assert_eq!(ask("/api/text").await["status"], 415);
        assert_eq!(ask("/mcp/x").await["status"], 400);
    }

    #[test]
    fn what_a_page_says_is_told_apart() {
        let said = |text: &str| serde_json::from_str::<Said>(text);
        assert!(matches!(
            said(r#"{"visible":true}"#),
            Ok(Said::Visible { visible: true })
        ));
        assert!(matches!(
            said(r#"{"ask":3,"get":"/api/a"}"#),
            Ok(Said::Ask { ask: 3, .. })
        ));
        assert!(matches!(
            said(r#"{"writing":["c_1"]}"#),
            Ok(Said::Writing { writing }) if writing == ["c_1"]
        ));
        assert!(matches!(said(r#"{"drop":3}"#), Ok(Said::Drop { drop: 3 })));
        assert!(said(r#"{"other":1}"#).is_err());
    }
}
