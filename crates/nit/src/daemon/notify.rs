//! The notifications nit shows on your device, from one place: every feature hands its news to
//! `Notifier::send`, which keeps to your settings (`[notifications]` in config.toml), says each
//! thing once however often nit restarts, and says nothing while a nit page is the window you are
//! in. How it reaches the screen is the system's own: on a Mac the menu bar process, which runs
//! from nit's own app (`menubar.rs`), on Linux the desktop's notification service (`notify-send`),
//! and else, for an open tab, the browser's notifications (`LiveEvent::Notify`).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use nit_app::conf::Notifications;
use nit_app::store::Store;
use nit_app::sync::lock;
use nit_app::types::now_ms;

/// What a notification is about, which is the switch in Settings that turns it off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A newer nit is out.
    Update,
    /// A co-review, a reading order or an apply run finished or failed.
    Ai,
    /// A pull request asks for your review.
    ReviewRequest,
    /// A pull request you have open in nit: checks red, new comments, a new push.
    PullRequest,
    /// Asked for from Settings: shown whatever the switches say.
    Test,
}

/// One notification: what it says, where a click goes in nit (a path: `/`, `/r/<id>/`), and the
/// key it is said once by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub kind: Kind,
    pub key: String,
    pub title: String,
    pub body: String,
    pub to: String,
}

/// Whether your settings let this kind be shown.
#[must_use]
pub fn allowed(settings: &Notifications, kind: Kind) -> bool {
    match kind {
        Kind::Test => true,
        Kind::Update => settings.enabled && settings.updates,
        Kind::Ai => settings.enabled && settings.ai,
        Kind::ReviewRequest => settings.enabled && settings.review_requests,
        Kind::PullRequest => settings.enabled && settings.pull_requests,
    }
}

/// How long a page's word that it is the focused window holds: a page in front says it again
/// every half minute, so one that was closed without saying so stops counting soon after.
pub const FOCUS_HOLDS: Duration = Duration::from_secs(45);

/// The keys said already, kept in the store so a restart doesn't say them again.
const SAID: &str = "notifications.said";
/// How many keys are kept: the oldest go first.
const KEPT: usize = 500;

/// Marks `key` said in `said` (key → when). True the first time; false when it was said before.
fn first_time(said: &mut BTreeMap<String, i64>, key: &str, now: i64) -> bool {
    if said.contains_key(key) {
        return false;
    }
    said.insert(key.to_owned(), now);
    while said.len() > KEPT {
        let Some(oldest) = said
            .iter()
            .min_by_key(|(_, at)| **at)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        said.remove(&oldest);
    }
    true
}

/// How a notification reaches the screen, and whether it can now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The system shows it.
    Allowed,
    /// The system asks you the first time nit notifies.
    #[cfg_attr(
        not(target_os = "macos"),
        allow(dead_code, reason = "said by a Mac's menu bar process")
    )]
    NotAsked,
    /// You turned nit's notifications off in the system's settings.
    #[cfg_attr(
        not(target_os = "macos"),
        allow(dead_code, reason = "said by a Mac's menu bar process")
    )]
    Denied,
    /// Nothing on this machine shows them (no notification service on Linux): an open tab's
    /// browser notifications stand in.
    Unavailable,
}

impl Reach {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::NotAsked => "not-asked",
            Self::Denied => "denied",
            Self::Unavailable => "unavailable",
        }
    }

    #[must_use]
    #[cfg_attr(
        not(target_os = "macos"),
        allow(dead_code, reason = "said by a Mac's menu bar process")
    )]
    pub fn from_word(word: &str) -> Self {
        match word {
            "allowed" => Self::Allowed,
            "not-asked" => Self::NotAsked,
            "denied" => Self::Denied,
            _ => Self::Unavailable,
        }
    }
}

/// Where notifications go to be shown: the system (`system`), and whether an open tab should
/// show them itself (`tabs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub system: bool,
    pub tabs: bool,
}

/// Where a notification goes, given how the system reaches the screen now.
#[must_use]
pub fn route(reach: Reach) -> Route {
    match reach {
        Reach::Allowed | Reach::NotAsked => Route {
            system: true,
            tabs: false,
        },
        Reach::Denied | Reach::Unavailable => Route {
            system: false,
            tabs: true,
        },
    }
}

