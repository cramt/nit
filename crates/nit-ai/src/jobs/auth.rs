//! Whether Claude Code and Codex are signed in, as their own commands say.

use nit_agents::transport::child_env;
use serde_json::Value;

use nit_app::keychain;
use nit_app::types::AuthStatus;

/// An agent's sign-in for the page and the terminal: `codex` for Codex, else Claude Code.
pub async fn auth_status(codex: bool) -> nit_app::types::AuthStatus {
    if codex {
        codex_status().await
    } else {
        claude_status().await
    }
}

/// `program args` in the environment the agent's runs get, so its answer is what they will
/// see; `None` when it cannot be run (not installed).
pub(super) async fn run(program: &str, args: &[&str]) -> Option<std::process::Output> {
    tokio::process::Command::new(program)
        .args(args)
        .env_clear()
        .envs(child_env())
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .ok()
}

/// Whether Claude can run. nit never signs you in itself: Claude Code's own login is yours to
/// manage, and nit only asks `claude auth status`.
pub(super) async fn claude_status() -> AuthStatus {
    let has_key = keychain::get(keychain::ANTHROPIC).is_some();
    let Some(out) = run("claude", &["auth", "status", "--json"]).await else {
        return AuthStatus {
            installed: false,
            logged_in: false,
            method: None,
            has_key,
        };
    };
    let status: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    AuthStatus {
        installed: true,
        logged_in: status["loggedIn"] == true,
        method: status["authMethod"].as_str().map(str::to_owned),
        has_key,
    }
}

/// Whether Codex can run: installed, and signed in (`codex login status`) or given a key.
pub(super) async fn codex_status() -> AuthStatus {
    let has_key = keychain::get(keychain::OPENAI).is_some();
    let Some(out) = run("codex", &["login", "status"]).await else {
        return AuthStatus {
            installed: false,
            logged_in: false,
            method: None,
            has_key,
        };
    };
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
    .to_lowercase();
    let logged_in = out.status.success() && !text.contains("not logged in");
    let method = if !logged_in {
        None
    } else if text.contains("chatgpt") {
        Some("ChatGPT".to_owned())
    } else if text.contains("api key") {
        Some("API key".to_owned())
    } else {
        None
    };
    AuthStatus {
        installed: true,
        logged_in,
        method,
        has_key,
    }
}
