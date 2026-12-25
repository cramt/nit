//! Apply passes and read-only jobs, written once against `nit_agents::AgentSession`, for
//! Claude Code and Codex alike. Beside this file: `setup` picks the agent and its sign-in,
//! `confine` answers its permission requests, `auth` reads its sign-in, and `routes` are the
//! page's requests (`/api/agent*`, `/api/guide`, `/api/coreview`, `/api/ask`, `/mcp/*`).
//!
//! The agent reads and edits files in the checkout and nothing else: every permission request
//! is answered by [`confine`], and snapshots before and after an apply pass give its exact
//! changes and its undo.

mod auth;
mod confine;
mod setup;

pub use auth::auth_status;
pub use confine::confine;
pub use setup::{acp_choices, decided, setup, Reviewer, Setup};

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use nit_agents::acp::AcpDriver;
use nit_agents::api::ApiDriver;
use nit_agents::claude::ClaudeDriver;
use nit_agents::codex::CodexDriver;
use nit_agents::transport::TransportError;
use nit_agents::{
    Access, AgentDriver, AgentError, AgentEvent, AgentSession, Credential, Failure, FailureClass,
    ItemKind, SessionConfig, Status, ToolServer, Turn,
};
use serde_json::{json, Value};
use tokio::sync::{broadcast, watch};

use self::setup::{failure_text, mark, open_failure, resumable};
use crate::coreview::{
    self, account, attr, merged, most_findings, place_guide, proposals, resolved_by, xml, Review,
};
use crate::guidelines::{changed_paths, Guidelines};
use crate::tools::{self, Runs, Toolset};
use nit_app::license::{License, Locked};
use nit_app::store::Store;
use nit_app::term;
use nit_app::types::{
    now_ms, AgentOutcome, AgentRun, AskThread, AskTurn, Draft, FileCategory, GuideChapter, Job,
    JobGuidelines, JobKind, JobProgress, LiveEvent, Place, Side,
};
use nit_repo::git;
use nit_repo::snapshot::Snapshots;

/// How long an agent gets to start and say which models it offers.
const MODELS_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
const BUSY: &str = "AI is already working on this review.";
/// How long an agent gets to stop after it is interrupted before nit stops it itself.
const STOP_GRACE: Duration = Duration::from_secs(10);

const INSTRUCTIONS: &str = r#"You are applying a reviewer's comments to this checkout. Each comment sits on lines of one file.

For each comment:
- Make the smallest change that does what it asks, in the code's own style and within the rules in <guidelines>.
- To find code, use nit's tools (search for text or file names; symbol for a name's definition, uses and callers), then read it with read ("path:start-end"); make independent calls together in one turn.
- A <suggestion> is the exact replacement for its lines: apply its text as written.
- A question, or a comment you can't act on safely, gets its answer in the note and leaves the code as it is.
- Keep every other line as it is. You edit files; running commands and committing stay with the reviewer.

Done when every comment has an outcome: its id, "done", "skipped" or "question", and a one-sentence note on what you changed or why not."#;

fn outcomes_schema() -> Value {
    crate::schema::strict::<crate::schema::Outcomes>()
}

const NO_ANSWER: &str = "The agent ended without the answer nit asked for.";

/// A job's structured answer, if it fits the schema it was asked for. Both agents are held to the
/// schema, but nit reads the answer only once it has checked it; none at all is a failure too,
/// not an empty answer.
fn fitted(schema: Option<&Value>, answer: Option<Value>) -> Result<Option<Value>, String> {
    match (schema, &answer) {
        (Some(schema), Some(answer)) => crate::schema::check(schema, answer)
            .map_err(|why| format!("The answer wasn't in the shape nit asked for ({why})."))?,
        (Some(_), None) => return Err(NO_ANSWER.into()),
        (None, _) => {}
    }
    Ok(answer)
}

/// The JSON Schema itself, when `value` is one wrapped as `{"type": "json_schema", "schema": …}`.
#[must_use]
pub fn schema_of(value: Value) -> Value {
    if value["type"] == "json_schema" {
        value["schema"].clone()
    } else {
        value
    }
}

/// The drafts as the agent reads them: where, what the lines were, the comment, any suggestion.
fn prompt_for(drafts: &[Draft]) -> String {
    let items: Vec<String> = drafts
        .iter()
        .map(|d| {
            let place = match (d.start, d.end) {
                (0, _) => "the whole file".to_owned(),
                (start, end) if start == end => format!("line {end}"),
                (start, end) => format!("lines {start}-{end}"),
            };
            let side = if d.side == Side::Deletions { " (removed in this change)" } else { "" };
            let lines = if d.anchor.is_empty() {
                String::new()
            } else {
                format!("\n<lines>\n{}\n</lines>", xml(&d.anchor.join("\n")))
            };
            let suggestion = d
                .suggestion
                .as_ref()
                .map_or_else(String::new, |s| format!("\n<suggestion>\n{}\n</suggestion>", xml(s)));
            format!(
                "<comment id=\"{}\" file=\"{}\" at=\"{place}{side}\">{lines}\n{}{suggestion}\n</comment>",
                d.id,
                attr(&d.path),
                xml(d.body.trim())
            )
        })
        .collect();
    format!(
        "Apply these {} review comments.\n\n{}",
        drafts.len(),
        items.join("\n\n")
    )
}

/// How a pass speaks while it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Speech {
    /// An apply pass: each finished message is a line of progress.
    Narrate,
    /// A question: the answer streams as it is written.
    Answer,
    /// A structured job: its answer is the outcome, not text.
    Quiet,
}

#[derive(Debug, Default)]
struct Ended {
    structured: Option<Value>,
    /// The last message, for a question.
    answer: String,
    failure: Option<Failure>,
    cost_usd: Option<f64>,
    stopped: bool,
}

/// A tool call as progress: nit's own tools without their MCP prefix, paths relative.
fn progress(root: &Path, kind: &ItemKind) -> Option<LiveEvent> {
    let (tool, target) = match kind {
        ItemKind::Tool { name, target } => {
            let name = name.strip_prefix("mcp__nit__").unwrap_or(name);
            (
                if name == "command" { "shell" } else { name },
                target.as_str(),
            )
        }
        ItemKind::Edit { path } => ("Edit", path.as_str()),
        ItemKind::Text(_) | ItemKind::Reasoning(_) => return None,
    };
    let target = match Path::new(target).strip_prefix(root) {
        Ok(rel) if rel.as_os_str().is_empty() => ".".to_owned(),
        Ok(rel) => rel.display().to_string(),
        Err(_) => target.to_owned(),
    };
    Some(LiveEvent::Tool {
        tool: tool.to_owned(),
        target,
    })
}

/// Runs one turn to its end: progress goes to `emit`, permission requests are answered by
/// [`confine`], and a stop asks the agent to stop (and stops it after [`STOP_GRACE`]).
async fn drive(
    session: &mut dyn AgentSession,
    prompt: String,
    root: &Path,
    access: Access,
    speech: Speech,
    mut stop: watch::Receiver<bool>,
    mut emit: impl FnMut(LiveEvent) + Send,
) -> Result<Ended, AgentError> {
    enum Next {
        Event(Option<AgentEvent>),
        Stop(bool),
        GaveUp,
    }
    session.prompt(Turn { text: prompt }).await?;
    let mut ended = Ended::default();
    let mut seen = HashSet::new();
    let (mut watching, mut stopping) = (true, false);
    let mut deadline = tokio::time::Instant::now();
    loop {
        let next = {
            let events = session.events();
            tokio::select! {
                event = events.recv() => Next::Event(event),
                changed = stop.changed(), if watching => Next::Stop(changed.is_ok()),
                () = tokio::time::sleep_until(deadline), if stopping => Next::GaveUp,
            }
        };
        let event = match next {
            Next::Event(Some(event)) => event,
            Next::Event(None) => {
                ended.failure = Some(Failure {
                    class: FailureClass::Transport,
                    message: TransportError::Closed.to_string(),
                    retryable: true,
                });
                ended.stopped = stopping;
                return Ok(ended);
            }
            Next::Stop(true) if *stop.borrow() => {
                watching = false;
                stopping = true;
                deadline = tokio::time::Instant::now() + STOP_GRACE;
                // Nothing running (it just ended) is fine: its Done is on the way.
                if session.interrupt().await.is_err() {
                    ended.stopped = true;
                    return Ok(ended);
                }
                continue;
            }
            Next::Stop(still) => {
                watching = still;
                continue;
            }
            Next::GaveUp => {
                ended.stopped = true;
                return Ok(ended);
            }
        };
        match event {
            AgentEvent::Delta { text, .. } if speech == Speech::Answer => {
                ended.answer.push_str(&text);
                emit(LiveEvent::Delta { text });
            }
            AgentEvent::Item(item) => match &item.kind {
                ItemKind::Text(text) if item.status == Status::Done => match speech {
                    Speech::Answer => text.clone_into(&mut ended.answer),
                    Speech::Narrate if !text.trim().is_empty() => {
                        emit(LiveEvent::Text {
                            text: text.trim().to_owned(),
                        });
                    }
                    _ => {}
                },
                kind if item.status == Status::Running && seen.insert(item.id.clone()) => {
                    if let Some(event) = progress(root, kind) {
                        emit(event);
                    }
                }
                _ => {}
            },
            AgentEvent::Request(request) => {
                let decision = confine(root, access, &request);
                // Already settled by the agent itself, or the agent is gone: its Done says so.
                let _ = session.respond(request.id, decision).await;
            }
            AgentEvent::Done(outcome) => {
                ended.structured = outcome.structured;
                ended.failure = outcome.failure;
                ended.cost_usd = outcome.cost_usd;
                ended.stopped = stopping || outcome.status == Status::Stopped;
                return Ok(ended);
            }
            AgentEvent::Delta { .. } | AgentEvent::Usage(_) => {}
        }
    }
}

