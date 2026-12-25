//! Any agent that speaks the Agent Client Protocol (agentclientprotocol.com): JSON-RPC over the
//! agent's stdin and stdout, one process per session. nit is the client. It offers the agent
//! no file system and no terminal of its own: the agent works in the session's folder with its
//! own tools and asks before it acts. Only protocol version 1 is spoken here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::agent::{
    target_of, Access, AgentDriver, AgentError, AgentEvent, AgentSession, Auth, Decision, Failure,
    FailureClass, Item, ItemKind, Outcome, Probe, Request, RequestId, SessionConfig, Status, Turn,
};
use crate::rpc::{lock, next_frame, refused, Rpc, Waiting};
use crate::transport::{wire, ChildTransport, Launch, Spawner, TransportError};

/// What ACP answers a method it doesn't have.
const NO_METHOD: i64 = -32601;
/// What ACP answers when the agent wants a sign-in first.
const AUTH_REQUIRED: i64 = -32000;

pub struct AcpDriver {
    id: &'static str,
    name: &'static str,
    /// The agent's command: `opencode acp`, `agy acp`.
    program: String,
    args: Vec<String>,
    spawn: Spawner,
    /// What to set on each session, by the choice's category: (`model`, `gpt-5`).
    wanted: Vec<(String, String)>,
}

/// The category of the choice that is the agent's model, in ACP's words.
pub const MODEL: &str = "model";
/// The category of the choice that is how hard the agent thinks.
pub const THOUGHT: &str = "thought_level";

/// Something an agent lets a session choose between (ACP's session config options): its
/// model, how hard it thinks. Only lists are read; a switch nit never shows is left as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    /// The agent's id for it, which setting it names.
    pub id: String,
    pub name: String,
    /// What kind of choice it is, when the agent says: [`MODEL`], [`THOUGHT`].
    pub category: Option<String>,
    /// The value in use until another is set.
    pub current: String,
    /// What can be chosen, in the agent's order.
    pub values: Vec<ChoiceValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChoiceValue {
    pub value: String,
    pub name: String,
}

/// The choices in the answer to `session/new` or `session/load`.
fn choices_of(result: &Value) -> Vec<Choice> {
    let text = |v: &Value, key: &str| v[key].as_str().map(str::to_owned);
    let listed = result["configOptions"].as_array();
    let choices = listed.into_iter().flatten().filter_map(|option| {
        if option["type"] != "select" {
            return None;
        }
        let values = option["options"]
            .as_array()
            .into_iter()
            .flatten()
            // A group holds its values under a heading: nit lists them flat, in order.
            .flat_map(|v| match v["options"].as_array() {
                Some(grouped) => grouped.iter().collect(),
                None => vec![v],
            })
            .filter_map(|v| {
                Some(ChoiceValue {
                    value: text(v, "value")?,
                    name: text(v, "name")?,
                })
            })
            .collect();
        Some(Choice {
            id: text(option, "id")?,
            name: text(option, "name")?,
            category: text(option, "category"),
            current: text(option, "currentValue")?,
            values,
        })
    });
    choices.collect()
}

impl AcpDriver {
    #[must_use]
    pub fn new(id: &'static str, name: &'static str, command: &[String]) -> Self {
        Self::with_spawner(id, name, command, ChildTransport::spawner())
    }

    /// A driver whose agent is whatever `spawn` returns: a recorded transcript, in tests.
    #[must_use]
    pub fn with_spawner(
        id: &'static str,
        name: &'static str,
        command: &[String],
        spawn: Spawner,
    ) -> Self {
        Self {
            id,
            name,
            program: command.first().cloned().unwrap_or_default(),
            args: command.get(1..).unwrap_or_default().to_vec(),
            spawn,
            wanted: Vec::new(),
        }
    }

