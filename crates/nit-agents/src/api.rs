//! nit's own AI engine: a model through its provider's API on a saved key, with no program to
//! install. nit runs the turn itself: nit's tools through the job's MCP endpoint (the same one
//! Claude Code and Codex call), and, for a pass that edits, two file tools whose every write is
//! asked through [`AgentEvent::Request`] as a CLI's would be. The provider is only the wire
//! ([`wire`], the one file that knows the library behind it).
//!
//! The key goes in the request's header and nowhere else: not in an event, an error or the
//! conversation.

pub mod wire;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot, watch};

use wire::{Ask, Call, Conversation, Piece, Reply, Stop, ToolSpec, Wire, WireError};
pub use wire::{Kind, Provider};

use crate::agent::{
    target_of, Access, AgentDriver, AgentError, AgentEvent, AgentSession, Auth, Decision, Failure,
    FailureClass, Item, ItemKind, Model, Outcome, Probe, Request, RequestId, SessionConfig, Status,
    Turn, Usage,
};

/// The most one answer may write, thinking included.
const MAX_TOKENS: u32 = 32_000;
/// The most model calls one turn makes before it stops.
const MOST_STEPS: usize = 150;
/// How often a request the provider turned away for load is tried again, and the longest wait.
const RETRIES: u32 = 3;
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// Conversations kept for a follow-up question, newest last.
const KEPT: usize = 16;

/// The model a provider is asked for: Settings' name, Anthropic's aliases for it, its own
/// default for Anthropic. `None` when the provider has no default nit can name.
#[must_use]
pub fn model_id(kind: Kind, name: Option<&str>) -> Option<String> {
    let name = name.map_or("", str::trim);
    match kind {
        Kind::Anthropic => Some(
            match name {
                "" | "default" | "opus" => "claude-opus-5-5",
                "sonnet" => "claude-sonnet-5-5",
                "haiku" => "claude-haiku-5-5",
                other => other,
            }
            .to_owned(),
        ),
        Kind::OpenAi | Kind::Compatible => {
            (!name.is_empty() && name != "default").then(|| name.to_owned())
        }
    }
}

/// How long a provider gets to list its models.
const MODELS_WAIT: Duration = Duration::from_secs(15);

/// The models a provider offers on this key, as it names them, asked of the provider itself:
/// Settings lists these, so a model that came out yesterday is there and one that was retired
/// is not. Anthropic gives a name beside each id and lists the newest first; `OpenAI`'s list, and
/// a server's that speaks its API, has ids alone, put newest first by when each was made.
///
/// # Errors
/// In words for the page: the provider didn't answer, or refused the key.
pub async fn models(provider: &Provider, http: &reqwest::Client) -> Result<Vec<Model>, String> {
    let url = format!("{}models", provider.base());
    let mut request = http.get(&url).timeout(MODELS_WAIT);
    request = match (provider.kind, &provider.key) {
        (Kind::Anthropic, Some(key)) => request
            .header("x-api-key", key)
            .header("anthropic-version", "2023-06-01")
            .query(&[("limit", "1000")]),
        (_, Some(key)) => request.bearer_auth(key),
        (_, None) => request,
    };
    let name = provider.name();
    let answer = request
        .send()
        .await
        .map_err(|_| format!("Couldn't reach {name} to list its models."))?;
    let status = answer.status();
    let body: Value = answer.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        // The provider's own words when it gives them ("invalid x-api-key"), never the key.
        let said = body["error"]["message"]
            .as_str()
            .unwrap_or("no reason given");
        return Err(format!("{name} didn't list its models ({status}): {said}"));
    }
    Ok(models_of(&body))
}

/// The models in a provider's answer: its `data`, each by `id`, with Anthropic's `display_name`
/// when there is one. A list that says when each was made (`created`) is put newest first.
fn models_of(body: &Value) -> Vec<Model> {
    let mut listed: Vec<(i64, Model)> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            let model = Model {
                id: id.to_owned(),
                name: m["display_name"].as_str().unwrap_or(id).to_owned(),
            };
            Some((m["created"].as_i64().unwrap_or(0), model))
        })
        .collect();
    // Stable: a list with no dates keeps the provider's own order.
    listed.sort_by_key(|(created, _)| std::cmp::Reverse(*created));
    listed.into_iter().map(|(_, model)| model).collect()
}

