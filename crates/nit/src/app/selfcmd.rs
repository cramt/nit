//! `nit status`, `nit update`, `nit uninstall`, `nit license` and the daily update notice. nit knows how it was installed (Homebrew, the install script, or built
//! from source) and does each the way that install expects.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::app::{hosts, VERSION};
use nit_app::store::data_dir;
use nit_app::term::{self, color as c, NitError};
use nit_app::types::{now_ms, AuthStatus};
use nit_app::{keychain, license, REPO};

// ---------- what a release looks like on GitHub. install.sh and scripts/compile.ts
// spell the same names by hand: keep them in step.

fn asset_name(os: &str, arch: &str) -> String {
    format!("nit-{os}-{arch}.tar.gz")
}

/// Where releases are listed and downloaded: GitHub, or `NIT_RELEASES_URL` (a stand-in server,
/// for trying an update without publishing one).
fn releases() -> String {
    std::env::var("NIT_RELEASES_URL").unwrap_or_else(|_| format!("https://github.com/{REPO}"))
}

/// Where a version's asset downloads from; its checksum is beside it at `<url>.sha256`.
pub(crate) fn asset_url(version: &str, asset: &str) -> String {
    format!("{}/releases/download/v{version}/{asset}", releases())
}

/// The hash in a .sha256 file, which is "<hash>  <name>" as `shasum -a 256` prints it.
fn sha256_of(file: &str) -> &str {
    file.split_whitespace().next().unwrap_or_default()
}

/// This machine as the release names it (Node's `process.platform` and `process.arch`).
fn platform() -> Option<(&'static str, &'static str)> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        _ => return None,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return None,
    };
    Some((os, arch))
}

// ---------- versions

/// "1.10.0" > "1.9.2": numbers, not text.
pub(crate) fn newer(version: &str, than: &str) -> bool {
    // As JavaScript's Number does: "" is 0, anything else that isn't a number never compares.
    let parts = |v: &str| -> Vec<f64> {
        v.strip_prefix('v')
            .unwrap_or(v)
            .split('.')
            .map(|p| {
                if p.is_empty() {
                    0.0
                } else {
                    p.parse().unwrap_or(f64::NAN)
                }
            })
            .collect()
    };
    let (mine, theirs) = (parts(version), parts(than));
    for i in 0..3 {
        let at = |v: &[f64]| v.get(i).copied().unwrap_or(0.0);
        match at(&mine).partial_cmp(&at(&theirs)) {
            Some(std::cmp::Ordering::Equal) => {}
            Some(order) => return order == std::cmp::Ordering::Greater,
            None => return false,
        }
    }
    false
}

/// The version in where GitHub redirects /releases/latest: ".../tag/v1.2.3".
fn tag_of(location: &str) -> Option<&str> {
    let tag = location.rsplit_once("/tag/")?.1;
    let tag = tag.strip_prefix('v').unwrap_or(tag);
    (!tag.is_empty() && tag.bytes().all(|b| b.is_ascii_digit() || b == b'.')).then_some(tag)
}

/// The latest release's version, from where GitHub redirects /releases/latest: no API limits.
async fn fetch_latest() -> Option<String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(3))
        .build()
        .ok()?;
    let r = client
        .get(format!("{}/releases/latest", releases()))
        .send()
        .await
        .ok()?;
    let location = r.headers().get("location")?.to_str().ok()?;
    tag_of(location).map(str::to_owned)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Latest {
    version: String,
    checked_at: i64,
}

/// How long an answer from GitHub stands before nit's server asks again.
pub const HOUR: i64 = 60 * 60 * 1000;

/// Where the last check's answer is kept, for the server and for every `nit` run after it.
fn cache() -> PathBuf {
    data_dir().join("update.json")
}

/// Whether GitHub should be asked again: the last answer is `within` old or older. `within` 0
/// asks now.
fn due(checked_at: i64, now: i64, within: i64) -> bool {
    !(0..within).contains(&(now - checked_at))
}

/// The latest version, asked of GitHub when the last answer is `within` milliseconds old or
/// older. `None` when GitHub can't be reached.
async fn latest(within: i64) -> Option<Latest> {
    let cache = cache();
    let cached = std::fs::read_to_string(&cache)
        .ok()
        .and_then(|t| serde_json::from_str::<Latest>(&t).ok());
    if let Some(cached) = cached.filter(|c| !due(c.checked_at, now_ms(), within)) {
        return Some(cached);
    }
    let entry = Latest {
        version: fetch_latest().await?,
        checked_at: now_ms(),
    };
    // Not keeping it only means asking GitHub again the next time.
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(text) = serde_json::to_string(&entry) {
        let _ = std::fs::write(&cache, text);
    }
    Some(entry)
}

/// The newer version in what the last check kept (`cache`), if it is newer than `current`.
fn newer_in(kept: Option<&str>, current: &str) -> Option<String> {
    let kept = serde_json::from_str::<Latest>(kept?).ok()?;
    newer(&kept.version, current).then_some(kept.version)
}

/// A newer nit's version for the line `nit` prints, as the server's last check found it: the
/// server looks every hour, so a run never waits on GitHub. Quiet from source, or turned off.
#[must_use]
pub fn update_notice() -> Option<String> {
    if install().kind == Kind::Source || checks_off() {
        return None;
    }
    newer_in(std::fs::read_to_string(cache()).ok().as_deref(), VERSION)
}

/// Whether update checks are turned off (`NIT_NO_UPDATE_CHECK=1`): no notice, no badge.
#[must_use]
pub fn checks_off() -> bool {
    std::env::var("NIT_NO_UPDATE_CHECK").as_deref() == Ok("1")
}

/// A newer release's version however nit was installed, asked of GitHub when the last answer is
/// `within` milliseconds old or older (0 asks now). For the page, which shows a nit built from
/// source the command to run instead.
pub async fn newer_release(within: i64) -> Option<String> {
    if checks_off() {
        return None;
    }
    latest(within)
        .await
        .filter(|l| newer(&l.version, VERSION))
        .map(|l| l.version)
}

/// How this nit was installed, as the page names it: `binary`, `brew` or `source`.
#[must_use]
pub fn install_kind() -> &'static str {
    match install().kind {
        Kind::Brew => "brew",
        Kind::Binary => "binary",
        Kind::Source => "source",
    }
}

/// What a step of an update from the page has done: `stage`, and `done` of `total` bytes when
/// downloading.
pub type Progress<'a> = &'a (dyn Fn(&str, u64, u64) + Sync);

/// Installs `version` the way `nit update` does, for the page: the release downloaded, checked
/// against its checksum and swapped in, or `brew upgrade`. Returns the binary to start next.
///
/// # Errors
/// Explained; the running nit and its binary are left as they were.
pub async fn update_to(version: &str, progress: Progress<'_>) -> anyhow::Result<PathBuf> {
    let i = install();
    match i.kind {
        Kind::Source => Err(explained(
            "This nit runs from source",
            None,
            "Update it with git pull, then mise build.",
        )),
        Kind::Brew => {
            brew_upgrade(progress).await?;
            Ok(brew_bin(&i.path))
        }
        Kind::Binary => {
            replace_binary(&i.path, version, progress).await?;
            Ok(i.path)
        }
    }
}