    /// Sets these on every session it opens, each by its choice's category and value:
    /// (`model`, `gpt-5`). An agent that offers no choice of that category keeps its own.
    #[must_use]
    pub fn with_choices(mut self, wanted: Vec<(String, String)>) -> Self {
        self.wanted = wanted;
        self
    }

    /// What this agent lets a session choose between, read from a session opened in `cwd` and
    /// closed again with nothing asked of it.
    ///
    /// # Errors
    /// When the agent can't be started or signed in, or opens no session.
    pub async fn choices(&self, cwd: &std::path::Path) -> Result<Vec<Choice>, AgentError> {
        let agent = self.connect(Some(cwd)).await?;
        let made = agent
            .session("session/new", json!({"cwd": cwd, "mcpServers": []}))
            .await?;
        Ok(choices_of(&made))
    }

    /// Sets what was asked for ([`Self::with_choices`]) on a session, where it differs from
    /// what the agent already uses.
    async fn choose(
        &self,
        agent: &Connection,
        session: &str,
        offered: &[Choice],
    ) -> Result<(), AgentError> {
        for (category, value) in &self.wanted {
            let of_category = |c: &&Choice| c.category.as_deref() == Some(category.as_str());
            let Some(choice) = offered.iter().find(of_category) else {
                continue;
            };
            if choice.current == *value {
                continue;
            }
            // Asked for by name in Settings: a value the agent no longer has is said, not skipped.
            if !choice.values.iter().any(|v| v.value == *value) {
                return Err(AgentError::Refused(format!(
                    "The agent has no {} called {value}: choose again in Settings → AI",
                    choice.name.to_lowercase()
                )));
            }
            let set = json!({"sessionId": session, "configId": choice.id, "value": value});
            agent
                .rpc
                .ask("session/set_config_option", &set)
                .await?
                .map_err(|error| refused("session/set_config_option", &error))?;
        }
        Ok(())
    }

    async fn connect(&self, cwd: Option<&std::path::Path>) -> Result<Connection, AgentError> {
        let launch = Launch {
            program: self.program.clone(),
            args: self.args.clone(),
            cwd: cwd.map(std::path::Path::to_path_buf),
            env: crate::transport::provider_env(),
        };
        Connection::start((self.spawn)(&launch)?).await
    }
}

#[async_trait]
impl AgentDriver for AcpDriver {
    fn id(&self) -> &'static str {
        self.id
    }

    fn name(&self) -> &'static str {
        self.name
    }

    async fn probe(&self) -> Probe {
        match self.connect(None).await {
            Ok(agent) => Probe {
                installed: true,
                version: agent.hello["agentInfo"]["version"]
                    .as_str()
                    .map(str::to_owned),
                // An ACP agent says whether it is signed in only when a session is asked for.
                auth: Auth::Unknown,
                models: Vec::new(),
                note: None,
            },
            Err(AgentError::Transport(e @ TransportError::NotInstalled { .. })) => {
                Probe::missing(e.to_string())
            }
            Err(e) => Probe {
                installed: true,
                version: None,
                auth: Auth::Unknown,
                models: Vec::new(),
                note: Some(e.to_string()),
            },
        }
    }

    async fn open(&self, config: SessionConfig) -> Result<Box<dyn AgentSession>, AgentError> {
        let agent = self.connect(Some(&config.cwd)).await?;
        let capabilities = &agent.hello["agentCapabilities"];
        // nit's tools are reached over HTTP; an agent that can't is left with its own.
        let servers = match &config.tools {
            Some(tools) if capabilities["mcpCapabilities"]["http"] == true => json!([{
                "type": "http",
                "name": "nit",
                "url": tools.url,
                "headers": [{"name": "Authorization", "value": format!("Bearer {}", tools.token)}],
            }]),
            _ => json!([]),
        };
        let mut params = json!({"cwd": config.cwd, "mcpServers": servers});
        let resumed = config
            .resume
            .as_ref()
            .filter(|_| capabilities["loadSession"] == true);
        let (session, opened) = if let Some(id) = resumed {
            params["sessionId"] = json!(id);
            // The agent replays the conversation as updates while it loads: nit has it already.
            (id.clone(), agent.session("session/load", params).await?)
        } else {
            let made = agent.session("session/new", params).await?;
            let id = made["sessionId"]
                .as_str()
                .ok_or_else(|| AgentError::Protocol("session/new returned no session id".into()))?
                .to_owned();
            (id, made)
        };
        let offered = choices_of(&opened);
        self.choose(&agent, &session, &offered).await?;
        let read_only = config.access == Access::ReadOnly;
        // In the agent's own read-only mode it never tries; without one, a turn that tries fails.
        let watch = read_only && !read_only_mode(&agent, &session, &opened, &offered).await?;
        let (events_tx, events) = mpsc::channel(256);
        let reader = Reader {
            state: Arc::clone(&agent.state),
            out: agent.rpc.out.downgrade(),
            events: events_tx,
            read_only,
            cwd: config.cwd.clone(),
            unreadable: config.unreadable.clone(),
            watch: watch.then(|| session.clone()),
            tried: None,
            structured: config.output.is_some(),
            message: None,
            tools: HashMap::new(),
            last_text: String::new(),
            cost_usd: None,
        };
        let frames = agent.take_frames();
        tokio::spawn(reader.run(frames));
        Ok(Box::new(AcpSession {
            agent,
            session,
            // A resumed conversation has its instructions already.
            first: resumed.is_none(),
            config,
            events,
        }))
    }
}