/// Hands a notification on: to the system, or to the open tabs.
type Deliver = Box<dyn Fn(&Note) + Send + Sync>;

/// The one notifier of nit's server.
pub struct Notifier {
    store: Store,
    focused_until: Mutex<Option<Instant>>,
    reach: Mutex<Reach>,
    /// Hands a notification to the system's route; set by whatever delivers on this platform.
    system: Mutex<Option<Deliver>>,
    /// Hands it to the open tabs.
    tabs: Deliver,
}

/// One read-and-write of what was said at a time, whichever notifier: the store's settings are
/// shared, and two at once would lose one's key.
static SAYING: Mutex<()> = Mutex::new(());

impl Notifier {
    pub fn new(store: Store, tabs: Deliver) -> Self {
        Self {
            store,
            focused_until: Mutex::new(None),
            reach: Mutex::new(Reach::Unavailable),
            system: Mutex::new(None),
            tabs,
        }
    }

    /// The system's route, once there is one, and how it reaches the screen.
    pub fn set_system(&self, deliver: Deliver, reach: Reach) {
        *lock(&self.system) = Some(deliver);
        *lock(&self.reach) = reach;
    }

    /// The system said how it reaches the screen now (the user changed it in its settings).
    #[cfg_attr(
        not(target_os = "macos"),
        allow(dead_code, reason = "said by a Mac's menu bar process")
    )]
    pub fn set_reach(&self, reach: Reach) {
        *lock(&self.reach) = reach;
    }

    /// No system route any more (the menu bar process went away).
    #[cfg_attr(
        not(target_os = "macos"),
        allow(dead_code, reason = "said by a Mac's menu bar process")
    )]
    pub fn lose_system(&self) {
        *lock(&self.system) = None;
        *lock(&self.reach) = Reach::Unavailable;
    }

    #[must_use]
    pub fn reach(&self) -> Reach {
        if lock(&self.system).is_none() {
            return Reach::Unavailable;
        }
        *lock(&self.reach)
    }

    /// A page said it is (or isn't) the window in front.
    pub fn set_focused(&self, focused: bool) {
        *lock(&self.focused_until) = focused.then(|| Instant::now() + FOCUS_HOLDS);
    }

    /// Whether a nit page is the window in front now.
    #[must_use]
    pub fn focused(&self) -> bool {
        lock(&self.focused_until).is_some_and(|until| Instant::now() < until)
    }

    /// Shows `note`: when its kind is on, no nit page is in front, and it wasn't said before.
    /// Returns whether it was handed on. A test is shown whatever the rest says.
    pub fn send(&self, note: &Note, settings: &Notifications) -> bool {
        let test = note.kind == Kind::Test;
        if !test && (!allowed(settings, note.kind) || self.focused()) {
            return false;
        }
        if !test && !self.first_time(&note.key) {
            return false;
        }
        let to = route(self.reach());
        if to.system {
            if let Some(deliver) = lock(&self.system).as_ref() {
                deliver(note);
            }
        }
        if to.tabs {
            (self.tabs)(note);
        }
        true
    }

    /// Whether `key` is new, and marks it said: kept in the store, so a restart doesn't say it
    /// again. Without a store that answers, it is said (better twice than never).
    fn first_time(&self, key: &str) -> bool {
        let _one = lock(&SAYING);
        let mut said: BTreeMap<String, i64> =
            serde_json::from_value(self.store.setting(SAID)).unwrap_or_default();
        if !first_time(&mut said, key, now_ms()) {
            return false;
        }
        let _ = self.store.set_setting(SAID, &json!(said));
        true
    }

    /// Marks `keys` said without showing them: a summary that accounted for each was shown.
    pub fn mark_said(&self, keys: &[String]) {
        let _one = lock(&SAYING);
        let mut said: BTreeMap<String, i64> =
            serde_json::from_value(self.store.setting(SAID)).unwrap_or_default();
        let now = now_ms();
        for key in keys {
            first_time(&mut said, key, now);
        }
        let _ = self.store.set_setting(SAID, &json!(said));
    }

    /// Whether `key` was said before, without saying it.
    #[must_use]
    pub fn said(&self, key: &str) -> bool {
        self.store.setting(SAID).get(key).is_some()
    }
}