/// A conversation by id, for a follow-up question to go on with.
type Kept = Vec<(String, Conversation)>;

static CONVERSATIONS: LazyLock<Mutex<Kept>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn kept(id: &str) -> Option<Conversation> {
    let list = CONVERSATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    list.iter().find(|(k, _)| k == id).map(|(_, h)| h.clone())
}

fn keep(id: &str, history: Conversation) {
    let mut list = CONVERSATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    list.retain(|(k, _)| k != id);
    list.push((id.to_owned(), history));
    let over = list.len().saturating_sub(KEPT);
    list.drain(..over);
}

fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{now:x}{:x}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// nit's engine on one provider and key.
pub struct ApiDriver {
    provider: Provider,
    http: reqwest::Client,
}

impl ApiDriver {
    #[must_use]
    pub fn new(provider: Provider, http: reqwest::Client) -> Self {
        Self { provider, http }
    }
}

#[async_trait]
impl AgentDriver for ApiDriver {
    fn id(&self) -> &'static str {
        "nit"
    }

    fn name(&self) -> &'static str {
        "API key"
    }

    /// Nothing to install; whether it can run is whether a key is saved, which nit knows.
    async fn probe(&self) -> Probe {
        Probe {
            installed: true,
            version: None,
            auth: Auth::Unknown,
            models: Vec::new(),
            note: None,
        }
    }

    async fn open(&self, config: SessionConfig) -> Result<Box<dyn AgentSession>, AgentError> {
        let Some(model) = model_id(self.provider.kind, config.model.as_deref()) else {
            return Err(AgentError::Refused(
                "Name the model to ask for in Settings → AI.".into(),
            ));
        };
        let resumed = config
            .resume
            .as_deref()
            .and_then(|id| Some((id.to_owned(), kept(id)?)));
        let (id, history) = resumed.unwrap_or_else(|| (new_id(), Conversation::default()));
        let wire =
            Wire::new(self.provider.clone(), self.http.clone()).map_err(AgentError::Refused)?;
        let (tx, events) = mpsc::channel(512);
        Ok(Box::new(ApiSession {
            id,
            work: Arc::new(Work {
                wire,
                http: self.http.clone(),
                model,
                config,
                tx,
                pending: Mutex::new(HashMap::new()),
            }),
            history: Arc::new(tokio::sync::Mutex::new(history)),
            events,
            stop: None,
            task: None,
        }))
    }
}

/// What a turn works with, shared with the task that runs it.
struct Work {
    wire: Wire,
    /// For nit's own tools.
    http: reqwest::Client,
    model: String,
    config: SessionConfig,
    tx: mpsc::Sender<AgentEvent>,
    /// Edits waiting for nit's answer.
    pending: Mutex<HashMap<RequestId, oneshot::Sender<Decision>>>,
}

