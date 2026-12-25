//! The ACP adapter against a transcript written from the protocol's schema (version 1), and,
//! when asked, against a real agent: `NIT_ACP_COMMAND="opencode acp" cargo test -p
//! nit-agents --test acp -- --ignored --nocapture` asks one small question, read-only.

mod common;

use common::{config, finish, replay};
use nit_agents::acp::AcpDriver;
use nit_agents::{
    Access, AgentDriver, AgentEvent, Item, ItemKind, SessionConfig, Status, ToolServer, Turn,
};
use serde_json::json;

const ASK: &str = include_str!("transcripts/acp_ask.ndjson");
const CHOICES: &str = include_str!("transcripts/acp_choices.ndjson");

#[tokio::test]
async fn a_read_only_turn_streams_refuses_changes_and_returns_the_structured_answer() {
    let (spawner, launches) = replay(ASK);
    let command = ["example".to_owned(), "acp".to_owned()];
    let driver = AcpDriver::with_spawner("acp", "Example", &command, spawner);
    let mut session = driver
        .open(SessionConfig {
            model: None,
            output: Some(json!({"type": "object"})),
            tools: Some(ToolServer {
                url: "http://localhost:41414/r/abc/mcp/tok".into(),
                token: "tok".into(),
                names: vec!["grep".into()],
            }),
            ..config("/scratch/work/acp", Access::ReadOnly)
        })
        .await
        .unwrap();
    assert_eq!(session.native_id(), Some("s-1"));
    let launch = launches.lock().unwrap()[0].clone();
    assert_eq!(
        (launch.program.as_str(), launch.args),
        ("example", vec!["acp".to_owned()])
    );

    session
        .prompt(Turn {
            text: "What is 2+2?".into(),
        })
        .await
        .unwrap();
    let (events, outcome) = finish(session.as_mut()).await;
    let item = |id: &str, kind, status| {
        AgentEvent::Item(Item {
            id: id.into(),
            kind,
            status,
            native: None,
        })
    };
    let delta = |item: &str, text: &str| AgentEvent::Delta {
        item: item.into(),
        text: text.into(),
    };
    let read = || ItemKind::Tool {
        name: "Read a.rs".into(),
        target: "src/a.rs".into(),
    };
    // The edit was refused without asking and the file read was refused: neither is an event.
    assert_eq!(
        events[..events.len() - 1],
        [
            delta("message-1", "Adding."),
            item(
                "message-1",
                ItemKind::Reasoning("Adding.".into()),
                Status::Done
            ),
            item("t1", read(), Status::Running),
            item("t1", read(), Status::Done),
            delta("message-2", "{\"answer\":"),
            delta("message-2", " \"4\"}"),
            item(
                "message-2",
                ItemKind::Text("{\"answer\": \"4\"}".into()),
                Status::Done
            ),
        ]
    );
    assert_eq!(outcome.status, Status::Done, "{outcome:?}");
    assert_eq!(outcome.structured, Some(json!({"answer": "4"})));
    assert_eq!(outcome.cost_usd, Some(0.01));
}

