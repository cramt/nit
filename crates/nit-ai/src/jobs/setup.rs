//! Which agent runs a job and how: the reviewer chosen in Settings, its key or sign-in, its
//! effort, the conversation it may resume, and what to say when it can't start.

use std::path::Path;
use std::time::Duration;

use nit_agents::api::{Kind, Provider};
use nit_agents::transport::TransportError;
use nit_agents::{acp, catalog};
use nit_agents::{AgentError, Credential, Effort, Failure, FailureClass};

use super::auth::{claude_status, codex_status};
use nit_app::types::JobKind;
use nit_app::{keychain, prefs};

pub(super) const SIGN_IN_ERROR: &str = "Claude isn't signed in, or its sign-in expired.";
pub(super) const API_KEY_ERROR: &str =
    "The API key saved in nit was refused. Replace it in Settings → AI.";
pub(super) const CODEX_SIGN_IN_ERROR: &str = "Codex isn't signed in, or its sign-in expired.";
pub(super) const CODEX_KEY_ERROR: &str =
    "The OpenAI API key saved in nit was refused. Replace it in Settings → AI.";

/// Which agent works for the review: Settings' reviewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reviewer {
    Claude,
    Codex,
    /// Any agent that speaks the Agent Client Protocol: one nit knows by name, or Settings'
    /// command.
    Acp,
    /// nit's own engine: a model through its provider's API on a saved key, nothing installed.
    Nit,
}

/// Codex's and an ACP agent's conversations are stored marked, so one is never resumed with
/// another agent.
const CODEX_MARK: &str = "codex-";
const ACP_MARK: &str = "acp-";
const NIT_MARK: &str = "nit-";

pub(super) fn mark(reviewer: Reviewer, id: &str) -> String {
    match reviewer {
        Reviewer::Claude => id.to_owned(),
        Reviewer::Codex => format!("{CODEX_MARK}{id}"),
        Reviewer::Acp => format!("{ACP_MARK}{id}"),
        Reviewer::Nit => format!("{NIT_MARK}{id}"),
    }
}

/// The conversation `saved` names, when it is this reviewer's to resume.
pub(super) fn resumable(reviewer: Reviewer, saved: Option<&str>) -> Option<String> {
    let saved = saved?;
    match reviewer {
        Reviewer::Codex => saved.strip_prefix(CODEX_MARK).map(str::to_owned),
        Reviewer::Acp => saved.strip_prefix(ACP_MARK).map(str::to_owned),
        Reviewer::Nit => saved.strip_prefix(NIT_MARK).map(str::to_owned),
        Reviewer::Claude => {
            let other = [CODEX_MARK, ACP_MARK, NIT_MARK]
                .iter()
                .any(|mark| saved.starts_with(mark));
            (!other).then(|| saved.to_owned())
        }
    }
}

/// Who runs a pass, on whose login, and how hard it thinks: from Settings, as the pass starts.
pub struct Setup {
    pub reviewer: Reviewer,
    /// Where nit's own engine sends its requests, and on what key; `None` for an agent.
    pub provider: Option<Provider>,
    pub credential: Credential,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    /// The ACP agent's command; empty for Claude and Codex.
    pub command: Vec<String>,
    /// What to set on the ACP agent's sessions, by category: its model, how hard it thinks.
    pub choices: Vec<(String, String)>,
}

pub(super) fn effort(pref: &str) -> Option<Effort> {
    match pref {
        "low" => Some(Effort::Low),
        "medium" => Some(Effort::Medium),
        "high" => Some(Effort::High),
        "xhigh" => Some(Effort::XHigh),
        "max" => Some(Effort::Max),
        _ => None,
    }
}

/// Settings' effort, else the effort a job you wait on gets: questions and the reading guide
/// answer about twice as fast at low effort with the same grounding. `None` is an apply pass.
fn effort_for(pref: &str, kind: Option<JobKind>) -> Option<Effort> {
    effort(pref).or(match kind {
        Some(JobKind::Ask | JobKind::Guide) => Some(Effort::Low),
        _ => None,
    })
}

