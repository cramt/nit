//! The wire to a model provider, and the only file that knows the library behind it (genai).
//! nit's loop ([`super`]) owns the turn: the steps, the retries, stopping, tools and edits. This
//! file only sends one request and reads its answer as it streams. Swapping the library means
//! rewriting this file alone.
//!
//! The key goes in the request's header and nowhere else: never into an error, the conversation
//! or a log line. Nothing is read from the environment.

use std::time::Duration;

use futures_util::StreamExt;
use genai::adapter::AdapterKind;
use genai::chat::{
    CacheControl, ChatMessage, ChatOptions, ChatRequest, ChatResponseFormat, ChatRole, ChatStream,
    ChatStreamEvent, JsonSpec, MessageContent, ReasoningEffort, StopReason, StreamEnd, Tool,
    ToolResponse,
};
use genai::resolver::{AuthData, Endpoint};
use genai::{ModelIden, ServiceTarget};
use serde_json::Value;

use crate::agent::Effort;

/// Who answers: Anthropic's API, `OpenAI`'s, or any server that speaks `OpenAI`'s chat API
/// (`OpenRouter`, Ollama, LM Studio) at its own address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Anthropic,
    OpenAi,
    Compatible,
}

/// Where requests go and on what key.
#[derive(Clone, PartialEq, Eq)]
pub struct Provider {
    pub kind: Kind,
    /// The API's address, ending in its version (`…/v1`); the provider's own when `None`.
    pub base: Option<String>,
    /// None for a local server that wants none.
    pub key: Option<String>,
}

// Debug output reaches logs; the key must not.
impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("kind", &self.kind)
            .field("base", &self.base)
            .field("key", &self.key.as_ref().map(|_| ".."))
            .finish()
    }
}

impl Provider {
    pub(super) fn base(&self) -> String {
        let base = self.base.as_deref().unwrap_or(match self.kind {
            Kind::Anthropic => "https://api.anthropic.com/v1",
            Kind::OpenAi | Kind::Compatible => "https://api.openai.com/v1",
        });
        format!("{}/", base.trim_end_matches('/'))
    }

    /// The provider's words in nit's messages.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::Anthropic => "Anthropic's API",
            Kind::OpenAi => "OpenAI's API",
            Kind::Compatible => "the model server",
        }
    }
}

/// A tool the model may call.
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub schema: Value,
}

/// The conversation so far, as the provider wants it back: thinking and its signatures as they
/// came, so a tool turn goes on where it left off.
#[derive(Clone, Default)]
pub struct Conversation(Vec<ChatMessage>);

impl Conversation {
    pub fn user(&mut self, text: &str) {
        self.0.push(ChatMessage::user(text));
    }

    pub fn answered(&mut self, reply: &Reply) {
        self.0.push(reply.message.clone());
    }

    /// Each call's result, by call id; an error's text says it is one.
    pub fn results(&mut self, results: Vec<(String, String, bool)>) {
        let responses: Vec<ToolResponse> = results
            .into_iter()
            .map(|(id, text, error)| {
                ToolResponse::new(
                    id,
                    if error {
                        format!("Error: {text}")
                    } else {
                        text
                    },
                )
            })
            .collect();
        self.0
            .push(ChatMessage::tool(MessageContent::from_tool_responses(
                responses,
            )));
    }
}

/// One request: the model, what it is told, the tools, how hard it thinks, the answer's shape.
pub struct Ask<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub tools: &'a [ToolSpec],
    pub effort: Option<Effort>,
    pub schema: Option<&'a Value>,
    pub max_tokens: u32,
}

/// Why the model stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    Done,
    Tools,
    /// At the most it may write.
    Cut,
    Refused,
    Other(String),
}

/// A tool call; `input` is `None` when what the model wrote for it isn't a JSON object.
#[derive(Debug, Clone)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub input: Option<Value>,
}

/// One whole answer.
pub struct Reply {
    message: ChatMessage,
    pub text: String,
    pub calls: Vec<Call>,
    pub stop: Stop,
    /// All the input, cache reads and writes included.
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// Of the input, what the provider read from its prompt cache, and what it wrote into it.
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

/// Part of an answer as it streams.
pub enum Piece {
    Text(String),
    End(Reply),
}

/// A request that failed, as the provider said it.
#[derive(Debug, Clone)]
pub struct WireError {
    /// The HTTP status, when the provider answered.
    pub status: Option<u16>,
    /// How long the provider asked to wait before trying again.
    pub wait: Option<Duration>,
    pub message: String,
    /// The provider's own name for the error, such as `overloaded_error`.
    pub code: Option<String>,
}

pub struct Wire {
    client: genai::Client,
    provider: Provider,
}

impl Wire {
    /// # Errors
    /// When the library can't be set up (with nit's own HTTP client given, it always can).
    pub fn new(provider: Provider, http: reqwest::Client) -> Result<Self, String> {
        let client = genai::Client::builder()
            .with_reqwest(http)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { client, provider })
    }