#[tokio::test]
#[ignore = "needs an ACP agent installed and signed in"]
async fn a_real_agent_answers_a_question() {
    let command: Vec<String> = std::env::var("NIT_ACP_COMMAND")
        .expect("NIT_ACP_COMMAND names the agent")
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let driver = AcpDriver::new("acp", "ACP agent", &command);
    let probe = driver.probe().await;
    println!("probe: {probe:?}");
    assert!(probe.installed, "{probe:?}");

    let cwd = std::env::temp_dir();
    let mut session = driver
        .open(SessionConfig {
            model: None,
            instructions: "Answer in one word.".into(),
            ..config(&cwd.to_string_lossy(), Access::ReadOnly)
        })
        .await
        .unwrap();
    let text = "What is 2+2? Answer with just the number.".into();
    session.prompt(Turn { text }).await.unwrap();
    // A real agent may think for longer than a transcript does.
    let mut events = Vec::new();
    let outcome = loop {
        let wait = std::time::Duration::from_secs(120);
        let event = tokio::time::timeout(wait, session.events().recv())
            .await
            .expect("the agent went quiet")
            .expect("the event stream closed before Done");
        if let AgentEvent::Done(outcome) = event {
            break outcome;
        }
        events.push(event);
    };
    println!("outcome: {outcome:?}");
    let answer = events.iter().rev().find_map(|event| match event {
        AgentEvent::Item(item) => match &item.kind {
            ItemKind::Text(text) => Some(text.clone()),
            _ => None,
        },
        _ => None,
    });
    println!("answer: {answer:?}");
    assert_eq!(outcome.status, Status::Done, "{outcome:?}");
    assert!(answer.is_some_and(|text| text.contains('4')));
}

mod both_sides {
    //! nit's ACP client (`acp.rs`) against nit's ACP agent (`acp_agent.rs`), in memory, with a
    //! scripted agent behind it: what one side writes, the other must read.

    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use nit_agents::acp::AcpDriver;
    use nit_agents::transport::{Spawner, Transport, TransportError};
    use nit_agents::{
        Access, AgentDriver, AgentError, AgentEvent, AgentSession, Auth, Decision, Item, ItemKind,
        Outcome, Probe, Request, RequestId, SessionConfig, Status, Turn,
    };
    use tokio::io::{
        AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf,
    };
    use tokio::sync::{mpsc, oneshot};

    use super::common::{config, next};

    struct Pipe {
        lines: Lines<BufReader<ReadHalf<DuplexStream>>>,
        write: WriteHalf<DuplexStream>,
    }

    #[async_trait]
    impl Transport for Pipe {
        async fn send(&mut self, line: &str) -> Result<(), TransportError> {
            self.write.write_all(format!("{line}\n").as_bytes()).await?;
            Ok(())
        }
        async fn recv(&mut self) -> Result<Option<String>, TransportError> {
            Ok(self.lines.next_line().await?)
        }
        async fn kill(&mut self) {}
    }

    struct Scripted {
        decided: Arc<Mutex<Option<Decision>>>,
    }

    struct Script {
        events: mpsc::Receiver<AgentEvent>,
        feed: mpsc::Sender<AgentEvent>,
        answer: Option<oneshot::Sender<Decision>>,
        decided: Arc<Mutex<Option<Decision>>>,
    }

    fn item(id: &str, kind: ItemKind, status: Status) -> AgentEvent {
        AgentEvent::Item(Item {
            id: id.into(),
            kind,
            status,
            native: None,
        })
    }