/// What starts Settings' other agent: the command of the one it names, else the command it
/// spells out.
fn acp_command(agent: &str, command: &str) -> Result<Vec<String>, String> {
    if !agent.is_empty() {
        return catalog::find(agent).map(catalog::Known::command).ok_or_else(|| {
            format!("Settings → AI names an agent nit doesn't know: {agent}. Pick one it lists, or give the command that starts yours in ACP mode.")
        });
    }
    let command: Vec<String> = command.split_whitespace().map(str::to_owned).collect();
    if command.is_empty() {
        return Err("Settings → AI is set to another agent, but doesn't say which. Pick one it lists, give the command that starts yours in ACP mode, or pick Claude Code or Codex.".into());
    }
    Ok(command)
}

/// What Settings chose for the other agent, as its driver takes it: nothing for a choice left
/// at the agent's own.
fn acp_choices_wanted(model: &str, effort: &str) -> Vec<(String, String)> {
    [(acp::MODEL, model), (acp::THOUGHT, effort)]
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(category, value)| (category.to_owned(), value.to_owned()))
        .collect()
}

/// What another agent lets a session choose between (its models, how hard it thinks), asked of
/// the agent itself: it is started in `root`, opens a session and is closed again. `agent` and
/// `command` as Settings shows them, ahead of their save; the saved ones when `None`.
///
/// # Errors
/// In words for the page: no agent chosen, or it didn't start, sign in or answer in time.
pub async fn acp_choices(
    root: &Path,
    shown: Option<(&str, &str)>,
) -> Result<Vec<acp::Choice>, String> {
    let p = prefs::now();
    let (agent, command) = shown.unwrap_or((&p.acp_agent, &p.acp_command));
    let command = acp_command(agent, command)?;
    let driver = acp::AcpDriver::new("acp", "ACP agent", &command);
    match tokio::time::timeout(CHOICES_WAIT, driver.choices(root)).await {
        Ok(Ok(choices)) => Ok(choices),
        Ok(Err(e)) => Err(open_failure(Reviewer::Acp, &e)),
        Err(_) => Err("The agent didn't answer in time.".into()),
    }
}

/// The provider whose API key Settings → AI is on, by its name there, with the key saved for it:
/// what its list of models is asked with.
///
/// # Errors
/// In words for the page: that provider has nothing saved to ask with.
pub fn provider_named(name: &str) -> Result<Provider, String> {
    let kind = match name {
        "anthropic" => Kind::Anthropic,
        "openai" => Kind::OpenAi,
        "compatible" => Kind::Compatible,
        other => return Err(format!("nit knows no provider called {other}.")),
    };
    let p = prefs::now();
    let here = Here {
        anthropic_key: keychain::get(keychain::ANTHROPIC),
        openai_key: keychain::get(keychain::OPENAI),
        server: Some(p.nit_url.trim().to_owned())
            .filter(|u| !u.is_empty())
            .map(|url| (url, keychain::get(keychain::COMPATIBLE))),
        ..Here::default()
    };
    engine(Some(kind), &here)?.ok_or_else(|| "Nothing is saved for it yet.".to_owned())
}

/// How long an agent gets to start and list its choices.
const CHOICES_WAIT: Duration = Duration::from_secs(20);