#[derive(Default)]
struct State {
    /// The id of the running turn's `session/prompt`: its answer ends the turn.
    turn: Option<u64>,
    /// Permission requests waiting for `respond`: the JSON-RPC id to answer, and the options.
    pending: HashMap<RequestId, (Value, Value)>,
}

/// One running agent, after `initialize`.
struct Connection {
    rpc: Rpc,
    state: Arc<Mutex<State>>,
    /// What isn't an answer to a call, until a session's reader takes it.
    frames: Mutex<Option<mpsc::UnboundedReceiver<Value>>>,
    hello: Value,
}

impl Connection {
    async fn start(transport: Box<dyn crate::transport::Transport>) -> Result<Self, AgentError> {
        let wire = wire(transport);
        let state: Arc<Mutex<State>> = Arc::default();
        let (frames_tx, frames) = mpsc::unbounded_channel();
        let rpc = Rpc::new(wire.out, true, "the agent");
        tokio::spawn(route(
            wire.inbound,
            rpc.waiting(),
            Arc::clone(&state),
            frames_tx,
        ));
        let mut agent = Self {
            rpc,
            state,
            frames: Mutex::new(Some(frames)),
            hello: Value::Null,
        };
        agent.hello = agent
            .rpc
            .call(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
                    "clientInfo": {"name": "nit", "title": "nit", "version": env!("CARGO_PKG_VERSION")},
                }),
            )
            .await?;
        Ok(agent)
    }

    fn take_frames(&self) -> mpsc::UnboundedReceiver<Value> {
        let taken = self
            .frames
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // Taken once, by the one session a connection serves.
        taken.unwrap_or_else(|| mpsc::unbounded_channel().1)
    }

    /// `session/new` or `session/load`. An agent that wants a sign-in first is signed in with
    /// the first way it offers that needs no terminal (its saved login, usually), once.
    async fn session(&self, method: &str, params: Value) -> Result<Value, AgentError> {
        match self.rpc.ask(method, &params).await? {
            Err(error) if error["code"] == AUTH_REQUIRED => {}
            answered => return answered.map_err(|error| refused(method, &error)),
        }
        // In the agent's own words: it knows why (no saved login, an account it won't take).
        let signed_out = |error: &Value| {
            let why = error["message"].as_str().unwrap_or("it gave no reason");
            AgentError::Refused(format!("The agent couldn't sign in: {why}"))
        };
        let ways = self.hello["authMethods"].as_array();
        let Some(way) = ways
            .into_iter()
            .flatten()
            .find(|way| way["type"] != "terminal")
            .and_then(|way| way["id"].as_str())
        else {
            return Err(AgentError::Refused(
                "The agent isn't signed in: sign in with its own command, then try again".into(),
            ));
        };
        self.rpc
            .ask("authenticate", &json!({"methodId": way}))
            .await?
            .map_err(|error| signed_out(&error))?;
        self.rpc
            .ask(method, &params)
            .await?
            .map_err(|error| signed_out(&error))
    }
}