/// `brew upgrade`, saying which of its steps it is on as it says so itself: updating its own
/// lists takes a while, and downloading the release from GitHub can take minutes.
async fn brew_upgrade(progress: Progress<'_>) -> anyhow::Result<()> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    progress("brew", 0, 0);
    let mut child = tokio::process::Command::new("brew")
        .args(["upgrade", "sidwebworks/tap/nit"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(bool, String)>();
    for (is_err, stream) in [
        (
            false,
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Send + Unpin>),
        ),
        (
            true,
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Send + Unpin>),
        ),
    ] {
        let (Some(stream), tx) = (stream, tx.clone()) else {
            continue;
        };
        tokio::spawn(async move {
            let mut lines = BufReader::new(stream).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = tx.send((is_err, line));
            }
        });
    }
    drop(tx);
    let (mut errors, mut stage) = (Vec::new(), "brew");
    while let Some((is_err, line)) = rx.recv().await {
        if let Some(next) = brew_stage(&line).filter(|next| *next != stage) {
            stage = next;
            progress(stage, 0, 0);
        }
        if is_err {
            errors.push(line);
        }
    }
    if !child.wait().await?.success() {
        return Err(explained(
            "Homebrew couldn't upgrade nit",
            Some(errors.join("\n").trim()),
            "Try it yourself: brew upgrade sidwebworks/tap/nit",
        ));
    }
    Ok(())
}

/// The step of an update a line of Homebrew's says it has reached.
fn brew_stage(line: &str) -> Option<&'static str> {
    let said = line.strip_prefix("==> ")?;
    if said.starts_with("Fetching") || said.starts_with("Downloading") {
        Some("brew-download")
    } else if ["Upgrading", "Pouring", "Installing"]
        .iter()
        .any(|word| said.starts_with(word))
        // "Upgrading 1 outdated package:" comes first, before the download.
        && !said.contains(" outdated ")
    {
        Some("install")
    } else {
        None
    }
}

/// Homebrew's `bin/nit` for a nit in its Cellar: an upgrade puts the new version in a Cellar
/// folder of its own, and `bin/nit` points at it.
fn brew_bin(exe: &Path) -> PathBuf {
    let path = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let text = path.to_string_lossy();
    text.split_once("/Cellar/").map_or_else(
        || path.clone(),
        |(prefix, _)| Path::new(prefix).join("bin/nit"),
    )
}

// ---------- how nit was installed

#[derive(PartialEq, Eq)]
enum Kind {
    Brew,
    Binary,
    Source,
}

struct Install {
    kind: Kind,
    path: PathBuf,
}

fn install() -> Install {
    let path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("nit"));
    // A debug build is one made from a checkout (cargo run); releases are built --release.
    let kind = if cfg!(debug_assertions) {
        Kind::Source
    } else if std::fs::canonicalize(&path)
        .unwrap_or_else(|_| path.clone())
        .to_string_lossy()
        .contains("/Cellar/nit/")
    {
        Kind::Brew
    } else {
        Kind::Binary
    };
    Install { kind, path }
}

fn how_installed(i: &Install) -> &'static str {
    match i.kind {
        Kind::Brew => "Homebrew",
        Kind::Binary => "install script",
        Kind::Source => "from source",
    }
}

// ---------- output

fn say(line: &str) {
    // A closed stdout (nit status | head) is no failure.
    let _ = writeln!(std::io::stdout(), "{line}");
}

fn dot(tone: &str) -> String {
    match tone {
        "green" => c::green("●"),
        "yellow" => c::yellow("●"),
        "red" => c::red("●"),
        _ => c::dim("○"),
    }
}