/// Who runs a pass of `kind` (`None` for an apply pass).
///
/// # Errors
/// The pass's failure, in words for the page: what is missing for the way Settings chose, and
/// the cheapest fix.
pub async fn setup(kind: Option<JobKind>) -> Result<Setup, String> {
    let p = prefs::now();
    // Another agent reads and reviews. Applying comments edits the checkout, which nit can
    // confine only for an agent it knows: that stays with Claude Code.
    if p.reviewer == "acp" && kind.is_some() {
        let command = acp_command(&p.acp_agent, &p.acp_command)?;
        // Its own login always; its own model and effort unless Settings chose from what it
        // offers (`choices`).
        return Ok(Setup {
            reviewer: Reviewer::Acp,
            provider: None,
            credential: Credential::External,
            model: None,
            effort: None,
            command,
            choices: acp_choices_wanted(&p.acp_model, &p.acp_effort),
        });
    }
    let (chosen, here) = weighed(&p).await;
    let way = route(chosen, &here)?;
    let Here {
        anthropic_key,
        openai_key,
        ..
    } = here;
    let agent = |reviewer, credential, model, effort| Setup {
        reviewer,
        provider: None,
        credential,
        model,
        effort,
        command: Vec::new(),
        choices: Vec::new(),
    };
    Ok(match way {
        Way::Codex { key } => agent(
            Reviewer::Codex,
            openai_key
                .filter(|_| key)
                .map_or(Credential::External, Credential::Key),
            Some(p.codex_model.trim().to_owned()).filter(|m| !m.is_empty()),
            effort_for(&p.codex_effort, kind),
        ),
        Way::Claude { key } => agent(
            Reviewer::Claude,
            anthropic_key
                .filter(|_| key)
                .map_or(Credential::External, Credential::Key),
            Some(p.model).filter(|m| m != "default"),
            effort_for(&p.effort, kind),
        ),
        Way::Nit(provider) => Setup {
            provider: Some(provider),
            ..agent(
                Reviewer::Nit,
                Credential::External,
                Some(p.nit_model.trim().to_owned()).filter(|m| !m.is_empty()),
                effort_for(&p.nit_effort, kind),
            )
        },
    })
}

/// What Settings → AI chose and what this machine has, as the router weighs them. Only the CLI
/// that may run is asked about: `claude auth status` takes a second.
async fn weighed(p: &nit_app::types::Prefs) -> (Chosen, Here) {
    let compatible_key = keychain::get(keychain::COMPATIBLE);
    let mut here = Here {
        anthropic_key: keychain::get(keychain::ANTHROPIC),
        openai_key: keychain::get(keychain::OPENAI),
        server: Some(p.nit_url.trim().to_owned())
            .filter(|u| !u.is_empty())
            .map(|url| (url, compatible_key)),
        ..Here::default()
    };
    let chosen = Chosen::of(p);
    match chosen {
        Chosen::Codex { .. } => here.codex = Cli::of(&codex_status().await),
        Chosen::Claude { .. } | Chosen::Auto { .. } => {
            here.claude = Cli::of(&claude_status().await);
        }
        Chosen::Nit { .. } => {}
    }
    (chosen, here)
}

/// How AI runs now and why, in a line for the page and `nit status`. `runs` is `nit` (an API
/// key, on `provider`), `claude`, `codex` or `acp`; null when nothing can, and `why` says what's
/// missing.
pub async fn decided() -> serde_json::Value {
    let p = prefs::now();
    if p.reviewer == "acp" {
        return serde_json::json!({"runs": "acp", "why": "Picked in Settings → AI."});
    }
    let (chosen, here) = weighed(&p).await;
    let both = torn(chosen, &here);
    let (runs, why, provider) = match route(chosen, &here) {
        Ok(way) => {
            let provider = match &way {
                Way::Nit(p) => Some(p.name()),
                _ => None,
            };
            let runs = match way {
                Way::Nit(_) => "nit",
                Way::Claude { .. } => "claude",
                Way::Codex { .. } => "codex",
            };
            let why = match chosen {
                _ if both => "Not picked: your subscription comes before a saved API key.",
                Chosen::Auto { .. } if runs == "nit" => "Not picked: an API key is saved.",
                Chosen::Auto { .. } => "Not picked: no API key is saved.",
                _ => "Picked in Settings → AI.",
            };
            (Some(runs), why.to_owned(), provider)
        }
        Err(why) => (None, why, None),
    };
    serde_json::json!({"runs": runs, "provider": provider, "why": why})
}

/// Nothing picked, with both an API key saved and Claude Code signed in to its own account:
/// the subscription runs, which costs nothing more, until Settings → AI picks the key.
fn torn(chosen: Chosen, here: &Here) -> bool {
    let Chosen::Auto {
        provider,
        claude_key: false,
    } = chosen
    else {
        return false;
    };
    here.claude.installed && here.claude.signed_in && matches!(engine(provider, here), Ok(Some(_)))
}