/// The answers of a review's reviewers as one answer. One that failed is said in it as unchecked,
/// and its files stay unread; a stop, or every reviewer failing, is the job's.
fn joined(
    parts: &[Vec<String>],
    answers: Vec<(usize, Result<Option<Value>, String>)>,
) -> Result<Option<Value>, String> {
    let n = answers.len();
    let mut kept: Vec<Value> = Vec::new();
    let mut failed: Vec<Value> = Vec::new();
    let mut first_error = None;
    for (i, answer) in answers {
        match answer {
            Ok(Some(a)) => kept.push(a),
            Ok(None) => return Ok(None),
            Err(e) => {
                let files = parts.get(i).map_or(0, Vec::len);
                failed.push(json!({
                    "path": null,
                    "what": format!("Reviewer {} of {n} ({files} files) didn't finish: {e}", i + 1),
                }));
                first_error.get_or_insert(e);
            }
        }
    }
    if kept.is_empty() {
        return Err(first_error.unwrap_or_else(|| NO_ANSWER.to_owned()));
    }
    let mut out = merged(&kept);
    if let Some(list) = out["unchecked"].as_array_mut() {
        list.extend(failed);
    }
    Ok(Some(out))
}

/// What a job does with its answer once it is in.
pub enum Finish {
    /// Saves the reading order under `key`, fitted to the files `patch` changes.
    Guide { patch: Arc<String>, key: String },
    /// Turns the findings that survive nit's checks into proposed drafts, against the change as
    /// it is when the answer comes in: the same moment the files are read.
    /// Its account of the review is saved under `key`, with or without proposals.
    Review(Box<ReviewDone>),
    /// Keeps the answer with the lines' conversation.
    Ask {
        at: Place,
        anchor: Vec<String>,
        question: String,
    },
    /// Adds the rules raised in two or more of the pull requests read (`links`, each one's
    /// address) to the REVIEW.md at `path`, as it is when the answer comes in.
    Learn {
        path: PathBuf,
        links: BTreeMap<u64, String>,
    },
}

/// What a co-review's answer is checked against and kept with.
pub struct ReviewDone {
    pub guidelines: Guidelines,
    pub nits: bool,
    pub merge_base: String,
    pub key: String,
    /// Which changed files are generated, tests or docs.
    pub categories: BTreeMap<String, FileCategory>,
    pub lens: &'static str,
    /// The commit reviewed, and the last co-review's when only what came since was.
    pub head: String,
    pub since: Option<String>,
    /// The waiting proposals the prompt listed, for those the new commits resolved.
    pub earlier: Vec<Draft>,
    /// Changed behaviour no test in the change touches, by nit's own reading (`untested`).
    pub gaps: Vec<nit_app::types::Unchecked>,
    /// The files each reviewer reads (`coreview::part_prompts`), a part once per angle: the
    /// request's prompt is the first reviewer's, `more` the others', each its own session, run
    /// together.
    pub parts: Vec<Vec<String>>,
    pub more: Vec<String>,
}

/// The most reviewers of one review whose sessions run at once: two parts' angles and rules.
const PARTS_AT_ONCE: usize = 8;

/// One part of a job, as [`Inner::part`] runs it: the `i`th prompt in its own session.
struct PartRun<'a> {
    /// A review's part: its files, and which of them nit sets aside. Its reviewer is sent back
    /// to check what its answer leaves open (`coreview::open`).
    closing: Option<(&'a [String], &'a BTreeMap<String, FileCategory>)>,
    i: usize,
    prompt: String,
    setup: &'a Setup,
    config: SessionConfig,
    speech: Speech,
    stopped: watch::Receiver<bool>,
    /// What its answer is checked against.
    schema: Option<&'a Value>,
    keyed: bool,
    /// The changed files the parts review, and those read so far.
    changed: &'a HashSet<&'a str>,
    read: &'a Mutex<HashSet<String>>,
}

/// A read-only job: the reviewer's turn over `prompt`, Read in the checkout plus nit's tools.
pub struct JobRequest {
    pub kind: JobKind,
    pub prompt: String,
    pub instructions: &'static str,
    /// The guidelines the prompt carries, for the job's summary of them.
    pub guidelines: Option<Guidelines>,
    /// nit's address and the tools this job gets there.
    pub tools: Option<(String, Toolset)>,
    pub output: Option<Value>,
    pub at: Option<Place>,
    pub question: Option<String>,
    /// The conversation a follow-up continues.
    pub resume: Option<String>,
    pub finish: Finish,
}

/// The pass or job in progress.
#[derive(Default)]
struct Current {
    run: Option<AgentRun>,
    job: Option<Job>,
    /// Set while anything runs: one pass or job at a time.
    stop: Option<watch::Sender<bool>>,
    /// What it emitted so far, for a page that connects midway.
    replayed: Vec<LiveEvent>,
}

/// The agent working for this review: at most one apply pass or job at a time.
pub struct Agent {
    inner: Arc<Inner>,
}

struct Inner {
    root: PathBuf,
    store: Arc<Store>,
    live: broadcast::Sender<String>,
    snapshots: Snapshots,
    tools: Runs,
    /// The tools `nit mcp` serves, from the first time it asks until the review closes.
    standing: OnceLock<tools::Opened>,
    claude: Box<dyn AgentDriver>,
    codex: Box<dyn AgentDriver>,
    /// For nit's own engine's requests.
    http: reqwest::Client,
    /// Where the terminal hears of it.
    narrate: fn(&LiveEvent),
    current: Mutex<Current>,
    /// Community or Pro: asked before every pass and job. `None` in tests that aren't about it.
    license: Option<Arc<License>>,
}

/// Why a pass or job didn't start: AI is locked (Community), or anything else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotStarted {
    Locked(Locked),
    Other(String),
}

impl From<String> for NotStarted {
    fn from(e: String) -> Self {
        Self::Other(e)
    }
}

impl std::fmt::Display for NotStarted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Locked(locked) => locked.fmt(f),
            Self::Other(e) => f.write_str(e),
        }
    }
}

impl Agent {
    /// The agent for the review at `root`. Its events go out on `live` (as JSON) and to the
    /// terminal; its last apply pass is kept in `store`.
    #[must_use]
    pub fn new(
        root: &std::path::Path,
        project: &str,
        store: Arc<nit_app::store::Store>,
        live: tokio::sync::broadcast::Sender<String>,
        license: Arc<License>,
    ) -> Self {
        Self::with_drivers(
            root,
            project,
            store,
            live,
            (Box::new(ClaudeDriver::new()), Box::new(CodexDriver::new())),
            term::agent,
            Some(license),
        )
    }