fn row(label: &str, value: &str, detail: &str) {
    let detail = if detail.is_empty() {
        String::new()
    } else {
        format!("  {}", c::dim(detail))
    };
    say(&format!(
        "  {}{value}{detail}",
        c::dim(&format!("{label:<10}"))
    ));
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn ago(ms: i64) -> String {
    let m = ((now_ms() - ms) as f64 / 60_000.0).round() as i64;
    let round = |n: i64, by: i64| (n as f64 / by as f64).round() as i64;
    if m < 1 {
        "just now".into()
    } else if m < 60 {
        format!("{m}m ago")
    } else if m < 1440 {
        format!("{}h ago", round(m, 60))
    } else {
        format!("{}d ago", round(m, 1440))
    }
}

fn size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    std::fs::read_dir(path).map_or(0, |d| d.flatten().map(|e| size(&e.path())).sum())
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn mb(n: u64) -> String {
    if n < 1024 * 1024 {
        format!("{} KB", ((n as f64 / 1024.0).round() as u64).max(1))
    } else {
        format!("{:.1} MB", n as f64 / 1024.0 / 1024.0)
    }
}

// ---------- nit status

fn ai(name: &str, s: &AuthStatus) -> String {
    if !s.installed {
        format!("{} {name} {}", dot("dim"), c::dim("not installed"))
    } else if s.logged_in {
        let method = s.method.as_deref().map_or(String::new(), |m| {
            c::dim(&format!(
                " · {}",
                if m == "claude.ai" {
                    "Claude subscription"
                } else {
                    m
                }
            ))
        });
        format!("{} {name}{method}", dot("green"))
    } else if s.has_key {
        format!("{} {name} {}", dot("green"), c::dim("· API key"))
    } else {
        format!("{} {name} {}", dot("yellow"), c::dim("not signed in"))
    }
}

/// What runs AI now and why, in one line, as the one place that decides it says.
async fn runs_ai() -> String {
    let d = nit_ai::jobs::decided().await;
    let why = c::dim(&format!("· {}", d["why"].as_str().unwrap_or_default()));
    let name = match (d["runs"].as_str(), d["provider"].as_str()) {
        (Some("nit"), Some(provider)) => format!("API key · {provider}"),
        (Some("nit"), None) => "API key".into(),
        (Some("claude"), _) => "Claude Code".into(),
        (Some("codex"), _) => "Codex".into(),
        (Some(_), _) => "another agent".into(),
        (None, _) => {
            return format!(
                "{} {}",
                dot("yellow"),
                c::dim(d["why"].as_str().unwrap_or_default())
            )
        }
    };
    format!("{} runs with {name} {why}", dot("green"))
}

/// # Errors
/// With an explained failure.
#[allow(clippy::too_many_lines)]
pub async fn status() -> anyhow::Result<()> {
    term::header(VERSION);
    let i = install();
    let source = i.kind == Kind::Source;
    let (update, claude, codex, gh) = term::task(
        "Checking",
        async {
            tokio::join!(
                async {
                    if source {
                        None
                    } else {
                        latest(0).await
                    }
                },
                nit_ai::jobs::auth_status(false),
                nit_ai::jobs::auth_status(true),
                nit_repo::github::account("github.com"),
            )
        },
        |_| "Checked".into(),
    )
    .await;
    say("");

    match &update {
        _ if source => row(
            "Version",
            &format!("{VERSION} {}", c::dim("from source")),
            "",
        ),
        None => row(
            "Version",
            VERSION,
            "couldn't reach GitHub to check for updates",
        ),
        Some(u) if newer(&u.version, VERSION) => row(
            "Version",
            &format!(
                "{VERSION} {}",
                c::yellow(&format!("→ {} is out", u.version))
            ),
            "run nit update",
        ),
        Some(_) => row("Version", &format!("{VERSION} {}", c::green("latest")), ""),
    }
    row("Installed", &term::tilde(&i.path), how_installed(&i));
    let data = data_dir();
    row(
        "Data",
        &term::tilde(&data),
        &if data.exists() {
            mb(size(&data))
        } else {
            "nothing yet".into()
        },
    );
    let cfg = nit_app::conf::user_config_path();
    row(
        "Config",
        &term::tilde(&cfg),
        if cfg.exists() { "" } else { "not created yet" },
    );
    say("");

    row("AI", &runs_ai().await, "");
    row("", &ai("Claude Code", &claude), "");
    row("", &ai("Codex", &codex), "");
    // Any other agent nit knows by name and finds here: Settings → AI can pick it.
    for agent in nit_agents::catalog::installed() {
        row(
            "",
            &format!("{} {}", dot("green"), agent.name),
            &agent.command().join(" "),
        );
    }
    let github = match (gh["login"].as_str(), gh["source"].as_str()) {
        (Some(login), source) => {
            format!(
                "{} {login} {}",
                dot("green"),
                c::dim(if source == Some("nit") {
                    "· token"
                } else {
                    "· GitHub CLI"
                })
            )
        }
        (None, Some(_)) => format!("{} {}", dot("red"), c::red("sign-in refused")),
        (None, None) => format!(
            "{} not signed in {}",
            dot("yellow"),
            c::dim("· gh auth login")
        ),
    };
    row("GitHub", &github, "");
    say("");

    if hosts::host() != hosts::NAME {
        row(
            "Address",
            &format!("{} localhost", dot("yellow")),
            "this system doesn't know nit.localhost · sudo nit hosts",
        );
    }
    match crate::client::status().await {
        None => row("Server", &c::dim("not running"), "nit starts it"),
        Some(s) => {
            row(
                "Server",
                &format!(
                    "{} {}",
                    dot("green"),
                    crate::daemon::address(
                        s["port"]
                            .as_u64()
                            .and_then(|p| u16::try_from(p).ok())
                            .unwrap_or(0)
                    )
                ),
                &format!(
                    "pid {}{}",
                    s["pid"],
                    if s["service"] == true {
                        " · login service"
                    } else {
                        ""
                    }
                ),
            );
            let open = s["reviews"].as_array().cloned().unwrap_or_default();
            if open.is_empty() {
                row("Reviews", &c::dim("none open"), "");
            }
            for (n, r) in open.iter().enumerate() {
                let text = |k: &str| r[k].as_str().unwrap_or_default().to_owned();
                row(
                    if n == 0 { "Reviews" } else { "" },
                    &format!(
                        "{}  {} {}",
                        c::cyan(&text("url")),
                        text("folder"),
                        c::dim(&text("branch"))
                    ),
                    &ago(r["openedAt"].as_i64().unwrap_or_else(now_ms)),
                );
            }
        }
    }
    say("");
    Ok(())
}

// ---------- nit license

/// The edition as `nit license status` shows it: the value and the detail beside it.
fn edition_line(edition: &license::Edition) -> (String, String) {
    use license::{Edition, Locked, ProReason};
    match edition {
        Edition::Pro(ProReason::Key {
            plan, checked_at, ..
        }) => (
            format!(
                "{} Pro {}",
                dot("green"),
                c::dim(match plan.as_str() {
                    "year" => "· yearly subscription",
                    "lifetime" => "· lifetime key",
                    "shared" => "· shared key",
                    _ => "· licence key",
                })
            ),
            format!("checked {}", ago(*checked_at)),
        ),
        Edition::Pro(ProReason::Kept { ended_at, .. }) => (
            format!("{} Pro {}", dot("green"), c::dim("· this version is yours to keep")),
            format!(
                "the subscription ended {}; versions released after it need it again",
                ago(*ended_at)
            ),
        ),
        Edition::Pro(ProReason::Local) => (
            format!("{} Pro {}", dot("green"), c::dim("· a build of your own")),
            "no licence key is needed in a nit you built; a release asks for one".into(),
        ),
        Edition::Community(locked) => (
            format!("{} Community", dot("yellow")),
            match locked {
                Locked::NoKey => {
                    "no licence key: start the free trial to get one, then nit license activate <key>"
                        .into()
                }
                Locked::KeyInvalid => "the licence key is no longer valid".into(),
                Locked::UpdatesEnded { ended_at } => format!(
                    "the subscription ended {}, before this version came out; the versions from before keep AI",
                    ago(*ended_at)
                ),
                Locked::Offline { .. } => "no answer from Dodo Payments for 14 days".into(),
                Locked::Unchecked => "waiting to check the key with Dodo Payments".into(),
                Locked::ClockBack => {
                    "this machine's clock went back since the key was checked: set it right, or nit license to check again"
                        .into()
                }
            },
        ),
    }
}

/// A key as it is shown: its last four characters.
fn masked(key: &str) -> String {
    format!("•••• {}", license::last4(key))
}

/// `nit license`, `nit license activate <key>`, `nit license deactivate`.
///
/// # Errors
/// Explained, when the key can't be activated or the device freed.
pub async fn license(action: crate::cli::License) -> anyhow::Result<()> {
    use crate::cli::License as Action;
    term::header(VERSION);
    let license = license::License::new(std::sync::Arc::new(nit_app::store::Store::open("")?));
    match action {
        Action::Status => {
            // Asked for, so Dodo is asked now: a subscription renewed or ended since the daily
            // check shows as it is.
            license.validate(true).await;
            let (edition, detail) = edition_line(&license.edition());
            row("Edition", &edition, &detail);
            match license.activation() {
                Some(key) => row(
                    "Key",
                    &masked(&key.key),
                    &format!("{} · {}", key.product, license::device_label()),
                ),
                None => row("Key", &c::dim("none"), "nit license activate <key>"),
            }
            say("");
        }
        Action::Activate(key) => {
            let activated = term::try_task("Activating your key", license.activate(&key), |a| {
                format!("Activated {}", a.product)
            })
            .await;
            let activated = activated.map_err(|e| {
                let hint = match e {
                    license::ActivateError::Unreachable(_) => {
                        "Check your connection and try again."
                    }
                    _ => "nit license status shows where things stand.",
                };
                NitError::new(
                    "Couldn't activate the key",
                    Some(e.to_string()),
                    Some(hint.into()),
                )
            })?;
            say(&format!(
                "\n  {} nit Pro is on {}\n",
                c::green("✓"),
                c::dim(&format!(
                    "· {} · {}",
                    masked(&activated.key),
                    license::device_label()
                ))
            ));
        }
        Action::Deactivate => {
            if license.activation().is_none() {
                say(&format!(
                    "  {}\n",
                    c::dim("No key is activated on this device.")
                ));
                return Ok(());
            }
            term::try_task("Freeing this device", license.deactivate(), |()| {
                "Freed this device".into()
            })
            .await
            .map_err(|e| {
                NitError::new(
                    "Couldn't deactivate the key",
                    Some(e),
                    Some("Check your connection and try again.".into()),
                )
            })?;
            say(&format!(
                "\n  {} This device no longer uses your key {}\n",
                c::green("✓"),
                c::dim("· it can be activated on another")
            ));
        }
    }
    Ok(())
}

// ---------- nit update

fn explained(title: &str, detail: Option<&str>, hint: &str) -> anyhow::Error {
    NitError::new(title, detail.map(str::to_owned), Some(hint.to_owned())).into()
}

/// Runs a command with the terminal, as if typed.
async fn interactive(cmd: &str, args: &[&str]) -> bool {
    tokio::process::Command::new(cmd)
        .args(args)
        .status()
        .await
        .is_ok_and(|s| s.success())
}

/// # Errors
/// With an explained failure.
pub async fn update() -> anyhow::Result<()> {
    term::header(VERSION);
    let i = install();
    if i.kind == Kind::Source {
        return Err(explained(
            "This nit runs from source",
            Some(&format!(
                "{} isn't an installed release.",
                term::tilde(&i.path)
            )),
            "Update it with git pull, or install a release: brew install sidwebworks/tap/nit",
        ));
    }
    let l = term::task("Checking for a newer nit", latest(0), |r| {
        r.as_ref()
            .map_or_else(|| "Checked".into(), |r| format!("Latest is {}", r.version))
    })
    .await;
    let Some(l) = l else {
        return Err(explained(
            "Couldn't reach GitHub",
            Some("nit checks its releases there."),
            "Check your connection and try again.",
        ));
    };
    if !newer(&l.version, VERSION) {
        say(&format!(
            "\n  {} nit {VERSION} is the latest\n",
            c::green("✓")
        ));
        return Ok(());
    }
    let next = if i.kind == Kind::Brew {
        say(&format!("  {}\n", c::dim("· through Homebrew")));
        if !interactive("brew", &["upgrade", "sidwebworks/tap/nit"]).await {
            return Err(explained(
                "Homebrew couldn't upgrade nit",
                None,
                "Try it yourself: brew upgrade sidwebworks/tap/nit",
            ));
        }
        brew_bin(&i.path)
    } else {
        let label = format!("Installing {}", l.version);
        let note = |_: &str, got: u64, total: u64| {
            term::note(&if total > 0 {
                format!("{} of {}", mb(got), mb(total))
            } else {
                mb(got)
            });
        };
        term::try_task(&label, replace_binary(&i.path, &l.version, &note), |()| {
            label.clone()
        })
        .await?;
        i.path.clone()
    };
    // The server from before the update stops, and the new one starts in its place. Only now that
    // the new nit is in: a failed download leaves the old server running.
    term::try_task(
        "Restarting nit's server",
        crate::client::restart_after_update(&next),
        |replaced| {
            if *replaced {
                format!("nit {} is serving", l.version)
            } else {
                "No server was running".into()
            }
        },
    )
    .await?;
    say(&format!(
        "\n  {} Updated nit {} → {}\n",
        c::green("✓"),
        c::dim(VERSION),
        c::bold(&l.version)
    ));
    Ok(())
}

/// A release fetched, checked against its checksum and unpacked beside the nit it replaces, which
/// is untouched until `switch_to`.
pub struct Staged {
    staged: PathBuf,
    path: PathBuf,
}

/// Fetches `version` for a nit that updates itself (`install_kind` is `binary`) and leaves it
/// ready beside the running one, for `switch_to` once nothing would be interrupted.
///
/// # Errors
/// Explained; the running nit and its binary are left as they were.
pub async fn stage(version: &str, progress: Progress<'_>) -> anyhow::Result<Staged> {
    let path = install().path;
    let staged = fetch_staged(&path, version, progress).await?;
    Ok(Staged { staged, path })
}

/// Puts a staged release where nit is, and returns the binary to start next.
///
/// # Errors
/// When the file can't be moved; the running nit's binary is as it was.
pub fn switch_to(release: &Staged) -> anyhow::Result<PathBuf> {
    switch(&release.staged, &release.path)?;
    Ok(release.path.clone())
}

/// Drops a staged release that will not be switched to.
pub fn discard(release: &Staged) {
    let _ = std::fs::remove_file(&release.staged);
}

/// Downloads a release for this machine, checks it against its checksum, and swaps it in.
async fn replace_binary(path: &Path, version: &str, progress: Progress<'_>) -> anyhow::Result<()> {
    let staged = fetch_staged(path, version, progress).await?;
    Ok(switch(&staged, path)?)
}

/// Downloads a release for this machine, checks it against its checksum and unpacks it beside
/// `path`: the file `switch` renames over it.
async fn fetch_staged(
    path: &Path,
    version: &str,
    progress: Progress<'_>,
) -> anyhow::Result<PathBuf> {
    let Some((os, arch)) = platform() else {
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        return Err(
            NitError::new(format!("There's no nit build for {os} {arch}"), None, None).into(),
        );
    };
    let asset = asset_name(os, arch);
    let base = asset_url(version, &asset);
    // A server that goes quiet is given up on, before the download as well as during it.
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_default();
    let (tar, sum) = tokio::join!(
        client.get(&base).send(),
        client.get(format!("{base}.sha256")).send()
    );
    let (tar, sum) = (tar?, sum?);
    if !tar.status().is_success() || !sum.status().is_success() {
        let detail = format!("{base} answered {}.", tar.status().as_u16());
        return Err(NitError::new(
            format!("Couldn't download nit {version}"),
            Some(detail),
            None,
        )
        .into());
    }
    let sum = sum.text().await?;
    let bytes = download(tar, progress).await?;
    progress("install", 0, 0);
    stage_in(
        &bytes,
        &sum,
        &asset,
        path,
        &data_dir().join(format!("update-{version}")),
    )
    .await
}

/// A download, read as it arrives so the spinner can say how far along it is. A connection that
/// goes quiet for 30 seconds is given up on, rather than left spinning.
async fn download(mut res: reqwest::Response, progress: Progress<'_>) -> anyhow::Result<Vec<u8>> {
    let total = res.content_length().unwrap_or(0);
    let mut out = Vec::new();
    loop {
        let Ok(chunk) = tokio::time::timeout(Duration::from_secs(30), res.chunk()).await else {
            return Err(explained(
                "The download stalled",
                Some("No data arrived for 30 seconds."),
                "Check your connection and run nit update again.",
            ));
        };
        let Some(chunk) = chunk? else { break };
        out.extend_from_slice(&chunk);
        progress("download", out.len() as u64, total);
    }
    Ok(out)
}

fn sha256_hex(bytes: &[u8]) -> String {
    nit_app::id::hex(&Sha256::digest(bytes))
}

/// Checks `bytes` (the release's .tar.gz) against `sum` (its .sha256), unpacks it in `dir` and
/// puts its `nit` where `path` is.
#[cfg(test)]
async fn swap_in(
    bytes: &[u8],
    sum: &str,
    asset: &str,
    path: &Path,
    dir: &Path,
) -> anyhow::Result<()> {
    let staged = stage_in(bytes, sum, asset, path, dir).await?;
    Ok(switch(&staged, path)?)
}

/// Renames a staged nit over the installed one: a running nit keeps its copy, and there is never
/// half a file where nit was.
fn switch(staged: &Path, path: &Path) -> std::io::Result<()> {
    std::fs::rename(staged, path)
}

/// Checks `bytes` (the release's .tar.gz) against `sum` (its .sha256), unpacks it in `dir` and
/// leaves its `nit` beside `path`, as `<path>.new`, ready to run: the file it returns.
async fn stage_in(
    bytes: &[u8],
    sum: &str,
    asset: &str,
    path: &Path,
    dir: &Path,
) -> anyhow::Result<PathBuf> {
    let want = sha256_of(sum);
    let got = sha256_hex(bytes);
    if want != got {
        return Err(explained(
            "The download didn't match its checksum",
            Some(&format!("Expected {want}, got {got}.")),
            "Try again; if it keeps happening, report it.",
        ));
    }
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir)?;
    let result = unpack_beside(bytes, asset, path, dir).await;
    let _ = std::fs::remove_dir_all(dir);
    result
}