/// A command-line agent as the router weighs it.
#[derive(Debug, Clone, Copy, Default)]
struct Cli {
    installed: bool,
    signed_in: bool,
}

impl Cli {
    fn of(status: &nit_app::types::AuthStatus) -> Self {
        Self {
            installed: status.installed,
            signed_in: status.logged_in,
        }
    }
}

/// What can run on this machine now: the CLI asked about, the keys saved in nit, and the model
/// server Settings names (its address, and its key when it wants one).
#[derive(Default)]
struct Here {
    claude: Cli,
    codex: Cli,
    anthropic_key: Option<String>,
    openai_key: Option<String>,
    server: Option<(String, Option<String>)>,
}

/// What Settings → AI chose, as the router reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chosen {
    /// The default: nit's own engine when something is saved for it, else Claude Code.
    Auto {
        provider: Option<Kind>,
        claude_key: bool,
    },
    Nit {
        provider: Option<Kind>,
    },
    Claude {
        key: bool,
    },
    Codex {
        key: bool,
    },
}

impl Chosen {
    fn of(p: &nit_app::types::Prefs) -> Self {
        let provider = match p.nit_provider.as_str() {
            "anthropic" => Some(Kind::Anthropic),
            "openai" => Some(Kind::OpenAi),
            "compatible" => Some(Kind::Compatible),
            _ => None,
        };
        match p.reviewer.as_str() {
            "nit" => Self::Nit { provider },
            // Applying comments for another agent: Claude Code, as before.
            "claude" | "acp" => Self::Claude {
                key: p.auth == "apiKey",
            },
            "codex" => Self::Codex {
                key: p.codex_auth == "apiKey",
            },
            _ => Self::Auto {
                provider,
                claude_key: p.auth == "apiKey",
            },
        }
    }
}

/// How a job runs. `key`: a CLI on the key saved in nit rather than its own login.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Way {
    Nit(Provider),
    Claude { key: bool },
    Codex { key: bool },
}

const ADD_KEY: &str =
    "add an Anthropic or OpenAI API key, or a model server's address, in Settings → AI";

/// What nit's own engine runs on: the provider Settings names, else the first saved of an
/// Anthropic key, an `OpenAI` key and a model server. `Ok(None)` when nothing is saved.
fn engine(provider: Option<Kind>, here: &Here) -> Result<Option<Provider>, String> {
    let keyed = |kind, key: &Option<String>| {
        key.clone().map(|key| Provider {
            kind,
            base: None,
            key: Some(key),
        })
    };
    let anthropic = || keyed(Kind::Anthropic, &here.anthropic_key);
    let openai = || keyed(Kind::OpenAi, &here.openai_key);
    let server = || {
        here.server.clone().map(|(url, key)| Provider {
            kind: Kind::Compatible,
            base: Some(url),
            key,
        })
    };
    let (found, missing) = match provider {
        None => return Ok(anthropic().or_else(openai).or_else(server)),
        Some(Kind::Anthropic) => (anthropic(), "an Anthropic API key"),
        Some(Kind::OpenAi) => (openai(), "an OpenAI API key"),
        Some(Kind::Compatible) => (server(), "the model server's address"),
    };
    found
        .map(Some)
        .ok_or_else(|| format!("Settings → AI runs on {missing}, but none is saved. Add it there."))
}