    #[must_use]
    pub fn provider(&self) -> &Provider {
        &self.provider
    }

    fn target(&self, model: &str) -> ServiceTarget {
        // OpenAI and the servers that copy it: its chat API, the one they all speak.
        let kind = match self.provider.kind {
            Kind::Anthropic => AdapterKind::Anthropic,
            Kind::OpenAi | Kind::Compatible => AdapterKind::OpenAI,
        };
        ServiceTarget {
            endpoint: Endpoint::from_owned(self.provider.base()),
            auth: self
                .provider
                .key
                .clone()
                .map_or(AuthData::from_single(""), AuthData::from_single),
            model: ModelIden::new(kind, model.to_owned()),
        }
    }

    /// Sends one request; its answer streams from what this returns.
    pub async fn ask(&self, ask: &Ask<'_>, conversation: &Conversation) -> Answering {
        let mut request = if self.provider.kind == Kind::Anthropic {
            ChatRequest::from_messages(cached(ask.system, &conversation.0))
        } else {
            let request = ChatRequest::from_messages(conversation.0.clone());
            if ask.system.is_empty() {
                request
            } else {
                request.with_system(ask.system)
            }
        };
        if !ask.tools.is_empty() {
            let eager = self.provider.kind == Kind::Anthropic;
            request = request.with_tools(ask.tools.iter().map(|t| {
                let tool = Tool::new(t.name.clone())
                    .with_description(t.description.clone())
                    .with_schema(t.schema.clone());
                if eager {
                    tool.with_eager_input_streaming(true)
                } else {
                    tool
                }
            }));
        }
        let mut options = ChatOptions::default()
            .with_max_tokens(ask.max_tokens)
            .with_capture_usage(true)
            .with_capture_content(true)
            .with_capture_tool_calls(true)
            .with_capture_reasoning_content(true);
        // Anthropic's breakpoints are on the messages (`cached`); the others cache by themselves.
        if self.provider.kind != Kind::Anthropic {
            options.cache_control = Some(CacheControl::Ephemeral);
        }
        // A local server may not know effort: only the two providers get it.
        if self.provider.kind != Kind::Compatible {
            options.reasoning_effort = ask.effort.map(effort);
        }
        if let Some(schema) = ask.schema {
            options.response_format = Some(ChatResponseFormat::JsonSpec(JsonSpec::new(
                "answer",
                schema.clone(),
            )));
        }
        let stream = self
            .client
            .exec_chat_stream(self.target(ask.model), request, Some(&options))
            .await
            .map(|r| r.stream)
            .map_err(|e| wire_error(&e, &self.provider));
        let (stream, failed) = match stream {
            Ok(stream) => (Some(stream), None),
            Err(e) => (None, Some(e)),
        };
        Answering {
            stream,
            failed,
            provider: self.provider.clone(),
        }
    }
}

/// The conversation as Anthropic gets it, with three of its four cache breakpoints: the system
/// prompt (which caches the tools before it too), the newest message (written for the next step to
/// read) and the one before the last answer (written by the step before, read now). Without the
/// two on messages each step of a tool loop would pay for the whole conversation again.
fn cached(system: &str, messages: &[ChatMessage]) -> Vec<ChatMessage> {
    let mut out = Vec::with_capacity(messages.len() + 1);
    if !system.is_empty() {
        out.push(ChatMessage::system(system).with_options(CacheControl::Ephemeral));
    }
    let start = out.len();
    out.extend(messages.iter().cloned());
    let asked: Vec<usize> = out[start..]
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role != ChatRole::Assistant)
        .map(|(i, _)| start + i)
        .collect();
    for &i in asked.iter().rev().take(2) {
        out[i] = out[i].clone().with_options(CacheControl::Ephemeral);
    }
    out
}

fn effort(effort: Effort) -> ReasoningEffort {
    match effort {
        Effort::Low => ReasoningEffort::Low,
        Effort::Medium => ReasoningEffort::Medium,
        Effort::High => ReasoningEffort::High,
        Effort::XHigh => ReasoningEffort::XHigh,
        Effort::Max => ReasoningEffort::Max,
    }
}

