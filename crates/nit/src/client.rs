//! `nit` as the daemon's client (`daemon.rs`): it finds the daemon or starts it in the
//! background, asks it to open a review, opens the browser and leaves. And `nit stop`,
//! `nit logs`, `nit service` and `nit --attach`.

use std::fmt::Write as _;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::app::{selfcmd, VERSION};
use crate::daemon::{build, files};
use nit_app::store::{home, private_data_dir};
use nit_app::term::{self, color as c, explained, NitError};

/// One request to the daemon and its answer.
///
/// # Errors
/// When no daemon is listening, or it answered nothing.
pub async fn ask(request: &Value) -> std::io::Result<Value> {
    let stream = tokio::net::UnixStream::connect(crate::daemon::socket()?).await?;
    let (read, mut write) = stream.into_split();
    write.write_all(format!("{request}\n").as_bytes()).await?;
    let mut line = String::new();
    BufReader::new(read).read_line(&mut line).await?;
    serde_json::from_str(&line).map_err(std::io::Error::other)
}

async fn hello() -> Option<Value> {
    tokio::time::timeout(Duration::from_secs(2), ask(&json!({"cmd": "hello"})))
        .await
        .ok()?
        .ok()
}

/// Whether the daemon's lock is free: no daemon is running, or one is on its way out.
fn lock_free() -> bool {
    let Ok(file) = std::fs::OpenOptions::new().write(true).open(files().lock) else {
        return true;
    };
    file.try_lock().is_ok()
}

/// Starts `exe` with `args` (a daemon) in the background: its own process group (a ⌃C here
/// doesn't reach it), its output in the log.
///
/// # Errors
/// When the log can't be opened or the program started.
pub fn start(exe: &Path, args: &[&str]) -> anyhow::Result<()> {
    use std::os::unix::process::CommandExt;
    private_data_dir()?;
    let log_path = files().log;
    // One older log is kept.
    if std::fs::metadata(&log_path).is_ok_and(|m| m.len() > 5 * 1024 * 1024) {
        let _ = std::fs::rename(&log_path, log_path.with_extension("log.1"));
    }
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    std::process::Command::new(exe)
        .args(args)
        .current_dir(home())
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .process_group(0)
        .spawn()?;
    Ok(())
}

/// Asks the daemon to stop and waits until it has (ten seconds at most). False when none ran.
async fn stop_and_wait() -> bool {
    if ask(&json!({"cmd": "stop"})).await.is_err() {
        return false;
    }
    for _ in 0..200 {
        if lock_free() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    true
}

/// The `PATH` of the shell nit was last run from: what a nit started by its app or at login, which
/// have the system's short one, finds git, the agents and the language servers with.
#[must_use]
pub fn shell_path() -> String {
    std::fs::read_to_string(shell_path_file())
        .ok()
        .filter(|p| !p.is_empty())
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default()
}

fn shell_path_file() -> PathBuf {
    nit_app::store::data_dir().join("path")
}

/// Keeps this shell's `PATH` for `shell_path`.
fn keep_shell_path() {
    let Ok(path) = std::env::var("PATH") else {
        return;
    };
    if std::fs::read_to_string(shell_path_file()).ok().as_deref() != Some(&path) {
        let _ = private_data_dir();
        // Without it nit started by its app has the system's PATH, as before.
        let _ = std::fs::write(shell_path_file(), path);
    }
}

/// The daemon's hello, starting one (or replacing one from another build) when needed; and
/// whether it was started now.
///
/// # Errors
/// Explained, when the daemon doesn't come up.
pub async fn connect_or_start() -> anyhow::Result<(Value, bool)> {
    connect_or_start_as(false).await
}

/// How a daemon is started in place of one that ran as a login service, or didn't: a login
/// service stays one (it stays up until stopped), whoever replaces it.
fn daemon_args(service: bool) -> &'static [&'static str] {
    if service {
        &["daemon", "--service"]
    } else {
        &["daemon"]
    }
}

/// `connect_or_start`, where a daemon started now takes the place of one that was (`service`)
/// or wasn't a login service. One replaced here for being another build says which it was.
async fn connect_or_start_as(service: bool) -> anyhow::Result<(Value, bool)> {
    let mine = build();
    let mut service = service;
    match hello().await {
        Some(h) if h["build"] == mine.as_str() => return Ok((h, false)),
        // Another build (nit was updated or rebuilt): this one takes over.
        Some(h) => {
            service = service || h["service"] == true;
            stop_and_wait().await;
        }
        None => {}
    }
    start(&std::env::current_exe()?, daemon_args(service))?;
    for _ in 0..300 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if let Some(h) = hello().await {
            if h["build"] == mine.as_str() {
                return Ok((h, true));
            }
        }
    }
    Err(explained(
        "nit's server didn't start",
        last_lines(5),
        "See what it said with nit logs.",
    ))
}

fn last_lines(n: usize) -> Option<String> {
    let text = std::fs::read_to_string(files().log).ok()?;
    let lines: Vec<&str> = text.lines().collect();
    Some(lines[lines.len().saturating_sub(n)..].join("\n")).filter(|t| !t.is_empty())
}

/// Opens `url` in the browser; false when nit can't, so the caller prints it instead: told not to
/// (`NIT_NO_OPEN=1`), in an SSH session (a browser there opens on the wrong machine), no opener,
/// or the opener failed. An opener still running after two seconds (xdg-open waiting on a
/// browser it started) counts as opened.
async fn open_browser(url: &str) -> bool {
    let remote = ["SSH_CONNECTION", "SSH_TTY"]
        .iter()
        .any(|v| std::env::var_os(v).is_some());
    if remote || std::env::var("NIT_NO_OPEN").as_deref() == Ok("1") {
        return false;
    }
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let Ok(mut child) = tokio::process::Command::new(program)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
        Ok(status) => status.is_ok_and(|s| s.success()),
        Err(_) => true,
    }
}