/// The one place that decides how a job runs. A key saved for nit's own engine runs it, unless
/// Settings chose a CLI or Claude Code is signed in and you haven't said which (`torn`); with
/// none, Claude Code on its own sign-in, as before. Nothing else is
/// tried behind your back: when the way chosen can't run, what is missing and the cheapest fix.
fn route(chosen: Chosen, here: &Here) -> Result<Way, String> {
    let claude = |key: bool| {
        let claude_fix = if here.claude.installed {
            "run claude, then /login"
        } else {
            "install Claude Code (https://claude.com/claude-code) and sign in"
        };
        if key && here.anthropic_key.is_none() {
            Err("Settings → AI runs Claude Code on an API key, but none is saved. Add one there, or switch to your Claude sign-in.".into())
        } else if !here.claude.installed {
            Err(format!("Claude Code isn't installed. To run AI, {ADD_KEY} (nothing to install), or {claude_fix}."))
        } else if key || here.claude.signed_in {
            Ok(Way::Claude { key })
        } else {
            Err(format!(
                "Claude Code isn't signed in. To run AI, {claude_fix}, or {ADD_KEY}."
            ))
        }
    };
    match chosen {
        Chosen::Auto { .. } if torn(chosen, here) => claude(false),
        Chosen::Auto {
            provider,
            claude_key,
        } => match engine(provider, here)? {
            Some(provider) => Ok(Way::Nit(provider)),
            None => claude(claude_key),
        },
        Chosen::Nit { provider } => engine(provider, here)?
            .map(Way::Nit)
            .ok_or_else(|| format!("Nothing is saved to run AI on: {ADD_KEY}.")),
        Chosen::Claude { key } => claude(key),
        Chosen::Codex { key } => {
            if key && here.openai_key.is_none() {
                Err("Settings → AI is set to use an OpenAI API key for Codex, but none is saved. Add one there, or switch to your Codex sign-in.".into())
            } else if !here.codex.installed {
                Err("nit needs Codex for this. Install it (npm i -g @openai/codex, or brew install codex) and try again, or run AI on an API key.".into())
            } else if key || here.codex.signed_in {
                // Not signed in, Codex retries for half a minute before it gives up: asked first.
                Ok(Way::Codex { key })
            } else {
                Err(CODEX_SIGN_IN_ERROR.into())
            }
        }
    }
}

/// A failed turn in nit's words where the reviewer can do something about it.
pub(super) fn failure_text(reviewer: Reviewer, failure: &Failure, keyed: bool) -> String {
    let words = match (reviewer, failure.class, keyed) {
        (Reviewer::Claude, FailureClass::Auth, false) => SIGN_IN_ERROR,
        (Reviewer::Claude, FailureClass::Auth, true) | (Reviewer::Nit, FailureClass::Auth, _) => {
            API_KEY_ERROR
        }
        (Reviewer::Codex, FailureClass::Auth, false) => CODEX_SIGN_IN_ERROR,
        (Reviewer::Codex, FailureClass::Auth, true) => CODEX_KEY_ERROR,
        (Reviewer::Nit, FailureClass::UsageLimit, _) => {
            "The provider is limiting this key's requests. Try again in a minute."
        }
        (Reviewer::Claude, FailureClass::UsageLimit, _) => {
            "You've reached your Claude usage limit. Try again when it resets."
        }
        (Reviewer::Codex, FailureClass::UsageLimit, _) => {
            "You've reached your Codex usage limit. Try again when it resets."
        }
        // The adapter's own words for an answer outside the schema.
        (Reviewer::Codex, FailureClass::Invalid, _)
            if failure.message.contains("output schema") =>
        {
            "Codex's answer wasn't the structured result nit asked for. Try again."
        }
        _ => return failure.message.clone(),
    };
    words.to_owned()
}