/// An answer as it streams.
pub struct Answering {
    stream: Option<ChatStream>,
    failed: Option<WireError>,
    provider: Provider,
}

impl Answering {
    /// The next piece; `None` once the answer has ended.
    pub async fn next(&mut self) -> Option<Result<Piece, WireError>> {
        if let Some(e) = self.failed.take() {
            return Some(Err(e));
        }
        let stream = self.stream.as_mut()?;
        loop {
            return match stream.next().await? {
                Ok(ChatStreamEvent::Chunk(chunk)) => Some(Ok(Piece::Text(chunk.content))),
                Ok(ChatStreamEvent::End(end)) => Some(Ok(Piece::End(reply(end)))),
                Ok(_) => continue,
                Err(e) => Some(Err(wire_error(&e, &self.provider))),
            };
        }
    }
}

fn reply(end: StreamEnd) -> Reply {
    let usage = end.captured_usage.clone().unwrap_or_default();
    let cached = usage.prompt_tokens_details.as_ref();
    let count = |n: Option<i32>| n.and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
    let stop = match &end.captured_stop_reason {
        Some(StopReason::Completed(_) | StopReason::StopSequence(_)) | None => Stop::Done,
        Some(StopReason::ToolCall(_)) => Stop::Tools,
        Some(StopReason::MaxTokens(_)) => Stop::Cut,
        Some(StopReason::ContentFilter(_)) => Stop::Refused,
        Some(StopReason::Other(other)) if other == "refusal" => Stop::Refused,
        Some(StopReason::Other(other)) => Stop::Other(other.clone()),
    };
    let content = end.captured_content.clone().unwrap_or_default();
    let calls: Vec<Call> = content
        .tool_calls()
        .into_iter()
        .map(|c| Call {
            id: c.call_id.clone(),
            name: c.fn_name.clone(),
            input: c.fn_arguments.is_object().then(|| c.fn_arguments.clone()),
        })
        .collect();
    // Some servers end a tool turn as a finished one: the calls say which it was.
    let stop = if stop == Stop::Done && !calls.is_empty() {
        Stop::Tools
    } else {
        stop
    };
    let text = content.joined_texts().unwrap_or_default();
    let message = if calls.is_empty() {
        ChatMessage::assistant(content)
    } else {
        end.into_assistant_message_for_tool_use()
            .unwrap_or_else(|| ChatMessage::assistant(MessageContent::from_text(text.clone())))
    };
    Reply {
        message,
        text,
        calls,
        stop,
        input_tokens: count(usage.prompt_tokens),
        output_tokens: count(usage.completion_tokens),
        cache_read_tokens: count(cached.and_then(|d| d.cached_tokens)),
        cache_write_tokens: count(cached.and_then(|d| d.cache_creation_tokens)),
    }
}

/// The provider's error in nit's terms: its status, how long it asked to wait, its message.
/// Never the request, which holds the key in its headers.
fn wire_error(error: &genai::Error, provider: &Provider) -> WireError {
    // A stream's HTTP failure comes wrapped: the provider's answer is the error inside.
    let error = match error {
        genai::Error::WebStream { error: inner, .. } => {
            inner.downcast_ref::<genai::Error>().unwrap_or(error)
        }
        _ => error,
    };
    let status = error.status().map(|s| s.as_u16());
    let wait = error.headers().and_then(|h| {
        let header = |name: &str| h.get(name)?.to_str().ok()?.trim().parse::<f64>().ok();
        header("retry-after-ms")
            .map(|ms| ms / 1000.0)
            .or_else(|| header("retry-after"))
            .filter(|s| s.is_finite() && *s >= 0.0)
            .map(Duration::from_secs_f64)
    });
    // The body's own message where there is one: genai's text for an HTTP error, or a stream's
    // error event.
    let body: Option<Value> = match error {
        genai::Error::HttpError { body, .. } => serde_json::from_str(body).ok(),
        genai::Error::ChatResponse { body, .. } => Some(body.clone()),
        _ => None,
    };
    let said = body.as_ref().and_then(|b| {
        let e = b.get("error").unwrap_or(b);
        let message = e.get("message")?.as_str()?.to_owned();
        Some((
            message,
            e.get("type").and_then(Value::as_str).map(str::to_owned),
        ))
    });
    let (message, code) = said.unwrap_or_else(|| {
        let name = provider.name();
        let message = match status {
            Some(status) => format!(
                "{}{} answered {status}.",
                name[..1].to_uppercase(),
                &name[1..]
            ),
            None => format!("Couldn't reach {name}."),
        };
        (message, None)
    });
    WireError {
        status,
        wait,
        message,
        code,
    }
}