pub struct ApiSession {
    id: String,
    work: Arc<Work>,
    history: Arc<tokio::sync::Mutex<Conversation>>,
    events: mpsc::Receiver<AgentEvent>,
    stop: Option<watch::Sender<bool>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for ApiSession {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

#[async_trait]
impl AgentSession for ApiSession {
    async fn prompt(&mut self, turn: Turn) -> Result<(), AgentError> {
        if self.task.as_ref().is_some_and(|t| !t.is_finished()) {
            return Err(AgentError::Busy);
        }
        let (stop, stopped) = watch::channel(false);
        self.stop = Some(stop);
        let (work, history, id) = (
            Arc::clone(&self.work),
            Arc::clone(&self.history),
            self.id.clone(),
        );
        self.task = Some(tokio::spawn(async move {
            let mut history = history.lock().await;
            history.user(&turn.text);
            let outcome = run(&work, &mut history, stopped).await;
            keep(&id, history.clone());
            let _ = work.tx.send(AgentEvent::Done(outcome)).await;
        }));
        Ok(())
    }

    fn events(&mut self) -> &mut mpsc::Receiver<AgentEvent> {
        &mut self.events
    }

    async fn respond(&mut self, request: RequestId, decision: Decision) -> Result<(), AgentError> {
        let waiting = self
            .work
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&request);
        match waiting {
            Some(answer) => {
                let _ = answer.send(decision);
                Ok(())
            }
            None => Err(AgentError::UnknownRequest(request)),
        }
    }

    async fn interrupt(&mut self) -> Result<bool, AgentError> {
        let running = self.task.as_ref().is_some_and(|t| !t.is_finished());
        if let Some(stop) = &self.stop {
            stop.send_replace(true);
        }
        Ok(running)
    }

    fn native_id(&self) -> Option<&str> {
        Some(&self.id)
    }
}

fn outcome(status: Status, failure: Option<Failure>, structured: Option<Value>) -> Outcome {
    Outcome {
        status,
        failure,
        structured,
        reusable: true,
        cost_usd: None,
    }
}

fn failed(class: FailureClass, message: impl Into<String>) -> Outcome {
    outcome(
        Status::Failed,
        Some(Failure {
            class,
            message: message.into(),
            retryable: false,
        }),
        None,
    )
}

/// One turn: model calls and tool calls until the model ends it, it fails, or it is stopped.
async fn run(
    work: &Work,
    history: &mut Conversation,
    mut stopped: watch::Receiver<bool>,
) -> Outcome {
    let tools = match tools(work).await {
        Ok(tools) => tools,
        Err(e) => return failed(FailureClass::Transport, e),
    };
    for step in 0..MOST_STEPS {
        if *stopped.borrow() {
            return outcome(Status::Stopped, None, None);
        }
        let answer = match ask(work, history, &tools, step, &mut stopped).await {
            Ok(Some(answer)) => answer,
            Ok(None) => return outcome(Status::Stopped, None, None),
            Err(failure) => return outcome(Status::Failed, Some(failure), None),
        };
        history.answered(&answer);
        let _ = work
            .tx
            .send(AgentEvent::Usage(Usage {
                input_tokens: answer.input_tokens,
                output_tokens: answer.output_tokens,
                cache_read_tokens: answer.cache_read_tokens,
                cache_write_tokens: answer.cache_write_tokens,
            }))
            .await;
        match &answer.stop {
            Stop::Tools => {
                let mut results = Vec::new();
                for c in &answer.calls {
                    if *stopped.borrow() {
                        return outcome(Status::Stopped, None, None);
                    }
                    let (text, error) = call(work, c, &mut stopped).await;
                    results.push((c.id.clone(), text, error));
                }
                history.results(results);
            }
            Stop::Done => {
                return match &work.config.output {
                    None => outcome(Status::Done, None, None),
                    Some(_) => match serde_json::from_str::<Value>(answer.text.trim()) {
                        Ok(value) => outcome(Status::Done, None, Some(value)),
                        Err(_) => failed(
                            FailureClass::Invalid,
                            "The answer wasn't the JSON nit asked for.",
                        ),
                    },
                };
            }
            Stop::Cut => {
                return failed(
                    FailureClass::Invalid,
                    "The answer was cut off at the most it may write.",
                )
            }
            Stop::Refused => {
                return failed(FailureClass::Provider, "The model declined to answer this.")
            }
            Stop::Other(other) => {
                return failed(
                    FailureClass::Unknown,
                    format!("The model stopped for a reason nit doesn't know: {other}."),
                )
            }
        }
    }
    failed(
        FailureClass::Invalid,
        format!("Stopped after {MOST_STEPS} steps without an answer."),
    )
}

/// The two file tools a pass that edits gets: each write is asked of nit first.
fn edit_tools() -> Vec<ToolSpec> {
    let path = json!({"type": "string", "description": "The file, relative to the checkout"});
    vec![
        ToolSpec {
            name: "edit_file".into(),
            description: "Replace one exact occurrence of old_string with new_string in a file of the checkout. old_string must appear exactly once: include enough lines around it to make it unique.".into(),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": path,
                    "old_string": {"type": "string"},
                    "new_string": {"type": "string"}
                },
                "required": ["path", "old_string", "new_string"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "write_file".into(),
            description: "Write a whole file of the checkout, creating it if it doesn't exist.".into(),
            schema: json!({
                "type": "object",
                "properties": {"path": path, "content": {"type": "string"}},
                "required": ["path", "content"],
                "additionalProperties": false
            }),
        },
    ]
}

/// The tools the model gets: nit's (from the job's MCP endpoint, those it is allowed), and the
/// file tools when the pass edits.
async fn tools(work: &Work) -> Result<Vec<ToolSpec>, String> {
    let mut out = Vec::new();
    if let Some(server) = &work.config.tools {
        let listed = mcp(work, "tools/list", json!({})).await?;
        for tool in listed["tools"].as_array().into_iter().flatten() {
            let Some(name) = tool["name"].as_str() else {
                continue;
            };
            if !server.names.iter().any(|n| n == name) {
                continue;
            }
            out.push(ToolSpec {
                name: name.to_owned(),
                description: tool["description"].as_str().unwrap_or_default().to_owned(),
                schema: tool["inputSchema"].clone(),
            });
        }
    }
    if work.config.access == Access::Edit {
        out.extend(edit_tools());
    }
    Ok(out)
}

/// One JSON-RPC call to the job's MCP endpoint, answered as JSON or as one event.
async fn mcp(work: &Work, method: &str, params: Value) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let Some(server) = &work.config.tools else {
        return Err("no tools for this job".into());
    };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let response = work
        .http
        .post(&server.url)
        .bearer_auth(&server.token)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2025-06-18")
        .json(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
        .timeout(Duration::from_secs(180))
        .send()
        .await
        .map_err(|e| format!("nit's tools didn't answer: {}", e.without_url()))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|e| format!("nit's tools didn't answer: {}", e.without_url()))?;
    if !status.is_success() {
        return Err(format!("nit's tools answered {status}"));
    }
    // The answer itself, or the last event carrying it.
    let body = if text.trim_start().starts_with('{') {
        text
    } else {
        text.lines()
            .rev()
            .find_map(|l| l.strip_prefix("data:"))
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let reply: Value = serde_json::from_str(&body)
        .map_err(|_| "nit's tools answered out of protocol".to_owned())?;
    if let Some(error) = reply.get("error") {
        return Err(error["message"].as_str().unwrap_or("error").to_owned());
    }
    Ok(reply["result"].clone())
}

/// A tool call run: its result's text, and whether it failed. One whose input didn't parse is
/// never run.
async fn call(work: &Work, c: &Call, stopped: &mut watch::Receiver<bool>) -> (String, bool) {
    let Some(input) = &c.input else {
        return (
            "The tool input wasn't valid JSON. Call it again.".into(),
            true,
        );
    };
    let (id, name) = (c.id.as_str(), c.name.as_str());
    let edits = matches!(name, "edit_file" | "write_file");
    let kind = if edits {
        ItemKind::Edit {
            path: input["path"].as_str().unwrap_or_default().to_owned(),
        }
    } else {
        ItemKind::Tool {
            name: name.to_owned(),
            target: target_of(input),
        }
    };
    let item = |status| {
        AgentEvent::Item(Item {
            id: id.to_owned(),
            kind: kind.clone(),
            status,
            native: None,
        })
    };
    let _ = work.tx.send(item(Status::Running)).await;
    let (text, error) = if edits {
        edit(work, id, name, input, stopped).await
    } else {
        match mcp(
            work,
            "tools/call",
            json!({"name": name, "arguments": input}),
        )
        .await
        {
            Ok(r) => (
                r["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
                r["isError"] == true,
            ),
            Err(e) => (e, true),
        }
    };
    let status = if error { Status::Failed } else { Status::Done };
    let _ = work.tx.send(item(status)).await;
    (text, error)
}

/// An edit or a write, once nit has said yes to it.
async fn edit(
    work: &Work,
    id: &str,
    name: &str,
    input: &Value,
    stopped: &mut watch::Receiver<bool>,
) -> (String, bool) {
    let Some(rel) = input["path"].as_str() else {
        return ("No path given.".into(), true);
    };
    let path: PathBuf = if Path::new(rel).is_absolute() {
        PathBuf::from(rel)
    } else {
        work.config.cwd.join(rel)
    };
    let writes = name == "write_file";
    let (answer, decided) = oneshot::channel();
    work.pending
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id.to_owned(), answer);
    let asked = AgentEvent::Request(Request {
        id: id.to_owned(),
        action: if writes { "Write" } else { "Edit" }.to_owned(),
        resources: vec![path.display().to_string()],
    });
    if work.tx.send(asked).await.is_err() {
        return ("nit is gone.".into(), true);
    }
    let decision = tokio::select! {
        d = decided => d.unwrap_or(Decision::Reject),
        _ = stopped.changed() => Decision::Reject,
    };
    if decision == Decision::Reject {
        return (
            format!("nit refused to change {rel}: it is outside what this pass may change."),
            true,
        );
    }
    if writes {
        let content = input["content"].as_str().unwrap_or_default();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        return match std::fs::write(&path, content) {
            Ok(()) => (format!("Wrote {rel}."), false),
            Err(e) => (format!("Couldn't write {rel}: {e}"), true),
        };
    }
    let (old, new) = (
        input["old_string"].as_str().unwrap_or_default(),
        input["new_string"].as_str().unwrap_or_default(),
    );
    let Ok(text) = std::fs::read_to_string(&path) else {
        return (format!("Couldn't read {rel}."), true);
    };
    if old.is_empty() {
        return ("old_string is empty.".into(), true);
    }
    match text.matches(old).count() {
        0 => (format!("old_string isn't in {rel}."), true),
        1 => match std::fs::write(&path, text.replacen(old, new, 1)) {
            Ok(()) => (format!("Edited {rel}."), false),
            Err(e) => (format!("Couldn't write {rel}: {e}"), true),
        },
        n => (
            format!("old_string is in {rel} {n} times: include more lines around it."),
            true,
        ),
    }
}

/// Why the provider said no, in a class nit can act on.
fn refused(e: WireError) -> Failure {
    let class = match (e.status, e.code.as_deref()) {
        (Some(401 | 403), _) | (_, Some("authentication_error" | "permission_error")) => {
            FailureClass::Auth
        }
        (Some(429), _) | (_, Some("rate_limit_error")) => FailureClass::UsageLimit,
        (Some(400 | 404 | 413 | 422), _) | (_, Some("invalid_request_error")) => {
            FailureClass::Invalid
        }
        (Some(_), _) | (_, Some("overloaded_error" | "api_error")) => FailureClass::Provider,
        (None, _) => FailureClass::Transport,
    };
    let retryable = matches!(e.status, Some(429 | 500..=599))
        || matches!(e.code.as_deref(), Some("overloaded_error"));
    Failure {
        class,
        message: e.message,
        retryable,
    }
}

/// The next answer, streamed: its text to nit as it is written, tried again while the provider
/// is busy and nothing of it has been shown. `None` when it was stopped.
async fn ask(
    work: &Work,
    history: &Conversation,
    tools: &[ToolSpec],
    step: usize,
    stopped: &mut watch::Receiver<bool>,
) -> Result<Option<Reply>, Failure> {
    let request = Ask {
        model: &work.model,
        system: &work.config.instructions,
        tools,
        effort: work.config.effort,
        schema: work.config.output.as_ref(),
        max_tokens: MAX_TOKENS,
    };
    let item = format!("{}-{step}", new_id());
    let mut tries = 0;
    loop {
        let mut answering = tokio::select! {
            a = work.wire.ask(&request, history) => a,
            _ = stopped.changed() => return Ok(None),
        };
        let mut text = String::new();
        let failure = loop {
            let next = tokio::select! {
                n = answering.next() => n,
                _ = stopped.changed() => return Ok(None),
            };
            match next {
                Some(Ok(Piece::Text(more))) => {
                    text.push_str(&more);
                    let _ = work
                        .tx
                        .send(AgentEvent::Delta {
                            item: item.clone(),
                            text: more,
                        })
                        .await;
                }
                Some(Ok(Piece::End(reply))) => {
                    if !reply.text.is_empty() {
                        let _ = work.tx.send(text_item(&item, &reply.text)).await;
                    }
                    return Ok(Some(reply));
                }
                Some(Err(e)) => break (e.wait, refused(e)),
                None => {
                    break (
                        None,
                        Failure {
                            class: FailureClass::Transport,
                            message: "The answer broke off.".into(),
                            retryable: true,
                        },
                    )
                }
            }
        };
        let (wait, failure) = failure;
        let wait = wait.unwrap_or(Duration::from_secs(2u64.pow(tries + 1)));
        // Once text was shown, a second answer would repeat it: the failure stands.
        if !failure.retryable || !text.is_empty() || tries >= RETRIES || wait > LONGEST_WAIT {
            return Err(failure);
        }
        tries += 1;
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            _ = stopped.changed() => return Ok(None),
        }
    }
}

fn text_item(item: &str, text: &str) -> AgentEvent {
    AgentEvent::Item(Item {
        id: item.to_owned(),
        kind: ItemKind::Text(text.to_owned()),
        status: Status::Done,
        native: None,
    })
}

#[cfg(test)]
mod tests;