/// When nit couldn't open the browser: the sign-in link to open by hand, and what it does.
fn print_link(link: &str) {
    term::print(&format!("  {}  {}", c::green("➜"), c::cyan(link)));
    term::print(&c::dim(
        "     Open it to sign this browser in: it works once, within two minutes.",
    ));
    term::print("");
}

/// `nit [target]`: opens the review in the daemon and the browser.
///
/// # Errors
/// Explained, when the review can't be opened.
pub async fn review(target: Option<String>, attach: bool) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;
    // Said here, before any server starts for nothing.
    if nit_repo::git::repo_root(&cwd).await.is_none() {
        return Err(explained(
            "This isn't a git repository",
            Some(format!("{} isn't inside one.", term::tilde(&cwd))),
            "Run nit from inside the repository you want to review.",
        ));
    }
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        keep_shell_path();
    }
    let (_, started) = term::try_task("Starting nit", connect_or_start(), |(_, started)| {
        if *started {
            "Started nit in the background".into()
        } else {
            "nit is running".into()
        }
    })
    .await?;
    let _ = started;
    let reply = open(&cwd, target.as_deref()).await?;
    let r = &reply["review"];
    let text = |k: &str| r[k].as_str().unwrap_or_default().to_owned();
    let count = |k: &str| usize::try_from(r[k].as_u64().unwrap_or(0)).unwrap_or(0);
    let root = PathBuf::from(text("root"));
    // A tab that already shows this review is kept: running nit again in the same repository
    // doesn't pile up tabs. `nit --attach` and `o` open one all the same.
    let showing = r["showing"].as_bool().unwrap_or(false);
    let opened = showing || open_browser(&text("link")).await;
    term::banner(&term::Banner {
        title: r["title"].as_str(),
        pr: r["pr"].as_u64(),
        branch: &text("branch"),
        base: &text("base"),
        files: count("files"),
        add: count("add"),
        del: count("del"),
        url: &text("url"),
        root: &root,
    });
    if !opened {
        print_link(&text("link"));
    } else if showing {
        term::log(
            &c::dim("Already open in your browser: nit kept that tab and didn't open another."),
            &[],
        );
    }
    for n in reply["notices"].as_array().into_iter().flatten() {
        let detail: Vec<String> = n[1]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_str().map(str::to_owned))
            .collect();
        term::log(n[0].as_str().unwrap_or_default(), &detail);
    }
    if let Some(v) = selfcmd::update_notice() {
        term::log(
            &format!(
                "{} nit {v} is out {}",
                c::cyan("↑"),
                c::dim(&format!("(you have {VERSION}) · run nit update"))
            ),
            &[],
        );
    }
    if attach {
        return attach_to(&cwd, target).await;
    }
    term::print(&c::dim(
        "  nit keeps serving in the background. nit --attach shows its log, nit stop stops it.",
    ));
    term::print("");
    Ok(())
}

/// `nit mcp`: nit's code tools for any agent, as an MCP server on stdin and stdout. Each line
/// read is one JSON-RPC message, passed to the tools of the review this folder means (`repo`, or
/// the folder it runs in), or the one the agent chose with `review` (answered here: choosing
/// is the client's, since it is the address the messages go to that changes); each answer is one
/// line written. Nothing else goes to stdout.
///
/// Started where there is no review to serve (an app that starts its servers outside any
/// project, like Claude Desktop), it follows the review open in nit, and with none open it
/// stays up: it answers the handshake itself, and each call says how to choose a review.
///
/// # Errors
/// When nit can't be started, or stdout closes.
pub async fn mcp(repo: Option<PathBuf>) -> anyhow::Result<()> {
    let folder = match repo {
        Some(repo) => repo,
        None => std::env::current_dir()?,
    };
    let (hello, _) = connect_or_start().await?;
    let mut tools = None;
    // Why the folder's own review didn't open, said with every call until one is chosen.
    let mut why = String::new();
    match tools_address(&folder, None).await {
        Ok(served) => tools = Some(served),
        Err(e) => {
            // What failed, without the hint the CLI gives with it (run nit here): the call's
            // own answer says how to choose a review.
            let what: Vec<&str> = ["title", "detail"]
                .iter()
                .filter_map(|k| e[*k].as_str())
                .map(|t| t.trim_end_matches('.'))
                .collect();
            why = format!(" ({})", what.join(": "));
        }
    }
    let mut session = Session {
        folder,
        target: None,
        tools,
        why,
        build: hello["build"].clone(),
        version: None,
        http: reqwest::Client::new(),
    };
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        // The revision the client speaks: in initialize's params, or from 2026-07-28 in every
        // request's _meta.
        let asked = message["params"]["protocolVersion"].as_str().or_else(|| {
            message["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str()
        });
        if let Some(asked) = asked {
            session.version = Some(asked.to_owned());
        }
        // A caller that sent a progress token hears every few seconds that nit is still at it,
        // which also keeps it from giving up on a long first review.
        let token = message["params"]["_meta"]["progressToken"].clone();
        let mut notes = Vec::new();
        let answer = {
            let work = session.answer(message, &mut notes);
            tokio::pin!(work);
            let mut tick = tokio::time::interval(PROGRESS_EVERY);
            tick.tick().await;
            let mut ticks = 0u64;
            loop {
                tokio::select! {
                    answer = &mut work => break answer?,
                    _ = tick.tick(), if !token.is_null() => {
                        ticks += 1;
                        let seconds = ticks * PROGRESS_EVERY.as_secs();
                        let progress = json!({"jsonrpc": "2.0", "method": "notifications/progress",
                            "params": {"progressToken": token, "progress": ticks,
                                "message": format!("nit is still answering ({seconds}s)")}});
                        out.write_all(format!("{progress}\n").as_bytes()).await?;
                        out.flush().await?;
                    }
                }
            }
        };
        for line in notes.into_iter().chain(answer) {
            out.write_all(format!("{line}\n").as_bytes()).await?;
        }
        out.flush().await?;
    }
    Ok(())
}

