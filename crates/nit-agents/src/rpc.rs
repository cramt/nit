//! JSON-RPC over an agent's lines, as the Codex app server and ACP agents both speak it: a call
//! is numbered, its answer comes back under that number, and everything else is the agent's own
//! to say. Each driver keeps its own reader for that; the calls and their answers are here.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};

use crate::agent::AgentError;
use crate::transport::TransportError;

/// How long a call waits for its answer.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Where a call's answer goes: the result, or the error the agent gave.
pub(crate) type Answer = oneshot::Sender<Result<Value, Value>>;
type Calls = Arc<Mutex<HashMap<u64, Answer>>>;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Maps of channels and ids: still sound after a panic elsewhere.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The calling side of one connection.
pub(crate) struct Rpc {
    pub out: mpsc::UnboundedSender<String>,
    next_id: AtomicU64,
    calls: Calls,
    /// Whether frames say `"jsonrpc": "2.0"`: ACP does, Codex's app server doesn't.
    versioned: bool,
    /// Who is on the other end, for the error when it doesn't answer.
    who: &'static str,
}

impl Rpc {
    pub fn new(out: mpsc::UnboundedSender<String>, versioned: bool, who: &'static str) -> Self {
        Self {
            out,
            next_id: AtomicU64::new(1),
            calls: Arc::default(),
            versioned,
            who,
        }
    }

    /// The calls waiting for an answer, for the reader that gives them theirs ([`settle`]).
    pub fn waiting(&self) -> Waiting {
        Waiting(Arc::clone(&self.calls))
    }

    pub fn send(&self, message: &Value) -> Result<(), AgentError> {
        self.out
            .send(message.to_string())
            .map_err(|_| AgentError::Transport(TransportError::Closed))
    }

    /// Sends a request and returns its id; the answer goes to `answer`, when one is given.
    pub fn request(
        &self,
        method: &str,
        params: &Value,
        answer: Option<Answer>,
    ) -> Result<u64, AgentError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if let Some(answer) = answer {
            lock(&self.calls).insert(id, answer);
        }
        let mut frame = json!({"id": id, "method": method, "params": params});
        if self.versioned {
            frame["jsonrpc"] = json!("2.0");
        }
        self.send(&frame)?;
        Ok(id)
    }

    /// The answer to a request: its result, or the error the agent gave.
    pub async fn ask(
        &self,
        method: &str,
        params: &Value,
    ) -> Result<Result<Value, Value>, AgentError> {
        let (tx, rx) = oneshot::channel();
        let id = self.request(method, params, Some(tx))?;
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(_)) => Err(AgentError::Transport(TransportError::Closed)),
            Err(_) => {
                lock(&self.calls).remove(&id);
                Err(AgentError::Protocol(format!(
                    "{} did not answer {method}",
                    self.who
                )))
            }
        }
    }

    /// The result of a request; an error the agent gave is the call's failure.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, AgentError> {
        self.ask(method, &params)
            .await?
            .map_err(|error| refused(method, &error))
    }
}

/// An error the agent answered a call with, in its own words.
pub(crate) fn refused(method: &str, error: &Value) -> AgentError {
    let why = error["message"].as_str().unwrap_or("failed");
    AgentError::Protocol(format!("{method}: {why}"))
}

/// The reader's side of the calls: it gives each answer to the call waiting for it.
pub(crate) struct Waiting(Calls);

impl Waiting {
    /// Gives an answer frame to the call waiting for it; `false` when none is.
    pub fn settle(&self, frame: &Value) -> bool {
        let waiting = frame["id"]
            .as_u64()
            .and_then(|id| lock(&self.0).remove(&id));
        let Some(waiting) = waiting else {
            return false;
        };
        let _ = waiting.send(match frame.get("error") {
            Some(error) => Err(error.clone()),
            None => Ok(frame["result"].clone()),
        });
        true
    }

    /// The agent went away: every call still waiting fails as closed.
    pub fn close(&self) {
        lock(&self.0).clear();
    }
}

/// The next frame the agent sent, skipping lines that aren't JSON. `Err` is why there are no
/// more: the agent went away.
pub(crate) async fn next_frame(
    inbound: &mut mpsc::UnboundedReceiver<Result<String, TransportError>>,
) -> Result<Value, String> {
    loop {
        match inbound.recv().await {
            Some(Ok(line)) => {
                if let Ok(frame) = serde_json::from_str(&line) {
                    return Ok(frame);
                }
            }
            Some(Err(e)) => return Err(e.to_string()),
            None => return Err(TransportError::Closed.to_string()),
        }
    }
}
