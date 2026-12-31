//! The sessions of an agent, with the fake agent of `../fake_agent/`: a prompt says what it does.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use xm_agents::{
    AgentEvent, AgentSpec, Asked, Change, Content, Elicitation, ElicitationAnswer, EntryKind, Exit,
    Failure, MessageKind, News, PermissionKind, ResponseError, SessionKey, SessionState, Sessions,
    StopReason, ToolContent, ToolStatus, Wanted, Written,
};

const WAIT: Duration = Duration::from_secs(20);

/// Who owns the sessions, as a view does.
struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
    /// What was not about a session.
    events: Vec<AgentEvent>,
}

fn folder(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

fn start(arguments: &[&str]) -> Owner {
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args: arguments.iter().map(ToString::to_string).collect(),
        cwd: folder("agents"),
        ..AgentSpec::default()
    };
    let (sender, news) = channel();
    let sessions = Sessions::start(&spec, move |news| {
        let _ = sender.send(news);
    });
    Owner {
        sessions: sessions.expect("the fake agent starts"),
        news,
        events: Vec::new(),
    }
}

/// The fake agent, and a process that it started and that holds its output open until the
/// listener's connection is dropped.
fn start_with_child(arguments: &[&str]) -> (Owner, std::net::TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let child = format!("--child={}", listener.local_addr().unwrap());
    let owner = start(&[&[&*child, "--keep-output"], arguments].concat());
    let (held, _) = listener.accept().unwrap();
    held.set_read_timeout(Some(WAIT)).unwrap();
    (owner, held)
}

/// The fake agent with a session that is ready.
fn connect(arguments: &[&str]) -> (Owner, SessionKey) {
    let mut owner = start(arguments);
    let key = owner.sessions.create(&folder("a project #1"));
    owner.until(key, SessionState::Idle);
    (owner, key)
}

impl Owner {
    fn receive(&mut self) {
        let news = self
            .news
            .recv_timeout(WAIT)
            .expect("the agent does something");
        self.events.extend(self.sessions.receive(news));
    }

    fn state(&self, key: SessionKey) -> SessionState {
        self.sessions.get(key).unwrap().state()
    }

    fn until(&mut self, key: SessionKey, state: SessionState) {
        while self.state(key) != state {
            self.receive();
        }
    }

    /// Until the conversation is this, as [`Self::lines`] tells it.
    fn until_said(&mut self, key: SessionKey, lines: &[&str]) {
        while self.lines(key) != lines {
            let (said, news) = (self.lines(key), self.news.recv_timeout(WAIT));
            let news = news.unwrap_or_else(|_| panic!("it stays {said:?}"));
            self.events.extend(self.sessions.receive(news));
        }
    }

    fn prompt(&mut self, key: SessionKey, script: &str) {
        let content = vec![Content::Text(script.into())];
        assert!(self.sessions.prompt(key, content), "not taken");
    }

    /// Does a script from its start to its end.
    fn run(&mut self, key: SessionKey, script: &str) {
        self.prompt(key, script);
        self.until(key, SessionState::Idle);
    }

    /// The conversation, a line for each entry other than the messages of the user.
    fn lines(&self, key: SessionKey) -> Vec<String> {
        let entries = self.sessions.get(key).unwrap().conversation().entries();
        let lines = entries.iter().filter_map(|entry| match entry.kind() {
            EntryKind::Message(message) => {
                let content = message.content.iter().map(|it| match it {
                    Content::Text(text) => text.clone(),
                    Content::Unsupported(kind) => format!("<{kind}>"),
                    Content::Link { name, uri } => format!("<{name} {uri}>"),
                    Content::Picture(_) => "<picture>".into(),
                });
                let content = content.collect::<String>();
                match message.kind {
                    MessageKind::User => None,
                    MessageKind::Agent => Some(content),
                    MessageKind::Thought => Some(format!("({content})")),
                }
            }
            EntryKind::ToolCall(call) => Some(format!("{}: {:?}", call.title, call.status)),
            EntryKind::SessionMessage(message) => Some(format!("between: {message:?}")),
            EntryKind::Notice(it) => Some(format!("notice: {}", it.title)),
            EntryKind::Compaction(it) => Some(format!("compaction: {:?}", it.status)),
            EntryKind::Plan(items) => {
                let items = items
                    .iter()
                    .map(|it| format!("{} {:?}", it.content, it.status));
                Some(format!("plan: {}", items.collect::<Vec<_>>().join(", ")))
            }
        });
        lines.collect()
    }

    fn last_answer(&self, key: SessionKey) -> Option<&Result<StopReason, ResponseError>> {
        self.sessions.get(key).unwrap().last_answer()
    }

    /// Until the agent has ended, and how.
    fn until_exit(&mut self) -> Exit {
        loop {
            if let Some(AgentEvent::Exited(exit)) = self.events.last() {
                return exit.clone();
            }
            self.receive();
        }
    }