/// How often a caller with a progress token hears that a call is still being answered.
const PROGRESS_EVERY: Duration = Duration::from_secs(3);

/// What `nit mcp` keeps between messages: the review the tools answer for, and how to reach it.
struct Session {
    folder: PathBuf,
    /// The review the agent chose; none is the folder's branch.
    target: Option<String>,
    tools: Option<Tools>,
    /// Why the folder's own review didn't open, said with every call until one is chosen.
    why: String,
    /// The nit behind these tools: when another build answers after a reconnect (nit was
    /// updated and restarted), its tools may differ, and the client is told to list them again.
    build: Value,
    version: Option<String>,
    http: reqwest::Client,
}

impl Session {
    /// The answer to one message, if it wants one; notifications to send before it go in
    /// `notes`.
    async fn answer(
        &mut self,
        message: Value,
        notes: &mut Vec<Value>,
    ) -> anyhow::Result<Option<Value>> {
        let Self {
            folder,
            target,
            tools,
            why,
            build,
            version,
            http,
        } = self;
        // A stream of notifications: the daemon answers each request once, and a changed tool
        // list reaches the client as notifications/tools/list_changed on stdout instead.
        if message["method"] == "subscriptions/listen" {
            return Ok(Some(json!({"jsonrpc": "2.0", "id": message["id"],
                "error": {"code": -32601, "message": "not supported: subscriptions/listen"}})));
        }
        // A batch that chooses a review: chosen here first, the rest sent on for it.
        let (message, chosen) = choose_batched(message, folder, target, tools).await;
        if nothing_left(&message, chosen.as_ref()) {
            let empty = json!({"content": [{"type": "text", "text": ""}], "isError": false});
            let empty = json!({"jsonrpc": "2.0", "id": message["id"],
                "result": nit_ai::tools::complete(&message, empty)});
            return Ok(Some(with_review(empty, chosen)));
        }
        let answer = if let Some(args) = review_call(&message) {
            let said = choose(folder, target, tools, args).await;
            let whole = message["params"]["name"] == "review";
            Some(
                reviewed(
                    &message,
                    said,
                    whole,
                    http,
                    tools.as_ref(),
                    version.as_deref(),
                    args,
                )
                .await,
            )
        } else {
            // No review yet: the one a page shows, once there is one.
            if tools.is_none() && message["method"] == "tools/call" {
                if let Ok(open) = tools_address(folder, Some("open")).await {
                    *target = Some("open".to_owned());
                    *tools = Some(open);
                }
            }
            match tools {
                None => nit_ai::tools::unreviewed(&message, crate::app::VERSION, why),
                Some(served) => {
                    let mut answer = post(http, served, version.as_deref(), &message).await;
                    // The review was closed for idleness, or nit restarted: its tools have a
                    // new address.
                    if answer.is_none() {
                        let (hello, _) = connect_or_start().await?;
                        *tools = tools_address(folder, target.as_deref()).await.ok();
                        if hello["build"] != *build {
                            *build = hello["build"].clone();
                            notes.push(json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}));
                        }
                        answer = match tools {
                            Some(served) => post(http, served, version.as_deref(), &message).await,
                            None => Some(nit_ai::tools::unreviewed(
                                &message,
                                crate::app::VERSION,
                                why,
                            )),
                        };
                    }
                    answer.unwrap_or_else(|| unanswered(&message))
                }
            }
        };
        Ok(answer.map(|answer| with_review(answer, chosen)))
    }
}

/// A batched call (`ops: [...]`) with a `review` op among them: that op's arguments (with the
/// call's own beside them), and the call with the others only. The review is chosen first, so
/// the rest answer for it.
fn batched_review(message: &Value) -> Option<(Value, Value)> {
    let ops = message["params"]["arguments"]["ops"].as_array()?;
    let at = ops.iter().position(|o| o["op"] == "review")?;
    let mut rest = message.clone();
    if let Some(list) = rest["params"]["arguments"]["ops"].as_array_mut() {
        list.remove(at);
    }
    Some((ops[at].clone(), rest))
}

/// A batched call with a `review` among its ops: the review chosen, and the call without it
/// with the review's answer under its heading; any other message as it is.
async fn choose_batched(
    message: Value,
    folder: &mut PathBuf,
    target: &mut Option<String>,
    tools: &mut Option<Tools>,
) -> (Value, Option<String>) {
    match batched_review(&message) {
        Some((args, rest)) => {
            let said = choose(folder, target, tools, &args).await;
            (rest, Some(chosen_text(&args, said)))
        }
        None => (message, None),
    }
}

/// The review tool's answer: the review chosen and, for the `review` tool, its first turn whole
/// (what it can break and its CI too); or why it couldn't be chosen.
async fn reviewed(
    message: &Value,
    said: Result<String, String>,
    whole: bool,
    http: &reqwest::Client,
    tools: Option<&Tools>,
    version: Option<&str>,
    args: &Value,
) -> Value {
    let (text, error) = match (said, tools) {
        (Ok(text), Some(served)) if whole => {
            let rest = first_turn(http, served, version, args, &message["params"]["_meta"]).await;
            (format!("{}\n\n{rest}", text.trim_end()), false)
        }
        (Ok(text), _) => (text, false),
        (Err(why), _) => (why, true),
    };
    json!({
        "jsonrpc": "2.0",
        "id": message["id"],
        "result": nit_ai::tools::complete(
            message,
            json!({"content": [{"type": "text", "text": text}], "isError": error}),
        ),
    })
}

/// The error for a request the daemon didn't answer: a request must be answered even when
/// nit can't be reached.
fn unanswered(message: &Value) -> Option<Value> {
    message.get("id").map(|id| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32603, "message": "nit isn't answering"},
        })
    })
}

/// A batched review's answer, under its heading.
fn chosen_text(args: &Value, said: Result<String, String>) -> String {
    let heading = format!("=== review {}", args["target"].as_str().unwrap_or(""));
    format!(
        "{}\n{}",
        heading.trim_end(),
        said.unwrap_or_else(|why| why).trim_end()
    )
}

