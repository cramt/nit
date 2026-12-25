//! What nit prints where it was started: steps, the banner, logs, errors and the keys.
//!
//! Kept plain: progress on stdout (stderr renders red in many terminals, so normal steps looked
//! like errors), failures alone on stderr in red. No colour when output isn't a terminal or
//! `NO_COLOR` is set. While nit serves, a log of what happened with one status line under it.

use std::collections::HashSet;
use std::future::Future;
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::types::{now_ms, AgentRun, Job, JobKind, LiveEvent};
use crate::REPO;

/// A failure explained for a person: what happened, why, and what to do.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{title}")]
pub struct NitError {
    pub title: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
}

impl NitError {
    #[must_use]
    pub fn new(title: impl Into<String>, detail: Option<String>, hint: Option<String>) -> Self {
        Self {
            title: title.into(),
            detail,
            hint,
        }
    }
}

/// A failure a command returns, explained: what went wrong, the detail when there is one, and
/// what to do about it.
#[must_use]
pub fn explained(
    title: impl Into<String>,
    detail: Option<String>,
    hint: impl Into<String>,
) -> anyhow::Error {
    NitError::new(title, detail, Some(hint.into())).into()
}

pub struct Banner<'a> {
    pub title: Option<&'a str>,
    pub pr: Option<u64>,
    pub branch: &'a str,
    pub base: &'a str,
    pub files: usize,
    pub add: usize,
    pub del: usize,
    pub url: &'a str,
    pub root: &'a std::path::Path,
}

pub mod color {
    use std::io::IsTerminal;
    use std::sync::LazyLock;

    static ON: LazyLock<bool> = LazyLock::new(|| {
        std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
    });

    fn paint(code: &str, s: &str) -> String {
        if *ON {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_owned()
        }
    }
    #[must_use]
    pub fn dim(s: &str) -> String {
        paint("2", s)
    }
    #[must_use]
    pub fn bold(s: &str) -> String {
        paint("1", s)
    }
    #[must_use]
    pub fn green(s: &str) -> String {
        paint("32", s)
    }
    #[must_use]
    pub fn red(s: &str) -> String {
        paint("31", s)
    }
    #[must_use]
    pub fn yellow(s: &str) -> String {
        paint("33", s)
    }
    #[must_use]
    pub fn cyan(s: &str) -> String {
        paint("36", s)
    }
}

use color as c;

const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

static HEADED: AtomicBool = AtomicBool::new(false);
static RAW: AtomicBool = AtomicBool::new(false);
static TTY: LazyLock<bool> = LazyLock::new(|| std::io::stdout().is_terminal());
static DEBUG: LazyLock<bool> = LazyLock::new(|| std::env::var("NIT_DEBUG").as_deref() == Ok("1"));

struct Activity {
    label: String,
    since: i64,
    detail: String,
}

#[derive(Default)]
struct Status {
    /// The keys, shown when nothing is running.
    hint: String,
    activity: Option<Activity>,
    /// The jobs and runs that have said they started and not yet that they ended.
    running: HashSet<String>,
    ticking: bool,
    warned: HashSet<String>,
    /// What `note` last said beside the task spinner.
    progress: String,
}

static STATUS: LazyLock<Mutex<Status>> = LazyLock::new(Mutex::default);