async fn unpack_beside(
    bytes: &[u8],
    asset: &str,
    path: &Path,
    dir: &Path,
) -> anyhow::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;

    let archive = dir.join(asset);
    std::fs::write(&archive, bytes)?;
    let out = tokio::process::Command::new("tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(dir)
        .output()
        .await?;
    if !out.status.success() {
        anyhow::bail!(
            "tar couldn't unpack {asset}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    // Beside the old binary, to be renamed over it (`switch`): a failed update never leaves half
    // a file where nit was.
    let mut next = path.as_os_str().to_owned();
    next.push(".new");
    let next = PathBuf::from(next);
    std::fs::copy(dir.join("nit"), &next)?;
    let mut perms = std::fs::metadata(&next)?.permissions();
    perms.set_mode(perms.mode() | 0o111);
    std::fs::set_permissions(&next, perms)?;
    Ok(next)
}

// ---------- nit uninstall

/// `message [y/N] `, then true for y.
fn confirm(message: &str) -> bool {
    let mut stdout = std::io::stdout();
    let _ = write!(stdout, "{message} [y/N] ");
    let _ = stdout.flush();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).is_ok() && matches!(answer.trim(), "y" | "Y")
}

/// The list `nit uninstall` shows before it asks.
fn say_what_goes(i: &Install, previous: Option<&Path>, purge: bool, data: &Path, config: &Path) {
    let minus = c::red("−");
    say(&format!("  {}", c::bold("This removes")));
    say(&format!(
        "    {minus} {}",
        if i.kind == Kind::Brew {
            "the Homebrew package nit".into()
        } else {
            term::tilde(&i.path)
        }
    ));
    if let Some(previous) = previous {
        say(&format!(
            "    {minus} {} {}",
            term::tilde(previous),
            c::dim("the nit before this one")
        ));
    }
    #[cfg(target_os = "macos")]
    if crate::daemon::app_bundle::installed() {
        say(&format!("    {minus} nit's app"));
    }
    if purge {
        if data.exists() {
            let what = c::dim(&format!(
                "your reviews, drafts and settings · {}",
                mb(size(data))
            ));
            say(&format!("    {minus} {} {what}", term::tilde(data)));
        }
        if config.exists() {
            say(&format!(
                "    {minus} {} {}",
                term::tilde(config),
                c::dim("your config")
            ));
        }
        say(&format!(
            "    {minus} nit's keys in your keychain {}",
            c::dim("API keys and GitHub tokens")
        ));
    } else {
        say(&format!(
            "  {}",
            c::dim(&format!(
                "Your reviews and settings stay in {}; --purge removes them too.",
                term::tilde(data)
            ))
        ));
    }
}

/// # Errors
/// With an explained failure.
pub async fn uninstall(flags: &[String]) -> anyhow::Result<()> {
    use std::io::IsTerminal;

    term::header(VERSION);
    let has = |f: &str| flags.iter().any(|x| x == f);
    let purge = has("--purge");
    let yes = has("--yes") || has("-y");
    let i = install();
    if i.kind == Kind::Source {
        return Err(explained(
            "This nit runs from source",
            Some("There's no installed release to remove."),
            "Delete the checkout to remove it.",
        ));
    }

    let data = data_dir();
    let cfg = nit_app::conf::user_config_path();
    let config = cfg.parent().unwrap_or(&cfg);
    // What `mise run install:local` keeps beside the nit it replaced.
    let previous = i.path.with_extension("previous");
    let previous = (i.kind == Kind::Binary && previous.is_file()).then_some(previous);
    say_what_goes(&i, previous.as_deref(), purge, &data, config);
    say("");

    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err(explained(
                "nit asks before removing itself",
                None,
                "Run it in a terminal, or pass --yes.",
            ));
        }
        if !confirm(&format!("  {}", c::bold("Remove?"))) {
            say(&format!("  {}\n", c::dim("Nothing removed.")));
            return Ok(());
        }
    }

    // No server, agent or language server of nit's is left behind, and nothing starts it again.
    crate::client::stop_quietly().await;
    let _ = crate::client::remove_service().await;
    #[cfg(target_os = "macos")]
    crate::daemon::app_bundle::remove();
    if i.kind == Kind::Brew {
        if !interactive("brew", &["uninstall", "nit"]).await {
            return Err(explained(
                "Homebrew couldn't remove nit",
                None,
                "Try: brew uninstall nit",
            ));
        }
    } else if let Err(e) = std::fs::remove_file(&i.path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(e.into());
        }
    }
    if let Some(previous) = &previous {
        let _ = std::fs::remove_file(previous);
    }
    say(&format!("  {} Removed nit", c::green("✓")));
    hosts::forget();

    if purge {
        let _ = std::fs::remove_dir_all(&data);
        let _ = std::fs::remove_dir_all(config);
        keychain::purge();
        say(&format!(
            "  {} Removed your reviews, settings, config and keys",
            c::green("✓")
        ));
    }
    say(&format!("\n  {}\n", c::dim("Thanks for trying nit.")));
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn homebrews_own_lines_say_which_step_an_upgrade_is_on() {
        let steps: Vec<_> = [
            "==> Auto-updating Homebrew...",
            "==> Upgrading 1 outdated package:",
            "sidwebworks/tap/nit 1.14.0 -> 1.14.1",
            "==> Fetching downloads for: nit",
            "==> Fetching nit from sidwebworks/tap",
            "==> Upgrading sidwebworks/tap/nit",
            "==> Pouring nit--1.14.1.arm64_tahoe.bottle.tar.gz",
            "🍺  /opt/homebrew/Cellar/nit/1.14.1: 5 files",
        ]
        .iter()
        .map(|line| brew_stage(line))
        .collect();
        assert_eq!(
            steps,
            [
                None,
                None,
                None,
                Some("brew-download"),
                Some("brew-download"),
                Some("install"),
                Some("install"),
                None
            ]
        );
    }
    use std::process::Command;

    use super::*;

    #[test]
    fn github_is_asked_again_once_the_last_answer_is_older_than_asked_for() {
        const HOUR: i64 = 60 * 60 * 1000;
        assert!(!due(1_000, 1_000 + HOUR - 1, HOUR));
        assert!(due(1_000, 1_000 + HOUR, HOUR));
        // Asked now (the server starting, the About page's check): whatever its age.
        assert!(due(1_000, 1_001, 0));
        // A clock that was set back doesn't keep an old answer for good.
        assert!(due(5_000, 1_000, HOUR));
    }

    #[test]
    fn the_newer_nit_the_last_check_found_is_read_without_asking_again() {
        let found = r#"{"version":"9.0.0","checkedAt":1}"#;
        assert_eq!(newer_in(Some(found), "1.6.1"), Some("9.0.0".to_owned()));
        // The same version, an older one, nothing kept, or a file that isn't the cache: none.
        assert_eq!(
            newer_in(Some(r#"{"version":"1.6.1","checkedAt":1}"#), "1.6.1"),
            None
        );
        assert_eq!(
            newer_in(Some(r#"{"version":"1.5.0","checkedAt":1}"#), "1.6.1"),
            None
        );
        assert_eq!(newer_in(None, "1.6.1"), None);
        assert_eq!(newer_in(Some("not json"), "1.6.1"), None);
    }

    #[tokio::test]
    async fn a_staged_update_leaves_the_running_nit_as_it_was_until_it_is_switched_to() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let release = d.join("release");
        std::fs::create_dir(&release).unwrap();
        std::fs::write(release.join("nit"), "new nit").unwrap();
        let tgz = d.join("nit.tar.gz");
        assert!(std::process::Command::new("tar")
            .arg("-czf")
            .arg(&tgz)
            .arg("-C")
            .arg(&release)
            .arg("nit")
            .status()
            .unwrap()
            .success());
        let bytes = std::fs::read(&tgz).unwrap();
        let sum = format!("{}  nit.tar.gz\n", sha256_hex(&bytes));
        let installed = d.join("bin-nit");
        std::fs::write(&installed, "old nit").unwrap();

        let staged = stage_in(&bytes, &sum, "nit.tar.gz", &installed, &d.join("work"))
            .await
            .unwrap();
        // Fetched, checked and ready beside it: the nit that is running is untouched.
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "old nit");
        assert_eq!(std::fs::read_to_string(&staged).unwrap(), "new nit");
        assert_eq!(
            std::fs::metadata(&staged).unwrap().permissions().mode() & 0o111,
            0o111
        );
        assert!(
            !d.join("work").exists(),
            "the unpacked files are cleared away"
        );

        switch(&staged, &installed).unwrap();
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "new nit");
        assert!(!staged.exists());
    }

    #[test]
    fn versions_compare_as_numbers_with_or_without_a_v() {
        assert!(newer("1.10.0", "1.9.2"));
        assert!(newer("v1.2.0", "1.1.9"));
        assert!(!newer("1.1.0", "1.1.0"));
        assert!(!newer("1.0.9", "1.1.0"));
        assert!(newer("2.0", "1.99.99"));
        assert!(!newer("x.1.0", "1.0.0"));
    }

    #[test]
    fn a_release_is_named_and_found_as_install_sh_expects() {
        assert_eq!(asset_name("darwin", "arm64"), "nit-darwin-arm64.tar.gz");
        assert_eq!(
            asset_url("1.2.1", "nit-linux-x64.tar.gz"),
            "https://github.com/sidwebworks/nit/releases/download/v1.2.1/nit-linux-x64.tar.gz"
        );
        assert_eq!(sha256_of("abc123  nit-darwin-arm64.tar.gz\n"), "abc123");
        assert_eq!(
            tag_of("https://github.com/sidwebworks/nit/releases/tag/v1.3.0"),
            Some("1.3.0")
        );
        assert_eq!(tag_of("https://github.com/sidwebworks/nit/releases"), None);
        assert!(platform().is_some());
    }

    #[test]
    fn sizes_and_times_read_as_people_say_them() {
        assert_eq!(mb(10), "1 KB");
        assert_eq!(mb(3 * 1024 * 1024 + 300_000), "3.3 MB");
        assert_eq!(ago(now_ms()), "just now");
        assert_eq!(ago(now_ms() - 5 * 60_000), "5m ago");
        assert_eq!(ago(now_ms() - 3 * 3_600_000), "3h ago");
        assert_eq!(ago(now_ms() - 48 * HOUR), "2d ago");
    }

    #[tokio::test]
    async fn an_update_is_checked_then_renamed_over_the_old_binary() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        // A release as the workflow makes it: a .tar.gz holding `nit`.
        let release = d.join("release");
        std::fs::create_dir(&release).unwrap();
        std::fs::write(release.join("nit"), "new nit").unwrap();
        let tgz = d.join("nit.tar.gz");
        assert!(Command::new("tar")
            .arg("-czf")
            .arg(&tgz)
            .arg("-C")
            .arg(&release)
            .arg("nit")
            .status()
            .unwrap()
            .success());
        let bytes = std::fs::read(&tgz).unwrap();
        let hash = sha256_hex(&bytes);
        let installed = d.join("bin-nit");
        std::fs::write(&installed, "old nit").unwrap();
        let work = d.join("update-9.9.9");

        let wrong = swap_in(&bytes, "deadbeef  x", "nit.tar.gz", &installed, &work)
            .await
            .unwrap_err();
        assert_eq!(
            wrong.downcast_ref::<NitError>().unwrap().title,
            "The download didn't match its checksum"
        );
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "old nit");

        swap_in(
            &bytes,
            &format!("{hash}  nit.tar.gz\n"),
            "nit.tar.gz",
            &installed,
            &work,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read_to_string(&installed).unwrap(), "new nit");
        assert_eq!(
            std::fs::metadata(&installed).unwrap().permissions().mode() & 0o111,
            0o111
        );
        assert!(!work.exists(), "the unpacked files are cleared away");
        assert!(!d.join("bin-nit.new").exists());
    }
}