// ---------- what each kind says

/// The review a notification is about: its id (where a click goes) and how it reads.
#[derive(Debug, Clone, Copy)]
pub struct Review<'a> {
    pub id: &'a str,
    /// "branch → base", or the pull request's title.
    pub label: &'a str,
}

impl Review<'_> {
    fn to(&self) -> String {
        format!("/r/{}/", self.id)
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// An AI job or apply run that ended, from a review's live event: co-review, reading order and
/// applying comments, the long ones you walk away from. A question is answered where you asked
/// it, and one you stopped needs no word.
#[must_use]
pub fn ai_note(event: &Value, review: Review<'_>) -> Option<Note> {
    let (id, state, title, body) = match event["type"].as_str()? {
        "job" => {
            let job = &event["job"];
            let state = job["state"].as_str()?;
            let what = match job["kind"].as_str()? {
                "review" => "Co-review",
                "guide" => "Reading order",
                _ => return None,
            };
            let found = usize::try_from(job["found"].as_u64().unwrap_or(0)).unwrap_or(0);
            let (title, body) = match (state, what) {
                ("done", "Co-review") => (
                    "Co-review finished".to_owned(),
                    format!(
                        "{} · {}",
                        plural(found, "finding", "findings"),
                        review.label
                    ),
                ),
                ("done", _) => ("Reading order ready".to_owned(), review.label.to_owned()),
                ("failed", _) => (
                    format!("{what} failed"),
                    job["error"].as_str().unwrap_or(review.label).to_owned(),
                ),
                _ => return None,
            };
            (job["id"].as_str()?, state, title, body)
        }
        "run" => {
            let run = &event["run"];
            let state = run["state"].as_str()?;
            let drafts = run["drafts"].as_array().map_or(0, Vec::len);
            let (title, body) = match state {
                "done" => (
                    "Comments applied".to_owned(),
                    format!(
                        "{} · {}",
                        plural(drafts, "comment", "comments"),
                        review.label
                    ),
                ),
                "failed" => (
                    "Applying comments failed".to_owned(),
                    run["error"].as_str().unwrap_or(review.label).to_owned(),
                ),
                _ => return None,
            };
            (run["id"].as_str()?, state, title, body)
        }
        _ => return None,
    };
    Some(Note {
        kind: Kind::Ai,
        key: format!("ai:{id}:{state}"),
        title,
        body,
        to: review.to(),
    })
}

/// Every comment of a pull request's state: (id, author, body).
fn comments(state: &Value) -> Vec<(&str, &str, &str)> {
    state["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|t| t["comments"].as_array().into_iter().flatten())
        .filter_map(|c| {
            Some((
                c["id"].as_str()?,
                c["author"].as_str()?,
                c["body"].as_str().unwrap_or(""),
            ))
        })
        .collect()
}

/// The checks of a pull request's state, by name and state.
fn checks(state: &Value) -> Vec<(&str, &str)> {
    state["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| Some((c["name"].as_str()?, c["state"].as_str()?)))
        .collect()
}

/// What changed on a pull request you have open in nit, between two looks at it: its checks
/// finished with a failure, others commented, or its head moved.
#[must_use]
pub fn pr_notes(before: &Value, after: &Value, review: Review<'_>) -> Vec<Note> {
    if before["status"] != "ready" || after["status"] != "ready" {
        return Vec::new();
    }
    let number = after["pr"]["number"].as_u64().unwrap_or_default();
    let title = after["pr"]["title"].as_str().unwrap_or(review.label);
    let head = after["pr"]["headSha"].as_str().unwrap_or_default();
    let note = |what: &str, key: String, line: String| Note {
        kind: Kind::PullRequest,
        key: format!("pr:{}:{key}", review.id),
        title: format!("{what} #{number}"),
        body: line,
        to: review.to(),
    };
    let mut notes = Vec::new();
    if before["pr"]["headSha"] != after["pr"]["headSha"] && !head.is_empty() {
        notes.push(note(
            "New commits on",
            format!("push:{head}"),
            title.to_owned(),
        ));
    }
    let (was, now) = (checks(before), checks(after));
    let finished = !now.is_empty() && now.iter().all(|(_, state)| *state != "pending");
    let failed: Vec<&str> = now
        .iter()
        .filter(|(_, state)| *state == "failure")
        .map(|(name, _)| *name)
        .collect();
    let was_running = was.iter().any(|(_, state)| *state == "pending");
    if finished
        && !failed.is_empty()
        && (was_running || before["pr"]["headSha"] != after["pr"]["headSha"])
    {
        notes.push(note(
            "Checks failed on",
            format!("checks:{head}"),
            format!("{} · {title}", failed.join(", ")),
        ));
    }
    let viewer = after["viewer"].as_str().unwrap_or_default();
    let seen: Vec<&str> = comments(before).iter().map(|(id, _, _)| *id).collect();
    let new: Vec<(&str, &str, &str)> = comments(after)
        .into_iter()
        .filter(|(id, author, _)| !seen.contains(id) && *author != viewer)
        .collect();
    if let Some((id, author, body)) = new.last() {
        let what = if new.len() == 1 {
            "New comment on".to_owned()
        } else {
            format!("{} new comments on", new.len())
        };
        let first_line = body.lines().next().unwrap_or_default();
        notes.push(note(
            &what,
            format!("comment:{id}"),
            format!("{author}: {first_line}"),
        ));
    }
    notes
}

/// The pull requests that ask for your review and haven't been said (`said` answers by key), as
/// notifications, each with the keys it accounts for. The first look after nit starts (`after_start`)
/// says what came while it wasn't running as one summary, when there is more than one.
#[must_use]
pub fn waiting_notes(
    prs: &[Value],
    said: impl Fn(&str) -> bool,
    after_start: bool,
) -> Vec<(Note, Vec<String>)> {
    let key = |pr: &Value| format!("waiting:{}", pr["url"].as_str().unwrap_or_default());
    let new: Vec<&Value> = prs.iter().filter(|pr| !said(&key(pr))).collect();
    let short = |pr: &Value| {
        format!(
            "{} #{}",
            pr["repo"].as_str().unwrap_or_default(),
            pr["number"]
        )
    };
    if after_start && new.len() > 1 {
        let keys: Vec<String> = new.iter().map(|pr| key(pr)).collect();
        let note = Note {
            kind: Kind::ReviewRequest,
            key: format!("waiting:summary:{}", keys.join(",")),
            title: format!("{} pull requests wait for your review", new.len()),
            body: new
                .iter()
                .map(|pr| short(pr))
                .collect::<Vec<_>>()
                .join(", "),
            to: "/".into(),
        };
        return vec![(note, keys)];
    }
    new.into_iter()
        .map(|pr| {
            let note = Note {
                kind: Kind::ReviewRequest,
                key: key(pr),
                title: format!(
                    "Review requested: {}",
                    pr["title"].as_str().unwrap_or_default()
                ),
                body: format!(
                    "{} · {}",
                    short(pr),
                    pr["author"].as_str().unwrap_or_default()
                ),
                to: "/".into(),
            };
            let keys = vec![note.key.clone()];
            (note, keys)
        })
        .collect()
}

// ---------- Linux: the desktop's notification service

/// How `notify-send` shows a notification as nit's: nit's name and icon, and, when it can
/// (libnotify 0.7.9 and later), a default action whose click it prints, waiting for it.
#[must_use]
#[cfg_attr(
    target_os = "macos",
    allow(dead_code, reason = "Linux's; tested everywhere")
)]
pub fn notify_send_args(note: &Note, icon: &std::path::Path, clicks: bool) -> Vec<String> {
    let mut args = vec![
        "--app-name=nit".to_owned(),
        format!("--icon={}", icon.display()),
    ];
    if clicks {
        args.extend(["--action=default=Open".to_owned(), "--wait".to_owned()]);
    }
    // What follows `--` is never read as an option, whatever it starts with.
    args.extend(["--".to_owned(), note.title.clone(), note.body.clone()]);
    args
}

/// nit's icon beside a Linux notification, written into nit's data folder once.
#[cfg(not(target_os = "macos"))]
const ICON: &[u8] = include_bytes!("../nit.png");

/// Where `program` is on the PATH, if anywhere.
#[cfg(not(target_os = "macos"))]
fn on_path(program: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(program))
            .find(|p| p.is_file())
    })
}

