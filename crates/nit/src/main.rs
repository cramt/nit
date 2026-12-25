//! nit: keyboard-first local code review. One binary: the CLI, the server and the page.

mod app;
mod cli;
mod client;
mod daemon;
#[cfg(target_os = "macos")]
mod menubar;
mod server;
mod watch;

use app::{selfcmd, VERSION};
use nit_app::term;

/// nit for `x86_64` is built for CPUs with AVX2 (`.cargo/config.toml`). On an older one it would
/// stop on the first such instruction with no word of why, so it is said here, first.
#[cfg(target_arch = "x86_64")]
fn needs_avx2() {
    if !std::arch::is_x86_feature_detected!("avx2") {
        eprintln!("nit needs a CPU with AVX2 (Intel from 2013, AMD from 2015). This one has none.");
        std::process::exit(1);
    }
}

fn main() {
    #[cfg(target_arch = "x86_64")]
    needs_avx2();
    // nit's app, started by macOS for a click on one of its notifications: no arguments, and
    // nothing to review where it was started.
    #[cfg(target_os = "macos")]
    if std::env::args().len() == 1
        && std::env::current_exe().is_ok_and(|exe| daemon::app_bundle::inside_bundle(&exe))
    {
        menubar::respond();
    }
    let asked = match cli::parse(std::env::args().skip(1)) {
        Ok(asked) => asked,
        Err(e) => term::fail(&e.into()),
    };
    // The menu bar icon is AppKit's, which runs on the main thread and needs no runtime.
    #[cfg(target_os = "macos")]
    if let cli::Cli::MenuBar { icon } = asked {
        menubar::run(icon);
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => term::fail(&e.into()),
    };
    let done = runtime.block_on(run(asked));
    // Not waited for longer: a thread stuck in the system (a file watch that never started) would
    // keep a nit that stopped alive for good.
    runtime.shutdown_timeout(std::time::Duration::from_secs(2));
    if let Err(e) = done {
        term::fail(&e);
    }
}

async fn run(asked: cli::Cli) -> anyhow::Result<()> {
    use std::io::IsTerminal;
    // An agent or an editor starts these two and talks to them on stdin. Typed by hand there
    // is no one talking, and nothing would ever be printed: say what the command is for.
    let typed = std::io::stdin().is_terminal();
    let asked = match asked {
        cli::Cli::Mcp { .. } if typed => cli::Cli::Help(Some("mcp")),
        cli::Cli::Acp { .. } if typed => cli::Cli::Help(Some("acp")),
        asked => asked,
    };
    let (target, attach) = match asked {
        cli::Cli::Help(command) => {
            println!("{}", app::help::text(VERSION, command));
            return Ok(());
        }
        cli::Cli::Version => {
            println!("{VERSION}");
            return Ok(());
        }
        cli::Cli::Completions(shell) => {
            cli::completions(shell);
            return Ok(());
        }
        // Run as an administrator: before anything of nit's own is read or made.
        cli::Cli::Hosts { remove } => return app::hosts::run(remove),
        // nit looking after itself works from anywhere, not just a repository.
        cli::Cli::Status => return selfcmd::status().await,
        cli::Cli::Update => return selfcmd::update().await,
        cli::Cli::Uninstall { purge, yes } => {
            let flags: Vec<String> = [purge.then_some("--purge"), yes.then_some("--yes")]
                .into_iter()
                .flatten()
                .map(str::to_owned)
                .collect();
            return selfcmd::uninstall(&flags).await;
        }
        cli::Cli::Stop => return client::stop().await,
        cli::Cli::License(action) => return selfcmd::license(action).await,
        cli::Cli::Logs { follow } => return client::logs(follow).await,
        cli::Cli::Mcp { repo } => return client::mcp(repo).await,
        cli::Cli::McpAdd { app, print } => return selfcmd::mcp_add(&app, print),
        cli::Cli::McpSkill { print } => return selfcmd::mcp_skill(print),
        cli::Cli::Acp { codex } => {
            // The agent's own CLI behind ACP, on this terminal's stdin and stdout.
            let driver: Box<dyn nit_agents::AgentDriver> = if codex {
                Box::new(nit_agents::codex::CodexDriver::new())
            } else {
                Box::new(nit_agents::claude::ClaudeDriver::new())
            };
            let input = tokio::io::BufReader::new(tokio::io::stdin());
            nit_agents::acp_agent::serve(driver.as_ref(), input, tokio::io::stdout()).await?;
            return Ok(());
        }
        cli::Cli::Notices => {
            // The notices travel beside the binary, not in it: a megabyte nit never reads.
            println!(
                "\n  nit is free software under the GNU AGPL, version 3. Its source:\n  {}\n\n  It includes third-party software, each under its own licence.\n  Their notices are THIRD-PARTY-NOTICES.txt, beside nit in every release archive:\n  {}\n",
                term::color::dim(&format!("https://github.com/{}", nit_app::REPO)),
                term::color::dim(&format!(
                    "https://github.com/{}/releases/tag/v{VERSION}",
                    nit_app::REPO
                ))
            );
            return Ok(());
        }
        cli::Cli::Service { install: true } => return client::service_install().await,
        cli::Cli::Service { install: false } => return client::service_uninstall().await,
        cli::Cli::Daemon { service, takeover } => return daemon::run(service, takeover).await,
        // Run from `main`, before there was a runtime.
        #[cfg(target_os = "macos")]
        cli::Cli::MenuBar { .. } => return Ok(()),
        cli::Cli::Review { target, attach } => (target, attach),
    };
    term::header(VERSION);
    client::review(target, attach).await
}