/// Whether a batch asked only for its review.
fn nothing_left(message: &Value, chosen: Option<&String>) -> bool {
    chosen.is_some()
        && message["params"]["arguments"]["ops"]
            .as_array()
            .is_some_and(Vec::is_empty)
}

/// `answer` with a batched review's answer before the rest's.
fn with_review(mut answer: Value, review: Option<String>) -> Value {
    let text = answer["result"]["content"][0]["text"]
        .as_str()
        .map(str::to_owned);
    if let (Some(review), Some(text)) = (review, text) {
        let joined = if text.is_empty() {
            review
        } else {
            format!("{review}\n\n{text}")
        };
        answer["result"]["content"][0]["text"] = json!(joined);
    }
    answer
}

/// The arguments of a call to the code tool's `review` op, which this client answers itself.
fn review_call(message: &Value) -> Option<&Value> {
    let params = &message["params"];
    let call = message["method"] == "tools/call";
    let review = params["name"] == "review"
        || (params["name"] == nit_ai::tools::TOOL && params["arguments"]["op"] == "review");
    (call && review).then_some(&params["arguments"])
}

/// What the review tool says after the review it chose: what the change can break and its CI,
/// asked of the review's own tools together, so the first turn is one call.
async fn first_turn(
    http: &reqwest::Client,
    served: &Tools,
    version: Option<&str>,
    args: &Value,
    meta: &Value,
) -> String {
    let ask = |tool: &str| {
        let mut arguments = json!({});
        if let Some(detail) = args.get("detail") {
            arguments["detail"] = detail.clone();
        }
        let mut call = json!({"jsonrpc": "2.0", "id": 0, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}});
        // A client of 2026-07-28 says who it is in every request: these speak for it. Its
        // progress token is the review's own, answered here.
        if let Some(meta) = meta.as_object() {
            let mut meta = meta.clone();
            meta.remove("progressToken");
            call["params"]["_meta"] = Value::Object(meta);
        }
        call
    };
    let brief = post(http, served, version, &ask(nit_ai::tools::FIRST_TURN))
        .await
        .flatten()
        .and_then(|a| {
            a["result"]["content"][0]["text"]
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "nit didn't answer for the change.".into());
    let (found, change) = brief
        .split_once(nit_ai::tools::WHOLE_CHANGE)
        .map_or((brief.as_str(), None), |(f, c)| (f, Some(c)));
    let mut out = found.trim_end().to_owned();
    if let Some(change) = change {
        let _ = write!(out, "\n\n== The change\n{}", change.trim_end());
    }
    out.push_str(
        "\n\nNext: diff {} for the whole change by importance, or diff {\"at\": \"path\"}; read {\"at\": \"path:line\"}; symbol {\"name\": \"x\", \"at\": \"path:line\", \"show\": [\"callers\"]}.",
    );
    out
}