/// Whether there is a session bus for the desktop's notification service to be on. Without one
/// `notify-send` doesn't fail: it waits.
#[cfg(not(target_os = "macos"))]
fn session_bus() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
        || std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|dir| std::path::Path::new(&dir).join("bus").exists())
}

/// How long a notification waits for a click before nit stops waiting (it stays shown).
#[cfg(not(target_os = "macos"))]
const CLICK_WAIT: std::time::Duration = std::time::Duration::from_hours(1);

/// Shows nit's notifications through the desktop's notification service (`notify-send`, which
/// speaks its D-Bus interface); a click opens what it names in your browser, through
/// `xdg-open`. Without `notify-send` or a session bus there is no system route: an open tab
/// stands in.
#[cfg(not(target_os = "macos"))]
pub fn desktop(d: &std::sync::Arc<super::Daemon>) {
    let Some(send) = on_path("notify-send").filter(|_| session_bus()) else {
        return;
    };
    let icon = nit_app::store::data_dir().join("nit.png");
    if !icon.exists() {
        let _ = std::fs::write(&icon, ICON);
    }
    let clicks = std::process::Command::new(&send)
        .arg("--help")
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("--action"));
    let weak = std::sync::Arc::downgrade(d);
    d.notifier.set_system(
        Box::new(move |note: &Note| {
            let args = notify_send_args(note, &icon, clicks);
            let (send, weak, to) = (send.clone(), weak.clone(), note.to.clone());
            tokio::spawn(async move {
                let shown = tokio::process::Command::new(&send)
                    .args(&args)
                    .stdin(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .output();
                let Ok(Ok(out)) = tokio::time::timeout(CLICK_WAIT, shown).await else {
                    return;
                };
                let clicked = String::from_utf8_lossy(&out.stdout).trim() == "default";
                if let (true, Some(d)) = (clicked, weak.upgrade()) {
                    let _ = tokio::process::Command::new("xdg-open")
                        .arg(d.link(&to))
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .await;
                }
            });
        }),
        Reach::Allowed,
    );
}

