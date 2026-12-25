//! The CLI's socket: one JSON line asked and one answered per connection (`client.rs`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::spec::resolve;
use super::{address, folder, loopback, Daemon};
use crate::app::VERSION;
use crate::server::AppState;
use nit_ai::guidelines::changed_paths;
use nit_ai::jobs;
use nit_app::term::{self, NitError};

pub(super) async fn listen(d: Arc<Daemon>, socket: tokio::net::UnixListener) {
    loop {
        let Ok((stream, _)) = socket.accept().await else {
            continue;
        };
        let d = Arc::clone(&d);
        tokio::spawn(async move {
            let (read, mut write) = stream.into_split();
            let mut line = String::new();
            if BufReader::new(read).read_line(&mut line).await.is_err() {
                return;
            }
            let request: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            let reply = answer(&d, &request).await;
            // The client went away: nobody to tell.
            let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
            if request["cmd"] == "stop" {
                let _ = d.stopping.send(true);
            }
        });
    }
}

/// An error as the client prints it.
fn error_json(e: &anyhow::Error) -> Value {
    match e.downcast_ref::<NitError>() {
        Some(n) => json!({"title": n.title, "detail": n.detail, "hint": n.hint}),
        None => json!({"title": e.to_string()}),
    }
}

async fn answer(d: &Arc<Daemon>, request: &Value) -> Value {
    match request["cmd"].as_str() {
        Some("hello") => json!({
            "build": d.build,
            "version": VERSION,
            "pid": std::process::id(),
            "port": d.port,
            "service": d.service(),
        }),
        Some("open") => open_for_cli(d, request).await,
        Some("mcp") => tools_for_cli(d, request).await,
        Some("reviews") => json!({"reviews": open_list(d)}),
        Some("link") => json!({"url": d.link(request["to"].as_str().unwrap_or("/"))}),
        Some("status") => {
            let reviews: Vec<Value> = d
                .open_reviews()
                .iter()
                .map(|o| {
                    let (branch, base) = o.spec.shown();
                    json!({
                        "url": format!("{}/r/{}/", address(d.port), o.spec.id),
                        "folder": folder(&o.spec.root),
                        "branch": branch,
                        "base": base,
                        "pages": o.state.sockets.load(std::sync::atomic::Ordering::SeqCst),
                        "openedAt": o.spec.opened_at,
                    })
                })
                .collect();
            json!({"reviews": reviews, "port": d.port, "pid": std::process::id(), "service": d.service()})
        }
        Some("stop") => json!({"ok": true}),
        _ => json!({"error": {"title": "nit's server didn't understand the request"}}),
    }
}

/// Where `nit mcp` reaches the tools of a review, opened without a page, and what that review
/// is, for the agent. `target` names it as `nit <target>` would (a pull request by number or
/// URL, in its own worktree and brought up to its head when that loses nothing, or a branch);
/// `"open"` is the review a page has open in nit, of `cwd`'s repository first; none is `cwd`'s
/// own branch.
async fn tools_for_cli(d: &Arc<Daemon>, request: &Value) -> Value {
    let cwd = PathBuf::from(request["cwd"].as_str().unwrap_or_default());
    let target = request["target"].as_str().filter(|t| !t.trim().is_empty());
    let opened = async {
        if target == Some("open") {
            return shown_in_a_page(d, &cwd).await;
        }
        let cwd = known_clone(&cwd, target).await.unwrap_or(cwd);
        let spec = match target {
            Some(t) if nit_repo::checkout::parse_pr_arg(Some(t)).is_none() => {
                branch_spec(&cwd, t).await?
            }
            _ => resolve(&cwd, target, None, None).await?,
        };
        d.open(spec).await
    }
    .await;
    match opened {
        Ok(open) => {
            let token = open.state.agent.standing_tools();
            let url = format!("{}/r/{}/mcp/{token}", loopback(d.port), open.spec.id);
            let review = described(&open).await;
            json!({"url": url, "token": token, "review": review})
        }
        Err(e) => json!({"error": error_json(&e)}),
    }
}

/// A branch an agent names, reviewed on its own against its base: the folder's own branch where
/// it is that one, else in the worktree that has it, or one nit makes for it as for a pull
/// request. (`nit <branch>` on the command line compares the folder's branch with it instead.)
async fn branch_spec(cwd: &std::path::Path, branch: &str) -> anyhow::Result<super::spec::Spec> {
    let Some(here) = nit_repo::git::repo_root(cwd).await else {
        return resolve(cwd, None, None, None).await;
    };
    if nit_repo::git::current_branch(&here).await == branch {
        return resolve(&here, None, None, None).await;
    }
    let (path, reused) = nit_repo::checkout::checkout_branch(&here, branch).await?;
    let mut spec = resolve(&path, None, None, None).await?;
    spec.clone = here;
    spec.reused = reused;
    Ok(spec)
}