    #[async_trait]
    impl AgentDriver for Scripted {
        fn id(&self) -> &'static str {
            "scripted"
        }
        fn name(&self) -> &'static str {
            "Scripted"
        }
        async fn probe(&self) -> Probe {
            Probe {
                installed: true,
                version: None,
                auth: Auth::SignedIn {
                    method: "test".into(),
                },
                models: Vec::new(),
                note: None,
            }
        }
        async fn open(&self, _: SessionConfig) -> Result<Box<dyn AgentSession>, AgentError> {
            let (feed, events) = mpsc::channel(16);
            Ok(Box::new(Script {
                events,
                feed,
                answer: None,
                decided: Arc::clone(&self.decided),
            }))
        }
    }

    #[async_trait]
    impl AgentSession for Script {
        async fn prompt(&mut self, turn: Turn) -> Result<(), AgentError> {
            let (answer, answered) = oneshot::channel();
            self.answer = Some(answer);
            let (feed, decided) = (self.feed.clone(), Arc::clone(&self.decided));
            tokio::spawn(async move {
                let edit = || ItemKind::Edit {
                    path: "src/a.rs".into(),
                };
                let before = [
                    item("m1", ItemKind::Text(String::new()), Status::Running),
                    AgentEvent::Delta {
                        item: "m1".into(),
                        text: format!("You said: {}", turn.text),
                    },
                    item("e1", edit(), Status::Running),
                    AgentEvent::Request(Request {
                        id: "ask-1".into(),
                        action: "Edit src/a.rs".into(),
                        resources: vec!["src/a.rs".into()],
                    }),
                ];
                for event in before {
                    let _ = feed.send(event).await;
                }
                let answer = answered.await.ok();
                if let Ok(mut decided) = decided.lock() {
                    *decided = answer;
                }
                let _ = feed.send(item("e1", edit(), Status::Done)).await;
                let done = Outcome {
                    status: Status::Done,
                    failure: None,
                    structured: None,
                    reusable: true,
                    cost_usd: None,
                };
                let _ = feed.send(AgentEvent::Done(done)).await;
            });
            Ok(())
        }
        fn events(&mut self) -> &mut mpsc::Receiver<AgentEvent> {
            &mut self.events
        }
        async fn respond(&mut self, _: RequestId, decision: Decision) -> Result<(), AgentError> {
            if let Some(answer) = self.answer.take() {
                let _ = answer.send(decision);
            }
            Ok(())
        }
        async fn interrupt(&mut self) -> Result<bool, AgentError> {
            Ok(false)
        }
        fn native_id(&self) -> Option<&str> {
            None
        }
    }

    #[tokio::test]
    async fn the_client_and_the_agent_understand_each_other() {
        let decided = Arc::new(Mutex::new(None));
        let behind = Arc::clone(&decided);
        let spawner: Spawner = Arc::new(move |_| {
            let (client, server) = tokio::io::duplex(64 * 1024);
            let (read, write) = tokio::io::split(server);
            let scripted = Scripted {
                decided: Arc::clone(&behind),
            };
            tokio::spawn(async move {
                nit_agents::acp_agent::serve(&scripted, BufReader::new(read), write).await
            });
            let (read, write) = tokio::io::split(client);
            Ok(Box::new(Pipe {
                lines: BufReader::new(read).lines(),
                write,
            }) as Box<dyn Transport>)
        });
        let driver =
            AcpDriver::with_spawner("acp", "nit's own", &["nit".into(), "acp".into()], spawner);
        assert!(driver.probe().await.installed);
        let mut session = driver
            .open(SessionConfig {
                instructions: String::new(),
                ..config("/scratch", Access::Edit)
            })
            .await
            .unwrap();
        assert_eq!(session.native_id(), Some("nit-1"));
        session
            .prompt(Turn {
                text: "hello".into(),
            })
            .await
            .unwrap();

        let delta = AgentEvent::Delta {
            item: "message-1".into(),
            text: "You said: hello".into(),
        };
        assert_eq!(next(session.as_mut()).await, delta);
        let said = item(
            "message-1",
            ItemKind::Text("You said: hello".into()),
            Status::Done,
        );
        assert_eq!(next(session.as_mut()).await, said);
        let edit = |status| {
            item(
                "e1",
                ItemKind::Edit {
                    path: "src/a.rs".into(),
                },
                status,
            )
        };
        assert_eq!(next(session.as_mut()).await, edit(Status::Running));
        let AgentEvent::Request(asked) = next(session.as_mut()).await else {
            panic!("the agent asks before it edits");
        };
        assert_eq!(
            (asked.action.as_str(), &asked.resources),
            ("Edit src/a.rs", &vec!["src/a.rs".to_owned()])
        );
        session.respond(asked.id, Decision::Always).await.unwrap();
        assert_eq!(next(session.as_mut()).await, edit(Status::Done));
        let AgentEvent::Done(outcome) = next(session.as_mut()).await else {
            panic!("the turn ends");
        };
        assert_eq!(outcome.status, Status::Done);
        assert_eq!(*decided.lock().unwrap(), Some(Decision::Always));
    }
}