/// Answers go to the call waiting for them; everything else, and the answer that ends a turn,
/// goes to the session's reader. When the agent goes away the reader hears it once.
async fn route(
    mut inbound: mpsc::UnboundedReceiver<Result<String, TransportError>>,
    calls: Waiting,
    state: Arc<Mutex<State>>,
    frames: mpsc::UnboundedSender<Value>,
) {
    let lost = loop {
        let frame = match next_frame(&mut inbound).await {
            Ok(frame) => frame,
            Err(lost) => break lost,
        };
        if frame.get("method").is_some() {
            // Decided as it arrives: what a conversation replays while it loads, before any
            // turn, is history nit has already.
            let replayed = frame["method"] == "session/update" && lock(&state).turn.is_none();
            if !replayed {
                let _ = frames.send(frame);
            }
            continue;
        }
        let id = frame["id"].as_u64();
        if !calls.settle(&frame) && id.is_some() && id == lock(&state).turn {
            let _ = frames.send(json!({"method": "nit/turn", "params": frame}));
        }
    };
    calls.close();
    let _ = frames.send(json!({"method": "nit/lost", "params": {"message": lost}}));
}

struct AcpSession {
    agent: Connection,
    session: String,
    first: bool,
    config: SessionConfig,
    events: mpsc::Receiver<AgentEvent>,
}

#[async_trait]
impl AgentSession for AcpSession {
    async fn prompt(&mut self, turn: Turn) -> Result<(), AgentError> {
        if lock(&self.agent.state).turn.is_some() {
            return Err(AgentError::Busy);
        }
        let mut text = turn.text;
        if std::mem::take(&mut self.first) {
            // ACP has no place for instructions every agent honours: they lead the first turn.
            let mut lead = self.config.instructions.clone();
            if let Some(schema) = &self.config.output {
                lead.push_str("\n\nAnswer with one JSON value that matches this JSON Schema, and nothing else:\n");
                lead.push_str(&schema.to_string());
            }
            if !lead.trim().is_empty() {
                text = format!("{lead}\n\n{text}");
            }
        }
        let params = json!({"sessionId": self.session, "prompt": [{"type": "text", "text": text}]});
        // Held across the send, so the answer can't arrive before its id is known.
        let mut state = lock(&self.agent.state);
        state.turn = Some(self.agent.rpc.request("session/prompt", &params, None)?);
        Ok(())
    }

    fn events(&mut self) -> &mut mpsc::Receiver<AgentEvent> {
        &mut self.events
    }

    async fn respond(&mut self, request: RequestId, decision: Decision) -> Result<(), AgentError> {
        let Some((id, options)) = lock(&self.agent.state).pending.remove(&request) else {
            return Err(AgentError::UnknownRequest(request));
        };
        self.agent
            .rpc
            .send(&answer_permission(&id, &options, decision))
    }

    async fn interrupt(&mut self) -> Result<bool, AgentError> {
        let (running, waiting) = {
            let mut state = lock(&self.agent.state);
            (state.turn.is_some(), std::mem::take(&mut state.pending))
        };
        if !running {
            return Ok(false);
        }
        // A cancelled turn's open questions are answered as cancelled, as ACP asks.
        for (id, _) in waiting.into_values() {
            self.agent
                .rpc.send(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}}))?;
        }
        self.agent.rpc.send(
            &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": self.session}}),
        )?;
        Ok(true)
    }

    fn native_id(&self) -> Option<&str> {
        Some(&self.session)
    }
}