/// For a pull request's URL asked from outside any repository (an app that starts nit mcp
/// nowhere in particular): the clone of that repository nit has reviewed in before.
async fn known_clone(cwd: &std::path::Path, target: Option<&str>) -> Option<PathBuf> {
    if nit_repo::git::repo_root(cwd).await.is_some() {
        return None;
    }
    let pr = nit_repo::checkout::parse_pr_arg(target)?;
    let (owner, name) = (pr.owner?, pr.name?);
    let same = |r: &nit_repo::git::Remote| {
        r.owner.eq_ignore_ascii_case(&owner) && r.name.eq_ignore_ascii_case(&name)
    };
    let mut seen = Vec::new();
    for spec in super::spec::specs() {
        if seen.contains(&spec.clone) || !spec.clone.is_dir() {
            continue;
        }
        seen.push(spec.clone.clone());
        if nit_repo::git::origin(&spec.clone)
            .await
            .is_some_and(|r| same(&r))
        {
            return Some(spec.clone);
        }
    }
    None
}

/// The review a page has open in nit: of `cwd`'s repository when one is, the one used last.
async fn shown_in_a_page(d: &Arc<Daemon>, cwd: &std::path::Path) -> anyhow::Result<super::Open> {
    let here = nit_repo::git::repo_root(cwd).await;
    let shown = d
        .open_reviews()
        .into_iter()
        .filter(|o| o.state.sockets.load(std::sync::atomic::Ordering::SeqCst) > 0);
    let last_used = |o: &super::Open| *nit_app::sync::lock(&o.state.last_used);
    shown
        .max_by_key(|o| (Some(&o.spec.clone) == here.as_ref(), last_used(o)))
        .ok_or_else(|| {
            term::explained(
                "No review is open in nit",
                Some("No page of nit shows a review right now.".into()),
                "Open one in nit, or name a pull request or branch.",
            )
        })
}

/// A review as an agent is told of it: where, what, how big, and anything to know first.
async fn described(open: &super::Open) -> Value {
    let s = &open.state;
    let patch = s.patch(false).await;
    let (branch, base) = open.spec.shown();
    // The pull request as GitHub has it for the branch the folder is on now (never one a saved
    // review remembers), with its description for an agent to check the change against.
    let github = s.github.state(false).await;
    let ready = github["status"] == "ready";
    let pr = github["pr"]["number"].as_u64().filter(|_| ready);
    let title = pr.and(github["pr"]["title"].as_str()).map(str::to_owned);
    let description = if ready {
        github["body"].clone()
    } else {
        Value::Null
    };
    json!({
        "folder": s.root,
        "branch": branch,
        "base": base,
        "pr": pr,
        "description": description,
        "title": title,
        "files": changed_paths(&patch).len(),
        "changed": dated(s, changed_files(&patch)).await,
        "behind": open.spec.behind,
        "worktree": reused(open).await,
        "pages": s.sockets.load(std::sync::atomic::Ordering::SeqCst),
    })
}

/// The files a patch changes, each with its lines added and removed and how it changed, for an
/// agent to choose what to read.
fn changed_files(patch: &str) -> Vec<Value> {
    use nit_code::patch::{parse, Kind, Part};
    parse(patch)
        .iter()
        .map(|f| {
            let (add, del) = f
                .hunks
                .iter()
                .flat_map(|h| &h.parts)
                .fold((0, 0), |(a, d), part| match part {
                    Part::Change(c) => (a + c.additions, d + c.deletions),
                    Part::Context(_) => (a, d),
                });
            let how = match f.kind {
                Kind::New => "new",
                Kind::Deleted => "deleted",
                Kind::RenamePure | Kind::RenameChanged => "renamed",
                Kind::Change => "changed",
            };
            json!({"path": f.name, "from": f.prev_name, "add": add, "del": del, "how": how})
        })
        .collect()
}

/// For a pull request in a worktree that already had its branch (not one nit made): how many
/// files it holds uncommitted and untracked, which are someone's work and not the pull request's.
async fn reused(open: &super::Open) -> Value {
    if !open.spec.reused {
        return Value::Null;
    }
    let status = nit_repo::git::out(&open.state.root, ["status", "--porcelain"]).await;
    let untracked = status.lines().filter(|l| l.starts_with("??")).count();
    let uncommitted = status.lines().count() - untracked;
    json!({"uncommitted": uncommitted, "untracked": untracked})
}