/// Against a real agent, with nothing asked of it: `NIT_ACP_COMMAND="opencode acp" cargo test -p
/// nit-agents --test acp a_real_agent_lists -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "needs an ACP agent installed and signed in"]
async fn a_real_agent_lists_its_choices_and_takes_one() {
    let command: Vec<String> = std::env::var("NIT_ACP_COMMAND")
        .expect("NIT_ACP_COMMAND names the agent")
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let cwd = std::env::temp_dir();
    let driver = AcpDriver::new("acp", "ACP agent", &command);
    let choices = driver.choices(&cwd).await.unwrap();
    for choice in &choices {
        let some: Vec<&str> = choice
            .values
            .iter()
            .take(6)
            .map(|v| v.value.as_str())
            .collect();
        println!(
            "{} ({:?}): {} in use, {} to choose from, such as {some:?}",
            choice.name,
            choice.category,
            choice.current,
            choice.values.len()
        );
    }
    let model = choices
        .iter()
        .find(|c| c.category.as_deref() == Some(nit_agents::acp::MODEL));
    let Some(other) = model.and_then(|m| m.values.iter().find(|v| v.value != m.current)) else {
        println!("the agent offers no other model to set");
        return;
    };
    // Another model than the one in use is set on a new session.
    let wanted = vec![(nit_agents::acp::MODEL.to_owned(), other.value.clone())];
    let session = AcpDriver::new("acp", "ACP agent", &command)
        .with_choices(wanted)
        .open(config(&cwd.to_string_lossy(), Access::ReadOnly))
        .await
        .unwrap();
    println!("set {} on session {:?}", other.value, session.native_id());
}

/// The transcript up to the answer to `session/new`, where the agent lists its choices. Kept
/// for the test's life, as `replay` takes its transcript.
fn until_the_session() -> &'static str {
    let lines: Vec<&str> = CHOICES.lines().take(4).collect();
    Box::leak(lines.join("\n").into_boxed_str())
}

#[tokio::test]
async fn an_agents_choices_are_read_flat_and_only_its_lists() {
    let (spawner, _) = replay(until_the_session());
    let command = ["example".to_owned(), "acp".to_owned()];
    let driver = AcpDriver::with_spawner("acp", "Example", &command, spawner);
    let choices = driver
        .choices(std::path::Path::new("/scratch/work/acp"))
        .await
        .unwrap();
    let said: Vec<_> = choices
        .iter()
        .map(|c| (c.id.as_str(), c.category.as_deref(), c.current.as_str()))
        .collect();
    // The switch (`brave`) is not a list, so it is not offered.
    assert_eq!(
        said,
        [
            ("model", Some("model"), "fast"),
            ("thinking", Some("thought_level"), "low")
        ]
    );
    let values =
        |i: usize| -> Vec<&str> { choices[i].values.iter().map(|v| v.value.as_str()).collect() };
    assert_eq!(values(0), ["fast", "deep"]);
    // Grouped under two headings by the agent, one list here.
    assert_eq!(values(1), ["low", "high", "max"]);
    assert_eq!(choices[1].values[2].name, "Maximum");
}

#[tokio::test]
async fn a_session_is_set_to_what_settings_chose_and_only_where_it_differs() {
    let (spawner, _) = replay(CHOICES);
    let command = ["example".to_owned(), "acp".to_owned()];
    let wanted = vec![
        ("model".to_owned(), "deep".to_owned()),
        // Already what the agent uses: nothing is sent for it.
        ("thought_level".to_owned(), "low".to_owned()),
        // A kind of choice this agent doesn't offer: it keeps its own.
        ("mode".to_owned(), "plan".to_owned()),
    ];
    let driver = AcpDriver::with_spawner("acp", "Example", &command, spawner).with_choices(wanted);
    let session = driver
        .open(config("/scratch/work/acp", Access::ReadOnly))
        .await
        .unwrap();
    assert_eq!(session.native_id(), Some("s-1"));
}

