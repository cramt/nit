//! How an adapter reaches its agent: one JSON message per line, each way. The real transport is
//! a child process; tests replay a recorded transcript through the same trait.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use rustix::process::{kill_process_group, Pid, Signal};
use serde::Deserialize;
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, Notify};

#[async_trait]
pub trait Transport: Send {
    async fn send(&mut self, line: &str) -> Result<(), TransportError>;
    /// The next line, or `None` once the agent has closed its side. Safe to drop mid-wait.
    async fn recv(&mut self) -> Result<Option<String>, TransportError>;
    async fn kill(&mut self);
}

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("{program} is not installed")]
    NotInstalled { program: String },
    #[error("could not talk to the agent: {0}")]
    Io(#[from] std::io::Error),
    #[error("the agent closed the connection")]
    Closed,
    #[error("transcript replay: {0}")]
    Replay(String),
}

/// The process an adapter wants started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Set for the child on top of [`child_env`].
    pub env: Vec<(String, String)>,
}

/// What an agent inherits from nit's environment: only what a command-line tool needs to run
/// as the user. Credentials and endpoints in nit's own environment (`ANTHROPIC_API_KEY`,
/// `ANTHROPIC_BASE_URL`, `CLAUDECODE` and the like) must not decide whose login it runs on.
#[must_use]
pub fn child_env() -> Vec<(OsString, OsString)> {
    const KEEP: [&str; 26] = [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "TMPDIR",
        "TERM",
        "COLORTERM",
        "LANG",
        "TZ",
        "SSH_AUTH_SOCK",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
        // Where the agent keeps its login and settings, when not in its default place.
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        // A corporate network needs these to reach the agent's API at all.
        "NODE_EXTRA_CA_CERTS",
        "SSL_CERT_FILE",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "no_proxy",
    ];
    std::env::vars_os()
        .filter(|(key, _)| {
            key.to_str()
                .is_some_and(|key| KEEP.contains(&key) || key.starts_with("LC_"))
        })
        .collect()
}

/// What an ACP agent inherits on top of [`child_env`]: its provider's key and endpoint
/// (`GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `OPENAI_API_BASE`, `MISTRAL_BASE_URL`), since many
/// such agents sign in with nothing else. Claude and Codex never get these.
#[must_use]
pub fn provider_env() -> Vec<(String, String)> {
    const ENDINGS: [&str; 3] = ["_API_KEY", "_API_BASE", "_BASE_URL"];
    std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(key, _)| ENDINGS.iter().any(|end| key.ends_with(end)))
        .collect()
}

/// Starts an agent. Adapters take one so tests can hand them a [`ReplayTransport`].
pub type Spawner = Arc<dyn Fn(&Launch) -> Result<Box<dyn Transport>, TransportError> + Send + Sync>;

/// The agent as a child process, talking over its stdin and stdout.
pub struct ChildTransport {
    child: Child,
    /// Lines for the task that writes them, so a write the agent isn't reading yet never holds
    /// up reading what it says.
    stdin: mpsc::UnboundedSender<String>,
    stdout: BufReader<ChildStdout>,
    /// The line being read, kept across a `recv` dropped mid-wait.
    line: Vec<u8>,
}

impl ChildTransport {
    /// # Errors
    /// When the program is missing or cannot be started.
    pub fn spawn(launch: &Launch) -> Result<Self, TransportError> {
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env_clear()
            .envs(child_env())
            .envs(launch.env.iter().map(|(key, value)| (key, value)))
            .kill_on_drop(true);
        // Its own group, so stopping it stops what it started too (a shell, an MCP server).
        command.process_group(0);
        if let Some(cwd) = &launch.cwd {
            command.current_dir(cwd);
        }
        let mut child = command.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => TransportError::NotInstalled {
                program: launch.program.clone(),
            },
            _ => TransportError::Io(e),
        })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(TransportError::Closed);
        };
        Ok(Self {
            child,
            stdin: writer(stdin),
            stdout: BufReader::new(stdout),
            line: Vec::new(),
        })
    }

    #[must_use]
    pub fn spawner() -> Spawner {
        Arc::new(|launch| Ok(Box::new(Self::spawn(launch)?) as Box<dyn Transport>))
    }
}