/// The answer to a permission request: the agent's own option of the kind the decision means.
fn answer_permission(id: &Value, options: &Value, decision: Decision) -> Value {
    let wanted: &[&str] = match decision {
        Decision::Once => &["allow_once", "allow_always"],
        Decision::Always => &["allow_always", "allow_once"],
        Decision::Reject => &["reject_once", "reject_always"],
    };
    let option = wanted.iter().find_map(|kind| {
        let options = options.as_array()?;
        options.iter().find(|o| o["kind"] == *kind)?["optionId"].as_str()
    });
    let outcome = match option {
        Some(option) => json!({"outcome": "selected", "optionId": option}),
        // Nothing the agent offered means this: the action doesn't happen.
        None => json!({"outcome": "cancelled"}),
    };
    json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}})
}

/// Turns the agent's frames into nit's events.
struct Reader {
    state: Arc<Mutex<State>>,
    /// Weak, so the session dropping its connection is what stops the agent.
    out: mpsc::WeakUnboundedSender<String>,
    events: mpsc::Sender<AgentEvent>,
    read_only: bool,
    cwd: std::path::PathBuf,
    /// What the session keeps unreadable: a request to touch it is refused.
    unreadable: Vec<String>,
    /// The session, when a read-only turn must be stopped as soon as the agent tries a change.
    watch: Option<String>,
    /// The change a read-only turn tried, which fails it.
    tried: Option<String>,
    structured: bool,
    /// The message being streamed: its item id, whether it is a thought, and its text so far.
    message: Option<(String, bool, String)>,
    /// Tool calls seen, by id: ACP sends only what changed.
    tools: HashMap<String, Item>,
    /// The turn's last message: the answer, when a structured one was asked for.
    last_text: String,
    cost_usd: Option<f64>,
}

impl Reader {
    async fn run(mut self, mut frames: mpsc::UnboundedReceiver<Value>) {
        let mut messages = 0_u64;
        while let Some(frame) = frames.recv().await {
            let params = &frame["params"];
            let events = match frame["method"].as_str().unwrap_or_default() {
                "session/update" => self.update(&params["update"], &mut messages),
                "session/request_permission" => self.permission(&frame["id"], params),
                "nit/turn" => self.done(params),
                "nit/lost" => self.lost(params["message"].as_str().unwrap_or("closed")),
                _ => {
                    // nit offers no file system and no terminal: a request for one is refused.
                    if !frame["id"].is_null() {
                        self.send(&json!({"jsonrpc": "2.0", "id": frame["id"], "error": {"code": NO_METHOD, "message": "nit doesn't offer this"}}));
                    }
                    Vec::new()
                }
            };
            for event in events {
                if self.events.send(event).await.is_err() {
                    return;
                }
            }
        }
    }

    /// An answer to the agent, while the session is still there to want one.
    fn send(&self, message: &Value) {
        if let Some(out) = self.out.upgrade() {
            let _ = out.send(message.to_string());
        }
    }

    /// The streamed message as a finished item, if one was being streamed.
    fn close_message(&mut self) -> Option<AgentEvent> {
        let (id, thought, text) = self.message.take()?;
        if !thought {
            self.last_text.clone_from(&text);
        }
        let kind = if thought {
            ItemKind::Reasoning(text)
        } else {
            ItemKind::Text(text)
        };
        Some(AgentEvent::Item(Item {
            id,
            kind,
            status: Status::Done,
            native: None,
        }))
    }