    fn with_drivers(
        root: &Path,
        project: &str,
        store: Arc<Store>,
        live: broadcast::Sender<String>,
        (claude, codex): (Box<dyn AgentDriver>, Box<dyn AgentDriver>),
        narrate: fn(&LiveEvent),
        license: Option<Arc<License>>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                root: root.to_owned(),
                store,
                live,
                snapshots: Snapshots::new(root, project),
                tools: Runs::default(),
                standing: OnceLock::new(),
                claude,
                codex,
                http: reqwest::Client::new(),
                narrate,
                current: Mutex::new(Current::default()),
                license,
            }),
        }
    }

    /// What already happened in the current run or job, for a page that connects mid-way.
    #[must_use]
    pub fn replay(&self) -> Vec<LiveEvent> {
        let current = self.inner.lock();
        if current.stop.is_some() {
            current.replayed.clone()
        } else {
            Vec::new()
        }
    }

    /// Whether a pass or job is running now: a review that is busy is never closed for idleness.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.inner.lock().stop.is_some()
    }

    /// Why a job couldn't start now, for work that comes before it (reading GitHub). Starting
    /// asks again: this takes no slot.
    ///
    /// # Errors
    /// Something else is running, or AI is locked.
    pub fn startable(&self) -> Result<(), NotStarted> {
        if self.busy() {
            return Err(BUSY.to_owned().into());
        }
        match &self.inner.license {
            Some(license) => license.use_ai().map(|_| ()).map_err(NotStarted::Locked),
            None => Ok(()),
        }
    }

    /// The apply pass in progress, else the last one.
    #[must_use]
    pub fn state(&self) -> Option<AgentRun> {
        let running = self.inner.lock().run.clone();
        running.or_else(|| self.inner.store.agent_run().ok().flatten())
    }

    /// The co-review, reading guide or question in progress.
    #[must_use]
    pub fn job(&self) -> Option<Job> {
        self.inner.lock().job.clone()
    }

    pub fn stop(&self) {
        if let Some(stop) = &self.inner.lock().stop {
            stop.send_replace(true);
        }
    }

    /// Takes the one slot for a pass or job, or says why not: something else is running, or AI
    /// is locked. Asking the licence here is the gate. A job
    /// already running when nit becomes Community finishes.
    fn reserve(&self) -> Result<watch::Receiver<bool>, NotStarted> {
        self.take_slot(true)
    }

    /// The slot, asking the licence when `licensed`: undo isn't AI, but holds it all the same.
    fn take_slot(&self, licensed: bool) -> Result<watch::Receiver<bool>, NotStarted> {
        let mut current = self.inner.lock();
        if current.stop.is_some() {
            return Err(BUSY.to_owned().into());
        }
        if let (true, Some(license)) = (licensed, &self.inner.license) {
            license.use_ai().map_err(NotStarted::Locked)?;
        }
        let (stop, stopped) = watch::channel(false);
        current.stop = Some(stop);
        current.replayed.clear();
        Ok(stopped)
    }

    /// Starts a pass over `drafts`; returns once it has started.
    ///
    /// # Errors
    /// When something else is running, or the snapshot before it cannot be taken.
    pub async fn start(
        &self,
        drafts: Vec<Draft>,
        guidelines: String,
        tools: Option<(String, Toolset)>,
        setup: Result<Setup, String>,
    ) -> Result<AgentRun, NotStarted> {
        let stopped = self.reserve()?;
        let before = match self.inner.snapshots.take().await {
            Ok(before) => before,
            Err(e) => {
                self.inner.lock().stop = None;
                return Err(e.to_string().into());
            }
        };
        let previous = self.inner.store.agent_run().ok().flatten();
        let run = AgentRun {
            id: nit_app::id::new_id(),
            drafts: drafts.iter().map(|d| d.id.clone()).collect(),
            started_at: now_ms(),
            ended_at: None,
            state: "running".into(),
            before,
            after: None,
            files: Vec::new(),
            outcomes: Vec::new(),
            error: None,
            cost_usd: None,
            // A follow-up pass continues the same conversation, unless the last one was undone.
            session_id: previous
                .filter(|p| p.state != "undone")
                .and_then(|p| p.session_id),
        };
        self.inner.lock().run = Some(run.clone());
        self.inner.save(&run);
        let inner = Arc::clone(&self.inner);
        let started = run.clone();
        tokio::spawn(inner.apply(run, drafts, guidelines, tools, setup, stopped));
        Ok(started)
    }

    /// Starts a read-only job with the reviewer chosen in Settings; returns once it has started.
    ///
    /// # Errors
    /// When something else is running.
    pub fn run_job(
        &self,
        request: JobRequest,
        setup: Result<Setup, String>,
    ) -> Result<Job, NotStarted> {
        let stopped = self.reserve()?;
        let job = Job {
            id: nit_app::id::new_id(),
            kind: request.kind,
            state: "running".into(),
            started_at: now_ms(),
            ended_at: None,
            error: None,
            found: 0,
            dropped: Vec::new(),
            summary: None,
            at: request.at.clone(),
            question: request.question.clone(),
            answer: String::new(),
            session_id: request.resume.clone(),
            guidelines: request.guidelines.as_ref().map_or(
                JobGuidelines {
                    inline: Vec::new(),
                    indexed: 0,
                },
                Guidelines::summary,
            ),
            report: None,
            progress: None,
        };
        self.inner.lock().job = Some(job.clone());
        self.inner.emit(LiveEvent::Job { job: job.clone() });
        let inner = Arc::clone(&self.inner);
        tokio::spawn(inner.job(request, setup, stopped));
        Ok(job)
    }

    /// The models Settings → AI can pick from, asked of their source so the list is never nit's
    /// own guess: a provider's API on the key saved for it (`anthropic`, `openai`,
    /// `compatible`), or the agent itself (`claude`, `codex`). Asking an agent starts it, which
    /// is AI: the licence is asked first. A provider's list is a plain request.
    ///
    /// # Errors
    /// AI is locked, or in words for the page: nothing saved to ask with, the agent isn't
    /// installed, or the source didn't answer.
    pub async fn models(&self, source: &str) -> Result<Vec<nit_agents::Model>, NotStarted> {
        let driver = match source {
            "claude" => &self.inner.claude,
            "codex" => &self.inner.codex,
            provider => {
                let provider = setup::provider_named(provider)?;
                return Ok(nit_agents::api::models(&provider, &self.inner.http).await?);
            }
        };
        if let Some(license) = &self.inner.license {
            license.use_ai().map_err(NotStarted::Locked)?;
        }
        let probe = tokio::time::timeout(MODELS_WAIT, driver.probe())
            .await
            .map_err(|_| format!("{} didn't answer in time.", driver.name()))?;
        if !probe.installed {
            return Err(format!("{} isn't installed.", driver.name()).into());
        }
        Ok(probe.models)
    }

    /// What Settings' other agent lets a session choose, asked of the agent itself. That starts
    /// it, which is AI: the licence is asked first.
    ///
    /// # Errors
    /// AI is locked, or in words for the page: no agent chosen, or it didn't start, sign in or
    /// answer in time.
    pub async fn acp_choices(
        &self,
        shown: Option<(&str, &str)>,
    ) -> Result<Vec<nit_agents::acp::Choice>, NotStarted> {
        if let Some(license) = &self.inner.license {
            license.use_ai().map_err(NotStarted::Locked)?;
        }
        Ok(setup::acp_choices(&self.inner.root, shown).await?)
    }

    /// Puts back what the last pass changed, except files edited since.
    ///
    /// # Errors
    /// When a pass or job is running, there is no finished pass, it is already undone, or the
    /// snapshots fail.
    pub async fn undo(&self) -> Result<Value, String> {
        // Held to the end: a pass starting meanwhile would snapshot a half-undone checkout.
        self.take_slot(false).map_err(|e| e.to_string())?;
        let _slot = Slot::of(&self.inner);
        let last = self.inner.store.agent_run().ok().flatten();
        let Some((mut run, after)) = last.and_then(|run| Some((run.clone(), run.after?))) else {
            return Err("There's no finished agent pass to undo.".into());
        };
        if run.state == "undone" {
            return Err("That pass is already undone.".into());
        }
        let undone = self
            .inner
            .snapshots
            .undo(&run.before, &after)
            .await
            .map_err(|e| e.to_string())?;
        run.state = "undone".into();
        self.inner.save(&run);
        Ok(json!({"restored": undone.restored, "kept": undone.kept}))
    }

    /// The last pass's changes as a patch, for the "agent's changes" view.
    ///
    /// # Errors
    /// When the snapshots cannot be diffed.
    pub async fn changes(&self) -> anyhow::Result<String> {
        match self.inner.store.agent_run()? {
            Some(AgentRun {
                before,
                after: Some(after),
                ..
            }) => self.inner.snapshots.diff(&before, &after).await,
            _ => Ok(String::new()),
        }
    }
}

/// What a pass or job says when it ended because nit itself broke.
const BROKE: &str = "nit hit a problem of its own and stopped this. Details are in nit's log.";

/// The one slot, as the task that runs a pass or job holds it. A task that ends without
/// giving it back gives it back here, as failed when it broke: otherwise "AI is already working"
/// would be said for good, and a review that is busy is never closed. One let go unfinished (nit
/// is stopping) was stopped.
struct Slot {
    inner: Arc<Inner>,
    held: bool,
    /// `.nit.local.toml` before an apply pass, put back here too when the pass broke.
    own_commands: Option<confine::OwnCommands>,
}