#[async_trait]
impl Transport for ChildTransport {
    async fn send(&mut self, line: &str) -> Result<(), TransportError> {
        self.stdin
            .send(line.to_owned())
            .map_err(|_| TransportError::Closed)
    }

    async fn recv(&mut self) -> Result<Option<String>, TransportError> {
        Ok(read_line(&mut self.stdout, &mut self.line, MAX_LINE).await?)
    }

    async fn kill(&mut self) {
        // Asked to stop first, so it can save the conversation; then the group goes, whatever
        // of it is left.
        if let Some(pid) = self.child.id() {
            signal_group(pid, Signal::TERM);
            let _ = tokio::time::timeout(GRACE, self.child.wait()).await;
            signal_group(pid, Signal::KILL);
        }
        // Already gone is fine: there is nothing left to stop.
        let _ = self.child.kill().await;
    }
}

impl Drop for ChildTransport {
    fn drop(&mut self) {
        // Not stopped by `kill`: `kill_on_drop` reaches the child only, so its group goes here.
        if let Some(pid) = self.child.id() {
            signal_group(pid, Signal::KILL);
        }
    }
}

/// Writes each line it is given to `stdin`, until the agent stops reading or the sender goes.
fn writer(mut stdin: ChildStdin) -> mpsc::UnboundedSender<String> {
    let (tx, mut lines) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        while let Some(line) = lines.recv().await {
            let wrote = async {
                stdin.write_all(line.as_bytes()).await?;
                stdin.write_all(b"\n").await?;
                stdin.flush().await
            };
            if wrote.await.is_err() {
                break;
            }
        }
    });
    tx
}

/// The longest line an agent may send: a whole file read back to it fits many times over.
const MAX_LINE: usize = 64 << 20;

/// The next line, without its line ending, or `None` at the end. Bytes that aren't UTF-8 are
/// replaced, not fatal; a line longer than `max` is. `line` holds what a read dropped mid-wait
/// had already read, so no byte is lost.
async fn read_line(
    reader: &mut (impl AsyncBufRead + Unpin),
    line: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<Option<String>> {
    let room = (max + 1).saturating_sub(line.len()) as u64;
    let read = reader.take(room).read_until(b'\n', line).await?;
    if line.ends_with(b"\n") {
        line.pop();
        if line.ends_with(b"\r") {
            line.pop();
        }
    } else if line.len() > max {
        line.clear();
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("the agent sent a line longer than {max} bytes"),
        ));
    } else if read == 0 && line.is_empty() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(line).into_owned();
    line.clear();
    Ok(Some(text))
}

/// How long an agent has to stop on its own before it is killed.
const GRACE: Duration = Duration::from_secs(2);

/// Sends `signal` to the process group `pid` leads. Already gone is fine. Never through the `kill`
/// program: Ubuntu 24.04's reads only the first digit of `kill -TERM -167`, and `-1` is everything
/// you are running.
fn signal_group(pid: u32, signal: Signal) {
    if let Some(group) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        let _ = kill_process_group(group, signal);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    ExpectOutbound(Value),
    EmitInbound(Value),
    Exit(serde::de::IgnoredAny),
}

/// A recorded conversation played back: each `expect_outbound` must be the next line sent,
/// each `emit_inbound` is the next line received, and `exit` closes the stream.
pub struct ReplayTransport {
    steps: VecDeque<Step>,
    sent: Arc<Notify>,
}

impl ReplayTransport {
    /// # Errors
    /// When a line of the transcript is not one of the three steps.
    pub fn from_ndjson(transcript: &str) -> Result<Self, TransportError> {
        let steps = transcript
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                serde_json::from_str(line).map_err(|e| TransportError::Replay(e.to_string()))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            steps,
            sent: Arc::new(Notify::new()),
        })
    }
}

#[async_trait]
impl Transport for ReplayTransport {
    async fn send(&mut self, line: &str) -> Result<(), TransportError> {
        let got: Value =
            serde_json::from_str(line).map_err(|e| TransportError::Replay(e.to_string()))?;
        match self.steps.front() {
            Some(Step::ExpectOutbound(want)) if *want == got => {
                self.steps.pop_front();
                self.sent.notify_one();
                Ok(())
            }
            Some(Step::ExpectOutbound(want)) => Err(TransportError::Replay(format!(
                "sent {got}, the transcript expects {want}"
            ))),
            _ => Err(TransportError::Replay(format!(
                "sent {got} when the transcript expects nothing"
            ))),
        }
    }