/// Points the tools at the review `args.target` names (or says which they answer for now), and
/// says what it is and what else is open in nit. A folder (`~/code/app`, `/abs/path`) is a
/// repository to work in: its branch, and the pull requests and branches named after it. A
/// review that won't open leaves the tools where they were.
async fn choose(
    folder: &mut PathBuf,
    target: &mut Option<String>,
    tools: &mut Option<Tools>,
    args: &Value,
) -> Result<String, String> {
    let asked = args["target"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let (at, next) = match asked {
        Some(t) if t.starts_with(['/', '~', '.']) => {
            let path = match t.strip_prefix('~') {
                Some(rest) => home().join(rest.trim_start_matches('/')),
                None => folder.join(t),
            };
            if !path.is_dir() {
                return Err(format!("{t} isn't a folder on this machine."));
            }
            (path, None)
        }
        Some("here") => (folder.clone(), None),
        Some(t) => (folder.clone(), Some(t.trim_start_matches('#').to_owned())),
        None => (folder.clone(), target.clone()),
    };
    let chosen = tools_address(&at, next.as_deref())
        .await
        .map_err(|e| said(&e))?;
    *folder = at;
    *target = next;
    let review = chosen.review.clone();
    *tools = Some(chosen);
    let others = ask(&json!({"cmd": "reviews"})).await.unwrap_or_default();
    let others = others["reviews"].as_array().cloned().unwrap_or_default();
    Ok(review_text(&review, &others))
}

/// A refusal from the daemon in a sentence or three, for the agent to pass on.
fn said(e: &Value) -> String {
    ["title", "detail", "hint"]
        .iter()
        .filter_map(|k| e[*k].as_str())
        .map(|t| t.trim_end_matches('.'))
        .collect::<Vec<_>>()
        .join(". ")
        + "."
}

/// One review in a few words: `#2223 "Title" (pr-2223 into main)` or `feature into main`.
fn review_name(r: &Value) -> String {
    let text = |k: &str| r[k].as_str().unwrap_or("?");
    let branches = format!("{} into {}", text("branch"), text("base"));
    match (r["pr"].as_u64(), r["title"].as_str()) {
        (Some(n), Some(title)) => format!("pull request #{n} \"{title}\" ({branches})"),
        _ => branches,
    }
}

/// How many changed files the review's answer lists by name.
const CHANGED_LISTED: usize = 60;

/// What the agent is told of the review the tools now answer for, and of the others open in nit.
/// How much of a pull request's description the review op shows.
const DESCRIPTION_CHARS: usize = 4000;

/// A pull request in the worktree that already had its branch: said, with what it holds.
fn reused_worktree(worktree: &Value) -> String {
    let Some(held) = worktree.as_object() else {
        return String::new();
    };
    let count = |key: &str, one: &str| {
        let n = held.get(key).and_then(Value::as_u64).unwrap_or(0);
        (n > 0).then(|| format!("{n} {one}{}", if n == 1 { "" } else { "s" }))
    };
    let files: Vec<String> = [
        count("uncommitted", "uncommitted file"),
        count("untracked", "untracked file"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let held = if files.is_empty() {
        "nothing uncommitted or untracked".to_owned()
    } else {
        format!("{}, read as part of the change", files.join(" and "))
    };
    format!("It is using the worktree that already has this branch, not one nit made: it holds {held}.\n")
}

fn review_text(review: &Value, others: &[Value]) -> String {
    let files = review["files"].as_u64().unwrap_or(0);
    let mut out = format!(
        "The tools answer for {}, in {}.\n",
        review_name(review),
        review["folder"].as_str().unwrap_or("?")
    );
    let (branch, base) = (
        review["branch"].as_str().unwrap_or("?"),
        review["base"].as_str().unwrap_or("?"),
    );
    out.push_str(&reused_worktree(&review["worktree"]));
    let _ = if files == 0 {
        writeln!(
            out,
            "It has no changes: {branch} has nothing {base} doesn't. Point the tools at a pull request or branch with target."
        )
    } else {
        let noun = if files == 1 { "file" } else { "files" };
        let pr = if review["pr"].is_null() {
            " No pull request, so no description or CI."
        } else {
            ""
        };
        writeln!(out, "{files} {noun} changed.{pr}")
    };
    let changed = review["changed"].as_array().map_or(&[][..], Vec::as_slice);
    if !changed.is_empty() {
        out.push('\n');
        for f in changed.iter().take(CHANGED_LISTED) {
            let path = f["path"].as_str().unwrap_or("?");
            let how = match (f["how"].as_str(), f["from"].as_str()) {
                (Some("renamed"), Some(from)) => format!(", renamed from {from}"),
                (Some("new"), _) if f["before"].is_string() => {
                    let newest = f["before"].as_str().unwrap_or_default();
                    let newest = newest.rsplit('/').next().unwrap_or(newest);
                    format!(", new, dated before {base}'s newest {newest}")
                }
                (Some(how @ ("new" | "deleted")), _) => format!(", {how}"),
                _ => String::new(),
            };
            let _ = writeln!(out, "  {path}  +{} -{}{how}", f["add"], f["del"]);
        }
        if changed.len() > CHANGED_LISTED {
            let _ = writeln!(out, "  …and {} more", changed.len() - CHANGED_LISTED);
        }
    }
    if let Some(description) = review["description"]
        .as_str()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        let cut = description
            .char_indices()
            .nth(DESCRIPTION_CHARS)
            .map_or(description, |(at, _)| &description[..at]);
        let more = if cut.len() < description.len() {
            "\n…(cut; the rest is on GitHub)"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "\nIts description, to check the change against:\n{cut}{more}"
        );
    }
    if let Some(behind) = review["behind"].as_str() {
        let _ = writeln!(out, "Its checkout is behind: {behind}");
    }
    let mut rest: Vec<String> = Vec::new();
    for o in others
        .iter()
        .filter(|o| o["folder"] != review["folder"] || o["base"] != review["base"])
    {
        let shown = if o["pages"].as_u64().unwrap_or(0) > 0 {
            ", open in a page"
        } else {
            ""
        };
        // Two of nit's reviews can read the same (one folder and base, opened twice): one line.
        let line = format!("- {}{shown}", review_name(o));
        if !rest.contains(&line) {
            rest.push(line);
        }
    }
    if !rest.is_empty() {
        let _ = write!(out, "\nAlso open in nit:\n{}\n", rest.join("\n"));
    }
    out
}

/// The address and token of a review's standing tools, and what the review is.
struct Tools {
    url: String,
    token: String,
    review: Value,
}

/// The standing tools of the review `target` names in `cwd` (none: `cwd`'s own branch), or the
/// daemon's explained refusal.
async fn tools_address(cwd: &Path, target: Option<&str>) -> Result<Tools, Value> {
    let reply = ask(&json!({"cmd": "mcp", "cwd": cwd, "target": target}))
        .await
        .map_err(|e| json!({"title": format!("nit isn't answering: {e}")}))?;
    if let Some(e) = reply.get("error") {
        return Err(e.clone());
    }
    let text = |key: &str| reply[key].as_str().unwrap_or_default().to_owned();
    Ok(Tools {
        url: text("url"),
        token: text("token"),
        review: reply["review"].clone(),
    })
}

/// One message to the tools: `Some(None)` when it was heard and needs no answer (a
/// notification), `None` when the tools aren't there.
async fn post(
    http: &reqwest::Client,
    Tools { url, token, .. }: &Tools,
    version: Option<&str>,
    message: &Value,
) -> Option<Option<Value>> {
    let mut request = http
        .post(url)
        .bearer_auth(token)
        .header("accept", "application/json, text/event-stream")
        .json(message);
    if let Some(version) = version.filter(|_| message["method"] != "initialize") {
        request = request.header("mcp-protocol-version", version);
    }
    // From protocol 2026-07-28 a request says over HTTP what it is (SEP-2243): its method, and
    // the tool or prompt it names. nit's names are plain ASCII, so they go as they are.
    if let Some(method) = message["method"].as_str() {
        request = request.header("mcp-method", method);
        if let Some(name) = message["params"]["name"].as_str().filter(|n| n.is_ascii()) {
            if matches!(method, "tools/call" | "prompts/get") {
                request = request.header("mcp-name", name);
            }
        }
    }
    let response = request.send().await.ok()?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return None;
    }
    Some(response.json().await.ok())
}

/// Asks the daemon to open the review `nit [target]` in `cwd` means.
async fn open(cwd: &Path, target: Option<&str>) -> anyhow::Result<Value> {
    let request = json!({
        "cmd": "open",
        "cwd": cwd,
        "arg": target,
        "pr": std::env::var("NIT_PR").ok().and_then(|p| p.parse::<u64>().ok()),
        // This run's own checkout command: the server checks out, and its environment is the
        // one it was started in, not this one.
        "checkout": std::env::var("NIT_COMMANDS_CHECKOUT").ok(),
    });
    let reply = term::try_task("Opening the review", ask(&request), |reply| {
        let r = &reply["review"];
        match r["files"].as_u64() {
            None => "Opened".into(),
            Some(0) => format!(
                "No changes against {} yet",
                r["base"].as_str().unwrap_or_default()
            ),
            Some(n) => format!(
                "{n} {} changed against {}",
                if n == 1 { "file" } else { "files" },
                r["base"].as_str().unwrap_or_default()
            ),
        }
    })
    .await?;
    if let Some(e) = reply.get("error") {
        let s = |k: &str| e[k].as_str().map(str::to_owned);
        return Err(NitError::new(s("title").unwrap_or_default(), s("detail"), s("hint")).into());
    }
    Ok(reply)
}

/// Keeps this terminal: the daemon's log as it's written, and `o` to open the review again, `r`
/// to restart the daemon (the tab reconnects), `q` to leave it running.
async fn attach_to(cwd: &Path, target: Option<String>) -> anyhow::Result<()> {
    let (keys, mut pressed) = tokio::sync::mpsc::unbounded_channel::<char>();
    let key = |key: char, label: &'static str| {
        let keys = keys.clone();
        term::Key {
            key,
            label,
            run: Box::new(move || {
                let _ = keys.send(key);
            }),
        }
    };
    term::keys(vec![
        key('o', "open"),
        key('r', "restart"),
        term::Key {
            key: 'q',
            label: "leave it running",
            run: Box::new(|| term::exit(0)),
        },
    ]);
    tokio::spawn(follow(true));
    loop {
        tokio::select! {
            Some(k) = pressed.recv() => match k {
                'o' => {
                    let to = open(cwd, target.as_deref()).await?;
                    let link = to["review"]["link"].as_str().unwrap_or_default();
                    if !open_browser(link).await {
                        print_link(link);
                    }
                }
                'r' => {
                    restart().await?;
                    // Open again, so the tab's next request finds it ready.
                    open(cwd, target.as_deref()).await?;
                }
                _ => {}
            },
            _ = tokio::signal::ctrl_c() => term::exit(0),
        }
    }
}