// ---------- Settings' routes

/// What Settings shows about notifications: whether the system shows nit's, on which system.
pub async fn status(
    axum::extract::State(d): axum::extract::State<std::sync::Arc<super::Daemon>>,
) -> axum::Json<Value> {
    axum::Json(json!({ "os": std::env::consts::OS, "reach": d.notifier.reach().word() }))
}

/// Asks the system whether nit may notify (on a Mac, macOS asks you, once).
pub async fn ask(
    axum::extract::State(d): axum::extract::State<std::sync::Arc<super::Daemon>>,
) -> axum::Json<Value> {
    #[cfg(target_os = "macos")]
    super::menubar::ask_permission();
    axum::Json(json!({ "reach": d.notifier.reach().word() }))
}

/// Shows a notification now, whatever the switches say: Settings' "Send a test".
pub async fn test(
    axum::extract::State(d): axum::extract::State<std::sync::Arc<super::Daemon>>,
) -> axum::Json<Value> {
    let shown = d.notifier.send(
        &Note {
            kind: Kind::Test,
            key: "test".into(),
            title: "nit can notify you".into(),
            body: "This is how a finished co-review, a review request or a newer nit reaches you."
                .into(),
            to: "/settings".into(),
        },
        &Notifications::default(),
    );
    axum::Json(json!({ "shown": shown, "reach": d.notifier.reach().word() }))
}

