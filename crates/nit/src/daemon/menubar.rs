//! The menu bar process (`crate::menubar`), kept beside the server on a Mac while it has work:
//! nit's icon (`appearance.menu-bar`) and nit's notifications (`notifications.enabled`). It is
//! there whenever the server runs, started again with the icon or without as the settings change,
//! and gone when the server is. It runs from nit's own app (`app_bundle.rs`), so its
//! notifications are nit's: the server hands them to it on its stdin, one JSON line each, and
//! hears on its stdout whether macOS lets nit notify.

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;

use super::notify::{Note, Reach};
use super::{app_bundle, build, Daemon};
use nit_app::conf::ConfigFile;
use nit_app::sync::lock;
use nit_app::term;

/// An icon that was up this long ended for a reason of its own, and is started again at once.
const STEADY: Duration = Duration::from_secs(10);
const SOONEST: Duration = Duration::from_secs(1);
const LATEST: Duration = Duration::from_secs(60);

/// What the menu bar process is wanted for now: `None` for nothing, else whether with the icon.
fn wanted() -> Option<bool> {
    let config = ConfigFile::shared().get();
    let c = &config.config;
    (c.appearance.menu_bar || c.notifications.enabled).then_some(c.appearance.menu_bar)
}

/// Where the lines for the menu bar process go while one runs.
static SAY: Mutex<Option<mpsc::UnboundedSender<String>>> = Mutex::new(None);

/// Hands a line to the menu bar process, if one runs.
fn say(line: String) {
    if let Some(say) = lock(&SAY).as_ref() {
        let _ = say.send(line);
    }
}

/// Asks macOS (and so you) whether nit may notify: what Settings' button does.
pub fn ask_permission() {
    say(json!({ "ask": true }).to_string());
}

/// Starts the menu bar process from nit's app (from this nit when the app can't be made: the icon
/// then, but no notifications). Its stdin is held here: the end of it is this server's end.
async fn start(icon: bool) -> std::io::Result<Child> {
    let exe = std::env::current_exe()?;
    let from = exe.clone();
    let inside = tokio::task::spawn_blocking(move || app_bundle::ensure(&from, &build()))
        .await
        .map_err(std::io::Error::other)?
        .unwrap_or_else(|e| {
            term::warn(&format!(
                "nit's notifications are off: nit.app couldn't be made ({e})"
            ));
            exe
        });
    let mut command = Command::new(inside);
    command.arg("menubar");
    if !icon {
        command.arg("--no-icon");
    }
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()
}

/// Lets it go: its stdin ends, and it takes the icon out of the menu bar itself. Never killed: an
/// icon whose process just vanished is drawn as a blank for a moment.
fn let_go(d: &Daemon, mut running: Child) {
    d.notifier.lose_system();
    *lock(&SAY) = None;
    drop(running.stdin.take());
    tokio::spawn(async move { running.wait().await });
}

/// How long until one that ended by itself is started again, given the wait before it and how
/// long it ran. One that didn't last (no screen to draw on, in an SSH session) is tried again
/// twice as late each time, a minute apart at most.
fn wait_after(last: Duration, ran: Duration) -> Duration {
    if ran >= STEADY {
        SOONEST
    } else {
        (last * 2).min(LATEST)
    }
}

/// The line that hands a notification to the menu bar process.
fn line(note: &Note) -> String {
    json!({ "notify": { "key": note.key, "title": note.title, "body": note.body, "to": note.to } })
        .to_string()
}

/// Connects a menu bar process that just started: notifications go to its stdin, and what it
/// says about macOS's permission comes from its stdout.
fn connect(d: &Arc<Daemon>, child: &mut Child) -> Option<mpsc::UnboundedReceiver<String>> {
    let (tx, rx) = mpsc::unbounded_channel();
    *lock(&SAY) = Some(tx.clone());
    d.notifier.set_system(
        Box::new(move |note: &Note| {
            let _ = tx.send(line(note));
        }),
        // Until it says otherwise: macOS asks you the first time.
        Reach::NotAsked,
    );
    let out = child.stdout.take()?;
    let heard = Arc::clone(d);
    tokio::spawn(async move {
        let mut lines = BufReader::new(out).lines();
        while let Ok(Some(said)) = lines.next_line().await {
            let said: serde_json::Value = serde_json::from_str(&said).unwrap_or_default();
            if let Some(word) = said["permission"].as_str() {
                heard.notifier.set_reach(Reach::from_word(word));
            }
        }
    });
    Some(rx)
}