/// Prints the log as it grows; from its end when `from_end`, else all of it first.
async fn follow(from_end: bool) {
    let path = files().log;
    let mut at = if from_end {
        std::fs::metadata(&path).map_or(0, |m| m.len())
    } else {
        0
    };
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut partial = String::new();
    loop {
        tick.tick().await;
        let Ok(mut file) = std::fs::File::open(&path) else {
            continue;
        };
        let len = file.metadata().map_or(0, |m| m.len());
        // Rotated or cleared: start over.
        if len < at {
            at = 0;
        }
        if len == at || file.seek(SeekFrom::Start(at)).is_err() {
            continue;
        }
        let mut new = String::new();
        if file.read_to_string(&mut new).is_err() {
            continue;
        }
        at = len;
        partial.push_str(&new);
        while let Some(end) = partial.find('\n') {
            term::print(&partial[..end]);
            partial.drain(..=end);
        }
    }
}

/// `nit stop`.
///
/// # Errors
/// Never; the result keeps the commands alike.
pub async fn stop() -> anyhow::Result<()> {
    term::header(VERSION);
    let stopped = term::task("Stopping nit", stop_and_wait(), |stopped| {
        if *stopped {
            "Stopped nit".into()
        } else {
            "nit isn't running".into()
        }
    })
    .await;
    let _ = stopped;
    term::print("");
    Ok(())
}

/// `nit logs`, and `nit logs -f` to keep following.
///
/// # Errors
/// Never; there may just be no log yet.
pub async fn logs(follow_on: bool) -> anyhow::Result<()> {
    let path = files().log;
    if !path.exists() {
        term::print(&c::dim(&format!(
            "  No log yet: nit writes {} once it runs.",
            term::tilde(&path)
        )));
        return Ok(());
    }
    if follow_on {
        follow(false).await;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    print!("{text}");
    Ok(())
}

/// After `nit update`: stops the server from before it, if one is running, and starts the newly
/// installed nit (`exe`) in its place, a login service again if it was one. Says whether a server
/// was replaced. The new nit is started by its own path, not this one's: a Homebrew upgrade puts
/// it in a folder of its own, and this nit's folder may be the old version's, or gone.
///
/// # Errors
/// When the new nit's server doesn't answer: the old one is stopped, and the next `nit` starts it.
pub async fn restart_after_update(exe: &Path) -> anyhow::Result<bool> {
    let Some(old) = hello().await else {
        return Ok(false);
    };
    stop_and_wait().await;
    start(exe, daemon_args(old["service"] == true))?;
    // Anything that answers now is the new nit: the old one has stopped. Its build is not this
    // process's, which is still the old version.
    for _ in 0..300 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if hello().await.is_some_and(|h| h["build"] != old["build"]) {
            return Ok(true);
        }
    }
    Err(explained(
        "The new nit's server didn't start",
        last_lines(5),
        "Run nit to start it, or see what it said with nit logs.",
    ))
}

/// Stops the daemon and starts this nit's in its place: a login service again, if it was one.
async fn restart() -> anyhow::Result<()> {
    let service = hello().await.is_some_and(|h| h["service"] == true);
    stop_and_wait().await;
    connect_or_start_as(service).await?;
    Ok(())
}

/// Stops the daemon for good: `nit uninstall`.
pub async fn stop_quietly() {
    stop_and_wait().await;
}

/// The reviews the daemon has open, for `nit status`; `None` when it isn't running.
pub async fn status() -> Option<Value> {
    ask(&json!({"cmd": "status"})).await.ok()
}

// ---------- nit service

const LABEL: &str = "com.sidwebworks.nit";