/// Opens the system's settings for nit's notifications (a Mac's System Settings, at nit).
pub async fn system_settings() -> axum::Json<Value> {
    #[cfg(target_os = "macos")]
    {
        let (id, _) = super::app_bundle::identity();
        let _ = tokio::process::Command::new("open")
            .arg(format!(
                "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={id}"
            ))
            .status()
            .await;
    }
    axum::Json(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run() -> &'static str {
        static RUN: std::sync::LazyLock<String> = std::sync::LazyLock::new(nit_app::id::new_token);
        &RUN
    }

    fn on() -> Notifications {
        Notifications::default()
    }

    /// A note whose key is this run's own: the store's settings outlive a test run.
    fn note(kind: Kind, key: &str) -> Note {
        Note {
            kind,
            key: format!("{key}:{}", run()),
            title: "t".into(),
            body: "b".into(),
            to: "/".into(),
        }
    }

    /// A notifier over a store of its own, and what it handed the system and the tabs.
    fn notifier(reach: Reach) -> (Notifier, std::sync::Arc<Mutex<Vec<String>>>) {
        let shown = std::sync::Arc::new(Mutex::new(Vec::new()));
        let (system, tabs) = (shown.clone(), shown.clone());
        let n = Notifier::new(
            Store::open(&format!("notify-test-{}", nit_app::id::new_token())).unwrap(),
            Box::new(move |n: &Note| lock(&tabs).push(format!("tab:{}", n.key))),
        );
        n.set_system(
            Box::new(move |n: &Note| lock(&system).push(format!("system:{}", n.key))),
            reach,
        );
        (n, shown)
    }

    #[test]
    fn every_kind_is_on_by_default_and_each_has_its_own_switch_under_one_for_all() {
        let mut s = on();
        for kind in [
            Kind::Update,
            Kind::Ai,
            Kind::ReviewRequest,
            Kind::PullRequest,
        ] {
            assert!(allowed(&s, kind), "{kind:?}");
        }
        s.pull_requests = false;
        assert!(!allowed(&s, Kind::PullRequest));
        assert!(allowed(&s, Kind::Ai));
        s.enabled = false;
        assert!(!allowed(&s, Kind::Update));
        // Asked for from Settings: shown however the switches are.
        assert!(allowed(&s, Kind::Test));
    }

    #[test]
    fn a_thing_is_said_once_and_the_oldest_are_let_go_past_the_limit() {
        let mut said = BTreeMap::new();
        assert!(first_time(&mut said, "update:1.7.0", 1));
        assert!(!first_time(&mut said, "update:1.7.0", 2));
        for i in 0..KEPT {
            first_time(&mut said, &format!("k{i}"), 10 + i64::try_from(i).unwrap());
        }
        assert_eq!(said.len(), KEPT);
        assert!(!said.contains_key("update:1.7.0"), "the oldest went first");
    }

    #[test]
    fn it_is_said_once_even_after_a_restart() {
        let store = format!("notify-test-{}", nit_app::id::new_token());
        let update = note(Kind::Update, "update:1.7.0");
        let make = || Notifier::new(Store::open(&store).unwrap(), Box::new(|_: &Note| {}));
        let first = make();
        first.set_system(Box::new(|_: &Note| {}), Reach::Allowed);
        assert!(first.send(&update, &on()));
        // The server restarted: a new notifier over the same store.
        let again = make();
        again.set_system(Box::new(|_: &Note| {}), Reach::Allowed);
        assert!(!again.send(&update, &on()));
        assert!(again.said(&update.key));
    }

    #[test]
    fn nothing_is_shown_while_a_nit_page_is_in_front_and_it_is_not_used_up() {
        let (n, shown) = notifier(Reach::Allowed);
        n.set_focused(true);
        assert!(!n.send(&note(Kind::Ai, "job:1"), &on()));
        assert!(lock(&shown).is_empty());
        // Not said, so it can still be said once you are away: the next news of it is.
        assert!(!n.said(&format!("job:1:{}", run())));
        n.set_focused(false);
        assert!(n.send(&note(Kind::Ai, "job:1"), &on()));
        assert_eq!(*lock(&shown), [format!("system:job:1:{}", run())]);
    }

    #[test]
    fn the_system_shows_it_and_an_open_tab_stands_in_only_when_the_system_cannot() {
        let (n, shown) = notifier(Reach::NotAsked);
        n.send(&note(Kind::Update, "a"), &on());
        n.set_reach(Reach::Denied);
        n.send(&note(Kind::Update, "b"), &on());
        n.lose_system();
        n.send(&note(Kind::Update, "c"), &on());
        let r = run();
        assert_eq!(
            *lock(&shown),
            [
                format!("system:a:{r}"),
                format!("tab:b:{r}"),
                format!("tab:c:{r}")
            ]
        );
        assert_eq!(n.reach(), Reach::Unavailable);
    }

    #[test]
    fn a_test_is_shown_whatever_the_switches_the_focus_and_the_past_say() {
        let (n, shown) = notifier(Reach::Allowed);
        let off = Notifications {
            enabled: false,
            ..on()
        };
        n.set_focused(true);
        assert!(n.send(&note(Kind::Test, "test"), &off));
        assert!(n.send(&note(Kind::Test, "test"), &off));
        assert_eq!(lock(&shown).len(), 2);
    }

    // ---------- what each kind says

    fn review() -> Review<'static> {
        Review {
            id: "abc",
            label: "fix/cart-rounding → main",
        }
    }

    #[test]
    fn an_ai_job_that_ended_is_said_once_by_its_id_and_how_it_ended() {
        let done = json!({ "type": "job", "job": { "id": "j1", "kind": "review", "state": "done", "found": 3 } });
        let note = ai_note(&done, review()).unwrap();
        assert_eq!(note.kind, Kind::Ai);
        assert_eq!(note.key, "ai:j1:done");
        assert_eq!(note.title, "Co-review finished");
        assert_eq!(note.body, "3 findings · fix/cart-rounding → main");
        assert_eq!(note.to, "/r/abc/");
        let one = json!({ "type": "job", "job": { "id": "j1", "kind": "review", "state": "done", "found": 1 } });
        assert_eq!(
            ai_note(&one, review()).unwrap().body,
            "1 finding · fix/cart-rounding → main"
        );
        let guide = json!({ "type": "job", "job": { "id": "j2", "kind": "guide", "state": "done", "found": 0 } });
        assert_eq!(
            ai_note(&guide, review()).unwrap().title,
            "Reading order ready"
        );
        let failed = json!({ "type": "job", "job": { "id": "j3", "kind": "review", "state": "failed", "error": "Claude stopped" } });
        let note = ai_note(&failed, review()).unwrap();
        assert_eq!(
            (note.title.as_str(), note.body.as_str()),
            ("Co-review failed", "Claude stopped")
        );
        let applied =
            json!({ "type": "run", "run": { "id": "r1", "state": "done", "drafts": ["a", "b"] } });
        let note = ai_note(&applied, review()).unwrap();
        assert_eq!(
            (note.title.as_str(), note.key.as_str()),
            ("Comments applied", "ai:r1:done")
        );
        assert_eq!(note.body, "2 comments · fix/cart-rounding → main");
        // Still running, a question (answered in the page, where you asked it), or stopped by you: nothing.
        for quiet in [
            json!({ "type": "job", "job": { "id": "j4", "kind": "review", "state": "running" } }),
            json!({ "type": "job", "job": { "id": "j5", "kind": "ask", "state": "done" } }),
            json!({ "type": "job", "job": { "id": "j6", "kind": "review", "state": "stopped" } }),
            json!({ "type": "delta", "text": "…" }),
        ] {
            assert_eq!(ai_note(&quiet, review()), None, "{quiet}");
        }
    }

    fn pr(head: &str, checks: &[(&str, &str)], comments: &[(&str, &str, &str)]) -> Value {
        json!({
            "status": "ready",
            "viewer": "me",
            "pr": { "number": 7, "title": "Round cart totals", "headSha": head },
            "checks": checks.iter().map(|(name, state)| json!({ "name": name, "state": state })).collect::<Vec<_>>(),
            "threads": [{ "comments": comments.iter().map(|(id, author, body)| json!({ "id": id, "author": author, "body": body })).collect::<Vec<_>>() }],
        })
    }

    #[test]
    fn a_pull_request_says_checks_that_went_red_new_comments_from_others_and_a_push() {
        let before = pr(
            "a1",
            &[("Test", "pending"), ("Lint", "success")],
            &[("c1", "mira", "Looks good")],
        );
        let red = pr(
            "a1",
            &[("Test", "failure"), ("Lint", "success")],
            &[("c1", "mira", "Looks good")],
        );
        let notes = pr_notes(&before, &red, review());
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, "Checks failed on #7");
        assert_eq!(notes[0].body, "Test · Round cart totals");
        assert_eq!(notes[0].key, "pr:abc:checks:a1");
        // Still running, or all green: nothing.
        let running = pr("a1", &[("Test", "failure"), ("Lint", "pending")], &[]);
        assert!(pr_notes(&before, &running, review())
            .iter()
            .all(|n| !n.key.contains("checks")));
        let green = pr(
            "a1",
            &[("Test", "success"), ("Lint", "success")],
            &[("c1", "mira", "Looks good")],
        );
        assert_eq!(pr_notes(&before, &green, review()), []);

        // Comments: only others', counted once each.
        let talk = pr(
            "a1",
            &[("Test", "pending"), ("Lint", "success")],
            &[
                ("c1", "mira", "Looks good"),
                ("c2", "me", "Thanks"),
                ("c3", "jonas", "Can this be a const?\nIt reads twice."),
            ],
        );
        let notes = pr_notes(&before, &talk, review());
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, "New comment on #7");
        assert_eq!(notes[0].body, "jonas: Can this be a const?");
        assert_eq!(notes[0].key, "pr:abc:comment:c3");

        // A push: the head moved.
        let pushed = pr(
            "b2",
            &[("Test", "pending")],
            &[("c1", "mira", "Looks good")],
        );
        let notes = pr_notes(&before, &pushed, review());
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, "New commits on #7");
        assert_eq!(notes[0].key, "pr:abc:push:b2");
        assert_eq!(notes[0].kind, Kind::PullRequest);

        // Not ready (signed out, no pull request): nothing either way.
        assert_eq!(pr_notes(&json!({ "status": "none" }), &red, review()), []);
    }

    #[test]
    fn review_requests_are_said_one_by_one_and_after_a_restart_as_one_summary() {
        let prs = [
            json!({ "repo": "acme/shop", "number": 418, "title": "Round cart totals", "url": "https://github.com/acme/shop/pull/418", "author": "mira" }),
            json!({ "repo": "acme/billing", "number": 97, "title": "Tax codes", "url": "https://github.com/acme/billing/pull/97", "author": "jonas" }),
        ];
        let said = |_: &str| false;
        let one = waiting_notes(&prs[..1], said, false);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].0.title, "Review requested: Round cart totals");
        assert_eq!(one[0].0.body, "acme/shop #418 · mira");
        assert_eq!(
            one[0].0.key,
            "waiting:https://github.com/acme/shop/pull/418"
        );
        assert_eq!(one[0].1, ["waiting:https://github.com/acme/shop/pull/418"]);
        // Two at once while nit runs: one each.
        assert_eq!(waiting_notes(&prs, said, false).len(), 2);
        // The first look after nit starts: what came while it wasn't running is one summary,
        // which accounts for each.
        let summary = waiting_notes(&prs, said, true);
        assert_eq!(summary.len(), 1);
        assert_eq!(summary[0].0.title, "2 pull requests wait for your review");
        assert_eq!(summary[0].0.body, "acme/shop #418, acme/billing #97");
        assert_eq!(summary[0].1.len(), 2);
        // What was said before is not said again.
        let first_said = |k: &str| k.ends_with("/418");
        let rest = waiting_notes(&prs, first_said, true);
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].0.title, "Review requested: Tax codes");
        assert_eq!(rest[0].0.to, "/");
    }

    #[test]
    fn on_linux_notify_send_says_it_as_nit_and_waits_for_a_click_when_it_can() {
        let n = Note {
            kind: Kind::Ai,
            key: "ai:j1:done".into(),
            title: "Co-review finished".into(),
            body: "-3 findings".into(),
            to: "/r/abc/".into(),
        };
        let icon = std::path::Path::new("/home/me/.local/share/nit/nit.png");
        assert_eq!(
            notify_send_args(&n, icon, true),
            [
                "--app-name=nit",
                "--icon=/home/me/.local/share/nit/nit.png",
                "--action=default=Open",
                "--wait",
                "--",
                "Co-review finished",
                "-3 findings"
            ]
        );
        // An older notify-send: shown, but a click can't come back.
        let old = notify_send_args(&n, icon, false);
        assert!(!old
            .iter()
            .any(|a| a.starts_with("--action") || a == "--wait"));
        assert_eq!(old.last().map(String::as_str), Some("-3 findings"));
    }
}