#[tokio::test]
async fn a_choice_the_agent_no_longer_has_is_said_not_skipped() {
    let (spawner, _) = replay(until_the_session());
    let command = ["example".to_owned(), "acp".to_owned()];
    let wanted = vec![("model".to_owned(), "gone".to_owned())];
    let driver = AcpDriver::with_spawner("acp", "Example", &command, spawner).with_choices(wanted);
    let Err(refused) = driver
        .open(config("/scratch/work/acp", Access::ReadOnly))
        .await
    else {
        panic!("a model the agent doesn't have must not open a session")
    };
    // In words to show as they are, with nothing about the protocol in front.
    assert!(
        refused
            .to_string()
            .starts_with("The agent has no model called gone"),
        "{refused}"
    );
}

#[tokio::test]
async fn dropping_a_session_stops_the_agent() {
    let alive = format!(
        "{}\n{{\"expect_outbound\": {{\"never\": true}}}}",
        until_the_session()
    );
    let (spawner, seen) = common::watched(alive);
    let command = ["example".to_owned(), "acp".to_owned()];
    let driver = AcpDriver::with_spawner("acp", "Example", &command, spawner);
    let session = driver
        .open(config("/scratch/work/acp", Access::ReadOnly))
        .await
        .unwrap();
    assert!(!seen.killed());

    drop(session);
    common::eventually(|| seen.killed()).await;
}

#[tokio::test]
async fn what_a_loaded_conversation_replays_is_not_part_of_the_next_answer() {
    let hello: Vec<&str> = ASK.lines().take(2).collect();
    let transcript = [
        hello[0],
        hello[1],
        r#"{"expect_outbound": {"jsonrpc": "2.0", "id": 2, "method": "session/load", "params": {"cwd": "/scratch/work/acp", "mcpServers": [], "sessionId": "s-1"}}}"#,
        r#"{"emit_inbound": {"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s-1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "old"}}}}}"#,
        r#"{"emit_inbound": {"jsonrpc": "2.0", "id": 2, "result": {}}}"#,
        r#"{"expect_outbound": {"jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {"sessionId": "s-1", "prompt": [{"type": "text", "text": "Again?"}]}}}"#,
        r#"{"emit_inbound": {"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s-1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "new"}}}}}"#,
        r#"{"emit_inbound": {"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}}}"#,
    ];
    let (spawner, _) = common::watched(transcript.join("\n"));
    let command = ["example".to_owned(), "acp".to_owned()];
    let driver = AcpDriver::with_spawner("acp", "Example", &command, spawner);
    let mut session = driver
        .open(SessionConfig {
            resume: Some("s-1".into()),
            ..config("/scratch/work/acp", Access::ReadOnly)
        })
        .await
        .unwrap();
    session
        .prompt(Turn {
            text: "Again?".into(),
        })
        .await
        .unwrap();
    let (events, outcome) = finish(session.as_mut()).await;
    assert_eq!(outcome.status, Status::Done, "{outcome:?}");
    assert_eq!(
        events[..events.len() - 1],
        [
            AgentEvent::Delta {
                item: "message-1".into(),
                text: "new".into()
            },
            AgentEvent::Item(Item {
                id: "message-1".into(),
                kind: ItemKind::Text("new".into()),
                status: Status::Done,
                native: None
            }),
        ]
    );
}

/// A read-only session in a transcript: `opened` is what `session/new` answers, then `rest`.
fn read_only_session(opened: &str, rest: &[&str]) -> String {
    let mut lines: Vec<String> = CHOICES.lines().take(3).map(str::to_owned).collect();
    lines.push(format!(
        r#"{{"emit_inbound": {{"jsonrpc": "2.0", "id": 2, "result": {opened}}}}}"#
    ));
    lines.extend(rest.iter().map(|&l| l.to_owned()));
    lines.join("\n")
}