/// The changed files, with `before` (the newest file of its folder on the base) on each new
/// dated file that sorts before it: a migration that would run out of order.
async fn dated(s: &AppState, mut changed: Vec<Value>) -> Vec<Value> {
    let added: Vec<String> = changed
        .iter()
        .filter(|f| f["how"] == "new")
        .filter_map(|f| f["path"].as_str().map(str::to_owned))
        .collect();
    for (path, newest) in nit_repo::git::backdated(&s.root, &s.base, &added).await {
        if let Some(f) = changed.iter_mut().find(|f| f["path"] == path.as_str()) {
            f["before"] = json!(newest);
        }
    }
    changed
}

/// Every review open in nit, for an agent choosing one.
pub(super) fn open_list(d: &Daemon) -> Vec<Value> {
    d.open_reviews()
        .iter()
        .map(|o| {
            let (branch, base) = o.spec.shown();
            json!({
                "folder": o.spec.root,
                "branch": branch,
                "base": base,
                "pr": o.spec.title.as_ref().and(o.spec.pr),
                "title": o.spec.title,
                "pages": o.state.sockets.load(std::sync::atomic::Ordering::SeqCst),
            })
        })
        .collect()
}

async fn open_for_cli(d: &Arc<Daemon>, request: &Value) -> Value {
    let cwd = PathBuf::from(request["cwd"].as_str().unwrap_or_default());
    let opened = async {
        // The checkout command of the run that asks: its environment is not this server's.
        let (arg, pr) = (request["arg"].as_str(), request["pr"].as_u64());
        let spec = resolve(&cwd, arg, pr, request["checkout"].as_str()).await?;
        let behind = spec.behind.clone();
        Ok::<_, anyhow::Error>((d.open(spec).await?, behind))
    }
    .await;
    let (open, behind) = match opened {
        Ok(opened) => opened,
        Err(e) => return json!({"error": error_json(&e)}),
    };
    let s = &open.state;
    let (text, mut notices) = tokio::join!(s.patch(false), notices(s));
    // A checkout nit left behind its pull request is said first: the diff is of older code.
    if let Some(why) = behind {
        let line = format!("{} {why}", term::color::yellow("!"));
        notices.insert(0, (line, Vec::new()));
    }
    let lines = |sign: char, header: &str| {
        text.lines()
            .filter(|l| l.starts_with(sign) && !l.starts_with(header))
            .count()
    };
    let (branch, base) = open.spec.shown();
    let to = format!("/r/{}/", open.spec.id);
    json!({
        "review": {
            "id": open.spec.id,
            "url": format!("{}{to}", address(d.port)),
            "link": d.link(&to),
            "title": open.spec.title,
            "pr": open.spec.title.as_ref().and(open.spec.pr),
            "branch": branch,
            "base": base,
            "files": changed_paths(&text).len(),
            "add": lines('+', "+++ "),
            "del": lines('-', "--- "),
            "root": s.root,
            // A tab already has this review open: the CLI says so instead of opening another.
            "showing": s.sockets.load(std::sync::atomic::Ordering::SeqCst) > 0,
        },
        "notices": notices,
    })
}

/// What won't work, said up front rather than only in the page: `[line, [detail…]]` each. GitHub
/// gets four seconds.
async fn notices(s: &AppState) -> Vec<(String, Vec<String>)> {
    use term::color as c;
    let gh = async {
        let Ok(gh) = tokio::time::timeout(Duration::from_secs(4), s.github.state(false)).await
        else {
            return None;
        };
        if gh["status"] == "ready" {
            let open = gh["threads"]
                .as_array()
                .map_or(0, |t| t.iter().filter(|t| t["resolved"] != true).count());
            let threads = if open == 0 {
                String::new()
            } else {
                c::dim(&format!(
                    " · {open} open {}",
                    if open == 1 { "thread" } else { "threads" }
                ))
            };
            return Some(format!(
                "{} GitHub  PR #{}{threads}",
                c::green("✓"),
                gh["pr"]["number"]
            ));
        }
        let reason = gh["reason"].as_str().unwrap_or_default();
        Some(if reason.to_lowercase().contains("no open pull request") {
            c::dim(&format!(
                "· {reason} Comments stay local until there is one."
            ))
        } else {
            format!("{} GitHub: {reason}", c::yellow("!"))
        })
    };
    // What Settings → AI runs, asked of the one place that decides it: its words when it can't.
    let ai = async {
        jobs::setup(Some(nit_app::types::JobKind::Ask))
            .await
            .err()
            .map(|why| (format!("{} AI is off: {why}", c::yellow("!")), Vec::new()))
    };
    let (gh, ai) = tokio::join!(gh, ai);
    gh.map(|g| (g, Vec::new())).into_iter().chain(ai).collect()
}