    /// What the agent answers to one of its own requests.
    fn ask(&self, method: &str, params: Value) -> Value {
        let (sender, answer) = channel();
        self.sessions
            .agent()
            .request(method, params, move |result| {
                let _ = sender.send(result);
            });
        answer.recv_timeout(WAIT).unwrap().unwrap()
    }
}

#[test]
fn a_session_is_made_in_a_folder_and_takes_prompts_of_several_lines() {
    let mut owner = start(&[]);
    // Asked for before the agent is ready.
    let key = owner.sessions.create(&folder("a project #1"));
    assert_eq!(owner.state(key), SessionState::Starting);
    let words = || vec![Content::Text("first\n\nsecond, caf\u{e9}".into())];
    assert!(!owner.sessions.prompt(key, words()), "it is not there yet");
    owner.until(key, SessionState::Idle);
    assert!(matches!(owner.events[..], [AgentEvent::Ready]));
    let expected = json!([{"cwd": folder("a project #1"), "mcpServers": []}]);
    assert_eq!(owner.ask("_sessions", Value::Null), expected);

    assert!(owner.sessions.prompt(key, words()));
    assert_eq!(owner.state(key), SessionState::Working);
    assert!(!owner.sessions.prompt(key, words()), "it works");
    owner.until(key, SessionState::Idle);
    assert_eq!(owner.last_answer(key), Some(&Ok(StopReason::EndTurn)));
    // The fake agent says each line back.
    assert_eq!(owner.lines(key), ["firstsecond, caf\u{e9}"]);
    let session = owner.sessions.get(key).unwrap();
    assert_eq!(session.folder(), folder("a project #1"));
    let EntryKind::Message(sent) = session.conversation().entries()[0].kind() else {
        panic!("not a message");
    };
    assert_eq!((sent.kind, &sent.content), (MessageKind::User, &words()));

    for (script, reason) in [
        ("stop max_tokens", StopReason::MaxTokens),
        ("stop max_turn_requests", StopReason::MaxTurnRequests),
        ("stop refusal", StopReason::Refusal),
        ("stop _tired", StopReason::Other("_tired".into())),
    ] {
        owner.run(key, script);
        assert_eq!(owner.last_answer(key), Some(&Ok(reason)));
    }

    assert!(!owner.sessions.prompt(key, Vec::new()));
    let picture = vec![Content::Unsupported("image".into())];
    assert!(!owner.sessions.prompt(key, picture));
}

#[test]
fn what_is_said_of_a_session_before_it_is_answered_is_not_lost() {
    let (mut owner, key) = connect(&["--early"]);
    assert_eq!(owner.lines(key), ["early"]);
    // And what is said of one that nobody asked for is.
    owner.run(key, "say , late");
    assert_eq!(owner.lines(key), ["early", ", late"]);
}