fn service_file() -> PathBuf {
    if cfg!(target_os = "macos") {
        home().join(format!("Library/LaunchAgents/{LABEL}.plist"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map_or_else(|| home().join(".config"), PathBuf::from)
            .join("systemd/user/nit.service")
    }
}

/// Whether nit is set to start at login: the service's file is there.
#[must_use]
pub fn service_installed() -> bool {
    service_file().exists()
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The login service's definition: `nit daemon --service`, with this shell's PATH (so it finds
/// git, the agents and the language servers) and data folder.
fn service_definition(exe: &Path, path_var: &str, data: Option<&str>, log: &Path) -> String {
    if cfg!(target_os = "macos") {
        let data = data.map_or(String::new(), |d| {
            format!("<key>NIT_DATA_DIR</key><string>{}</string>", xml(d))
        });
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>daemon</string><string>--service</string></array>
  <key>RunAtLoad</key><true/>
  <key>EnvironmentVariables</key>
  <dict><key>PATH</key><string>{}</string>{data}</dict>
  <key>StandardOutPath</key><string>{}</string>
  <key>StandardErrorPath</key><string>{}</string>
</dict>
</plist>
"#,
            xml(&exe.display().to_string()),
            xml(path_var),
            xml(&log.display().to_string()),
            xml(&log.display().to_string()),
        )
    } else {
        let data = data.map_or(String::new(), |d| {
            format!("Environment=\"NIT_DATA_DIR={d}\"\n")
        });
        format!(
            "[Unit]\nDescription=nit, keyboard-first code review\n\n[Service]\nExecStart=\"{}\" daemon --service\nEnvironment=\"PATH={path_var}\"\n{data}StandardOutput=append:{}\nStandardError=append:{}\n\n[Install]\nWantedBy=default.target\n",
            exe.display(),
            log.display(),
            log.display()
        )
    }
}

async fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let out = tokio::process::Command::new(program)
        .args(args)
        .output()
        .await
        .map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

async fn uid() -> String {
    tokio::process::Command::new("id")
        .arg("-u")
        .output()
        .await
        .map_or_default(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

/// `nit service install`: nit starts at login and stays up until `nit stop`.
///
/// # Errors
/// Explained, when the service can't be written or loaded.
pub async fn service_install() -> anyhow::Result<()> {
    term::header(VERSION);
    let exe = std::env::current_exe()?;
    let file = service_file();
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    private_data_dir()?;
    let data = std::env::var("NIT_DATA_DIR").ok();
    std::fs::write(
        &file,
        service_definition(
            &exe,
            &std::env::var("PATH").unwrap_or_default(),
            data.as_deref(),
            &files().log,
        ),
    )?;
    // The service's daemon takes over from one started here.
    stop_and_wait().await;
    let loaded = if cfg!(target_os = "macos") {
        let domain = format!("gui/{}", uid().await);
        let _ = run("launchctl", &["bootout", &format!("{domain}/{LABEL}")]).await;
        run(
            "launchctl",
            &["bootstrap", &domain, &file.display().to_string()],
        )
        .await
    } else {
        match run("systemctl", &["--user", "daemon-reload"]).await {
            Ok(()) => run("systemctl", &["--user", "enable", "--now", "nit.service"]).await,
            Err(e) => Err(e),
        }
    };
    if let Err(e) = loaded {
        return Err(explained(
            "Couldn't start nit's login service",
            Some(e),
            format!("The service file is {}.", term::tilde(&file)),
        ));
    }
    term::print(&format!(
        "  {} nit starts at login {}",
        c::green("✓"),
        c::dim(&format!("· {}", term::tilde(&file)))
    ));
    term::print(&c::dim("  nit service uninstall undoes it."));
    term::print("");
    Ok(())
}

/// Start at login, turned on or off from the page. The nit that is running stays, since it is the
/// one serving the page that asked; `nit service install` and `uninstall` are the ones that also
/// start and stop it now.
///
/// # Errors
/// When the service file can't be written or removed, or systemd won't enable it.
pub async fn set_login_service(on: bool) -> anyhow::Result<()> {
    let file = service_file();
    let systemd = !cfg!(target_os = "macos");
    if on {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let data = std::env::var("NIT_DATA_DIR").ok();
        std::fs::write(
            &file,
            service_definition(
                &std::env::current_exe()?,
                &shell_path(),
                data.as_deref(),
                &files().log,
            ),
        )?;
        // launchd reads the folder at login; systemd has to be told.
        if systemd {
            let _ = run("systemctl", &["--user", "daemon-reload"]).await;
            run("systemctl", &["--user", "enable", "nit.service"])
                .await
                .map_err(anyhow::Error::msg)?;
        }
    } else if file.exists() {
        if systemd {
            let _ = run("systemctl", &["--user", "disable", "nit.service"]).await;
        }
        std::fs::remove_file(&file)?;
        if systemd {
            let _ = run("systemctl", &["--user", "daemon-reload"]).await;
        }
    }
    Ok(())
}

/// `nit service uninstall`.
///
/// # Errors
/// When the service file can't be removed.
pub async fn service_uninstall() -> anyhow::Result<()> {
    term::header(VERSION);
    let removed = remove_service().await?;
    term::print(&if removed {
        format!("  {} nit no longer starts at login", c::green("✓"))
    } else {
        c::dim("  nit wasn't set to start at login")
    });
    term::print("");
    Ok(())
}

/// Unloads and deletes the login service; false when there was none.
///
/// # Errors
/// When the file is there but can't be deleted.
pub async fn remove_service() -> anyhow::Result<bool> {
    let file = service_file();
    if !file.exists() {
        return Ok(false);
    }
    if cfg!(target_os = "macos") {
        let _ = run(
            "launchctl",
            &["bootout", &format!("gui/{}/{LABEL}", uid().await)],
        )
        .await;
    } else {
        let _ = run("systemctl", &["--user", "disable", "--now", "nit.service"]).await;
    }
    std::fs::remove_file(&file)?;
    if !cfg!(target_os = "macos") {
        let _ = run("systemctl", &["--user", "daemon-reload"]).await;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_code_tools_review_op_is_answered_here() {
        let call = |op: &str| {
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "code", "arguments": {"op": op, "target": "2223"}}})
        };
        assert_eq!(review_call(&call("review")).unwrap()["target"], "2223");
        assert!(review_call(&call("grep")).is_none());
        assert!(review_call(&json!({"method": "tools/list"})).is_none());
    }

    #[test]
    fn a_batch_that_names_a_review_chooses_it_before_the_rest() {
        let call = json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "code",
            "arguments": {"ops": [{"op": "blast_radius"}, {"op": "review", "target": "2307"}, {"op": "checks"}], "detail": "brief"}}});
        let (review, rest) = batched_review(&call).unwrap();
        assert_eq!(review, json!({"op": "review", "target": "2307"}));
        assert_eq!(
            rest["params"]["arguments"],
            json!({"ops": [{"op": "blast_radius"}, {"op": "checks"}], "detail": "brief"})
        );
        let plain =
            json!({"method": "tools/call", "params": {"arguments": {"ops": [{"op": "checks"}]}}});
        assert!(batched_review(&plain).is_none());
    }

    #[test]
    fn the_agent_is_told_which_review_the_tools_answer_for_and_what_else_is_open() {
        let pr = json!({"folder": "/src/app-fix", "branch": "fix", "base": "main", "pr": 2223,
            "title": "Clear fields", "files": 4, "behind": null, "pages": 0});
        let other = json!({"folder": "/src/app", "branch": "main", "base": "origin/main",
            "pr": null, "title": null, "pages": 1});
        let text = review_text(&pr, &[pr.clone(), other.clone()]);
        assert!(text.starts_with(
            "The tools answer for pull request #2223 \"Clear fields\" (fix into main), in /src/app-fix.\n4 files changed.\n"
        ), "{text}");
        assert!(
            text.contains("Also open in nit:\n- main into origin/main, open in a page\n"),
            "{text}"
        );
        assert!(
            !text.contains("- pull request #2223"),
            "the current one isn't listed again"
        );
        assert!(!text.contains("Its description"), "none given: {text}");
        let mut described = pr.clone();
        described["description"] = json!("  Fixes #12: clears the fields on save.\n");
        assert!(review_text(&described, &[]).contains(
            "\nIts description, to check the change against:\nFixes #12: clears the fields on save.\n"
        ));
        described["description"] = json!("x".repeat(DESCRIPTION_CHARS + 5));
        assert!(review_text(&described, &[]).contains("…(cut; the rest is on GitHub)"));
        let twice = review_text(&pr, &[other.clone(), other.clone()]);
        assert_eq!(
            twice.matches("- main into origin/main").count(),
            1,
            "{twice}"
        );
        let listed = json!({"folder": "/src/app-fix", "branch": "fix", "base": "main", "files": 2,
        "changed": [
            {"path": "src/a.ts", "from": null, "add": 32, "del": 3, "how": "changed"},
            {"path": "src/b.ts", "from": "src/old.ts", "add": 1, "del": 0, "how": "renamed"},
            {"path": "db/m/20261117_late.sql", "from": null, "add": 9, "del": 0, "how": "new",
                "before": "db/m/20261118_newest.sql"}
        ]});
        let text = review_text(&listed, &[]);
        assert!(
            text.contains("\n  src/a.ts  +32 -3\n  src/b.ts  +1 -0, renamed from src/old.ts\n"),
            "{text}"
        );
        // A migration dated before the base's newest runs out of order.
        assert!(
            text.contains("  db/m/20261117_late.sql  +9 -0, new, dated before main's newest 20261118_newest.sql\n"),
            "{text}"
        );

        // A worktree that already has the branch may be an agent's, with files of yours in it: nit
        // says it isn't its own.
        let reused = json!({"folder": "/src/.claude/worktrees/x", "branch": "fix", "base": "main",
            "files": 1, "worktree": {"uncommitted": 1, "untracked": 2}});
        let text = review_text(&reused, &[]);
        assert!(
            text.contains("It is using the worktree that already has this branch, not one nit made: it holds 1 uncommitted file and 2 untracked files, read as part of the change.\n"),
            "{text}"
        );
        let clean = json!({"folder": "/x", "branch": "fix", "base": "main", "files": 1,
            "worktree": {"uncommitted": 0, "untracked": 0}});
        assert!(review_text(&clean, &[])
            .contains("not one nit made: it holds nothing uncommitted or untracked.\n"));
        assert!(!review_text(&listed, &[]).contains("worktree that already"));

        let empty = json!({"folder": "/src/app", "branch": "main", "base": "origin/main",
            "files": 0, "behind": "it has commits of yours"});
        let text = review_text(&empty, &[]);
        assert!(
            text.contains("It has no changes: main has nothing origin/main doesn't."),
            "{text}"
        );
        assert!(
            text.contains("Its checkout is behind: it has commits of yours"),
            "{text}"
        );
    }

    #[test]
    fn a_refusal_reads_as_sentences() {
        let e = json!({"title": "That pull request is in a/b", "detail": "This is a clone of c/d.", "hint": "Run nit inside a clone of a/b."});
        assert_eq!(
            said(&e),
            "That pull request is in a/b. This is a clone of c/d. Run nit inside a clone of a/b."
        );
    }

    #[test]
    fn a_login_service_that_is_replaced_stays_one() {
        assert_eq!(daemon_args(true), ["daemon", "--service"]);
        assert_eq!(daemon_args(false), ["daemon"]);
    }

    #[test]
    fn the_service_runs_this_nit_with_this_path_and_escapes_what_it_writes() {
        let text = service_definition(
            Path::new("/opt/a&b/nit"),
            "/usr/bin:/opt/<x>",
            Some("/tmp/data"),
            Path::new("/tmp/nit.log"),
        );
        assert!(text.contains("daemon"));
        assert!(text.contains("--service"));
        assert!(text.contains("/tmp/data"));
        if cfg!(target_os = "macos") {
            assert!(text.contains("/opt/a&amp;b/nit"));
            assert!(text.contains("/opt/&lt;x&gt;"));
        } else {
            assert!(text.contains("ExecStart=\"/opt/a&b/nit\" daemon --service"));
        }
    }
}