#[tokio::test]
async fn a_read_only_session_is_put_in_the_agents_plan_mode() {
    let transcript = read_only_session(
        r#"{"sessionId": "s-1", "modes": {"currentModeId": "build", "availableModes": [{"id": "build", "name": "Build"}, {"id": "plan", "name": "Plan"}]}}"#,
        &[
            r#"{"expect_outbound": {"jsonrpc": "2.0", "id": 3, "method": "session/set_mode", "params": {"sessionId": "s-1", "modeId": "plan"}}}"#,
            r#"{"emit_inbound": {"jsonrpc": "2.0", "id": 3, "result": {}}}"#,
        ],
    );
    let (spawner, seen) = common::watched(transcript);
    let command = ["example".to_owned(), "acp".to_owned()];
    let driver = AcpDriver::with_spawner("acp", "Example", &command, spawner);
    driver
        .open(config("/scratch/work/acp", Access::ReadOnly))
        .await
        .unwrap();
    assert!(seen.sent(r#""modeId":"plan""#));
}

#[tokio::test]
async fn a_read_only_turn_without_a_plan_mode_fails_when_the_agent_starts_an_edit() {
    let transcript = read_only_session(
        r#"{"sessionId": "s-1"}"#,
        &[
            r#"{"expect_outbound": {"jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {"sessionId": "s-1", "prompt": [{"type": "text", "text": "Be brief.\n\nLook."}]}}}"#,
            r#"{"emit_inbound": {"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s-1", "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Edit a.rs", "kind": "edit", "status": "in_progress", "locations": [{"path": "src/a.rs"}]}}}}"#,
            r#"{"expect_outbound": {"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s-1"}}}"#,
            r#"{"emit_inbound": {"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "cancelled"}}}"#,
        ],
    );
    let (spawner, _) = common::watched(transcript);
    let command = ["example".to_owned(), "acp".to_owned()];
    let driver = AcpDriver::with_spawner("acp", "Example", &command, spawner);
    let mut session = driver
        .open(config("/scratch/work/acp", Access::ReadOnly))
        .await
        .unwrap();
    session
        .prompt(Turn {
            text: "Look.".into(),
        })
        .await
        .unwrap();
    let (_, outcome) = finish(session.as_mut()).await;
    assert_eq!(outcome.status, Status::Failed);
    assert_eq!(
        outcome.failure.map(|f| f.class),
        Some(nit_agents::FailureClass::Permission)
    );
}

#[tokio::test]
async fn an_acp_agent_gets_its_providers_key_from_the_environment_and_claude_does_not() {
    std::env::set_var("GEMINI_API_KEY", "nit-test-gemini-key");
    let launches = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = std::sync::Arc::clone(&launches);
    let spawner: nit_agents::transport::Spawner = std::sync::Arc::new(move |launch| {
        seen.lock().unwrap().push(launch.clone());
        Err(nit_agents::transport::TransportError::NotInstalled {
            program: launch.program.clone(),
        })
    });
    let command = ["example".to_owned(), "acp".to_owned()];
    AcpDriver::with_spawner("acp", "Example", &command, spawner.clone())
        .probe()
        .await;
    nit_agents::claude::ClaudeDriver::with_spawner(spawner)
        .probe()
        .await;

    let launches = launches.lock().unwrap();
    let has_key = |env: &[(String, String)]| env.iter().any(|(key, _)| key == "GEMINI_API_KEY");
    assert!(has_key(&launches[0].env), "the ACP agent gets the key");
    assert_eq!(launches[1].program, "claude");
    assert!(!has_key(&launches[1].env), "Claude doesn't");
    assert!(
        !nit_agents::transport::child_env()
            .iter()
            .any(|(key, _)| key == "GEMINI_API_KEY"),
        "nor does any agent's base environment"
    );
}