fn status() -> MutexGuard<'static, Status> {
    STATUS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `s` without control characters: text from outside (a pull request's title, a path, an
/// agent's error) could drive the terminal with them, and OSC 52 writes the clipboard. nit's own
/// colours (`ESC [ … m`), clearing the line (`ESC [ 2K`) and line ends stay.
fn printable(s: &str) -> String {
    /// The length of the colour or line-clearing sequence `s` starts with.
    fn kept(s: &str) -> Option<usize> {
        let body = s.strip_prefix("\x1b[")?;
        let n = body.find(|c: char| !c.is_ascii_digit() && c != ';')?;
        matches!(body.as_bytes()[n], b'm' | b'K').then_some(n + 3)
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(ch) = rest.chars().next() {
        let len = kept(rest).unwrap_or(ch.len_utf8());
        if len > ch.len_utf8() || !ch.is_control() || matches!(ch, '\n' | '\r' | '\t') {
            out.push_str(&rest[..len]);
        }
        rest = &rest[len..];
    }
    out
}

/// `s` as it goes to the terminal: printable, and in raw mode (while nit listens for keys),
/// where a line end only moves down, each one goes back to the start of the line too.
fn shown(s: &str) -> String {
    let s = printable(s);
    if RAW.load(Ordering::Relaxed) {
        s.replace('\n', "\r\n")
    } else {
        s
    }
}

fn write(s: &str) {
    let mut o = std::io::stdout().lock();
    // A closed stdout is no reason to stop serving.
    let _ = o.write_all(shown(s).as_bytes());
    let _ = o.flush();
}

#[cfg(not(any(test, feature = "testing")))]
fn out(s: &str) {
    write(&format!("{s}\n"));
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static PRINTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(any(test, feature = "testing"))]
fn out(s: &str) {
    PRINTED.with(|p| p.borrow_mut().push(printable(s)));
}

/// Shortens a path under the home folder to `~/…`.
#[must_use]
pub fn tilde(path: &std::path::Path) -> String {
    let p = path.display().to_string();
    let home = crate::store::home().display().to_string();
    match p.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => p,
    }
}

fn width() -> usize {
    let cols = if *TTY {
        crossterm::terminal::size().map_or(80, |(cols, _)| usize::from(cols))
    } else {
        80
    };
    cols.max(40)
}

fn fit(s: &str, room: usize) -> String {
    if s.chars().count() > room {
        format!(
            "{}…",
            s.chars().take(room.saturating_sub(1)).collect::<String>()
        )
    } else {
        s.to_owned()
    }
}

/// A step on the way to the review, dim: "· creating a worktree at …".
pub fn step(message: &str) {
    print(&format!("  {}", c::dim(&format!("· {message}"))));
}

/// A warning, once per run: config is re-read often (settings, opening the editor).
pub fn warn(message: &str) {
    if !status().warned.insert(message.to_owned()) {
        return;
    }
    print(&format!("  {} {message}", c::yellow("!")));
}

/// Any error as a `NitError`: GitHub's (401, 403, 404, rate limits) and the network's get plain
/// words and a next step; anything else is a bug in nit, and says where to report it.
fn explain(e: &anyhow::Error) -> NitError {
    if let Some(err) = e.downcast_ref::<NitError>() {
        return err.clone();
    }
    let message = e.to_string();
    let reach = || {
        NitError::new(
            "Couldn't reach GitHub",
            Some(message.clone()),
            Some("Check your connection, then try again.".into()),
        )
    };
    if let Some(err) = e.downcast_ref::<reqwest::Error>() {
        match err.status().map(|s| s.as_u16()) {
            Some(401) => {
                return NitError::new(
                    "GitHub didn't accept your sign-in",
                    Some("The token nit used is missing, expired or revoked.".into()),
                    Some("Run `gh auth login`, or save a token in nit's Settings → GitHub.".into()),
                )
            }
            Some(403 | 429) => {
                let hint = if message.to_lowercase().contains("rate limit") {
                    "Wait a few minutes and try again."
                } else {
                    "Check the token can read this repository."
                };
                return NitError::new(
                    "GitHub refused the request",
                    message.split(" - ").next().map(str::to_owned),
                    Some(hint.into()),
                );
            }
            Some(404) => {
                return NitError::new(
                    "GitHub couldn't find that",
                    Some("It doesn't exist, or the token can't see it.".into()),
                    Some("Check the repository and number, and that you're signed in to the right account.".into()),
                )
            }
            _ if err.is_connect() || err.is_timeout() => return reach(),
            _ => {}
        }
    }
    if let Some(err) = e.downcast_ref::<std::io::Error>() {
        use std::io::ErrorKind::{ConnectionRefused, ConnectionReset, TimedOut};
        if matches!(err.kind(), ConnectionRefused | ConnectionReset | TimedOut) {
            return reach();
        }
    }
    let lower = message.to_lowercase();
    if lower.contains("fetch failed") || lower.contains("unable to connect") {
        return reach();
    }
    NitError::new(
        message,
        Some("This looks like a bug in nit.".into()),
        Some(format!(
            "Run with NIT_DEBUG=1 for details, and report it at https://github.com/{REPO}/issues"
        )),
    )
}

fn wrap(text: &str, room: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.chars().count() + word.chars().count() + 1 > room {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        } else {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The red block for a failure: what went wrong in bold, why under it, then what to do.
fn block(err: &NitError, original: &anyhow::Error) -> Vec<String> {
    let room = (width().min(100) - 6).max(60);
    let mut lines = vec![format!("  {} {}", c::red("✕"), c::bold(&err.title))];
    for l in err.detail.as_deref().map_or_default(|d| wrap(d, room)) {
        lines.push(format!("    {}", c::dim(&l)));
    }
    if let Some(hint) = &err.hint {
        lines.push(format!("    {} {hint}", c::cyan("→")));
    }
    if *DEBUG {
        lines.push(String::new());
        lines.push(c::dim(&format!("{original:?}")));
    }
    lines
}

/// Leaves the terminal as nit found it, then exits.
pub fn exit(code: i32) -> ! {
    // A process that exits does not unwind: the language servers it started are stopped here.
    nit_lsp::stop_all();
    clear_footer();
    if RAW.swap(false, Ordering::Relaxed) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
    std::process::exit(code)
}

/// Prints the error and exits.
pub fn fail(error: &anyhow::Error) -> ! {
    stop_ticker();
    clear_footer();
    let lines = block(&explain(error), error).join("\n");
    // The header already left a blank line; otherwise start with one.
    let lead = if HEADED.load(Ordering::Relaxed) {
        ""
    } else {
        "\n"
    };
    let _ = write!(
        std::io::stderr(),
        "{}",
        shown(&format!("{lead}{lines}\n\n"))
    );
    exit(1)
}

/// Logs an error and keeps going (after the server is up).
pub fn error(error: &anyhow::Error) {
    let lines = block(&explain(error), error);
    let (first, rest) = lines
        .split_first()
        .map_or(("", &[][..]), |(f, r)| (f.as_str(), r));
    let rest: Vec<String> = rest.iter().map(|l| l.trim().to_owned()).collect();
    log(first.trim(), &rest);
}

/// "nit 0.1.0", before anything else.
pub fn header(version: &str) {
    HEADED.store(true, Ordering::Relaxed);
    out(&format!("\n  {} {}\n", c::bold("nit"), c::dim(version)));
}

/// Says `progress` beside the spinner of the task that is running.
pub fn note(progress: &str) {
    progress.clone_into(&mut status().progress);
}

/// Runs `work` under a spinner; how long it took, in ms.
async fn spin<T>(label: &str, work: impl Future<Output = T>) -> (T, u128) {
    let since = Instant::now();
    status().progress.clear();
    let result = if *TTY {
        let mut frame = 0;
        let mut tick = tokio::time::interval(Duration::from_millis(80));
        tokio::pin!(work);
        loop {
            tokio::select! {
                r = &mut work => break r,
                _ = tick.tick() => {
                    let progress = status().progress.clone();
                    let progress = if progress.is_empty() { String::new() } else { format!("  {}", c::dim(&progress)) };
                    write(&format!("\r\x1b[2K  {} {label}…{progress}", c::cyan(SPIN[frame % SPIN.len()])));
                    frame += 1;
                }
            }
        }
    } else {
        work.await
    };
    clear_footer();
    (result, since.elapsed().as_millis())
}

fn finished(text: &str, ms: u128) {
    let took = if ms >= 150 {
        format!("  {}", c::dim(&seconds(ms)))
    } else {
        String::new()
    };
    out(&format!("  {} {text}{took}", c::green("✓")));
}

/// Shows `label` with a spinner while `work` runs, then `done(result)`.
pub async fn task<T, F: Future<Output = T>>(
    label: &str,
    work: F,
    done: impl FnOnce(&T) -> String,
) -> T {
    let (r, ms) = spin(label, work).await;
    finished(&done(&r), ms);
    r
}

/// `task` for work that can fail: a cross by the label when it does.
///
/// # Errors
/// When `work` does.
pub async fn try_task<T, E, F: Future<Output = Result<T, E>>>(
    label: &str,
    work: F,
    done: impl FnOnce(&T) -> String,
) -> Result<T, E> {
    let (r, ms) = spin(label, work).await;
    match &r {
        Ok(v) => finished(&done(v), ms),
        Err(_) => out(&format!("  {} {label}", c::red("✕"))),
    }
    r
}

fn seconds(ms: u128) -> String {
    #[allow(clippy::cast_precision_loss)]
    let s = ms as f64 / 1000.0;
    if ms < 10_000 {
        format!("{s:.1}s")
    } else {
        format!("{}s", s.round())
    }
}

// ---------- while nit runs: a log of what happened, and one status line under it (TTY only)

/// The local time as "HH:MM".
fn clock() -> String {
    // The UTC offset is read once, so a run that crosses a DST change logs an hour off.
    static OFFSET: LazyLock<i64> = LazyLock::new(|| {
        let out = std::process::Command::new("date").arg("+%z").output().ok();
        let z = out.map_or_default(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
        let sign = if z.starts_with('-') { -1 } else { 1 };
        let hours = z.get(1..3).and_then(|h| h.parse::<i64>().ok()).unwrap_or(0);
        let mins = z.get(3..5).and_then(|m| m.parse::<i64>().ok()).unwrap_or(0);
        sign * (hours * 3600 + mins * 60)
    });
    let minutes = (now_ms() / 1000 + *OFFSET).rem_euclid(86_400) / 60;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn rounded_secs(ms: i64) -> i64 {
    (ms as f64 / 1000.0).round() as i64
}

fn footer(s: &Status) -> String {
    let Some(a) = &s.activity else {
        return s.hint.clone();
    };
    let secs = rounded_secs(now_ms() - a.since);
    let rest = [a.label.clone(), duration(secs), a.detail.clone()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let frame = usize::try_from(now_ms() / 80).unwrap_or(0) % SPIN.len();
    format!(
        "  {} {}",
        c::cyan(SPIN[frame]),
        c::dim(&fit(&rest, width() - 6))
    )
}

fn redraw() {
    if *TTY {
        let line = footer(&status());
        write(&format!("\r\x1b[2K{line}"));
    }
}

fn clear_footer() {
    if *TTY {
        write("\r\x1b[2K");
    }
}

/// One timestamped line (and dim detail lines) above the status line.
pub fn log(message: &str, detail: &[String]) {
    clear_footer();
    out(&format!("  {}  {message}", c::dim(&clock())));
    for d in detail {
        out(&format!("         {d}"));
    }
    redraw();
}

/// A plain line above the status line (it's cleared first and drawn again after).
pub fn print(line: &str) {
    clear_footer();
    out(line);
    redraw();
}

fn duration(secs: i64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {}s", secs / 60, secs % 60)
    }
}

fn took(from: i64, to: Option<i64>) -> String {
    let ms = to.unwrap_or(from) - from;
    c::dim(&duration(rounded_secs(ms)))
}

/// The agent is working: the status line spins and says on what until `idle()`.
fn busy(label: &str, since: i64) {
    let start = {
        let mut s = status();
        s.activity = Some(Activity {
            label: label.to_owned(),
            since,
            detail: String::new(),
        });
        !std::mem::replace(&mut s.ticking, true)
    };
    if start && *TTY {
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_millis(80));
            if !status().ticking {
                return;
            }
            redraw();
        });
    }
    redraw();
}

fn stop_ticker() {
    status().ticking = false;
}

fn idle() {
    {
        let mut s = status();
        s.activity = None;
        s.ticking = false;
    }
    redraw();
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn failed(what: &str, error: Option<&str>) {
    log(
        &format!(
            "{} {what}: {}",
            c::red("✕"),
            error.unwrap_or("unknown error")
        ),
        &[],
    );
}

/// True when this is the end of something that said it started; starts it when it is running.
fn ended(id: &str, state: &str, what: &str, since: i64) -> bool {
    if state == "running" {
        if status().running.insert(id.to_owned()) {
            log(&format!("{} {what}", c::dim("·")), &[]);
            busy(what, since);
        }
        return false;
    }
    if !status().running.remove(id) {
        return false;
    }
    idle();
    true
}

fn job(j: &Job) {
    let what = match (&j.kind, &j.at) {
        (JobKind::Review, _) => "AI reviewing the diff".to_owned(),
        (JobKind::Guide, _) => "AI ordering the files".to_owned(),
        (JobKind::Learn, _) => "AI reading past reviews".to_owned(),
        (JobKind::Ask, at) => {
            let place = at.as_ref().map_or(String::new(), |a| {
                let end = if a.end == a.start {
                    String::new()
                } else {
                    format!("-{}", a.end)
                };
                format!("{}:{}{end}", a.path, a.start)
            });
            format!("AI answering about {place}")
        }
    };
    if !ended(&j.id, &j.state, &what, j.started_at) {
        return;
    }
    let took = took(j.started_at, j.ended_at);
    match (j.state.as_str(), &j.kind) {
        ("stopped", _) => log(&format!("{} stopped {took}", c::dim("·")), &[]),
        ("failed", kind) => failed(
            match kind {
                JobKind::Review => "co-review",
                JobKind::Guide => "guide",
                JobKind::Ask => "question",
                JobKind::Learn => "reading past reviews",
            },
            j.error.as_deref(),
        ),
        (_, JobKind::Guide) => log(&format!("{} ordered the files {took}", c::green("✓")), &[]),
        (_, JobKind::Ask) => log(&format!("{} answered {took}", c::green("✓")), &[]),
        (_, JobKind::Learn) => log(
            &format!(
                "{} added {} to REVIEW.md {took}",
                c::green("✓"),
                plural(j.found, "rule")
            ),
            &[],
        ),
        (_, JobKind::Review) => {
            let dropped = if j.dropped.is_empty() {
                String::new()
            } else {
                c::dim(&format!(" · {} dropped by checks", j.dropped.len()))
            };
            // An empty review still says what it read.
            let read = j.report.as_ref().map_or(String::new(), |r| {
                format!("read {} of {} · ", r.covered.len(), plural(r.files, "file"))
            });
            log(
                &format!(
                    "{} {read}proposed {}{dropped} {took}",
                    c::green("✓"),
                    plural(j.found, "comment")
                ),
                &[],
            );
        }
    }
}

fn run(r: &AgentRun) {
    let what = format!("AI applying {}", plural(r.drafts.len(), "comment"));
    if !ended(&r.id, &r.state, &what, r.started_at) {
        return;
    }
    let took = took(r.started_at, r.ended_at);
    match r.state.as_str() {
        "stopped" => log(
            &format!("{} stopped; what AI changed is kept {took}", c::dim("·")),
            &[],
        ),
        "failed" => failed("apply", r.error.as_deref()),
        _ => {
            let done = r.outcomes.iter().filter(|o| o.status == "done").count();
            let files = plural(r.files.len(), "file");
            log(
                &format!(
                    "{} applied {done} of {} · {files} changed {took}",
                    c::green("✓"),
                    r.drafts.len()
                ),
                &[],
            );
        }
    }
}

/// What the agent is doing, as a line in the terminal: a line when a pass starts and ends, its
/// tools on the status line.
pub fn agent(event: &LiveEvent) {
    match event {
        LiveEvent::Job { job: j } => job(j),
        LiveEvent::Run { run: r } => run(r),
        LiveEvent::Tool { tool, target } => {
            if let Some(a) = &mut status().activity {
                format!("{tool} {target}").trim().clone_into(&mut a.detail);
            } else {
                return;
            }
            redraw();
        }
        _ => {}
    }
}

/// What's under review and where to open it.
pub fn banner(b: &Banner<'_>) {
    let head = b.title.map_or_else(
        || format!("{} → {}", b.branch, b.base),
        |t| fit(t, width() - 10),
    );
    let meta: Vec<String> = [
        b.pr.map(|n| format!("#{n}")),
        b.title.map(|_| format!("{} → {}", b.branch, b.base)),
        Some(format!(
            "{} {}",
            b.files,
            if b.files == 1 { "file" } else { "files" }
        )),
    ]
    .into_iter()
    .flatten()
    .collect();
    out("");
    out(&format!("  {}", c::bold(&head)));
    out(&format!(
        "  {}  {} {}",
        c::dim(&meta.join("  ·  ")),
        c::green(&format!("+{}", b.add)),
        c::red(&format!("−{}", b.del))
    ));
    out("");
    out(&format!("  {}  {}", c::green("➜"), c::cyan(b.url)));
    out(&format!("     {}", c::dim(&tilde(b.root))));
    out("");
}

#[allow(clippy::struct_field_names)]
pub struct Key {
    pub key: char,
    pub label: &'static str,
    pub run: Box<dyn Fn() + Send + Sync>,
}

/// Listens for single keys (o, r, q) while nit serves, when stdin is a terminal; they're shown
/// on the status line.
pub fn keys(keys: Vec<Key>) {
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};

    if !std::io::stdin().is_terminal() {
        return;
    }
    status().hint = format!(
        "  {}",
        keys.iter()
            .map(|k| format!("{} {}", c::bold(&k.key.to_string()), c::dim(k.label)))
            .collect::<Vec<_>>()
            .join(&c::dim("  ·  "))
    );
    redraw();
    if crossterm::terminal::enable_raw_mode().is_err() {
        return;
    }
    RAW.store(true, Ordering::Relaxed);
    std::thread::spawn(move || {
        loop {
            if !event::poll(Duration::from_millis(100)).unwrap_or(false) {
                continue;
            }
            let Ok(Event::Key(k)) = event::read() else {
                continue;
            };
            if k.kind != KeyEventKind::Press {
                continue;
            }
            let KeyCode::Char(ch) = k.code else { continue };
            // Raw mode swallows the signal, so ⌃C and ⌃D quit here.
            if k.modifiers.contains(KeyModifiers::CONTROL) {
                if matches!(ch, 'c' | 'd') {
                    exit(0);
                }
                continue;
            }
            if let Some(key) = keys
                .iter()
                .find(|key| ch.to_lowercase().eq(key.key.to_lowercase()))
            {
                (key.run)();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{AgentOutcome, ChangedFile, Dropped, JobGuidelines};

    fn plain(s: &str) -> String {
        regex::Regex::new("\x1b\\[[0-9]+m")
            .unwrap()
            .replace_all(s, "")
            .into_owned()
    }

    fn printed() -> Vec<String> {
        PRINTED.with(|p| p.borrow_mut().drain(..).map(|l| plain(&l)).collect())
    }

    /// The log lines without their clock.
    fn logged() -> Vec<String> {
        printed()
            .iter()
            .map(|l| l.get(9..).unwrap_or_default().to_owned())
            .collect()
    }

    #[test]
    fn long_text_wraps_by_word() {
        assert_eq!(wrap("a bb ccc dddd", 6), ["a bb", "ccc", "dddd"]);
        assert_eq!(wrap("", 6), Vec::<String>::new());
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("abc", 4), "abc");
        assert_eq!(duration(59), "59s");
        assert_eq!(duration(125), "2m 5s");
        assert_eq!(seconds(1234), "1.2s");
        assert_eq!(seconds(12_600), "13s");
    }

    #[test]
    fn text_from_outside_cant_drive_the_terminal() {
        let osc52 = "Fix\x1b]52;c;aGk=\x07 it\u{9b}2J";
        assert_eq!(printable(osc52), "Fix]52;c;aGk= it2J");
        let own = "\r\x1b[2K  \x1b[32m✓\x1b[0m done\n";
        assert_eq!(printable(own), own);
        assert_eq!(
            printable("\x1b[1;2H\x1b[0;31mred\x1b["),
            "[1;2H\x1b[0;31mred["
        );
    }

    #[test]
    fn in_raw_mode_a_line_end_goes_back_to_the_start() {
        assert_eq!(shown("a\nb"), "a\nb");
        RAW.store(true, Ordering::Relaxed);
        let raw = shown("a\nb\n");
        RAW.store(false, Ordering::Relaxed);
        assert_eq!(raw, "a\r\nb\r\n");
    }

    #[test]
    fn a_nit_error_is_kept_and_anything_else_is_a_bug() {
        let e: anyhow::Error = NitError::new("t", Some("why".into()), None).into();
        assert_eq!(explain(&e), NitError::new("t", Some("why".into()), None));
        let bug = explain(&anyhow::anyhow!("boom"));
        assert_eq!(bug.title, "boom");
        assert_eq!(bug.detail.as_deref(), Some("This looks like a bug in nit."));
        assert!(bug
            .hint
            .unwrap()
            .ends_with("https://github.com/sidwebworks/nit/issues"));
        let io: anyhow::Error = std::io::Error::from(std::io::ErrorKind::ConnectionRefused).into();
        assert_eq!(explain(&io).title, "Couldn't reach GitHub");
    }

    #[test]
    fn the_failure_block_says_what_why_and_what_to_do() {
        let e = NitError::new("Nope", Some("Because.".into()), Some("Do this.".into()));
        let lines: Vec<String> = block(&e, &anyhow::anyhow!("x"))
            .iter()
            .map(|l| plain(l))
            .collect();
        assert_eq!(lines[..3], ["  ✕ Nope", "    Because.", "    → Do this."]);
    }

    #[test]
    fn the_banner_says_what_is_under_review() {
        banner(&Banner {
            title: Some("Fix it"),
            pr: Some(12),
            branch: "fix",
            base: "main",
            files: 1,
            add: 3,
            del: 2,
            url: "http://127.0.0.1:4000",
            root: std::path::Path::new("/srv/repo"),
        });
        assert_eq!(
            printed(),
            [
                "",
                "  Fix it",
                "  #12  ·  fix → main  ·  1 file  +3 −2",
                "",
                "  ➜  http://127.0.0.1:4000",
                "     /srv/repo",
                ""
            ]
        );
    }

    fn a_job(kind: JobKind, state: &str) -> Job {
        Job {
            id: format!("{kind:?}"),
            kind,
            state: state.into(),
            started_at: 1_000,
            ended_at: Some(3_400),
            error: None,
            found: 2,
            dropped: vec![Dropped {
                reason: "x".into(),
                body: String::new(),
            }],
            summary: None,
            at: None,
            question: None,
            answer: String::new(),
            session_id: None,
            guidelines: JobGuidelines {
                inline: vec![],
                indexed: 0,
            },
            report: None,
            progress: None,
        }
    }

    #[test]
    fn a_job_says_when_it_starts_and_ends_and_nothing_else() {
        let j = |state| LiveEvent::Job {
            job: a_job(JobKind::Review, state),
        };
        agent(&j("done"));
        assert!(
            printed().is_empty(),
            "an end nit never saw start is not news"
        );
        agent(&j("running"));
        agent(&j("running"));
        agent(&j("done"));
        assert_eq!(
            logged(),
            [
                "· AI reviewing the diff",
                "✓ proposed 2 comments · 1 dropped by checks 2s"
            ]
        );
    }

    #[test]
    fn a_run_says_what_it_applied() {
        let r = |state: &str| AgentRun {
            id: "r1".into(),
            drafts: vec!["a".into(), "b".into()],
            started_at: 0,
            ended_at: Some(61_000),
            state: state.into(),
            before: String::new(),
            after: None,
            files: vec![ChangedFile {
                status: "M".into(),
                path: "x".into(),
            }],
            outcomes: vec![AgentOutcome {
                id: "a".into(),
                status: "done".into(),
                note: String::new(),
            }],
            error: None,
            cost_usd: None,
            session_id: None,
        };
        agent(&LiveEvent::Run { run: r("running") });
        agent(&LiveEvent::Run { run: r("done") });
        assert_eq!(
            logged(),
            [
                "· AI applying 2 comments",
                "✓ applied 1 of 2 · 1 file changed 1m 1s"
            ]
        );
    }
}