    async fn recv(&mut self) -> Result<Option<String>, TransportError> {
        loop {
            match self.steps.front() {
                Some(Step::EmitInbound(_)) => {
                    let Some(Step::EmitInbound(message)) = self.steps.pop_front() else {
                        continue;
                    };
                    return Ok(Some(message.to_string()));
                }
                // The agent says nothing more until the adapter has sent what it sent for real.
                Some(Step::ExpectOutbound(_)) => self.sent.notified().await,
                Some(Step::Exit(_)) | None => return Ok(None),
            }
        }
    }

    async fn kill(&mut self) {
        self.steps.clear();
    }
}

/// Both directions of a transport as channels, so a session can write while its reader waits.
/// Dropping `out` kills the agent. A transport error arrives once on `inbound`, then it closes.
pub(crate) struct Wire {
    pub out: mpsc::UnboundedSender<String>,
    pub inbound: mpsc::UnboundedReceiver<Result<String, TransportError>>,
}

pub(crate) fn wire(mut transport: Box<dyn Transport>) -> Wire {
    let (out, mut outbound) = mpsc::unbounded_channel::<String>();
    let (inbound_tx, inbound) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let step = tokio::select! {
                line = outbound.recv() => match line {
                    Some(line) => transport.send(&line).await.map(|()| true),
                    None => Ok(false),
                },
                line = transport.recv() => match line {
                    Ok(Some(line)) => Ok(inbound_tx.send(Ok(line)).is_ok()),
                    Ok(None) => Ok(false),
                    Err(e) => Err(e),
                },
            };
            match step {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => {
                    // Nobody listening means the session is gone, which is why we are stopping.
                    let _ = inbound_tx.send(Err(e));
                    break;
                }
            }
        }
        transport.kill().await;
    });
    Wire { out, inbound }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alive(pid: &str) -> bool {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[tokio::test]
    async fn a_line_is_read_whole_lossily_and_only_up_to_the_cap() {
        let mut input: &[u8] = b"{\"a\":1}\r\nbad \xff byte\n0123456789\ntail";
        let line = &mut Vec::new();
        let read = read_line(&mut input, line, 10).await.unwrap();
        assert_eq!(read.as_deref(), Some("{\"a\":1}"));
        let read = read_line(&mut input, line, 10).await.unwrap();
        assert_eq!(read.as_deref(), Some("bad \u{fffd} byte"));
        assert!(
            read_line(&mut input, line, 9).await.is_err(),
            "ten bytes are over a cap of nine"
        );
        let mut input: &[u8] = b"0123456789\ntail";
        let read = read_line(&mut input, line, 10).await.unwrap();
        assert_eq!(read.as_deref(), Some("0123456789"));
        let read = read_line(&mut input, line, 10).await.unwrap();
        assert_eq!(read.as_deref(), Some("tail"));
        assert_eq!(read_line(&mut input, line, 10).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_long_line_out_and_its_echo_back_do_not_wait_on_each_other() {
        let launch = Launch {
            program: "cat".into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
        };
        let mut wire = wire(Box::new(ChildTransport::spawn(&launch).unwrap()));
        let long = "x".repeat(1 << 20);
        wire.out.send(long.clone()).unwrap();
        let echoed = tokio::time::timeout(Duration::from_secs(5), wire.inbound.recv()).await;
        assert_eq!(echoed.unwrap().unwrap().unwrap(), long);
    }

    #[tokio::test]
    async fn killing_an_agent_kills_what_it_started_even_when_it_ignores_term() {
        let launch = Launch {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "trap '' TERM; sleep 300 & echo $!; cat > /dev/null".into(),
            ],
            cwd: None,
            env: Vec::new(),
        };
        let mut agent = ChildTransport::spawn(&launch).unwrap();
        let child = agent.recv().await.unwrap().unwrap();
        assert!(alive(&child), "the agent's child is running");
        agent.kill().await;
        for _ in 0..100 {
            if !alive(&child) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the agent's child {child} outlived it");
    }
}