    fn update(&mut self, update: &Value, messages: &mut u64) -> Vec<AgentEvent> {
        // What arrived after the turn's answer, read once its end is told, belongs to no turn.
        if lock(&self.state).turn.is_none() {
            return Vec::new();
        }
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            kind @ ("agent_message_chunk" | "agent_thought_chunk") => {
                let Some(text) = update["content"]["text"].as_str() else {
                    return Vec::new();
                };
                let thought = kind == "agent_thought_chunk";
                let mut events = Vec::new();
                if self.message.as_ref().is_some_and(|(_, t, _)| *t != thought) {
                    events.extend(self.close_message());
                }
                let (id, _, so_far) = self.message.get_or_insert_with(|| {
                    *messages += 1;
                    (format!("message-{messages}"), thought, String::new())
                });
                so_far.push_str(text);
                events.push(AgentEvent::Delta {
                    item: id.clone(),
                    text: text.to_owned(),
                });
                events
            }
            "tool_call" | "tool_call_update" => {
                self.stop_a_change(update);
                let mut events: Vec<_> = self.close_message().into_iter().collect();
                events.extend(self.tool(update).map(AgentEvent::Item));
                events
            }
            "usage_update" if update["cost"]["currency"] == "USD" => {
                self.cost_usd = update["cost"]["amount"].as_f64();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Cancels the turn the first time a read-only session's agent starts a change.
    fn stop_a_change(&mut self, update: &Value) {
        let Some(session) = &self.watch else {
            return;
        };
        if self.tried.is_some() || !changes(update) {
            return;
        }
        let what = update["title"].as_str().unwrap_or("a change");
        self.tried = Some(what.to_owned());
        let cancel =
            json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}});
        self.send(&cancel);
    }

    /// A tool call as it stands after this update.
    fn tool(&mut self, update: &Value) -> Option<Item> {
        let id = update["toolCallId"].as_str()?;
        let status = match update["status"].as_str() {
            Some("completed") => Some(Status::Done),
            Some("failed") => Some(Status::Failed),
            Some(_) => Some(Status::Running),
            None => None,
        };
        let path = update["locations"][0]["path"].as_str();
        let kind = match (update["kind"].as_str(), path, update["title"].as_str()) {
            (Some("edit" | "delete" | "move"), Some(path), _) => Some(ItemKind::Edit {
                path: path.to_owned(),
            }),
            (_, _, Some(title)) => Some(ItemKind::Tool {
                name: title.to_owned(),
                target: path.map_or_else(|| target_of(&update["rawInput"]), str::to_owned),
            }),
            _ => None,
        };
        let item = self.tools.entry(id.to_owned()).or_insert_with(|| Item {
            id: id.to_owned(),
            kind: ItemKind::Tool {
                name: "tool".into(),
                target: String::new(),
            },
            status: Status::Running,
            native: None,
        });
        if let Some(kind) = kind {
            item.kind = kind;
        }
        if let Some(status) = status {
            item.status = status;
        }
        Some(item.clone())
    }

    fn permission(&mut self, id: &Value, params: &Value) -> Vec<AgentEvent> {
        let call = &params["toolCall"];
        let resources: Vec<String> = call["locations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l["path"].as_str().map(str::to_owned))
            .collect();
        let kept = |path: &String| {
            let path = std::path::Path::new(path);
            let inside = path.strip_prefix(&self.cwd).unwrap_or(path);
            let inside = inside.to_string_lossy();
            let inside = inside.trim_start_matches("./");
            self.unreadable.iter().any(|p| matches_glob(p, inside))
        };
        // A read-only session never changes the checkout, whatever the agent asks.
        if self.read_only && changes(call) || resources.iter().any(kept) {
            self.send(&answer_permission(id, &params["options"], Decision::Reject));
            return Vec::new();
        }
        let request = call["toolCallId"]
            .as_str()
            .map_or_else(|| id.to_string(), str::to_owned);
        lock(&self.state)
            .pending
            .insert(request.clone(), (id.clone(), params["options"].clone()));
        vec![AgentEvent::Request(Request {
            id: request,
            action: call["title"].as_str().unwrap_or("act").to_owned(),
            resources,
        })]
    }

    /// The turn's end: the answer to its `session/prompt`.
    fn done(&mut self, answer: &Value) -> Vec<AgentEvent> {
        let mut events: Vec<_> = self.close_message().into_iter().collect();
        {
            let mut state = lock(&self.state);
            state.turn = None;
            state.pending.clear();
        }
        let failed = |class, message: String| Outcome {
            status: Status::Failed,
            failure: Some(Failure {
                class,
                message,
                retryable: false,
            }),
            structured: None,
            reusable: true,
            cost_usd: self.cost_usd,
        };
        let outcome = if let Some(tried) = self.tried.take() {
            failed(
                FailureClass::Permission,
                format!("the agent tried to change the checkout in a read-only session: {tried}"),
            )
        } else if let Some(error) = answer.get("error") {
            let message = error["message"].as_str().unwrap_or("the turn failed");
            let class = if error["code"] == AUTH_REQUIRED {
                FailureClass::Auth
            } else {
                FailureClass::Provider
            };
            failed(class, message.to_owned())
        } else {
            match answer["result"]["stopReason"].as_str() {
                Some("cancelled") => Outcome {
                    status: Status::Stopped,
                    failure: None,
                    structured: None,
                    reusable: true,
                    cost_usd: self.cost_usd,
                },
                Some("end_turn") | None => {
                    let structured = self.structured.then(|| json_in(&self.last_text));
                    match structured {
                        Some(None) => failed(
                            FailureClass::Invalid,
                            "the agent's answer wasn't the JSON nit asked for".into(),
                        ),
                        structured => Outcome {
                            status: Status::Done,
                            failure: None,
                            structured: structured.flatten(),
                            reusable: true,
                            cost_usd: self.cost_usd,
                        },
                    }
                }
                Some(reason) => failed(
                    FailureClass::Provider,
                    format!("the agent stopped early: {reason}"),
                ),
            }
        };
        self.last_text.clear();
        self.cost_usd = None;
        events.push(AgentEvent::Done(outcome));
        events
    }

    fn lost(&mut self, why: &str) -> Vec<AgentEvent> {
        self.tried = None;
        if lock(&self.state).turn.take().is_none() {
            return Vec::new();
        }
        vec![AgentEvent::Done(Outcome {
            status: Status::Failed,
            failure: Some(Failure {
                class: FailureClass::Transport,
                message: why.to_owned(),
                retryable: true,
            }),
            structured: None,
            reusable: false,
            cost_usd: None,
        })]
    }
}