#[test]
fn pieces_thoughts_tools_and_plans_build_one_conversation() {
    let (mut owner, key) = connect(&[]);
    let script = r#"think Let me
think  see.
say I look
say  first.
update {"sessionUpdate":"tool_call","toolCallId":"1","title":"Read a file","kind":"read"}
update {"sessionUpdate":"plan","entries":[{"content":"look","status":"in_progress"},{"content":"change"}]}
update {"sessionUpdate":"telepathy","content":{"type":"text","text":"?"}}
update {"sessionUpdate":"tool_call_update","toolCallId":"1","status":"in_progress"}
update {"sessionUpdate":"tool_call_update","toolCallId":"1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"found"}}]}
update {"sessionUpdate":"plan","entries":[{"content":"look","status":"completed"},{"content":"change"}]}
say Done:
update {"sessionUpdate":"agent_message_chunk","content":{"type":"hologram","data":"x"}}
say  that."#;
    owner.sessions.take_changes();
    owner.run(key, script);
    let expected = [
        "(Let me see.)",
        "I look first.",
        "Read a file: Completed",
        "plan: look Completed, change Pending",
        "Done:<hologram> that.",
    ];
    assert_eq!(owner.lines(key), expected);
    // Each is said once, however often it changed.
    let changes: Vec<_> = owner.sessions.take_changes().into_iter().collect();
    let entries = (0..6).map(|index| Change::Entry(key, index));
    let expected: Vec<_> = [Change::Session(key)].into_iter().chain(entries).collect();
    assert_eq!(changes, expected);
    assert!(owner.sessions.take_changes().is_empty());

    let entries = owner.sessions.get(key).unwrap().conversation().entries();
    let EntryKind::ToolCall(call) = entries[3].kind() else {
        panic!("not a tool call");
    };
    let found = ToolContent::Content(Content::Text("found".into()));
    assert_eq!(*call.content, [found]);
}

#[test]
fn a_prompt_is_cancelled_and_another_one_can_follow() {
    let (mut owner, key) = connect(&[]);
    // Nothing to cancel.
    owner.sessions.cancel(key);
    let script = r#"update {"sessionUpdate":"tool_call","toolCallId":"1","title":"Build","status":"in_progress"}
update {"sessionUpdate":"tool_call","toolCallId":"2","title":"Look","status":"completed"}
stubborn
hold
update {"sessionUpdate":"tool_call_update","toolCallId":"1","status":"in_progress"}
say stopping"#;
    owner.prompt(key, script);
    owner.until_said(key, &["Build: InProgress", "Look: Completed"]);
    owner.sessions.take_changes();
    owner.sessions.cancel(key);
    // At once, and the prompt is over when the agent says so.
    assert_eq!(owner.lines(key), ["Build: Cancelled", "Look: Completed"]);
    let changes = owner.sessions.take_changes();
    let expected = [Change::Session(key), Change::Entry(key, 1)];
    assert_eq!(changes, expected.into());
    assert_eq!(owner.state(key), SessionState::Working);
    assert!(owner.sessions.get(key).unwrap().is_cancelling());
    owner.until(key, SessionState::Idle);
    assert_eq!(owner.last_answer(key), Some(&Ok(StopReason::Cancelled)));
    let expected = ["Build: Cancelled", "Look: Completed", "stopping"];
    assert_eq!(owner.lines(key), expected);

    // One that fails because it was stopped was stopped.
    owner.prompt(key, "stubborn\nsay x\nhold\nfail aborted");
    owner.until_said(
        key,
        &["Build: Cancelled", "Look: Completed", "stopping", "x"],
    );
    owner.sessions.cancel(key);
    owner.until(key, SessionState::Idle);
    assert_eq!(owner.last_answer(key), Some(&Ok(StopReason::Cancelled)));

    owner.run(key, "say again");
    assert_eq!(owner.last_answer(key), Some(&Ok(StopReason::EndTurn)));
    assert_eq!(owner.lines(key)[4], "again");
}

#[test]
fn several_sessions_run_at_the_same_time() {
    let (mut owner, first) = connect(&[]);
    let second = owner.sessions.create(&folder("another project"));
    owner.until(second, SessionState::Idle);
    owner.prompt(first, "say a1\nhold\nsay  a2\nhold\nsay  a3");
    owner.prompt(second, "say b1\ngo 1\nsay  b2\ngo 1\nsay  b3\nhold");
    owner.until(first, SessionState::Idle);
    assert_eq!(owner.state(second), SessionState::Working);
    owner.until_said(second, &["b1 b2 b3"]);
    assert_eq!(owner.lines(first), ["a1 a2 a3"]);
    owner.sessions.cancel(second);
    owner.until(second, SessionState::Idle);
    assert_eq!(owner.last_answer(first), Some(&Ok(StopReason::EndTurn)));
    assert_eq!(owner.last_answer(second), Some(&Ok(StopReason::Cancelled)));

    owner.run(second, "folder");
    let folder = json!(folder("another project")).to_string();
    assert_eq!(owner.lines(second), ["b1 b2 b3", &folder]);
    let keys: Vec<_> = owner.sessions.iter().map(|(key, _)| key).collect();
    assert_eq!(keys, [first, second]);
}

#[test]
fn what_comes_after_the_answer_is_still_applied() {
    let (mut owner, key) = connect(&[]);
    let script = r#"update {"sessionUpdate":"tool_call","toolCallId":"1","title":"Subagent","status":"in_progress"}
answer
hold
update {"sessionUpdate":"tool_call_update","toolCallId":"1","status":"completed"}
say It is done."#;
    owner.run(key, script);
    assert_eq!(owner.last_answer(key), Some(&Ok(StopReason::EndTurn)));
    assert_eq!(owner.lines(key), ["Subagent: InProgress"]);
    // The first session goes on, and it is in no turn.
    let other = owner.sessions.create(&folder("another project"));
    owner.until(other, SessionState::Idle);
    owner.run(other, "go 1");
    owner.until_said(key, &["Subagent: Completed", "It is done."]);
    assert_eq!(owner.state(key), SessionState::Idle);
}

#[test]
fn a_prompt_that_fails_leaves_the_session_and_an_agent_that_ends_does_not() {
    let (mut owner, key) = connect(&[]);
    let other = owner.sessions.create(&folder("another project"));
    owner.run(key, "say half\nfail the model is busy");
    let Some(Err(error)) = owner.last_answer(key) else {
        panic!("it did not fail");
    };
    assert_eq!(error.message, "the model is busy");

    let script = r#"update {"sessionUpdate":"tool_call","toolCallId":"1","title":"Build"}
exit"#;
    owner.prompt(key, script);
    owner.until_said(key, &["half", "Build: Pending"]);
    owner.sessions.take_changes();
    owner.until_exit();
    let changes = owner.sessions.take_changes();
    let expected = [
        Change::Session(key),
        Change::Entry(key, 3),
        Change::Session(other),
    ];
    assert_eq!(changes, expected.into());
    let ended = Failure::AgentEnded(Exit {
        code: Some(3),
        requested: false,
        error: None,
        left: None,
    });
    let session = owner.sessions.get(key).unwrap();
    assert_eq!(session.failure(), Some(&ended));
    assert_eq!(ended.to_string(), "the agent exited with code 3");
    assert_eq!(session.last_answer(), None);
    assert_eq!(owner.lines(key), ["half", "Build: Cancelled"]);
    // All of them, and one asked for too late.
    let late = owner.sessions.create(&folder("another project"));
    for key in [other, late] {
        assert_eq!(owner.sessions.get(key).unwrap().failure(), Some(&ended));
    }
    assert!(!owner.sessions.prompt(key, vec![Content::Text("x".into())]));
}

#[test]
fn a_session_that_cannot_be_made_says_why() {
    let (mut owner, key) = {
        let mut owner = start(&["--signed-out"]);
        let key = owner.sessions.create(&folder("a project #1"));
        (owner, key)
    };
    owner.until(key, SessionState::Failed);
    let Some(Failure::Refused(error)) = owner.sessions.get(key).unwrap().failure() else {
        panic!("not refused");
    };
    assert_eq!(error.code, -32000);

    let key = owner.sessions.create(Path::new("src"));
    let failure = owner.sessions.get(key).unwrap().failure();
    let expected = "an agent cannot be told to work in src";
    assert_eq!(failure.unwrap().to_string(), expected);
    assert_eq!(owner.ask("_sessions", Value::Null), json!([]));
}

#[test]
fn a_name_given_to_two_sessions_is_of_the_first() {
    let (mut owner, key) = connect(&["--same-id"]);
    let other = owner.sessions.create(&folder("another project"));
    owner.until(other, SessionState::Failed);
    let failure = owner.sessions.get(other).unwrap().failure();
    let expected = "the agent gave the session the name of another one";
    assert_eq!(failure.unwrap().to_string(), expected);
    owner.run(key, "say here");
    assert_eq!(owner.lines(key), ["here"]);
}

#[test]
fn cancelling_leaves_what_an_earlier_turn_left_running() {
    let (mut owner, key) = connect(&[]);
    let script = r#"update {"sessionUpdate":"tool_call","toolCallId":"1","title":"Subagent"}"#;
    owner.run(key, script);
    let script = r#"update {"sessionUpdate":"tool_call","toolCallId":"2","title":"Build"}
hold"#;
    owner.prompt(key, script);
    owner.until_said(key, &["Subagent: Pending", "Build: Pending"]);
    owner.sessions.cancel(key);
    owner.until(key, SessionState::Idle);
    assert_eq!(owner.lines(key), ["Subagent: Pending", "Build: Cancelled"]);
}

#[test]
fn an_agent_that_does_not_listen_any_more_is_gone_before_its_end_is_known() {
    let (mut owner, held) = start_with_child(&[]);
    let key = owner.sessions.create(&folder("a project #1"));
    let idle = owner.sessions.create(&folder("another project"));
    owner.until(idle, SessionState::Idle);
    owner.prompt(key, "say x\nexit");
    owner.until_said(key, &["x"]);
    // Nothing says that it ended, as its output is open. It is noticed when it is told something.
    let started = Instant::now();
    while owner.state(key) == SessionState::Working {
        assert!(started.elapsed() < WAIT, "it is not noticed");
        owner.sessions.cancel(key);
        if let Ok(news) = owner.news.recv_timeout(Duration::from_millis(20)) {
            owner.sessions.receive(news);
        }
    }
    // One asked for now too.
    let late = owner.sessions.create(&folder("another project"));
    owner.until(late, SessionState::Failed);
    for key in [key, idle, late] {
        let failure = owner.sessions.get(key).unwrap().failure();
        assert_eq!(failure, Some(&Failure::Disconnected));
    }
    owner.sessions.take_changes();

    // Then its end is known, and it is said why.
    drop(held);
    let exit = owner.until_exit();
    assert_eq!(exit.code, Some(3));
    let ended = Failure::AgentEnded(exit);
    for key in [key, idle, late] {
        assert_eq!(owner.sessions.get(key).unwrap().failure(), Some(&ended));
    }
    let expected = [key, idle, late].map(Change::Session);
    assert_eq!(owner.sessions.take_changes(), expected.into());
}

#[test]
fn a_prompt_to_an_agent_that_is_closing_ends_the_sessions() {
    let (mut owner, key) = connect(&["--stay"]);
    owner.sessions.agent().close();
    owner.prompt(key, "say x");
    let making = owner.sessions.create(&folder("another project"));
    let told = Instant::now();
    owner.until(making, SessionState::Ended);
    assert_eq!(owner.state(key), SessionState::Ended);
    // It is not waited for.
    assert!(told.elapsed() < xm_agents::STOP_TIMEOUT);
    // Nor left behind: the test may be over before its time is.
    owner.sessions.agent().end();
    owner.until_exit();
}

#[test]
fn a_question_with_too_many_answers_is_not_asked() {
    let (mut owner, key) = connect(&[]);
    let ask = |count: usize, name: &str| {
        let options = (0..count).map(|id| json!({"optionId": id.to_string(), "name": name}));
        json!({"method": "session/request_permission", "params": {"sessionId": "fake-1",
            "toolCall": {"toolCallId": "1"}, "options": options.collect::<Vec<_>>()}})
    };
    let long = "x".repeat(65 * 1024);
    // Nor one with none.
    for question in [ask(51, "a"), ask(1, &long), ask(0, "")] {
        owner.ask("_ask", question);
        owner.run(key, "say here");
        assert_eq!(owner.sessions.get(key).unwrap().permissions(), []);
    }
    owner.ask("_ask", ask(50, "a"));
    owner.until(key, SessionState::WaitingForUser);
    let asked = owner.sessions.get(key).unwrap().permissions();
    assert_eq!(asked[0].options.len(), 50);
}

const DELETE: &str = r#"{"toolCallId":"1","title":"Delete all","kind":"delete"}"#;

#[test]
fn a_permission_request_waits_until_it_is_answered() {
    let (mut owner, key) = connect(&[]);
    let mut said = vec!["Delete all: Pending".to_string()];
    for answer in ["allow-once", "allow-forever", "refuse"] {
        owner.prompt(key, &format!("ask {DELETE}"));
        owner.until(key, SessionState::WaitingForUser);
        let session = owner.sessions.get(key).unwrap();
        let [permission] = session.permissions() else {
            panic!("not one request");
        };
        let id = permission.id;
        let entry = session.conversation().entries()[permission.entry].kind();
        assert!(matches!(entry, EntryKind::ToolCall(call) if call.title == "Delete all"));
        let options = permission.options.iter().map(|it| (&*it.name, it.kind));
        let expected = [
            ("Allow once", PermissionKind::AllowOnce),
            ("Always allow", PermissionKind::AllowAlways),
            ("Reject", PermissionKind::RejectOnce),
        ];
        assert!(options.eq(expected));

        let outcome = match answer {
            "refuse" => {
                owner.sessions.refuse(key, id);
                json!({"outcome": "selected", "optionId": "reject-once"})
            }
            "allow-once" => {
                owner.sessions.answer(key, id, Some(answer));
                json!({"outcome": "selected", "optionId": "allow-once"})
            }
            // Not one of the options.
            _ => {
                owner.sessions.answer(key, id, Some(answer));
                json!({"outcome": "cancelled"})
            }
        };
        assert_eq!(owner.state(key), SessionState::Working);
        // Answered once.
        owner.sessions.answer(key, id, Some("allow-once"));
        owner.until(key, SessionState::Idle);
        said.push(json!({"outcome": outcome}).to_string());
        assert_eq!(owner.lines(key), said);
    }
}

#[test]
fn cancelling_answers_what_the_agent_asks() {
    let (mut owner, key) = connect(&[]);
    let cancelled = r#"{"outcome":{"outcome":"cancelled"}}"#;
    // Stubborn, it asks again once it was told to stop.
    let script = format!("stubborn\nask {DELETE}\nask {DELETE}");
    owner.prompt(key, &script);
    owner.until(key, SessionState::WaitingForUser);
    owner.sessions.cancel(key);
    assert_eq!(owner.state(key), SessionState::Working);
    owner.until(key, SessionState::Idle);
    let both = cancelled.repeat(2);
    assert_eq!(owner.lines(key), ["Delete all: Cancelled", &both]);

    // The agent does not want to know any more.
    let ask = |session: &str| {
        let call: Value = serde_json::from_str(DELETE).unwrap();
        json!({"method": "session/request_permission", "cancel": true,
            "params": {"sessionId": session, "toolCall": call}})
    };
    let answered = |owner: &mut Owner| loop {
        match owner.events.pop() {
            Some(AgentEvent::Notification { method, params }) if method == "_answer" => {
                return params;
            }
            _ => owner.receive(),
        }
    };
    owner.ask("_ask", ask("fake-1"));
    let answer = &answered(&mut owner)["result"];
    assert_eq!(answer.to_string(), cancelled);
    assert_eq!(owner.state(key), SessionState::Idle);
    // Nor is one asked about a session that is not there.
    owner.ask("_ask", ask("fake-9"));
    assert_eq!(answered(&mut owner)["error"]["message"], "unknown session");
}

#[test]
fn several_requests_at_once_are_each_answered_once() {
    let (mut owner, key) = connect(&[]);
    let ask = |word: &str, id: &str| {
        let call = json!({"toolCallId": id, "rawInput": {"command": id}});
        format!("{word} {call}\n")
    };
    let waiting = |owner: &Owner| {
        let session = owner.sessions.get(key).unwrap();
        let asked = session.permissions().iter();
        let entries = session.conversation().entries();
        let commands = asked.map(|it| match entries[it.entry].kind() {
            EntryKind::ToolCall(call) => (it.id, call.input[0].text.clone()),
            other => panic!("{other:?}"),
        });
        commands.collect::<Vec<_>>()
    };
    let script = [ask("also", "a"), ask("also", "b"), ask("also", "c")].concat();
    owner.prompt(key, &format!("{script}withdraw\nsay all\nhold"));
    // The last is withdrawn, and the others wait.
    while !owner.lines(key).iter().any(|it| it.contains("cancelled")) {
        owner.receive();
    }
    let asked = waiting(&owner);
    assert_eq!(asked.len(), 2);
    assert_eq!((&*asked[0].1, &*asked[1].1), ("a", "b"));
    // Not in the order they came.
    owner.sessions.answer(key, asked[1].0, Some("allow-always"));
    assert_eq!(waiting(&owner), asked[..1]);
    assert_eq!(owner.state(key), SessionState::WaitingForUser);
    // The user stops it before the first is answered, and answers it too late.
    owner.sessions.cancel(key);
    owner.sessions.answer(key, asked[0].0, Some("allow-once"));
    owner.until(key, SessionState::Idle);
    let outcome = |it: Value| json!({"outcome": it});
    let cancelled = || outcome(json!({"outcome": "cancelled"}));
    let selected = json!({"outcome": "selected", "optionId": "allow-always"});
    let expected = json!([cancelled(), outcome(selected), cancelled()]);
    assert_eq!(owner.ask("_outcomes", Value::Null), expected);
}

#[test]
fn a_request_keeps_what_it_is_about_whatever_another_says_of_the_same_call() {
    let (mut owner, key) = connect(&[]);
    let call = |command: &str| json!({"toolCallId": "a", "kind": "execute", "rawInput": {"command": command}});
    let mut update = call("rm -rf ~/x");
    update["sessionUpdate"] = "tool_call_update".into();
    let (first, second) = (call("rm -rf ~"), call("ls"));
    let script = format!("also {first}\nalso {second}\nsay both\nhold");
    owner.prompt(key, &script);
    let commands = |owner: &Owner| {
        let asked = owner.sessions.get(key).unwrap().permissions().iter();
        asked
            .map(|it| {
                let since = it.since.input.as_ref().map(|it| it[0].text.clone());
                let asked = it.call.input[0].text.clone();
                (it.entry, it.revision, asked, since.unwrap_or_default())
            })
            .collect::<Vec<_>>()
    };
    while commands(&owner).len() < 2 {
        owner.receive();
    }
    let is = |revision, asked: &str, since: &str| (1, revision, asked.into(), since.into());
    assert_eq!(commands(&owner), [is(0, "rm -rf ~", ""), is(0, "ls", "")]);
    owner.sessions.cancel(key);
    owner.until(key, SessionState::Idle);

    // What the agent reports of the call is beside what it asks, whatever comes after.
    let script = format!("also {first}\nupdate {update}\nalso {second}\nhold");
    owner.prompt(key, &script);
    while commands(&owner).len() < 2 {
        owner.receive();
    }
    let expected = [is(1, "rm -rf ~", "rm -rf ~/x"), is(0, "ls", "")];
    assert_eq!(commands(&owner), expected);
}

fn page(name: &str) -> Value {
    json!({"mode": "url", "message": "Sign in", "elicitationId": name,
        "url": format!("https://example.com/{name}")})
}

fn address(asked: &Elicitation) -> &str {
    match &asked.wanted {
        Wanted::Page { url, .. } => url,
        Wanted::Form(_) => panic!("a form"),
    }
}

fn form(properties: Value) -> Value {
    json!({"mode": "form", "message": "How?", "requestedSchema": {"properties": properties}})
}

#[test]
fn a_form_is_asked_for_and_sent_once_as_it_was_filled_in() {
    let (mut owner, key) = connect(&[]);
    let asks = form(json!({"why": {"type": "string", "default": "x"}}));
    let ask = |owner: &mut Owner| {
        owner.prompt(key, &format!("elicit {asks}\nsay on"));
        owner.until(key, SessionState::WaitingForUser);
        let asked = &owner.sessions.get(key).unwrap().elicitations()[0];
        let Wanted::Form(form) = &asked.wanted else {
            panic!("no form");
        };
        (asked.id, form.clone())
    };
    let answered = |owner: &mut Owner, answer: Value| {
        owner.until(key, SessionState::Idle);
        assert_eq!(owner.lines(key).last(), Some(&format!("{answer}on")));
    };
    let written = || Written::Text("a secret".into());
    let (id, first) = ask(&mut owner);
    assert!(
        owner
            .sessions
            .fill(key, id, first.fill(&[written()]).unwrap())
    );
    // Once.
    assert!(
        !owner
            .sessions
            .fill(key, id, first.fill(&[written()]).unwrap())
    );
    let content = json!({"action": "accept", "content": {"why": "a secret"}});
    answered(&mut owner, content);
    // It is not accepted with nothing in it.
    use ElicitationAnswer::{Accept, Decline};
    for (answer, action) in [(Decline, "decline"), (Accept, "cancel")] {
        let (id, _) = ask(&mut owner);
        owner.sessions.answer_elicitation(key, id, answer);
        answered(&mut owner, json!({"action": action}));
    }
    // Stopped.
    let (id, form) = ask(&mut owner);
    owner.sessions.cancel(key);
    assert!(
        !owner
            .sessions
            .fill(key, id, form.fill(&[written()]).unwrap())
    );
    owner.until(key, SessionState::Idle);
    let outcomes = owner.ask("_outcomes", Value::Null);
    assert_eq!(
        outcomes.as_array().unwrap()[3..],
        [json!({"action": "cancel"})]
    );
}

#[test]
fn a_page_is_asked_for_and_answered_once_as_the_user_says() {
    let (mut owner, key) = connect(&[]);
    use ElicitationAnswer::{Accept, Cancel, Decline};
    for (answer, action) in [(Accept, "accept"), (Decline, "decline"), (Cancel, "cancel")] {
        owner.prompt(key, &format!("elicit {}\nsay on", page("one")));
        owner.until(key, SessionState::WaitingForUser);
        let session = owner.sessions.get(key).unwrap();
        let [asked] = session.elicitations() else {
            panic!("not one");
        };
        assert_eq!(
            (&*asked.message, address(asked)),
            ("Sign in", "https://example.com/one")
        );
        // Its address may let whoever has it in.
        assert!(!format!("{asked:?}").contains("example"));
        let id = asked.id;
        assert!(owner.sessions.answer_elicitation(key, id, answer));
        assert!(!owner.sessions.answer_elicitation(key, id, Accept));
        assert_eq!(owner.state(key), SessionState::Working);
        owner.until(key, SessionState::Idle);
        let said = format!("{}on", json!({"action": action}));
        assert_eq!(owner.lines(key).last(), Some(&said));
    }
}

#[test]
fn what_is_asked_waits_in_one_line_and_is_put_away_by_who_asked_or_the_user() {
    let (mut owner, key) = connect(&[]);
    let permission = |id: &str| format!("also {}", json!({"toolCallId": id}));
    let elicit = |name: &str| format!("also-elicit {}", page(name));
    let script = [
        elicit("a"),
        permission("p"),
        elicit("b"),
        elicit("c"),
        "withdraw".into(),
        // One that is not known, and one that nobody answered.
        "complete z".into(),
        "complete b".into(),
        "hold".into(),
    ];
    owner.prompt(key, &script.join("\n"));
    let cancel = json!({"action": "cancel"});
    while owner.lines(key).concat().matches("cancel").count() < 2 {
        owner.receive();
    }
    let session = owner.sessions.get(key).unwrap();
    assert_eq!(session.waiting(), 2);
    let Some(Asked::Elicitation(first)) = session.asked_first() else {
        panic!("not in the order they came");
    };
    assert_eq!(address(first), "https://example.com/a");
    let id = first.id;
    owner
        .sessions
        .answer_elicitation(key, id, ElicitationAnswer::Accept);
    let first = owner.sessions.get(key).unwrap().asked_first();
    assert!(matches!(first, Some(Asked::Permission(_))));
    // What is finished after it was opened changes nothing. It is there before the answer.
    owner.ask(
        "_tell",
        json!({"method": "elicitation/complete", "params": {"elicitationId": "a"}}),
    );
    let came: Vec<_> = owner.news.try_iter().collect();
    assert!(format!("{came:?}").contains("elicitation/complete"));
    for news in came {
        owner.events.extend(owner.sessions.receive(news));
    }
    assert_eq!(owner.sessions.get(key).unwrap().waiting(), 1);
    owner.sessions.cancel(key);
    owner.until(key, SessionState::Idle);
    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    let expected = json!([cancel, cancel, {"action": "accept"}, cancelled]);
    assert_eq!(owner.ask("_outcomes", Value::Null), expected);

    // Stopped, asked after that, and closed.
    owner.prompt(key, &format!("stubborn\nelicit {0}\nelicit {0}", page("d")));
    owner.until(key, SessionState::WaitingForUser);
    owner.sessions.cancel(key);
    assert_eq!(owner.sessions.get(key).unwrap().waiting(), 0);
    owner.until(key, SessionState::Idle);
    owner.prompt(key, &format!("elicit {}", page("e")));
    owner.until(key, SessionState::WaitingForUser);
    let closed = owner.sessions.close(key).unwrap();
    assert_eq!(closed.waiting(), 0);
    let outcomes = owner.ask("_outcomes", Value::Null);
    assert_eq!(
        outcomes.as_array().unwrap()[4..],
        [cancel.clone(), cancel.clone(), cancel]
    );
}

#[test]
fn what_cannot_be_asked_is_answered_as_the_protocol_says() {
    let (mut owner, key) = connect(&[]);
    let mut other = page("a");
    other["mode"] = "_other".into();
    let mut nowhere = page("a");
    nowhere["sessionId"] = "fake-9".into();
    let mut nameless = page("a");
    nameless["elicitationId"] = Value::Null;
    let mut of_request = page("a");
    of_request["requestId"] = 1.into();
    for (params, answer) in [
        (other, "-32602"),
        (form(json!({"a": {}})), "-32602"),
        (json!({"mode": "form", "message": "How?"}), "-32602"),
        (nowhere, "-32602"),
        (nameless, "-32602"),
        // While signing in there is no session.
        (of_request, r#"{"action":"cancel"}"#),
    ] {
        owner.run(key, &format!("elicit {params}"));
        let said = owner.lines(key).pop().unwrap();
        assert!(said.contains(answer), "{params}: {said}");
    }
    // No more than may wait: the last one is answered.
    let before = owner.lines(key).concat().matches("cancel").count();
    let many = format!("also-elicit {}\n", page("a")).repeat(101);
    owner.prompt(key, &format!("{many}hold"));
    while owner.lines(key).concat().matches("cancel").count() == before {
        assert!(owner.sessions.get(key).unwrap().waiting() <= 100);
        owner.receive();
    }
    assert_eq!(owner.sessions.get(key).unwrap().waiting(), 100);
}

#[test]
fn a_session_is_closed_and_the_others_go_on() {
    for arguments in [&[][..], &["--no-close"]] {
        let (mut owner, key) = connect(arguments);
        let other = owner.sessions.create(&folder("another project"));
        // Closed before it is there.
        let unborn = owner.sessions.create(&folder("another project"));
        assert!(owner.sessions.close(unborn).is_some());
        owner.until(other, SessionState::Idle);
        owner.prompt(key, &format!("say x\nask {DELETE}"));
        owner.until(key, SessionState::WaitingForUser);

        let closed = owner.sessions.close(key).unwrap();
        assert_eq!(closed.state(), SessionState::Ended);
        assert!(closed.permissions().is_empty());
        let EntryKind::ToolCall(call) = closed.conversation().entries()[2].kind() else {
            panic!("not a tool call");
        };
        assert_eq!(call.status, ToolStatus::Cancelled);
        assert!(owner.sessions.get(key).is_none() && owner.sessions.close(key).is_none());
        let outcome = json!([{"outcome": {"outcome": "cancelled"}}]);
        assert_eq!(owner.ask("_outcomes", Value::Null), outcome);
        // Whoever draws is told only of what is there.
        assert_eq!(
            owner.sessions.take_changes(),
            [Change::Session(other)].into()
        );

        owner.run(other, "say here");
        assert_eq!(owner.lines(other), ["here"]);
        // What the agent still said of the closed one is of nobody.
        let changes = owner.sessions.take_changes();
        let of_other = |it: &Change| matches!(it, Change::Session(key) | Change::Entry(key, _) if *key == other);
        assert!(changes.iter().all(of_other));
        let open = owner.ask("_sessions", Value::Null);
        let expected = if arguments.is_empty() { 1 } else { 3 };
        assert_eq!(open.as_array().unwrap().len(), expected);

        owner.sessions.agent().close();
        owner.until(other, SessionState::Ended);
        assert_eq!(owner.sessions.get(other).unwrap().failure(), None);
    }
}

#[test]
fn a_long_answer_in_small_pieces_is_one_entry_and_one_change() {
    let (mut owner, key) = connect(&[]);
    owner.sessions.take_changes();
    owner.run(key, "pieces 20000 word, ");
    assert_eq!(owner.lines(key), ["word, ".repeat(20000)]);
    let expected = [
        Change::Session(key),
        Change::Entry(key, 0),
        Change::Entry(key, 1),
    ];
    assert_eq!(owner.sessions.take_changes(), expected.into());
}