use nit_ai::tools::{skill_files, SKILLS};

/// Where nit's skills are written once, for every agent: `~/.agents/skills`, which Codex, Cursor,
/// Gemini CLI and opencode read.
fn shared_skills_dir() -> PathBuf {
    nit_app::store::home().join(".agents/skills")
}

/// Where Claude Code reads skills: `~/.claude/skills`, or under `CLAUDE_CONFIG_DIR` when that
/// is set. It doesn't read `~/.agents/skills`, so each skill is linked in from there.
fn claude_skills_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map_or_else(|| nit_app::store::home().join(".claude"), PathBuf::from)
        .join("skills")
}

/// `nit mcp skill`: installs the skills once in `~/.agents/skills` and links each into Claude
/// Code's skills (replacing older ones of nit's), or with `print` writes them to stdout.
///
/// # Errors
/// When a file can't be written.
pub fn mcp_skill(print: bool) -> anyhow::Result<()> {
    if print {
        let all: Vec<String> = SKILLS
            .iter()
            .flat_map(|(name, _)| skill_files(name).into_iter().map(move |f| (name, f)))
            .map(|(name, (path, text))| format!("<!-- {name}/{path} -->\n{text}"))
            .collect();
        print!("{}", all.join("\n"));
        return Ok(());
    }
    let shared = shared_skills_dir();
    write_skills(&shared)?;
    term::print(&format!(
        "  {} Installed nit's {} skills in {}, where Codex, Cursor, Gemini CLI and opencode read them",
        c::green("✓"),
        SKILLS.len(),
        term::tilde(&shared)
    ));
    let claude = claude_skills_dir();
    let placed = link_skills(&shared, &claude)?;
    let copied = placed.iter().any(|(_, p)| *p == Placed::Copied);
    term::print(&format!(
        "  {} {} them into {} for Claude Code",
        c::green("✓"),
        if copied { "Copied" } else { "Linked" },
        term::tilde(&claude)
    ));
    for (name, _) in placed.iter().filter(|(_, p)| *p == Placed::Kept) {
        term::warn(&format!(
            "{} is a folder of yours, not nit's, so Claude Code keeps it and won't see nit's {name}",
            term::tilde(&claude.join(name))
        ));
    }
    term::print(&c::dim(
        "  They teach an agent when to use nit's tools. For another agent: nit mcp skill --print",
    ));
    Ok(())
}