/// Whether `path`, from the checkout's top, is `pattern` in the gitignore style nit's are written
/// in: `**/AGENTS.md`, `.claude/rules/**`, `.github/copilot-instructions.md`.
fn matches_glob(pattern: &str, path: &str) -> bool {
    if let Some(rest) = pattern.strip_prefix("**/") {
        let tails = path.match_indices('/').map(|(at, _)| &path[at + 1..]);
        return std::iter::once(path)
            .chain(tails)
            .any(|tail| matches_glob(rest, tail));
    }
    if let Some(dir) = pattern.strip_suffix("/**") {
        return path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'));
    }
    pattern == path
}

/// Whether a tool call changes the checkout or runs a command, by the kind the agent gives it.
fn changes(call: &Value) -> bool {
    matches!(
        call["kind"].as_str(),
        Some("edit" | "delete" | "move" | "execute")
    )
}

/// Puts a read-only session in the agent's own mode for that (`plan`, `read-only`) when it offers
/// one, as a config option of the mode category or a session mode; true when the session is in it.
async fn read_only_mode(
    agent: &Connection,
    session: &str,
    opened: &Value,
    offered: &[Choice],
) -> Result<bool, AgentError> {
    let reads_only = |id: &str, name: &str| {
        ["plan", "read-only", "readonly", "read only"]
            .iter()
            .any(|m| id.eq_ignore_ascii_case(m) || name.eq_ignore_ascii_case(m))
    };
    let option = offered
        .iter()
        .filter(|c| c.category.as_deref() == Some("mode"))
        .find_map(|c| Some((c, c.values.iter().find(|v| reads_only(&v.value, &v.name))?)));
    if let Some((choice, value)) = option {
        if choice.current == value.value {
            return Ok(true);
        }
        let set = json!({"sessionId": session, "configId": choice.id, "value": value.value});
        return Ok(agent
            .rpc
            .ask("session/set_config_option", &set)
            .await?
            .is_ok());
    }
    let modes = &opened["modes"];
    let mode = modes["availableModes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| {
            let text = |key: &str| m[key].as_str().unwrap_or_default();
            reads_only(text("id"), text("name"))
        });
    let Some(id) = mode.and_then(|m| m["id"].as_str()) else {
        return Ok(false);
    };
    if modes["currentModeId"] == id {
        return Ok(true);
    }
    let set = json!({"sessionId": session, "modeId": id});
    Ok(agent.rpc.ask("session/set_mode", &set).await?.is_ok())
}