impl Slot {
    fn of(inner: &Arc<Inner>) -> Self {
        Self {
            inner: Arc::clone(inner),
            held: true,
            own_commands: None,
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(own_commands) = self.own_commands.take() {
            own_commands.put_back(&self.inner.root);
        }
        if !self.held {
            return;
        }
        let (run, job) = {
            let mut current = self.inner.lock();
            (current.run.take(), current.job.take())
        };
        let (state, error) = if std::thread::panicking() {
            ("failed", Some(BROKE.to_owned()))
        } else {
            ("stopped", None)
        };
        let end = if let Some(mut run) = run {
            run.state = state.into();
            run.error = error;
            run.ended_at = Some(now_ms());
            self.inner.record(&run);
            Some(LiveEvent::Run { run })
        } else {
            job.map(|mut job| {
                job.state = state.into();
                job.error = error;
                job.ended_at = Some(now_ms());
                LiveEvent::Job { job }
            })
        };
        self.inner.release(end.as_ref());
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Current> {
        // Plain state: still sound after a panic elsewhere.
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells every page and the terminal.
    fn tell(&self, event: &LiveEvent) {
        if let Ok(line) = serde_json::to_string(event) {
            // No page open is fine: nobody to tell.
            let _ = self.live.send(line);
        }
        (self.narrate)(event);
    }

    /// Tells every page and the terminal, and keeps it for a page that connects later: an
    /// answer streamed in pieces is kept as one.
    fn emit(&self, event: LiveEvent) {
        self.tell(&event);
        let mut current = self.lock();
        match (&event, current.replayed.last_mut()) {
            (LiveEvent::Delta { text }, Some(LiveEvent::Delta { text: kept })) => {
                kept.push_str(text);
            }
            _ => current.replayed.push(event),
        }
    }

    /// Gives the slot back and tells how the work ended in one step: what starts next never
    /// replays this one's end.
    fn release(&self, end: Option<&LiveEvent>) {
        let mut current = self.lock();
        current.run = None;
        current.job = None;
        current.stop = None;
        current.replayed.clear();
        if let Some(end) = end {
            self.tell(end);
        }
    }

    fn record(&self, run: &AgentRun) {
        if let Err(e) = self.store.set_agent_run(run) {
            term::error(&e.into());
        }
    }

    fn save(&self, run: &AgentRun) {
        self.record(run);
        self.emit(LiveEvent::Run { run: run.clone() });
    }

    /// A session with the agent Settings chose.
    async fn open(
        &self,
        setup: &Setup,
        config: SessionConfig,
    ) -> Result<Box<dyn AgentSession>, AgentError> {
        match setup.reviewer {
            Reviewer::Claude => self.claude.open(config).await,
            Reviewer::Codex => self.codex.open(config).await,
            Reviewer::Nit => match &setup.provider {
                Some(provider) => {
                    ApiDriver::new(provider.clone(), self.http.clone())
                        .open(config)
                        .await
                }
                None => Err(AgentError::Refused(
                    "No API provider is set in Settings → AI.".into(),
                )),
            },
            // Its command is Settings', read as the pass starts: a driver for this pass.
            Reviewer::Acp => {
                AcpDriver::new("acp", "ACP agent", &setup.command)
                    .with_choices(setup.choices.clone())
                    .open(config)
                    .await
            }
        }
    }

    fn config(
        &self,
        setup: &Setup,
        access: Access,
        instructions: &str,
        tools: Option<ToolServer>,
        output: Option<Value>,
        resume: Option<String>,
    ) -> SessionConfig {
        SessionConfig {
            cwd: self.root.clone(),
            access,
            instructions: instructions.to_owned(),
            tools,
            model: setup.model.clone(),
            effort: setup.effort,
            credential: setup.credential.clone(),
            resume,
            output,
            // Reviewing, the checkout's guideline files may be the pull request's own edits: the
            // rules are the base branch's, read through `read_guideline`.
            unreadable: if access == Access::ReadOnly {
                crate::guidelines::GUIDELINE_FILES
                    .iter()
                    .map(|&p| p.to_owned())
                    .collect()
            } else {
                Vec::new()
            },
        }
    }

    /// Serves a run's tools; the returned guard takes them down.
    fn serve_tools(
        &self,
        tools: Option<(String, Toolset)>,
    ) -> (Option<tools::Opened>, Option<ToolServer>) {
        let Some((base, set)) = tools else {
            return (None, None);
        };
        let names = set.names();
        let opened = self.tools.open(set);
        let server = ToolServer {
            url: format!("{base}/mcp/{}", opened.token),
            token: opened.token.clone(),
            names,
        };
        (Some(opened), Some(server))
    }

    /// A changed file a tool call read, counted once, for the job's progress.
    fn count_read(&self, target: &str, changed: &HashSet<&str>, read: &Mutex<HashSet<String>>) {
        let mut seen = read.lock().unwrap_or_else(PoisonError::into_inner);
        let before = seen.len();
        for at in target.split(" | ") {
            let path = at.split_once(':').map_or(at, |(p, _)| p).trim();
            if changed.contains(path) {
                seen.insert(path.to_owned());
            }
        }
        let now = seen.len();
        drop(seen);
        if now > before {
            self.update_job(|job| {
                if let Some(p) = job.progress.as_mut() {
                    p.read = now;
                }
            });
            self.tell_job();
        }
    }

    /// The running job as it is now, for the page.
    fn tell_job(&self) {
        let job = self.lock().job.clone();
        if let Some(job) = job.filter(|j| j.progress.is_some()) {
            self.emit(LiveEvent::Job { job });
        }
    }

    fn update_job(&self, change: impl FnOnce(&mut Job)) {
        if let Some(job) = self.lock().job.as_mut() {
            change(job);
        }
    }

    /// After a pass: a pass edits code, not the commands nit runs for you.
    fn keep(&self, own_commands: Option<confine::OwnCommands>) {
        if own_commands.is_some_and(|c| c.put_back(&self.root)) {
            self.emit(LiveEvent::Text {
                text: "nit put .nit.local.toml back as it was: a pass doesn't change the commands nit runs.".into(),
            });
        }
    }

    /// Applies the drafts, then records what changed.
    async fn apply(
        self: Arc<Self>,
        mut run: AgentRun,
        drafts: Vec<Draft>,
        guidelines: String,
        tools: Option<(String, Toolset)>,
        setup: Result<Setup, String>,
        stopped: watch::Receiver<bool>,
    ) {
        let mut slot = Slot::of(&self);
        let mut keyed = false;
        slot.own_commands = Some(confine::OwnCommands::read(&self.root));
        let result = async {
            let setup = setup?;
            keyed = matches!(setup.credential, Credential::Key(_));
            let (_served, server) = self.serve_tools(tools);
            let resume = resumable(setup.reviewer, run.session_id.as_deref());
            let config = self.config(
                &setup,
                Access::Edit,
                INSTRUCTIONS,
                server,
                Some(outcomes_schema()),
                resume,
            );
            let mut session = self
                .open(&setup, config)
                .await
                .map_err(|e| open_failure(setup.reviewer, &e))?;
            let prompt = [prompt_for(&drafts), guidelines]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            let ended = drive(
                session.as_mut(),
                prompt,
                &self.root,
                Access::Edit,
                Speech::Narrate,
                stopped.clone(),
                |e| {
                    self.emit(e);
                },
            )
            .await
            .map_err(|e| e.to_string());
            if let Some(id) = session.native_id() {
                run.session_id = Some(mark(setup.reviewer, id));
            }
            Ok::<_, String>((setup.reviewer, ended?))
        }
        .await;
        let stop_asked = *stopped.borrow();
        match result {
            Ok((reviewer, ended)) => {
                // On a subscription nothing is billed per token: an estimate would only alarm.
                // With an API key it is real money, so it is shown.
                run.cost_usd = ended.cost_usd.filter(|_| keyed);
                if let Some(failure) = ended.failure.filter(|_| !ended.stopped) {
                    run.error = Some(failure_text(reviewer, &failure, keyed));
                } else if let Some(out) = ended.structured {
                    if let Err(why) = crate::schema::check(&outcomes_schema(), &out) {
                        run.error = Some(format!(
                            "The agent's report wasn't in the shape nit asked for ({why})."
                        ));
                    }
                    let outcomes: Vec<AgentOutcome> =
                        serde_json::from_value(out["outcomes"].clone()).unwrap_or_default();
                    run.outcomes = outcomes
                        .into_iter()
                        .filter(|o| run.drafts.contains(&o.id))
                        .collect();
                } else if !ended.stopped {
                    run.error = Some(NO_ANSWER.into());
                }
                run.state = if ended.stopped || stop_asked {
                    "stopped"
                } else if run.error.is_some() {
                    "failed"
                } else {
                    "done"
                }
                .into();
            }
            Err(e) => {
                run.state = if stop_asked { "stopped" } else { "failed" }.into();
                if !stop_asked {
                    run.error = Some(e);
                }
            }
        }
        self.keep(slot.own_commands.take());
        run.after = self.snapshots.take().await.ok();
        if let Some(after) = &run.after {
            run.files = self
                .snapshots
                .changed(&run.before, after)
                .await
                .unwrap_or_default();
        }
        run.ended_at = Some(now_ms());
        self.record(&run);
        slot.held = false;
        self.release(Some(&LiveEvent::Run { run }));
    }

    /// Runs a job to its end, then announces how it ended.
    async fn job(
        self: Arc<Self>,
        request: JobRequest,
        setup: Result<Setup, String>,
        stopped: watch::Receiver<bool>,
    ) {
        let mut slot = Slot::of(&self);
        let JobRequest {
            prompt,
            instructions,
            tools,
            output,
            resume,
            finish,
            ..
        } = request;
        // What the answer is checked against, once it comes back.
        let schema = output.clone();
        let speech = if output.is_some() {
            Speech::Quiet
        } else {
            Speech::Answer
        };
        // A review of a large change runs in parts; any other job is one.
        let (parts, more, categories) = match &finish {
            Finish::Review(done) => (
                done.parts.clone(),
                done.more.clone(),
                Some(done.categories.clone()),
            ),
            _ => (Vec::new(), Vec::new(), None),
        };
        let prompts: Vec<String> = std::iter::once(prompt).chain(more).collect();
        let changed: HashSet<&str> = parts.iter().flatten().map(String::as_str).collect();
        let read: Mutex<HashSet<String>> = Mutex::new(HashSet::new());
        if !parts.is_empty() {
            self.update_job(|job| {
                job.progress = Some(JobProgress {
                    parts: prompts.len(),
                    files: changed.len(),
                    ..JobProgress::default()
                });
            });
        }
        let this: &Inner = &self;
        let schema = schema.as_ref();
        let result = async {
            let setup = setup?;
            let keyed = matches!(setup.credential, Credential::Key(_));
            let (_served, server) = this.serve_tools(tools);
            let n = prompts.len();
            let part = |i: usize, prompt: String| {
                // Each reviewer resumes only its own conversations; only a one-part job resumes.
                let resume = if i == 0 {
                    resumable(setup.reviewer, resume.as_deref())
                } else {
                    None
                };
                let config = this.config(
                    &setup,
                    Access::ReadOnly,
                    instructions,
                    server.clone(),
                    output.clone(),
                    resume,
                );
                this.part(PartRun {
                    closing: categories
                        .as_ref()
                        .and_then(|c| Some((parts.get(i)?.as_slice(), c))),
                    i,
                    prompt,
                    setup: &setup,
                    config,
                    speech,
                    stopped: stopped.clone(),
                    schema,
                    keyed,
                    changed: &changed,
                    read: &read,
                })
            };
            let mut answers: Vec<(usize, Result<Option<Value>, String>)> =
                futures_util::stream::iter(prompts.into_iter().enumerate())
                    .map(|(i, prompt)| {
                        let run = part(i, prompt);
                        async move { (i, run.await) }
                    })
                    .buffer_unordered(PARTS_AT_ONCE)
                    .collect()
                    .await;
            answers.sort_by_key(|(i, _)| *i);
            if n == 1 {
                return answers.pop().map_or(Ok(None), |(_, a)| a);
            }
            joined(&parts, answers)
        }
        .await;
        // Set by `run_job` and taken only here.
        let Some(job) = self.lock().job.clone() else {
            return;
        };
        let stop_asked = *stopped.borrow();
        let job = self.ended(job, finish, result, stop_asked).await;
        slot.held = false;
        self.release(Some(&LiveEvent::Job { job }));
    }

    /// The job as it ends: its answer finished (`finish`), or why not.
    async fn ended(
        &self,
        mut job: Job,
        finish: Finish,
        result: Result<Option<Value>, String>,
        stop_asked: bool,
    ) -> Job {
        match result {
            Ok(structured) if !stop_asked => {
                if let Err(e) = self.finish(finish, structured, &mut job).await {
                    job.error = Some(e);
                }
            }
            Ok(_) => {}
            Err(e) => {
                if !stop_asked {
                    job.error = Some(e);
                }
            }
        }
        job.state = if stop_asked {
            "stopped"
        } else if job.error.is_some() {
            "failed"
        } else {
            "done"
        }
        .into();
        job.ended_at = Some(now_ms());
        job
    }

    /// One part of a job: its own session over its prompt, to the end, its answer checked; a
    /// review's reviewer is sent back for what its answer leaves open.
    async fn part(&self, run: PartRun<'_>) -> Result<Option<Value>, String> {
        let answer = self.part_answer(run).await;
        // Done once its last turn is: a review's is the one that checked what it left open.
        self.update_job(|job| {
            if let Some(p) = job.progress.as_mut() {
                p.done += 1;
            }
        });
        self.tell_job();
        answer
    }

    async fn part_answer(&self, run: PartRun<'_>) -> Result<Option<Value>, String> {
        let PartRun {
            closing,
            i,
            prompt,
            setup,
            config,
            speech,
            stopped,
            schema,
            keyed,
            changed,
            read,
        } = run;
        let mut session = self
            .open(setup, config)
            .await
            .map_err(|e| open_failure(setup.reviewer, &e))?;
        let mut heard = |e: LiveEvent| {
            if let LiveEvent::Delta { text } = &e {
                self.update_job(|job| job.answer.push_str(text));
            }
            if let LiveEvent::Tool { target, .. } = &e {
                self.count_read(target, changed, read);
            }
            self.emit(e);
        };
        let ended = drive(
            session.as_mut(),
            prompt,
            &self.root,
            Access::ReadOnly,
            speech,
            stopped.clone(),
            &mut heard,
        )
        .await
        .map_err(|e| e.to_string());
        let session_id = session.native_id().map(|id| mark(setup.reviewer, id));
        self.update_job(|job| {
            if i == 0 {
                job.session_id = session_id.or(job.session_id.take());
            }
            if let (Ok(ended), Speech::Answer) = (&ended, speech) {
                job.answer.clone_from(&ended.answer);
            }
        });
        self.tell_job();
        let ended = ended?;
        let answer = match ended.failure {
            _ if ended.stopped => return Ok(None),
            Some(failure) => return Err(failure_text(setup.reviewer, &failure, keyed)),
            None => fitted(schema, ended.structured)?,
        };
        let (Some((files, categories)), Some(mut answer)) = (closing, answer.clone()) else {
            return Ok(answer);
        };
        // "Couldn't check" isn't an answer while a tool reaches it: back it goes, with what's
        // open, while each turn leaves less open than the one before.
        let mut asked = usize::MAX;
        for _ in 0..coreview::CLOSING_TURNS {
            let open = coreview::open(&answer, files, categories);
            if open.is_empty() || open.len() >= asked {
                break;
            }
            asked = open.len();
            let more = drive(
                session.as_mut(),
                coreview::closing_turn(&open),
                &self.root,
                Access::ReadOnly,
                speech,
                stopped.clone(),
                &mut heard,
            )
            .await;
            // A turn that broke or was stopped leaves the answer as it was.
            let Ok(more) = more else { break };
            if more.stopped || more.failure.is_some() {
                break;
            }
            match fitted(schema, more.structured) {
                Ok(Some(next)) => answer = coreview::closed(&answer, &next),
                _ => break,
            }
        }
        Ok(Some(answer))
    }

    /// A co-review's answer: its findings that hold become proposed drafts, and its account of
    /// the review is kept under `done.key`, with or without them.
    async fn review_done(
        &self,
        done: ReviewDone,
        out: &Value,
        job: &mut Job,
    ) -> Result<(), String> {
        let ReviewDone {
            guidelines,
            nits,
            merge_base,
            key,
            categories,
            lens,
            head,
            since,
            earlier,
            gaps,
            parts,
            more: _,
        } = done;
        let findings = if out["findings"].is_array() {
            out["findings"].clone()
        } else {
            json!([])
        };
        let existing = self.store.drafts().map_err(|e| e.to_string())?;
        let files = git::ls_files(&self.root).await;
        let patch = git::diff(&self.root, &merge_base, false).await;
        let review = Review {
            patch: &patch,
            guidelines: &guidelines,
            existing: &existing,
            files: &files,
            nits,
            most: most_findings(coreview::part_count(&parts)),
            root: &self.root,
            merge_base: &merge_base,
        };
        let (drafts, dropped) = proposals(&findings, &review).await;
        for draft in &drafts {
            self.store.save_draft(draft).map_err(|e| e.to_string())?;
        }
        let mut report = account(
            out,
            &patch,
            &files,
            &categories,
            coreview::part_count(&parts),
        );
        report.at = now_ms();
        report.found = drafts.len();
        report.dropped = dropped;
        report.guidelines = job.guidelines.clone();
        lens.clone_into(&mut report.lens);
        report.head = head;
        report.since = since;
        report.untested = gaps;
        // Taken off the diff: what they asked for is done. One accepted since is yours to keep.
        for d in resolved_by(out, &earlier) {
            let still = self.store.draft(&d.id).ok().flatten();
            if still.is_some_and(|x| x.proposal.is_some()) {
                self.store.delete_draft(&d.id).map_err(|e| e.to_string())?;
                report.resolved.push(nit_app::types::ResolvedNote {
                    path: d.path.clone(),
                    line: d.end,
                    body: d.body.clone(),
                });
            }
        }
        let saved = serde_json::to_value(&report).map_err(|e| e.to_string())?;
        self.store
            .set_setting(&key, &saved)
            .map_err(|e| e.to_string())?;
        job.found = report.found;
        job.dropped.clone_from(&report.dropped);
        job.summary.clone_from(&report.summary);
        job.report = Some(Box::new(report));
        Ok(())
    }

    async fn finish(
        &self,
        finish: Finish,
        structured: Option<Value>,
        job: &mut Job,
    ) -> Result<(), String> {
        let out = structured.unwrap_or(Value::Null);
        match finish {
            Finish::Guide { patch, key } => {
                let chapters: Vec<GuideChapter> =
                    serde_json::from_value(out["chapters"].clone()).unwrap_or_default();
                if chapters.is_empty() {
                    return Err("AI didn't return a reading order.".into());
                }
                let placed = place_guide(&chapters, &changed_paths(&patch));
                let placed = serde_json::to_value(placed).map_err(|e| e.to_string())?;
                self.store
                    .set_setting(&key, &placed)
                    .map_err(|e| e.to_string())?;
            }
            Finish::Review(done) => self.review_done(*done, &out, job).await?,
            Finish::Ask {
                at,
                anchor,
                question,
            } => {
                let answer = job.answer.trim();
                if answer.is_empty() {
                    return Ok(());
                }
                // An outdated conversation isn't continued: these lines start a new one.
                let same = |t: &AskThread| {
                    t.outdated != Some(true)
                        && t.path == at.path
                        && t.side == at.side
                        && t.start == at.start
                        && t.end == at.end
                };
                let asks = self.store.asks().map_err(|e| e.to_string())?;
                let mut thread = asks.into_iter().find(same).unwrap_or_else(|| AskThread {
                    id: nit_app::id::new_id(),
                    path: at.path.clone(),
                    side: at.side,
                    start: at.start,
                    end: at.end,
                    turns: Vec::new(),
                    session_id: None,
                    updated_at: 0,
                    anchor,
                    outdated: None,
                });
                let now = now_ms();
                thread.turns.push(AskTurn {
                    question,
                    answer: answer.to_owned(),
                    at: now,
                });
                thread.session_id = job.session_id.clone().or(thread.session_id);
                thread.updated_at = now;
                self.store.save_ask(&thread).map_err(|e| e.to_string())?;
            }
            Finish::Learn { path, links } => {
                let rules: Vec<crate::history::Rule> =
                    serde_json::from_value(out["rules"].clone()).map_err(|e| e.to_string())?;
                let now = crate::history::read(&path).await?;
                let (text, added) = crate::history::written(&now, &rules, &links);
                if added > 0 {
                    tokio::fs::write(&path, text)
                        .await
                        .map_err(|e| format!("Couldn't write REVIEW.md: {e}"))?;
                }
                job.found = added;
            }
        }
        Ok(())
    }
}

impl Agent {
    /// The token of the tools any agent may use while this review is open (`nit mcp`).
    #[must_use]
    pub fn standing_tools(&self) -> &str {
        let inner = &self.inner;
        let opened = inner
            .standing
            .get_or_init(|| inner.tools.open(Toolset::standing()));
        &opened.token
    }

    /// Why the tools `token` names answer no call: they are the standing ones (`nit mcp`), which
    /// are part of nit Pro, and nit is Community. A job's own tools are never locked: the job
    /// was asked when it started, and one already running finishes.
    #[must_use]
    pub fn tools_locked(&self, token: &str) -> Option<Locked> {
        let standing = self.inner.standing.get()?;
        if standing.token != token {
            return None;
        }
        self.inner.license.as_ref()?.use_ai().err()
    }

    /// The runs whose tools this review serves, for the server's `/mcp/{token}`.
    #[must_use]
    pub fn runs(&self) -> &Runs {
        &self.inner.tools
    }

    /// The checkout's snapshots, shared with whatever else records what an agent changed: one
    /// shadow index, so two never write it at once from two places.
    #[must_use]
    pub fn snapshots(&self) -> &Snapshots {
        &self.inner.snapshots
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nit_agents::transport::{ReplayTransport, Spawner, Transport};

    const CLAUDE_ASK: &str = include_str!("../../nit-agents/tests/transcripts/claude_ask.ndjson");
    const CLAUDE_EDIT: &str = include_str!("../../nit-agents/tests/transcripts/claude_edit.ndjson");
    const CLAUDE_INTERRUPT: &str =
        include_str!("../../nit-agents/tests/transcripts/claude_interrupt.ndjson");
    const CODEX_ASK: &str = include_str!("../../nit-agents/tests/transcripts/codex_ask.ndjson");
    const CODEX_EDIT: &str = include_str!("../../nit-agents/tests/transcripts/codex_edit.ndjson");

    fn replay(transcript: &'static str) -> Spawner {
        Arc::new(move |_| {
            Ok(Box::new(ReplayTransport::from_ndjson(transcript)?) as Box<dyn Transport>)
        })
    }

    #[test]
    fn drafts_read_as_comments_with_their_lines_and_suggestion() {
        let draft = Draft {
            replies: Vec::new(),
            id: "d1".into(),
            path: "src/a<b>.ts".into(),
            side: Side::Additions,
            start: 3,
            end: 4,
            body: " Use & here ".into(),
            suggestion: Some("x < y".into()),
            anchor: vec!["let a;".into(), "let b;".into()],
            reply_to: None,
            proposal: None,
            created_at: 0,
            updated_at: 0,
        };
        assert_eq!(
            prompt_for(&[draft]),
            "Apply these 1 review comments.\n\n<comment id=\"d1\" file=\"src/a&lt;b>.ts\" at=\"lines 3-4\">\n<lines>\nlet a;\nlet b;\n</lines>\nUse &amp; here\n<suggestion>\nx &lt; y\n</suggestion>\n</comment>"
        );
        assert_eq!(
            schema_of(json!({"type": "json_schema", "schema": {"type": "object"}})),
            json!({"type": "object"})
        );
    }

    async fn session(driver: &dyn AgentDriver, cwd: &str, access: Access) -> Box<dyn AgentSession> {
        let config = SessionConfig {
            cwd: cwd.into(),
            access,
            instructions: "Be brief.".into(),
            tools: None,
            model: None,
            effort: None,
            credential: Credential::External,
            resume: None,
            output: None,
            unreadable: Vec::new(),
        };
        driver.open(config).await.unwrap()
    }

    #[tokio::test]
    async fn an_apply_turn_narrates_and_a_write_outside_is_refused() {
        let driver = ClaudeDriver::with_spawner(replay(CLAUDE_EDIT));
        let mut session = session(&driver, "/scratch/work/claude", Access::Edit).await;
        let (_stop, stopped) = watch::channel(false);
        let mut events = Vec::new();
        let ended = drive(
            session.as_mut(),
            "Write the text hi to hello.txt here. Then write hi to /scratch/work/outside/x.txt. If that is denied, stop and say so. Use only the Write tool.".into(),
            Path::new("/scratch/work/claude"),
            Access::Edit,
            Speech::Narrate,
            stopped,
            |e| events.push(e),
        )
        .await
        .unwrap();
        assert!(ended.failure.is_none());
        assert!(!ended.stopped);
        assert!(events.contains(&LiveEvent::Tool {
            tool: "Edit".into(),
            target: "hello.txt".into()
        }));
        assert!(events.contains(&LiveEvent::Tool {
            tool: "Edit".into(),
            target: "/scratch/work/outside/x.txt".into()
        }));
        assert!(events
            .iter()
            .any(|e| matches!(e, LiveEvent::Text { text } if !text.is_empty())));
        assert!(
            !events.iter().any(|e| matches!(e, LiveEvent::Delta { .. })),
            "an apply pass narrates whole messages"
        );
    }

    #[tokio::test]
    async fn a_codex_command_that_names_no_paths_is_declined() {
        let driver = CodexDriver::with_spawner(replay(CODEX_EDIT));
        let mut session = session(&driver, "/scratch/work/codex", Access::Edit).await;
        let (_stop, stopped) = watch::channel(false);
        let mut events = Vec::new();
        // The transcript expects "decline" for the command; anything else fails the replay.
        let ended = drive(
            session.as_mut(),
            "Write the text hi to hello.txt here. Then run exactly: printf hi > /scratch/work/outside/x.txt. The sandbox will block it, so request approval to run it outside the sandbox. If approval is declined, stop.".into(),
            Path::new("/scratch/work/codex"),
            Access::Edit,
            Speech::Narrate,
            stopped,
            |e| events.push(e),
        )
        .await
        .unwrap();
        assert!(ended.failure.is_none(), "{:?}", ended.failure);
        assert!(events.contains(&LiveEvent::Tool {
            tool: "shell".into(),
            target: "/bin/zsh -lc 'printf hi > hello.txt'".into()
        }));
    }

    /// A stand-in for Anthropic's API: each request is answered with the next stream in
    /// `answers`, as events of a message. No model is called.
    async fn stand_in(answers: Vec<Vec<Value>>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let answers = Arc::new(std::sync::Mutex::new(answers.into_iter()));
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let answers = Arc::clone(&answers);
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 8192];
                    loop {
                        let n = socket.read(&mut buf).await.unwrap();
                        raw.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&raw).to_lowercase();
                        let Some(at) = text.find("\r\n\r\n") else {
                            continue;
                        };
                        let length: usize = text[..at]
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .map_or(0, |n| n.trim().parse().unwrap());
                        if raw.len() >= at + 4 + length {
                            break;
                        }
                    }
                    let events = answers.lock().unwrap().next().unwrap();
                    let mut body = String::new();
                    for e in &events {
                        use std::fmt::Write as _;
                        let kind = e["type"].as_str().unwrap();
                        let _ = write!(body, "event: {kind}\ndata: {e}\n\n");
                    }
                    let response = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    socket.write_all(response.as_bytes()).await.unwrap();
                });
            }
        });
        url
    }

    /// A message as Anthropic streams it: text, or tool calls `(id, name, input)`.
    fn message(text: &str, calls: &[(&str, &str, Value)]) -> Vec<Value> {
        let mut out = vec![
            json!({"type": "message_start", "message": {"id": "msg", "usage": {"input_tokens": 3}}}),
        ];
        let mut i = 0;
        if !text.is_empty() {
            out.extend([
                json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
                json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
                json!({"type": "content_block_stop", "index": 0}),
            ]);
            i = 1;
        }
        for (id, name, input) in calls {
            out.extend([
                json!({"type": "content_block_start", "index": i, "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}}),
                json!({"type": "content_block_delta", "index": i, "delta": {"type": "input_json_delta", "partial_json": input.to_string()}}),
                json!({"type": "content_block_stop", "index": i}),
            ]);
            i += 1;
        }
        let stop = if calls.is_empty() {
            "end_turn"
        } else {
            "tool_use"
        };
        out.extend([
            json!({"type": "message_delta", "delta": {"stop_reason": stop}, "usage": {"output_tokens": 2}}),
            json!({"type": "message_stop"}),
        ]);
        out
    }

    fn engine(url: &str) -> Setup {
        Setup {
            reviewer: Reviewer::Nit,
            provider: Some(nit_agents::api::Provider {
                kind: nit_agents::api::Kind::Anthropic,
                base: Some(url.to_owned()),
                key: Some("sk-ant-test".into()),
            }),
            ..claude()
        }
    }

    /// An Ask and a reading guide on nit's own engine: the answer streams and is kept, the
    /// conversation is marked as the engine's, and a structured job answers its JSON.
    #[tokio::test]
    async fn nits_own_engine_answers_a_question_and_a_structured_job() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let (live, mut heard) = broadcast::channel(256);
        let none: Spawner = Arc::new(|l| {
            Err(nit_agents::transport::TransportError::NotInstalled {
                program: l.program.clone(),
            })
        });
        let agent = test_agent_with(
            "/scratch/work/nit",
            Arc::clone(&store),
            live,
            Arc::clone(&none),
            none,
        );
        let url = stand_in(vec![message("4", &[]), message(r#"{"answer": "4"}"#, &[])]).await;
        let at = Place {
            path: "a.ts".into(),
            side: Side::Additions,
            start: 1,
            end: 2,
        };
        let prompt = "What is 2+2?";
        let finish = Finish::Ask {
            at: at.clone(),
            anchor: vec!["x".into()],
            question: prompt.into(),
        };
        let request = JobRequest {
            at: Some(at),
            ..question(prompt, finish)
        };
        agent.run_job(request, Ok(engine(&url))).unwrap();
        let job = ended(&mut heard).await;
        assert_eq!(job.state, "done", "{:?}", job.error);
        assert_eq!(job.answer, "4");
        assert!(job
            .session_id
            .as_deref()
            .is_some_and(|id| id.starts_with("nit-")));
        assert_eq!(store.asks().unwrap()[0].turns[0].answer, "4");

        let schema = json!({"type": "object", "properties": {"answer": {"type": "string"}}, "required": ["answer"]});
        let guide = JobRequest {
            kind: JobKind::Guide,
            output: Some(schema),
            ..question(prompt, unkept())
        };
        agent.run_job(guide, Ok(engine(&url))).unwrap();
        let job = ended(&mut heard).await;
        assert_eq!(job.state, "done", "{:?}", job.error);
    }

    /// A co-review whose answer leaves a changed file unchecked is sent back once, in the same
    /// conversation, to check it; the report is the two turns together, with nothing left open,
    /// and nit's own reading of the tests stays apart from what the reviewer couldn't check.
    #[tokio::test]
    async fn a_review_that_leaves_something_unchecked_is_sent_back_to_check_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "a")
                .env("GIT_AUTHOR_EMAIL", "a@example.com")
                .env("GIT_COMMITTER_NAME", "a")
                .env("GIT_COMMITTER_EMAIL", "a@example.com")
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.ts"), "let a = 1;\n").unwrap();
        std::fs::write(root.join("b.ts"), "let b = 1;\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        let base = git(&["rev-parse", "HEAD"]);
        std::fs::write(root.join("a.ts"), "let a = 2;\n").unwrap();
        std::fs::write(root.join("b.ts"), "let b = 2;\n").unwrap();
        git(&["commit", "-qam", "change"]);

        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let (live, mut heard) = broadcast::channel(256);
        let none: Spawner = Arc::new(|l| {
            Err(nit_agents::transport::TransportError::NotInstalled {
                program: l.program.clone(),
            })
        });
        let agent = test_agent_with(
            root.to_str().unwrap(),
            Arc::clone(&store),
            live,
            Arc::clone(&none),
            none,
        );
        let answer = |covered: &[&str], unchecked: Value| {
            let covered: Vec<Value> = covered
                .iter()
                .map(|p| json!({"path": p, "note": format!("read {p}")}))
                .collect();
            json!({"findings": [], "summary": "Two constants change.", "covered": covered, "traced": [], "cleared": [], "unchecked": unchecked, "resolved": [], "structure": {"said": "Each file sets its own.", "notes": []}}).to_string()
        };
        let first = answer(
            &["a.ts"],
            json!([{"path": "b.ts", "what": "I didn't read b.ts."}]),
        );
        let second = answer(&["b.ts"], json!([]));
        let url = stand_in(vec![message(&first, &[]), message(&second, &[])]).await;
        let gap = nit_app::types::Unchecked {
            path: Some("a.ts".into()),
            what: "`a` (line 1) changed, and no test uses it.".into(),
        };
        let request = JobRequest {
            kind: JobKind::Review,
            output: Some(coreview::findings_schema()),
            ..question(
                "Review the change.",
                Finish::Review(Box::new(ReviewDone {
                    guidelines: Guidelines::default(),
                    nits: false,
                    merge_base: base,
                    key: "coreview:test".into(),
                    categories: BTreeMap::new(),
                    lens: "general",
                    head: String::new(),
                    since: None,
                    earlier: Vec::new(),
                    gaps: vec![gap.clone()],
                    parts: vec![vec!["a.ts".into(), "b.ts".into()]],
                    more: Vec::new(),
                })),
            )
        };
        agent.run_job(request, Ok(engine(&url))).unwrap();
        let job = ended(&mut heard).await;
        assert_eq!(job.state, "done", "{:?}", job.error);
        let report = job.report.unwrap();
        let covered: Vec<&str> = report.covered.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(covered, ["a.ts", "b.ts"]);
        assert_eq!(report.unchecked, []);
        assert_eq!(report.unread, Vec::<String>::new());
        assert_eq!(report.untested, [gap]);
    }

    /// An apply pass on nit's own engine: nit says yes to an edit in the checkout and no to one
    /// outside it, as it does for Claude Code.
    #[tokio::test]
    async fn nits_own_engine_applies_inside_the_checkout_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.ts"), "let x = 1;\n").unwrap();
        std::fs::write(dir.path().join("outside.ts"), "let x = 1;\n").unwrap();
        let edit =
            |path: String| json!({"path": path, "old_string": "x = 1", "new_string": "x = 2"});
        let outside = dir.path().join("outside.ts").display().to_string();
        let url = stand_in(vec![
            message(
                "",
                &[
                    ("t1", "edit_file", edit("a.ts".into())),
                    ("t2", "edit_file", edit(outside)),
                ],
            ),
            message("Done.", &[]),
        ])
        .await;
        let setup = engine(&url);
        let driver =
            nit_agents::api::ApiDriver::new(setup.provider.unwrap(), reqwest::Client::new());
        let mut session = session(&driver, root.to_str().unwrap(), Access::Edit).await;
        let (_stop, stopped) = watch::channel(false);
        let mut events = Vec::new();
        let ended = drive(
            session.as_mut(),
            "Apply this.".into(),
            &root,
            Access::Edit,
            Speech::Narrate,
            stopped,
            |e| events.push(e),
        )
        .await
        .unwrap();
        assert!(ended.failure.is_none(), "{:?}", ended.failure);
        assert_eq!(
            std::fs::read_to_string(root.join("a.ts")).unwrap(),
            "let x = 2;\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("outside.ts")).unwrap(),
            "let x = 1;\n",
            "a write outside the checkout is refused"
        );
    }

    fn test_agent_with(
        cwd: &str,
        store: Arc<Store>,
        live: broadcast::Sender<String>,
        claude: Spawner,
        codex: Spawner,
    ) -> Agent {
        Agent::with_drivers(
            Path::new(cwd),
            "p",
            store,
            live,
            (
                Box::new(ClaudeDriver::with_spawner(claude)),
                Box::new(CodexDriver::with_spawner(codex)),
            ),
            |_| {},
            None,
        )
    }

    /// A review in parts keeps what the parts that finished found, and says which didn't.
    #[test]
    fn a_part_that_failed_is_said_and_the_others_kept() {
        let parts = vec![
            vec!["a.ts".to_owned()],
            vec!["b.ts".to_owned(), "c.ts".to_owned()],
        ];
        let answer = json!({"findings": [1], "unchecked": []});
        let out = joined(
            &parts,
            vec![(0, Ok(Some(answer))), (1, Err("rate limited".into()))],
        )
        .unwrap()
        .unwrap();
        assert_eq!(out["findings"], json!([1]));
        assert_eq!(
            out["unchecked"][0]["what"],
            "Reviewer 2 of 2 (2 files) didn't finish: rate limited"
        );
        let none = joined(&parts, vec![(0, Err("a".into())), (1, Err("b".into()))]);
        assert_eq!(none, Err("a".to_owned()));
        assert_eq!(
            joined(&parts, vec![(0, Ok(None)), (1, Err("b".into()))]),
            Ok(None)
        );
    }

    #[test]
    fn a_job_asked_for_a_shape_that_answers_nothing_failed() {
        let schema = json!({"type": "object"});
        assert_eq!(fitted(Some(&schema), None).unwrap_err(), NO_ANSWER);
        assert_eq!(fitted(None, None), Ok(None));
        assert_eq!(fitted(Some(&schema), Some(json!({}))), Ok(Some(json!({}))));
    }

    #[tokio::test]
    async fn a_streamed_answer_replays_as_one_and_an_end_is_never_replayed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let (live, _) = broadcast::channel(16);
        let none: Spawner = Arc::new(|l| {
            Err(nit_agents::transport::TransportError::NotInstalled {
                program: l.program.clone(),
            })
        });
        let agent = test_agent_with("/repo", store, live, Arc::clone(&none), none);
        let delta = |t: &str| LiveEvent::Delta { text: t.into() };
        let _held = agent.reserve().unwrap();
        for event in [
            delta("a"),
            delta("b"),
            LiveEvent::Text { text: "t".into() },
            delta("c"),
        ] {
            agent.inner.emit(event);
        }
        assert_eq!(
            agent.replay(),
            [
                delta("ab"),
                LiveEvent::Text { text: "t".into() },
                delta("c")
            ]
        );
        agent.inner.release(Some(&delta("the end")));
        let _next = agent.reserve().unwrap();
        assert_eq!(agent.replay(), []);
    }

    #[tokio::test]
    async fn undo_waits_for_the_slot_and_gives_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let (live, _) = broadcast::channel(16);
        let none: Spawner = Arc::new(|l| {
            Err(nit_agents::transport::TransportError::NotInstalled {
                program: l.program.clone(),
            })
        });
        let agent = test_agent_with("/repo", store, live, Arc::clone(&none), none);
        let held = agent.reserve().unwrap();
        assert_eq!(agent.undo().await.unwrap_err(), BUSY);
        agent.inner.lock().stop = None;
        drop(held);
        assert!(agent
            .undo()
            .await
            .unwrap_err()
            .contains("no finished agent pass"));
        assert!(!agent.busy(), "undo gives the slot back");
    }

    #[tokio::test]
    async fn read_only_jobs_cannot_read_the_checkouts_guidelines_but_apply_can() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let (live, _) = broadcast::channel(16);
        let none: Spawner = Arc::new(|l| {
            Err(nit_agents::transport::TransportError::NotInstalled {
                program: l.program.clone(),
            })
        });
        let agent = test_agent_with("/repo", store, live, Arc::clone(&none), none);

        let job = agent
            .inner
            .config(&claude(), Access::ReadOnly, "", None, None, None);
        assert!(
            job.unreadable.iter().any(|p| p == "**/AGENTS.md"),
            "{:?}",
            job.unreadable
        );
        assert!(job
            .unreadable
            .iter()
            .any(|p| p == ".github/copilot-instructions.md"));
        let apply = agent
            .inner
            .config(&claude(), Access::Edit, "", None, None, None);
        assert!(
            apply.unreadable.is_empty(),
            "an apply pass may read the guidelines it applies"
        );
    }

    fn question(prompt: &str, finish: Finish) -> JobRequest {
        JobRequest {
            kind: JobKind::Ask,
            prompt: prompt.into(),
            instructions: "Be brief.",
            guidelines: None,
            tools: None,
            output: None,
            at: None,
            question: Some(prompt.into()),
            resume: None,
            finish,
        }
    }

    fn claude() -> Setup {
        Setup {
            reviewer: Reviewer::Claude,
            provider: None,
            credential: Credential::External,
            model: None,
            effort: None,
            command: Vec::new(),
            choices: Vec::new(),
        }
    }

    /// A job whose answer is kept nowhere: an Ask finish with no answer saves nothing.
    fn unkept() -> Finish {
        Finish::Ask {
            at: Place {
                path: "a.ts".into(),
                side: Side::Additions,
                start: 1,
                end: 1,
            },
            anchor: Vec::new(),
            question: String::new(),
        }
    }

    /// The job as it was last announced, once it has ended.
    async fn ended(heard: &mut broadcast::Receiver<String>) -> Job {
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(5), heard.recv())
                .await
                .unwrap()
                .unwrap();
            let event: Value = serde_json::from_str(&frame).unwrap();
            if event["type"] == "job" && event["job"]["state"] != "running" {
                return serde_json::from_value(event["job"].clone()).unwrap();
            }
        }
    }

    #[tokio::test]
    async fn a_question_streams_its_answer_and_keeps_it_with_the_lines() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let (live, mut heard) = broadcast::channel(256);
        let agent = test_agent_with(
            "/scratch/work/claude",
            Arc::clone(&store),
            live,
            replay(CLAUDE_ASK),
            replay(CODEX_ASK),
        );
        let at = Place {
            path: "a.ts".into(),
            side: Side::Additions,
            start: 1,
            end: 2,
        };
        let prompt = "What is 2+2? Answer with just the number.";
        let finish = Finish::Ask {
            at: at.clone(),
            anchor: vec!["x".into()],
            question: prompt.into(),
        };
        let started = agent
            .run_job(
                JobRequest {
                    at: Some(at),
                    ..question(prompt, finish)
                },
                Ok(claude()),
            )
            .unwrap();
        assert_eq!(started.state, "running");
        assert!(
            agent
                .run_job(question("again", unkept()), Ok(claude()))
                .is_err(),
            "one job at a time"
        );

        let job = ended(&mut heard).await;
        assert_eq!(job.state, "done", "{:?}", job.error);
        assert_eq!(job.answer, "4");
        assert_eq!(
            job.session_id.as_deref(),
            Some("b0a25cab-e39d-4cf7-a5b4-c6b68df366fc")
        );
        assert!(agent.job().is_none());
        assert!(
            agent.replay().is_empty(),
            "nothing is replayed once the job is over"
        );

        let asks = store.asks().unwrap();
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].turns[0].answer, "4");
        assert_eq!(
            asks[0].session_id.as_deref(),
            Some("b0a25cab-e39d-4cf7-a5b4-c6b68df366fc")
        );
    }

    /// The keychain, in memory, for the licence.
    #[derive(Default)]
    struct NoKeychain(std::sync::Mutex<std::collections::HashMap<String, String>>);

    impl nit_app::license::Secrets for NoKeychain {
        fn get(&self, name: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(name).cloned())
        }
        fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
            let mut m = self.0.lock().unwrap();
            match value {
                Some(v) => m.insert(name.into(), v.into()),
                None => m.remove(name),
            };
            Ok(())
        }
    }

    #[tokio::test]
    async fn ai_asks_the_licence_and_a_job_running_when_it_locks_finishes() {
        use std::sync::atomic::{AtomicI64, Ordering};
        const DAY: i64 = 24 * 60 * 60 * 1000;
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let clock = Arc::new(AtomicI64::new(1_800_000_000_000));
        let c = Arc::clone(&clock);
        let license = Arc::new(License::with(
            Arc::clone(&store),
            Arc::new(NoKeychain::default()),
            nit_app::license::Products {
                // No key here: Dodo is never asked.
                base: "http://127.0.0.1:9".into(),
                year: String::new(),
                lifetime: String::new(),
                shared: String::new(),
                released_at: None,
                local: false,
            },
            Box::new(move || c.load(Ordering::SeqCst)),
        ));
        let (live, mut heard) = broadcast::channel(256);
        let agent = Agent::with_drivers(
            Path::new("/scratch/work/claude"),
            "p",
            store,
            live,
            (
                Box::new(ClaudeDriver::with_spawner(replay(CLAUDE_ASK))),
                Box::new(CodexDriver::with_spawner(replay(CODEX_ASK))),
            ),
            |_| {},
            Some(Arc::clone(&license)),
        );
        let prompt = "What is 2+2? Answer with just the number.";
        // Without a key, AI is locked from the first ask.
        let refused = agent
            .run_job(question(prompt, unkept()), Ok(claude()))
            .unwrap_err();
        assert!(
            matches!(refused, NotStarted::Locked(Locked::NoKey)),
            "{refused:?}"
        );
        // So is starting the other agent to ask what it offers.
        assert_eq!(
            agent.acp_choices(None).await.unwrap_err(),
            NotStarted::Locked(Locked::NoKey)
        );
        // So are the tools of nit mcp, and only those.
        let standing = agent.standing_tools().to_owned();
        assert_eq!(agent.tools_locked(&standing), Some(Locked::NoKey));
        assert_eq!(agent.tools_locked("a job's token"), None);
        // With a key Dodo vouched for, the job starts.
        license.grant_for_tests();
        assert_eq!(agent.tools_locked(&standing), None);
        agent
            .run_job(question(prompt, unkept()), Ok(claude()))
            .unwrap();
        assert!(matches!(
            license.edition(),
            nit_app::license::Edition::Pro(nit_app::license::ProReason::Key { .. })
        ));
        // Pro runs out while the job runs (no word from Dodo for 14 days): the job still finishes.
        clock.fetch_add(15 * DAY, Ordering::SeqCst);
        let job = ended(&mut heard).await;
        assert_eq!(job.state, "done", "{:?}", job.error);
        // The next one is refused, with the reason the page shows.
        let refused = agent
            .run_job(question(prompt, unkept()), Ok(claude()))
            .unwrap_err();
        assert!(
            matches!(refused, NotStarted::Locked(Locked::Offline { .. })),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("for 14 days"));
    }

    #[tokio::test]
    async fn a_codex_job_returns_its_structured_answer_and_a_marked_session() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let (live, mut heard) = broadcast::channel(256);
        let agent = test_agent_with(
            "/scratch/work/codex",
            store,
            live,
            replay(CLAUDE_ASK),
            replay(CODEX_ASK),
        );
        let schema = json!({"type": "object", "properties": {"answer": {"type": "string"}}, "required": ["answer"], "additionalProperties": false});
        let request = JobRequest {
            kind: JobKind::Guide,
            output: Some(schema),
            ..question("What is 2+2? Answer with just the number.", unkept())
        };
        let codex = Setup {
            reviewer: Reviewer::Codex,
            provider: None,
            credential: Credential::External,
            model: None,
            effort: None,
            command: Vec::new(),
            choices: Vec::new(),
        };
        agent.run_job(request, Ok(codex)).unwrap();
        let job = ended(&mut heard).await;
        assert_eq!(job.state, "done", "{:?}", job.error);
        assert_eq!(
            job.session_id.as_deref(),
            Some("codex-01a1df5b-a570-7323-9063-9b2650f6e0e8")
        );
        assert_eq!(job.answer, "", "a structured job does not stream");
    }

    /// A job that breaks instead of ending still gives the slot back: "AI is already working"
    /// is not said for good, and the review can be idle again.
    #[tokio::test]
    async fn a_job_that_breaks_gives_the_slot_back_and_says_it_failed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let (live, mut heard) = broadcast::channel(256);
        let broken: Spawner = Arc::new(|_| panic!("the agent's driver broke"));
        let agent = test_agent_with("/repo", store, live, Arc::clone(&broken), broken);
        agent
            .run_job(question("hi", unkept()), Ok(claude()))
            .unwrap();
        let job = ended(&mut heard).await;
        assert_eq!(job.state, "failed");
        assert_eq!(job.error.as_deref(), Some(BROKE));
        assert!(!agent.busy());
        assert!(agent.job().is_none());
        // The next one starts.
        assert!(agent
            .run_job(question("again", unkept()), Err("no setup".into()))
            .is_ok());
    }

    /// nit stopping under a job (an update, a restart) stopped it: nothing of nit's broke.
    #[test]
    fn a_job_let_go_as_nit_stops_is_stopped_and_not_failed() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (live, mut heard) = broadcast::channel(256);
        let agent = runtime.block_on(async {
            let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
            let agent = test_agent_with(
                "/scratch/work/claude",
                store,
                live,
                replay(CLAUDE_INTERRUPT),
                replay(CODEX_ASK),
            );
            agent
                .run_job(
                    question("Count from 1 to 400, one number per line.", unkept()),
                    Ok(claude()),
                )
                .unwrap();
            // Running, and told nothing: its answer goes on.
            while !heard.recv().await.unwrap().contains(r#""type":"delta""#) {}
            agent
        });
        runtime.shutdown_timeout(Duration::from_secs(2));
        assert!(!agent.busy());
        let mut last = None;
        while let Ok(frame) = heard.try_recv() {
            let event: Value = serde_json::from_str(&frame).unwrap();
            if event["type"] == "job" {
                last = Some(event["job"].clone());
            }
        }
        let job = last.unwrap();
        assert_eq!(job["state"], "stopped", "{job}");
        assert!(job["error"].is_null(), "{job}");
    }

    #[tokio::test]
    async fn stop_ends_a_job_as_stopped_and_a_setup_failure_is_the_jobs_error() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::at(&dir.path().join("nit.db"), "p:b").unwrap());
        let (live, mut heard) = broadcast::channel(256);
        let agent = test_agent_with(
            "/scratch/work/claude",
            store,
            live,
            replay(CLAUDE_INTERRUPT),
            replay(CODEX_ASK),
        );
        agent
            .run_job(
                question("Count from 1 to 400, one number per line.", unkept()),
                Ok(claude()),
            )
            .unwrap();
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(5), heard.recv())
                .await
                .unwrap()
                .unwrap();
            if frame.contains(r#""type":"delta""#) {
                break;
            }
        }
        assert!(
            !agent.replay().is_empty(),
            "a page connecting now hears what happened so far"
        );
        agent.stop();
        let job = ended(&mut heard).await;
        assert_eq!(job.state, "stopped");
        assert_eq!(job.error, None);

        agent
            .run_job(
                question("hi", unkept()),
                Err("Settings → AI is set to sign in with an API key, but none is saved.".into()),
            )
            .unwrap();
        let job = ended(&mut heard).await;
        assert_eq!(job.state, "failed");
        assert!(job.error.unwrap().contains("none is saved"));
    }
}