/// Why a session could not be opened, in words for the page.
pub(super) fn open_failure(reviewer: Reviewer, error: &AgentError) -> String {
    match (reviewer, error) {
        (Reviewer::Claude, AgentError::Transport(TransportError::NotInstalled { .. })) => {
            "nit needs Claude Code for this. Install it (https://claude.com/claude-code) and try again.".into()
        }
        (Reviewer::Codex, AgentError::Transport(TransportError::NotInstalled { .. })) => {
            "nit needs Codex for this. Install it (npm i -g @openai/codex, or brew install codex) and try again.".into()
        }
        (Reviewer::Acp, AgentError::Transport(TransportError::NotInstalled { program })) => {
            format!("nit couldn't start {program}. Check the agent's command in Settings → AI.")
        }
        _ => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nit_agents::Failure;

    #[test]
    fn failures_say_what_to_do() {
        let failure = |class, message: &str| Failure {
            class,
            message: message.into(),
            retryable: false,
        };
        let auth = failure(FailureClass::Auth, "Invalid API key · Fix external API key");
        assert_eq!(failure_text(Reviewer::Claude, &auth, false), SIGN_IN_ERROR);
        assert_eq!(failure_text(Reviewer::Claude, &auth, true), API_KEY_ERROR);
        assert_eq!(
            failure_text(Reviewer::Codex, &auth, false),
            CODEX_SIGN_IN_ERROR
        );
        assert_eq!(failure_text(Reviewer::Codex, &auth, true), CODEX_KEY_ERROR);
        let other = failure(FailureClass::Provider, "Overloaded");
        assert_eq!(failure_text(Reviewer::Claude, &other, false), "Overloaded");
        let schema = failure(
            FailureClass::Invalid,
            "codex's answer is not JSON in the output schema",
        );
        assert!(failure_text(Reviewer::Codex, &schema, false).starts_with("Codex's answer wasn't"));
    }

    fn cli(installed: bool, signed_in: bool) -> Cli {
        Cli {
            installed,
            signed_in,
        }
    }

    fn keys(anthropic: bool, openai: bool, server: bool) -> Here {
        Here {
            anthropic_key: anthropic.then(|| "a".to_owned()),
            openai_key: openai.then(|| "o".to_owned()),
            server: server.then(|| ("http://localhost:11434/v1".to_owned(), None)),
            ..Here::default()
        }
    }

    fn kind(way: Result<Way, String>) -> Option<Kind> {
        match way {
            Ok(Way::Nit(p)) => Some(p.kind),
            _ => None,
        }
    }

    const AUTO: Chosen = Chosen::Auto {
        provider: None,
        claude_key: false,
    };

    /// The users' case: a saved key runs nit's own engine, Claude Code installed or not.
    #[test]
    fn a_saved_key_runs_nits_own_engine() {
        let mut here = keys(true, false, false);
        assert_eq!(kind(route(AUTO, &here)), Some(Kind::Anthropic));
        // Installed but not signed in, nothing to weigh it against.
        here.claude = cli(true, false);
        assert_eq!(kind(route(AUTO, &here)), Some(Kind::Anthropic));
        assert!(!torn(AUTO, &here));
        // The first saved, in this order, unless Settings names the provider.
        assert_eq!(
            kind(route(AUTO, &keys(false, true, true))),
            Some(Kind::OpenAi)
        );
        assert_eq!(
            kind(route(AUTO, &keys(false, false, true))),
            Some(Kind::Compatible)
        );
        let server = Chosen::Nit {
            provider: Some(Kind::Compatible),
        };
        assert_eq!(
            kind(route(server, &keys(true, true, true))),
            Some(Kind::Compatible)
        );
    }

    /// A key and a Claude sign-in, never told which: Claude Code keeps running and Settings asks
    /// once. Either answer is a choice that is no longer Automatic, so it isn't asked again.
    #[test]
    fn a_key_and_a_claude_sign_in_ask_once_before_switching() {
        let mut here = keys(true, false, false);
        here.claude = cli(true, true);
        assert_eq!(route(AUTO, &here), Ok(Way::Claude { key: false }));
        assert!(torn(AUTO, &here));
        // An OpenAI key saved earlier for Codex doesn't move a Claude Code user either.
        let mut openai = keys(false, true, false);
        openai.claude = cli(true, true);
        assert_eq!(route(AUTO, &openai), Ok(Way::Claude { key: false }));
        assert!(torn(AUTO, &openai));
        let prefs = |reviewer: &str| nit_app::types::Prefs {
            reviewer: reviewer.into(),
            ..nit_app::types::Prefs::default()
        };
        // Yes: nit's own engine, on the key.
        let yes = Chosen::of(&prefs("nit"));
        assert_eq!(kind(route(yes, &here)), Some(Kind::Anthropic));
        assert!(!torn(yes, &here));
        // No: Claude Code, as before.
        let no = Chosen::of(&prefs("claude"));
        assert_eq!(route(no, &here), Ok(Way::Claude { key: false }));
        assert!(!torn(no, &here));
        // Unanswered, the default reads as Automatic.
        assert_eq!(Chosen::of(&prefs("auto")), AUTO);
    }

    /// No key and a signed-in CLI stays on the CLI; a CLI chosen runs even with a key saved.
    #[test]
    fn without_a_key_or_with_a_cli_chosen_the_cli_runs() {
        let mut here = keys(false, false, false);
        here.claude = cli(true, true);
        assert_eq!(route(AUTO, &here), Ok(Way::Claude { key: false }));
        let mut here = keys(true, true, false);
        here.claude = cli(true, true);
        let chosen = Chosen::Claude { key: false };
        assert_eq!(route(chosen, &here), Ok(Way::Claude { key: false }));
        here.codex = cli(true, true);
        let chosen = Chosen::Codex { key: false };
        assert_eq!(route(chosen, &here), Ok(Way::Codex { key: false }));
    }

    /// Nothing else is tried: what is missing, and the cheapest fix.
    #[test]
    fn when_the_way_chosen_cant_run_it_says_what_is_missing() {
        let e = route(AUTO, &keys(false, false, false)).unwrap_err();
        assert!(
            e.contains("Claude Code isn't installed") && e.contains("API key"),
            "{e}"
        );
        let mut here = keys(false, false, false);
        here.claude = cli(true, false);
        let e = route(AUTO, &here).unwrap_err();
        assert!(e.contains("isn't signed in") && e.contains("/login"), "{e}");
        // A signed-in Codex isn't run in its place.
        here.codex = cli(true, true);
        assert!(route(Chosen::Claude { key: false }, &here).is_err());
        let e = route(Chosen::Nit { provider: None }, &keys(false, false, false)).unwrap_err();
        assert!(e.contains("Nothing is saved to run AI on"), "{e}");
        let openai = Chosen::Nit {
            provider: Some(Kind::OpenAi),
        };
        let e = route(openai, &keys(true, false, false)).unwrap_err();
        assert!(e.contains("an OpenAI API key, but none is saved"), "{e}");
        let e = route(Chosen::Claude { key: true }, &keys(false, false, false)).unwrap_err();
        assert!(e.contains("none is saved"), "{e}");
    }

    #[test]
    fn a_conversation_is_resumed_only_by_the_reviewer_that_had_it() {
        let codex = mark(Reviewer::Codex, "01a1df5b");
        assert_eq!(codex, "codex-01a1df5b");
        assert_eq!(
            resumable(Reviewer::Codex, Some(&codex)).as_deref(),
            Some("01a1df5b")
        );
        assert_eq!(resumable(Reviewer::Claude, Some(&codex)), None);
        assert_eq!(resumable(Reviewer::Codex, Some("b0a25cab")), None);
        assert_eq!(
            resumable(Reviewer::Claude, Some("b0a25cab")).as_deref(),
            Some("b0a25cab")
        );
        assert_eq!(resumable(Reviewer::Claude, None), None);
        let ours = mark(Reviewer::Nit, "18a5");
        assert_eq!(
            resumable(Reviewer::Nit, Some(&ours)).as_deref(),
            Some("18a5")
        );
        assert_eq!(resumable(Reviewer::Claude, Some(&ours)), None);
    }

    #[test]
    fn another_agent_is_started_by_its_name_or_by_a_command() {
        // A name nit knows wins over a command left in Settings.
        assert_eq!(
            acp_command("opencode", "my-agent --acp"),
            Ok(vec!["opencode".to_owned(), "acp".to_owned()])
        );
        assert_eq!(
            acp_command("", " my-agent  --acp "),
            Ok(vec!["my-agent".to_owned(), "--acp".to_owned()])
        );
        assert!(acp_command("nope", "my-agent").is_err_and(|e| e.contains("nope")));
        assert!(acp_command("", "  ").is_err());
        // Only what Settings chose is set: a choice left alone stays the agent's own.
        assert_eq!(
            acp_choices_wanted("deep", ""),
            [("model".to_owned(), "deep".to_owned())]
        );
        assert_eq!(acp_choices_wanted("", ""), []);
    }
}