/// The JSON value in an answer: the whole text, or what a code fence or the outermost braces
/// hold when the agent wrapped it.
fn json_in(text: &str) -> Option<Value> {
    let text = text.trim();
    if let Ok(value) = serde_json::from_str(text) {
        return Some(value);
    }
    let (start, end) = (text.find(['{', '['])?, text.rfind(['}', ']'])?);
    serde_json::from_str(text.get(start..=end)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_as_json_with_or_without_a_wrapper() {
        assert_eq!(json_in(r#"{"a": 1}"#), Some(json!({"a": 1})));
        assert_eq!(
            json_in("```json\n{\"a\": [1, 2]}\n```"),
            Some(json!({"a": [1, 2]}))
        );
        assert_eq!(json_in("Here it is: [1, 2]. Done"), Some(json!([1, 2])));
        assert_eq!(json_in("no json here"), None);
    }

    #[test]
    fn a_path_is_kept_unreadable_by_nits_patterns() {
        assert!(matches_glob("**/AGENTS.md", "AGENTS.md"));
        assert!(matches_glob("**/AGENTS.md", "a/b/AGENTS.md"));
        assert!(!matches_glob("**/AGENTS.md", "a/NOT_AGENTS.md"));
        assert!(matches_glob(".claude/rules/**", ".claude/rules/x/y.md"));
        assert!(!matches_glob(".claude/rules/**", ".claude/rulesx/y.md"));
        assert!(matches_glob(
            ".github/copilot-instructions.md",
            ".github/copilot-instructions.md"
        ));
        assert!(!matches_glob(
            ".github/copilot-instructions.md",
            "x/.github/copilot-instructions.md"
        ));
    }

    #[test]
    fn a_decision_picks_the_agents_own_option() {
        let options = json!([
            {"optionId": "yes", "kind": "allow_once"},
            {"optionId": "no", "kind": "reject_once"},
        ]);
        let chosen = |decision| {
            answer_permission(&json!(7), &options, decision)["result"]["outcome"].clone()
        };
        assert_eq!(
            chosen(Decision::Once),
            json!({"outcome": "selected", "optionId": "yes"})
        );
        // No "always" on offer: once is the nearest yes.
        assert_eq!(
            chosen(Decision::Always),
            json!({"outcome": "selected", "optionId": "yes"})
        );
        assert_eq!(
            chosen(Decision::Reject),
            json!({"outcome": "selected", "optionId": "no"})
        );
        let none = answer_permission(&json!(7), &json!([]), Decision::Once);
        assert_eq!(none["result"]["outcome"], json!({"outcome": "cancelled"}));
    }
}