/// Writes what was handed on to the running process's stdin.
async fn write(stdin: &mut Option<ChildStdin>, line: String) {
    if let Some(stdin) = stdin.as_mut() {
        let _ = stdin.write_all(format!("{line}\n").as_bytes()).await;
        let _ = stdin.flush().await;
    }
}

/// Looks at the settings once a second, as a review looks at its own (`server::watch_settings`),
/// until the server stops, and keeps the menu bar process up meanwhile: one that ends is started
/// again, and the icon setting changing starts it again with the icon or without.
pub(super) async fn keep(d: Arc<Daemon>) {
    let mut stopping = d.stopping.subscribe();
    let mut running: Option<(Child, Instant, bool)> = None;
    let mut said: Option<mpsc::UnboundedReceiver<String>> = None;
    let (mut wait, mut next) = (SOONEST, Instant::now());
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        // What to hand the process, read out of the select first: awaiting inside one of its
        // branches would hold the others across the await.
        let handed = tokio::select! {
            _ = tick.tick() => None,
            _ = stopping.wait_for(|stop| *stop) => break,
            Some(line) = async { match said.as_mut() { Some(rx) => rx.recv().await, None => std::future::pending().await } } => Some(line),
        };
        if let Some(line) = handed {
            if let Some((child, _, _)) = running.as_mut() {
                write(&mut child.stdin, line).await;
            }
            continue;
        }
        let needed = wanted();
        if running
            .as_ref()
            .is_some_and(|(_, _, icon)| needed != Some(*icon))
        {
            if let Some((child, _, _)) = running.take() {
                let_go(&d, child);
            }
            said = None;
            if needed.is_none() {
                (wait, next) = (SOONEST, Instant::now());
            }
        }
        let Some(icon) = needed else { continue };
        if let Some((child, started, _)) = running.as_mut() {
            if !matches!(child.try_wait(), Ok(None)) {
                // Said once, not each time it is tried again.
                if wait == SOONEST {
                    term::log(&term::color::dim("○ The menu bar process ended"), &[]);
                }
                wait = wait_after(wait, started.elapsed());
                d.notifier.lose_system();
                (running, said, next) = (None, None, Instant::now() + wait);
            }
        }
        if running.is_none() && Instant::now() >= next {
            match start(icon).await {
                Ok(mut child) => {
                    said = connect(&d, &mut child);
                    running = Some((child, Instant::now(), icon));
                }
                Err(e) => {
                    if wait == SOONEST {
                        term::warn(&format!("The menu bar process didn't start: {e}"));
                    }
                    wait = wait_after(wait, Duration::ZERO);
                    next = Instant::now() + wait;
                }
            }
        }
    }
    if let Some((child, _, _)) = running {
        let_go(&d, child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_goes_to_the_menu_bar_process_as_one_json_line() {
        let note = Note {
            kind: super::super::notify::Kind::Ai,
            key: "job:1".into(),
            title: "Co-review finished".into(),
            body: "3 findings".into(),
            to: "/r/abc/".into(),
        };
        // What `menubar::notices::said` reads.
        assert_eq!(
            crate::menubar::notices::said(&line(&note)),
            Some(crate::menubar::notices::Said::Notify {
                key: "job:1".into(),
                title: "Co-review finished".into(),
                body: "3 findings".into(),
                to: "/r/abc/".into()
            })
        );
    }

    #[test]
    fn an_icon_that_keeps_ending_is_tried_again_later_each_time_and_never_given_up() {
        let s = Duration::from_secs;
        // It was up a while: back at once.
        assert_eq!(wait_after(s(32), s(600)), SOONEST);
        // It didn't last: twice as late each time, a minute at most.
        assert_eq!(wait_after(s(1), s(0)), s(2));
        assert_eq!(wait_after(s(2), s(1)), s(4));
        assert_eq!(wait_after(s(32), s(0)), LATEST);
        assert_eq!(wait_after(LATEST, s(0)), LATEST);
    }
}