/// How a skill reached an agent's skills folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    Linked,
    /// Where a link can't be made.
    Copied,
    /// A folder of that name that isn't nit's stays.
    Kept,
}

/// Whether `dir` holds only files nit writes for the skill `name`, its SKILL.md among them.
fn nits_skill(dir: &Path, name: &str) -> bool {
    let files = skill_files(name);
    let nits =
        |file: &std::ffi::OsStr| file == "SKILL.md" || files.iter().any(|(path, _)| file == *path);
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .map(|e| e.map(|e| e.file_name()))
            .collect::<Result<Vec<_>, _>>()
            .is_ok_and(|names| names.iter().all(|n| nits(n)))
    }) && std::fs::read_to_string(dir.join("SKILL.md"))
        .is_ok_and(|s| s.starts_with(&format!("---\nname: {name}\n")))
}

/// Links each skill in `shared` into `dir` (`<dir>/<name>` → `<shared>/<name>`), so one copy
/// serves every agent and an update reaches them all. A link or a folder nit wrote is replaced;
/// anything else of that name is kept. Where a link can't be made, the skill is copied.
fn link_skills(shared: &Path, dir: &Path) -> std::io::Result<Vec<(&'static str, Placed)>> {
    std::fs::create_dir_all(dir)?;
    remove_old_skill(dir)?;
    SKILLS
        .iter()
        .map(|(name, _)| {
            let at = dir.join(name);
            match std::fs::symlink_metadata(&at) {
                Ok(m) if m.file_type().is_symlink() => std::fs::remove_file(&at)?,
                Ok(_) if nits_skill(&at, name) => std::fs::remove_dir_all(&at)?,
                Ok(_) => return Ok((*name, Placed::Kept)),
                Err(_) => {}
            }
            if std::os::unix::fs::symlink(shared.join(name), &at).is_ok() {
                return Ok((*name, Placed::Linked));
            }
            std::fs::create_dir_all(&at)?;
            for (path, _) in skill_files(name) {
                std::fs::copy(shared.join(name).join(path), at.join(path))?;
            }
            Ok((*name, Placed::Copied))
        })
        .collect()
}

/// Takes away the one skill nit shipped before these (`<dir>/nit`), when it is still nit's.
fn remove_old_skill(dir: &Path) -> std::io::Result<()> {
    let old = dir.join("nit");
    if nits_skill(&old, "nit") {
        std::fs::remove_dir_all(&old)?;
    }
    Ok(())
}

/// Writes each skill's files to `<dir>/<name>/` (its SKILL.md and the files beside it), and
/// takes away the one skill nit shipped before them (`<dir>/nit`) when nothing else is in its
/// folder. Returns the files written.
fn write_skills(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    remove_old_skill(dir)?;
    SKILLS
        .iter()
        .flat_map(|(name, _)| skill_files(name).into_iter().map(move |f| (name, f)))
        .map(|(name, (path, text))| {
            let file = dir.join(name).join(path);
            std::fs::create_dir_all(dir.join(name))?;
            std::fs::write(&file, text)?;
            Ok(file)
        })
        .collect()
}

#[cfg(test)]
mod skill_tests {
    use super::*;

    #[test]
    fn the_skills_are_claude_codes_format_and_install_where_it_reads_skills() {
        let ops: [&[&str]; 5] = [
            &[
                "`review`",
                "`impact`",
                "`checks`",
                "`diff`",
                "\"callers\"",
                "`search`",
            ],
            &[
                "`impact`",
                "exact",
                "by-name",
                "\"definition\"",
                "\"callers\"",
                "\"uses\"",
            ],
            &[
                "`checks`",
                "gh run view --log-failed --job",
                "`diff`",
                "`symbol`",
            ],
            &["`source`", "\"find\"", "\"at\"", "brew --prefix", "`read`"],
            &[
                "`review`",
                "\"target\"",
                "`diff`",
                "`impact`",
                "`checks`",
                "`pr`",
            ],
        ];
        for ((name, skill), ops) in SKILLS.iter().zip(ops) {
            let front = skill
                .strip_prefix(&format!("---\nname: {name}\ndescription: "))
                .unwrap_or_else(|| panic!("{name}"));
            assert!(front.split_once("\n---\n").is_some(), "{name}");
            for op in ops {
                assert!(skill.contains(op), "{name}: {op}");
            }
            // The one tool of earlier releases, and its operations, are gone from the skills.
            for old in [
                "\"op\"",
                "blast_radius",
                "semantic_diff",
                "read_file",
                "multi_grep",
            ] {
                assert!(!skill.contains(old), "{name}: {old}");
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let skills = dir.path().join("skills");
        let old = skills.join("nit");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(
            old.join("SKILL.md"),
            "---\nname: nit\ndescription: old\n---\n",
        )
        .unwrap();
        let written = write_skills(&skills).unwrap();
        let files: Vec<(PathBuf, &str)> = SKILLS
            .iter()
            .flat_map(|(name, _)| {
                let dir = skills.join(name);
                skill_files(name)
                    .into_iter()
                    .map(move |(path, text)| (dir.join(path), text))
            })
            .collect();
        assert_eq!(
            written,
            files.iter().map(|(f, _)| f.clone()).collect::<Vec<_>>()
        );
        for (file, text) in &files {
            assert_eq!(&std::fs::read_to_string(file).unwrap(), text);
        }
        assert!(skills.join("nit-review-pr/structure.md").is_file());
        assert!(!old.exists(), "nit's older skill is taken away");

        // A folder named nit that holds something else is the person's, and stays.
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("SKILL.md"), "---\nname: nit\n---\n").unwrap();
        std::fs::write(old.join("notes.md"), "mine").unwrap();
        write_skills(&skills).unwrap();
        assert!(old.join("notes.md").exists());
    }

    #[test]
    fn each_skill_is_linked_into_claude_codes_folder_from_the_shared_one() {
        let home = tempfile::tempdir().unwrap();
        let (shared, claude) = (
            home.path().join(".agents/skills"),
            home.path().join(".claude/skills"),
        );
        write_skills(&shared).unwrap();
        let [(review, review_skill), (breaks, _), ..] = SKILLS;
        // An install from before links: nit's own folder, with a file beside its SKILL.md,
        // replaced by a link.
        std::fs::create_dir_all(claude.join(review)).unwrap();
        std::fs::write(claude.join(review).join("SKILL.md"), review_skill).unwrap();
        std::fs::write(claude.join(review).join("structure.md"), "older").unwrap();
        // A folder of the person's that happens to share a name: kept.
        std::fs::create_dir_all(claude.join(breaks)).unwrap();
        std::fs::write(claude.join(breaks).join("SKILL.md"), "mine").unwrap();

        let placed = link_skills(&shared, &claude).unwrap();
        assert_eq!(placed.len(), SKILLS.len());
        assert_eq!(placed[0], (review, Placed::Linked));
        assert_eq!(placed[1], (breaks, Placed::Kept));
        assert_eq!(
            std::fs::read_to_string(claude.join(breaks).join("SKILL.md")).unwrap(),
            "mine"
        );
        for (name, skill) in SKILLS.iter().filter(|(n, _)| *n != breaks) {
            let at = claude.join(name);
            assert!(
                std::fs::symlink_metadata(&at)
                    .unwrap()
                    .file_type()
                    .is_symlink(),
                "{name}"
            );
            assert_eq!(std::fs::read_link(&at).unwrap(), shared.join(name));
            assert_eq!(
                &std::fs::read_to_string(at.join("SKILL.md")).unwrap(),
                skill
            );
        }
        assert!(
            std::fs::read_to_string(claude.join(review).join("structure.md"))
                .unwrap()
                .starts_with("# Structure")
        );
        // Again, as an update does: the links are made anew, nothing else changes.
        assert_eq!(link_skills(&shared, &claude).unwrap(), placed);
    }
}

/// The path an app should start nit by: the one on your `PATH` when it is this nit (a
/// Homebrew or install.sh link, which an update keeps), else this binary's own.
fn nit_path() -> PathBuf {
    let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("nit"));
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    std::env::var_os("PATH")
        .map_or_default(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .into_iter()
        .map(|dir| dir.join("nit"))
        .find(|p| p.is_file() && real(p).is_some() && real(p) == real(&me))
        .unwrap_or(me)
}

/// The app's config file, and the entry for nit in it, at the path `nit` is.
fn mcp_entry(
    app: &str,
    nit: &Path,
) -> Option<(PathBuf, &'static [&'static str], serde_json::Value)> {
    let home = nit_app::store::home();
    let nit = nit.display().to_string();
    match app {
        "claude-desktop" => {
            let dir = if cfg!(target_os = "macos") {
                home.join("Library/Application Support/Claude")
            } else {
                std::env::var_os("XDG_CONFIG_HOME")
                    .map_or_else(|| home.join(".config"), PathBuf::from)
                    .join("Claude")
            };
            Some((
                dir.join("claude_desktop_config.json"),
                &["mcpServers", "nit"],
                serde_json::json!({"command": nit, "args": ["mcp"]}),
            ))
        }
        "opencode" => Some((
            std::env::var_os("XDG_CONFIG_HOME")
                .map_or_else(|| home.join(".config"), PathBuf::from)
                .join("opencode/opencode.json"),
            &["mcp", "nit"],
            serde_json::json!({"type": "local", "command": [nit, "mcp"], "enabled": true}),
        )),
        _ => None,
    }
}

/// `text` (a JSON config, or empty for none yet) with `entry` set at `at`, every other key as it
/// was; `None` when the file isn't plain JSON (opencode allows comments), to add by hand.
fn with_entry(text: &str, at: &[&str], entry: serde_json::Value) -> Option<String> {
    let mut doc: serde_json::Value = if text.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(text).ok()?
    };
    let (last, path) = at.split_last()?;
    let mut node = &mut doc;
    for key in path {
        let map = node.as_object_mut()?;
        node = map
            .entry((*key).to_owned())
            .or_insert_with(|| serde_json::json!({}));
    }
    node.as_object_mut()?.insert((*last).to_owned(), entry);
    serde_json::to_string_pretty(&doc).ok().map(|t| t + "\n")
}

/// `nit mcp add <app>`: adds nit to the app's MCP servers in its own config file, keeping every
/// other setting (`print`: says what to add instead). The app starts nit outside any project, so
/// the tools follow the review open in nit, and the agent can name another.
///
/// # Errors
/// When the file can't be read or written, or isn't plain JSON (then it says what to add).
pub fn mcp_add(app: &str, print: bool) -> anyhow::Result<()> {
    let nit = nit_path();
    let Some((file, at, entry)) = mcp_entry(app, &nit) else {
        anyhow::bail!("nit doesn't know the app {app}");
    };
    let snippet = with_entry("", at, entry.clone()).unwrap_or_default();
    if print {
        print!("{snippet}");
        return Ok(());
    }
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let Some(updated) = with_entry(&text, at, entry) else {
        return Err(NitError::new(
            format!(
                "{} isn't plain JSON, so nit leaves it as it is",
                term::tilde(&file)
            ),
            Some(format!("Add this to it:\n{snippet}")),
            None,
        )
        .into());
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, updated)?;
    let (name, then) = if app == "opencode" {
        (
            "opencode",
            "Its tools answer for the repository you run it in.",
        )
    } else {
        (
            "Claude Desktop",
            "Its tools follow the review open in nit; ask it to review a pull request and it opens that one.",
        )
    };
    term::print(&format!(
        "  {} Added nit to {name}'s MCP servers in {}",
        c::green("✓"),
        term::tilde(&file)
    ));
    term::print(&c::dim(&format!("  Restart {name}. {then}")));
    Ok(())
}

#[cfg(test)]
mod mcp_add_tests {
    use super::*;

    #[test]
    fn nit_goes_in_beside_the_apps_other_servers_and_settings() {
        let nit = Path::new("/opt/homebrew/bin/nit");
        let (_, at, entry) = mcp_entry("claude-desktop", nit).unwrap();
        let before = r#"{"mcpServers": {"other": {"command": "x"}}, "theme": "dark"}"#;
        let after: serde_json::Value =
            serde_json::from_str(&with_entry(before, at, entry).unwrap()).unwrap();
        assert_eq!(after["theme"], "dark");
        assert_eq!(after["mcpServers"]["other"]["command"], "x");
        assert_eq!(
            after["mcpServers"]["nit"]["command"],
            "/opt/homebrew/bin/nit"
        );
        assert_eq!(after["mcpServers"]["nit"]["args"][0], "mcp");

        let (_, at, entry) = mcp_entry("opencode", nit).unwrap();
        let fresh: serde_json::Value =
            serde_json::from_str(&with_entry("", at, entry.clone()).unwrap()).unwrap();
        assert_eq!(fresh["mcp"]["nit"]["command"][1], "mcp");
        assert_eq!(fresh["mcp"]["nit"]["type"], "local");
        // opencode allows comments; nit doesn't rewrite what it can't read whole.
        assert_eq!(with_entry("{ // mine\n}", at, entry), None);
        assert!(mcp_entry("notepad", nit).is_none());
    }
}
