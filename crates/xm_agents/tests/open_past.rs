//! The sessions that an agent keeps from before are opened again and renamed, with the fake agent
//! of `../fake_agent/`: a script says what it does while it opens one.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use xm_agents::{
    ActivityKind, AgentEvent, AgentSpec, Change, Content, EntryKind, Failure, MessageKind, News,
    PastSession, PastWork, SessionKey, SessionState, Sessions, Tool, ToolSet, Way,
};

const WAIT: Duration = Duration::from_secs(20);

/// Who owns the sessions, as a view does.
struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
    folder: PathBuf,
}

/// A session of before, with what the agent does when it is opened.
fn kept(id: &str, script: &str) -> Value {
    json!({"sessionId": id, "title": id.to_uppercase(), "script": script})
}

/// The fake agent, that keeps these and has listed them. The folder is of one test only.
fn listed(name: &str, mut kept: Value, arguments: &[&str]) -> Owner {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("open-past-{name}"));
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    for it in kept.as_array_mut().unwrap() {
        // The same folder, in the words of the agent.
        it["cwd"] = json!(folder.join(""));
    }
    let mut args = vec![format!("--kept={kept}"), "--list=everywhere".into()];
    args.extend(arguments.iter().map(ToString::to_string));
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args,
        cwd: folder.clone(),
        subagents: true,
        ..AgentSpec::default()
    };
    let (sender, news) = channel();
    let sessions = Sessions::start(&spec, move |news| {
        let _ = sender.send(news);
    });
    let mut owner = Owner {
        sessions: sessions.expect("the fake agent starts"),
        news,
        folder,
    };
    while !matches!(owner.receive(), Some(AgentEvent::Ready)) {}
    assert!(owner.sessions.list_past(&owner.folder.clone()));
    owner.until(|it| !it.past().is_asking());
    owner
}

fn update(kind: &str, mut said: Value) -> String {
    said["sessionUpdate"] = kind.into();
    format!("update {said}\n")
}

fn user(text: &str) -> String {
    let content = json!({"type": "text", "text": text});
    update("user_message_chunk", json!({"content": content}))
}

fn plan(text: &str) -> String {
    let entry = json!({"content": text, "priority": "high", "status": "completed"});
    update("plan", json!({"entries": [entry]}))
}

fn tool(id: &str, status: &str) -> String {
    let said = json!({"toolCallId": id, "title": id, "status": status});
    update("tool_call", said)
}

fn page(session: Option<&str>) -> String {
    let asked = json!({"mode": "url", "message": "m", "elicitationId": "e", "url": "https://a.b",
        "sessionId": session});
    format!("also-elicit {asked}\n")
}

/// The line of a script that says something in the session `id`, as of a child.
fn inside(id: &str, kind: &str, mut said: Value) -> String {
    said["sessionUpdate"] = kind.into();
    format!("in {id} {said}\n")
}

/// The line that says something of the child `id`.
fn child(id: &str, mut said: Value) -> String {
    said["sessionId"] = id.into();
    update("subagent_update", said)
}

impl Owner {
    fn receive(&mut self) -> Option<AgentEvent> {
        let news = self.news.recv_timeout(WAIT);
        self.sessions
            .receive(news.expect("the agent does something"))
    }

    fn until(&mut self, is_so: impl Fn(&Sessions) -> bool) {
        while !is_so(&self.sessions) {
            self.receive();
        }
    }

    fn until_state(&mut self, key: SessionKey, state: SessionState) {
        self.until(|it| it.get(key).unwrap().state() == state);
    }

    /// Until it has so many entries.
    fn until_said(&mut self, key: SessionKey, entries: usize) {
        self.until(|it| it.get(key).unwrap().conversation().entries().len() >= entries);
    }

    fn until_exit(&mut self) {
        while !matches!(self.receive(), Some(AgentEvent::Exited(_))) {}
    }

    fn past(&self, at: usize) -> PastSession {
        self.sessions.past().found()[at].clone()
    }

    fn open(&mut self, at: usize) -> SessionKey {
        let past = self.past(at);
        self.sessions.open_past(&past, Vec::new()).expect("it can")
    }

    /// Opens one, and waits until that is done.
    fn open_whole(&mut self, at: usize) -> SessionKey {
        let key = self.open(at);
        self.until_state(key, SessionState::Idle);
        key
    }

    fn prompt(&mut self, key: SessionKey, script: &str) -> bool {
        let content = vec![Content::Text(script.into())];
        self.sessions.prompt(key, content)
    }

    /// Does a script from its start to its end. What it adds to the conversation, after itself.
    fn run(&mut self, key: SessionKey, script: &str) -> Vec<String> {
        let before = self.lines(key).len();
        assert!(self.prompt(key, script));
        self.until_state(key, SessionState::Idle);
        self.lines(key).split_off(before + 1)
    }

    /// The conversation, a line for each entry.
    fn lines(&self, key: SessionKey) -> Vec<String> {
        let entries = self.sessions.get(key).unwrap().conversation().entries();
        let lines = entries.iter().map(|entry| match entry.kind() {
            EntryKind::Message(message) => {
                let text = message.content.iter().map(|it| match it {
                    Content::Text(text) => &**text,
                    _ => "?",
                });
                let who = match (message.kind, message.sent) {
                    (MessageKind::User, true) => "sent: ",
                    (MessageKind::User, false) => "user: ",
                    _ => "",
                };
                format!("{who}{}", text.collect::<String>())
            }
            EntryKind::ToolCall(call) => format!("{}: {:?}", call.title, call.status),
            EntryKind::Plan(items) => format!("plan: {}", items[0].content),
            EntryKind::SessionMessage(_) => "between".into(),
            EntryKind::Notice(it) => format!("notice: {}", it.title),
            EntryKind::Compaction(it) => format!("compaction: {:?}", it.status),
        });
        lines.collect()
    }

    /// What the agent answers to one of its own requests.
    fn ask(&self, method: &str) -> Value {
        let (sender, answer) = channel();
        let agent = self.sessions.agent();
        agent.request(method, Value::Null, move |result| {
            let _ = sender.send(result);
        });
        answer.recv_timeout(WAIT).unwrap().unwrap()
    }

    fn told(&self) -> Value {
        self.ask("_told")
    }
}

#[test]
fn a_loaded_session_has_what_was_said_and_goes_on() {
    let script = [
        user("first"),
        plan("one"),
        tool("done", "completed"),
        "say yes\n".into(),
        user("second"),
        plan("two"),
        "say then\n".into(),
        plan("three"),
        tool("left", "in_progress"),
        format!(
            "also {}\n",
            json!({"toolCallId": "asked", "title": "asked"})
        ),
        page(None),
        "hold".into(),
    ];
    let options = json!({"modes": {"currentModeId": "ask", "availableModes":
        [{"id": "ask", "name": "Ask"}, {"id": "code", "name": "Code"}]}});
    let all = json!([kept("a", &script.concat()), kept("b", "go 1")]);
    let mut owner = listed("loads", all, &[&format!("--options={options}")]);
    owner.sessions.take_changes();
    let key = owner.open(0);
    assert_eq!(owner.sessions.take_changes(), [Change::Session(key)].into());
    let session = owner.sessions.get(key).unwrap();
    assert_eq!(
        (session.title(), session.folder()),
        (Some("A"), &*owner.folder)
    );
    // It is open already.
    let past = owner.past(0);
    let again = owner.sessions.open_past(&past, Vec::new());
    assert_eq!(
        (again, owner.sessions.opened(&past)),
        (Some(key), Some(key))
    );
    assert_eq!(owner.told(), json!(["load a"]));

    // It holds: nothing of it asks the user, or takes anything from them.
    let cancelled = r#"{"outcome":{"outcome":"cancelled"}}{"action":"cancel"}"#;
    while owner.lines(key).last().is_none_or(|it| it != cancelled) {
        owner.receive();
        let session = owner.sessions.get(key).unwrap();
        assert!(session.is_loading() && session.waiting() == 0);
        assert!(session.state() == SessionState::Starting && !session.can_stop());
    }
    assert!(!owner.prompt(key, "x"));
    owner.sessions.cancel_with_children(key);
    assert_eq!(owner.told(), json!(["load a"]));

    owner.sessions.take_changes();
    let other = owner.open(1);
    owner.until_state(key, SessionState::Idle);
    let changes = owner.sessions.take_changes();
    assert!(changes.contains(&Change::Session(key)) && changes.contains(&Change::Entry(key, 7)));
    let mut expected = vec![
        "user: first",
        "plan: one",
        "done: Completed",
        "yes",
        "user: second",
        "plan: three",
        "then",
        "left: Cancelled",
        "asked: Cancelled",
        cancelled,
    ];
    assert_eq!(owner.lines(key), expected);
    let session = owner.sessions.get(key).unwrap();
    assert!(!session.is_loading() && !session.lacks_history());
    assert!(session.last_answer().is_none() && !owner.sessions.is_busy(key));
    assert_eq!(session.options().iter().count(), 1);
    // The agent is told of the folder in the words of the user.
    owner.until_state(other, SessionState::Idle);
    let asked = |id| json!({"cwd": owner.folder, "mcpServers": [], "sessionId": id});
    assert_eq!(owner.ask("_sessions"), json!([asked("a"), asked("b")]));

    // What the agent says the user said is no turn now.
    let script = plan("four") + &user("also") + &plan("five") + "say more";
    assert!(owner.prompt(key, &script));
    owner.until_state(key, SessionState::Idle);
    let sent = format!("sent: {script}");
    expected.extend([&*sent, "plan: five", "user: also", "more"]);
    assert_eq!(owner.lines(key), expected);
}

#[test]
fn an_agent_that_can_only_resume_goes_on_without_the_conversation() {
    let mut owner = listed("resumes", json!([kept("a", "")]), &["--resume"]);
    let key = owner.open_whole(0);
    let session = owner.sessions.get(key).unwrap();
    assert!(session.lacks_history() && session.conversation().entries().is_empty());
    assert_eq!(owner.told(), json!(["resume a"]));
    assert_eq!(owner.run(key, "say here"), ["here"]);
    // What it says then of the user is no turn.
    let script = plan("one") + &user("x") + &plan("two");
    assert_eq!(owner.run(key, &script), ["plan: two", "user: x"]);

    let mut owner = listed("resumes", json!([kept("a", "")]), &["--no-past"]);
    let past = owner.past(0);
    assert_eq!(owner.sessions.open_past(&past, Vec::new()), None);
    assert!(!owner.sessions.rename_past(&past, "B"));
    assert_eq!(owner.sessions.iter().count(), 0);
}

#[test]
fn a_session_that_cannot_be_loaded_whole_says_why_and_can_be_tried_again() {
    let script = [
        "say half\n",
        &tool("t", "pending"),
        &child("c", json!({})),
        &inside("c", "tool_call", json!({"toolCallId": "t", "title": "t"})),
        "fail no more",
    ];
    for arguments in [&[][..], &["--resume"]] {
        let mut owner = listed("fails", json!([kept("a", &script.concat())]), arguments);
        let first = owner.open(0);
        owner.until_state(first, SessionState::Failed);
        let session = owner.sessions.get(first).unwrap();
        assert!(!session.is_loading());
        let failure = session.failure();
        assert!(matches!(failure, Some(Failure::Refused(error)) if error.message == "no more"));
        assert_eq!(owner.lines(first), ["half", "t: Cancelled"]);
        // What was under it is over too.
        let (its, session) = owner.sessions.children(first).next().unwrap();
        assert_eq!(session.activity().kind, ActivityKind::Ended);
        assert_eq!(owner.lines(its), ["t: Cancelled"]);
        let past = owner.past(0);
        assert_eq!(owner.sessions.opened(&past), None);

        let second = owner.open(0);
        assert_ne!(first, second);
        owner.until(|it| it.children(second).next().is_some());
        // Closing the first takes nothing of the second away.
        assert!(owner.sessions.close(first).is_some());
        assert_eq!(owner.sessions.opened(&past), Some(second));
        owner.until_state(second, SessionState::Failed);
        let (its, _) = owner.sessions.children(second).next().unwrap();
        assert_eq!(owner.lines(its), ["t: Cancelled"]);
    }
}

#[test]
fn an_agent_that_ends_or_never_answers_leaves_what_was_said() {
    let mut owner = listed("ends", json!([kept("a", "say x\nexit")]), &[]);
    let key = owner.open(0);
    owner.until_exit();
    let session = owner.sessions.get(key).unwrap();
    assert!(session.state() == SessionState::Failed && !session.is_loading());
    assert_eq!(owner.lines(key), ["x"]);
    let past = owner.past(0);
    assert_eq!(owner.sessions.open_past(&past, Vec::new()), None);
    assert!(!owner.sessions.rename_past(&past, "B"));

    // Told to end meanwhile, it has not failed.
    let all = json!([kept("a", "say x\nhold")]);
    let mut owner = listed("ends", all.clone(), &[]);
    let key = owner.open(0);
    owner.until_said(key, 1);
    owner.sessions.agent().close();
    owner.until(|it| it.get(key).unwrap().state() != SessionState::Starting);
    assert_eq!(
        owner.sessions.get(key).unwrap().state(),
        SessionState::Ended
    );

    // Nobody waits for it: it is closed, with what it has.
    let mut owner = listed("ends", all, &[]);
    let key = owner.open(0);
    owner.until_said(key, 1);
    assert!(owner.sessions.get(key).unwrap().is_loading());
    let closed = owner.sessions.close(key).unwrap();
    assert!(closed.state() == SessionState::Ended && !closed.is_loading());
    assert_eq!(closed.conversation().entries().len(), 1);
    assert_eq!(owner.told(), json!(["load a", "give up a", "close a"]));
}

#[test]
fn one_that_is_closed_and_opened_again_has_nothing_of_the_first_time() {
    // It goes on for a while when it is told to stop, also after it has answered that.
    let slow = "stubborn\nsay one\nhold\npieces 1000 late\nanswer\nsay later\n";
    let asks = format!("also {}\n", json!({"toolCallId": "t", "title": "t"}));
    let all = json!([kept("a", &(slow.to_owned() + &asks)), kept("b", "")]);
    for arguments in [&[][..], &["--no-close"]] {
        let mut owner = listed("again", all.clone(), arguments);
        let first = owner.open(0);
        owner.until_said(first, 1);
        assert!(owner.sessions.close(first).is_some());
        let second = owner.open(0);
        assert_ne!(first, second);
        // Not before the first is over.
        let leaves = if arguments.is_empty() {
            "close a"
        } else {
            "cancel a"
        };
        assert_eq!(owner.told(), json!(["load a", "give up a", leaves]));
        while owner.lines(second).is_empty() {
            owner.receive();
        }
        if arguments.is_empty() {
            assert_eq!(owner.lines(second), ["one"]);
        }
        let told = json!(["load a", "give up a", leaves, "load a"]);
        assert_eq!(owner.told(), told);

        // Two times more at once: one that was not asked for yet has nothing to be told.
        owner.sessions.close(second);
        let third = owner.open(0);
        owner.sessions.close(third);
        let told = json!(["load a", "give up a", leaves, "load a", "give up a", leaves]);
        assert_eq!(owner.told(), told);
        let past = owner.past(0);
        assert_eq!(owner.sessions.opened(&past), None);
        let other = owner.open_whole(1);
        assert!(owner.lines(other).is_empty());
    }
}

#[test]
fn what_a_prompt_still_says_after_closing_is_not_of_the_one_opened_again() {
    let script = "stubborn\nsay x\nhold\npieces 1000 late\nanswer\nsay later";
    for arguments in [&[][..], &["--no-close"]] {
        let mut owner = listed("closed", json!([kept("a", "say old")]), arguments);
        // Nothing more is to come of one that did nothing.
        let idle = owner.open_whole(0);
        owner.sessions.close(idle);
        let first = owner.open_whole(0);
        assert!(owner.prompt(first, script));
        owner.until_said(first, 3);
        assert!(owner.sessions.close(first).is_some());
        let second = owner.open_whole(0);
        // Without a way to close it, that it answers is all that is known of its end.
        let said = owner.lines(second).concat();
        assert_eq!(said.replace("later", ""), "old");
        assert!(!arguments.is_empty() || said == "old", "{said}");
    }
}

#[test]
fn one_that_is_being_deleted_or_is_a_subagent_is_not_opened() {
    let script = child("c", json!({})) + &child("s0", json!({}));
    let all = json!([
        kept("a", &script),
        kept("b", ""),
        kept("c", ""),
        kept("s0", "")
    ]);
    let mut owner = listed("not", all, &[]);
    let (b, c, s0) = (owner.past(1), owner.past(2), owner.past(3));
    assert!(owner.sessions.delete_past(&b));
    assert_eq!(owner.sessions.open_past(&b, Vec::new()), None);
    let key = owner.open_whole(0);
    assert!(!owner.sessions.delete_past(&owner.past(0)), "it is open");
    assert_eq!(owner.sessions.open_past(&c, Vec::new()), None);
    // Nor one that made room for others: the first of them, that was silent for longest.
    let many = (0..999).map(|it| child(&format!("n{it}"), json!({"state": {"state": "idle"}})));
    owner.run(key, &many.collect::<String>());
    assert_eq!(owner.sessions.get(key).unwrap().children_let_go(), 1);
    assert_eq!(owner.sessions.opened(&c), None);
    assert!(owner.sessions.opened(&s0).is_some());
    assert_eq!(owner.sessions.open_past(&c, Vec::new()), None);
    assert_eq!(owner.sessions.iter().count(), 1);
}

#[test]
fn what_was_said_of_a_subagent_before_is_not_what_it_does_now() {
    let was = |state: &str| {
        json!({"title": "Kid", "capabilities": {"cancel": {}},
            "state": {"state": state, "stopReason": "cancelled"}})
    };
    let entry = |text: &str| json!([{"content": text, "status": "completed"}]);
    let modes = json!({"configOptions": [{"id": "m", "name": "M", "type": "select",
        "currentValue": "x", "options": [{"value": "x", "name": "X"}]}]});
    let script = [
        child("c", was("running")),
        inside("c", "plan", json!({"entries": entry("one")})),
        child("c", was("idle")),
        child("c", was("running")),
        inside("c", "plan", json!({"entries": entry("two")})),
        inside("c", "session_info_update", json!({"title": "Other"})),
        inside("c", "config_option_update", modes),
        inside("c", "tool_call", json!({"toolCallId": "t", "title": "t"})),
        update(
            "session_message",
            json!({"messageId": "m", "senderSessionId": "a", "recipientSessionId": "c"}),
        ),
        format!(
            "also {}\n",
            json!({"toolCallId": "q", "title": "q", "sessionId": "c"})
        ),
        page(Some("c")),
        "hold".into(),
    ];
    let all = json!([kept("a", &script.concat()), kept("b", "go 1")]);
    let mut owner = listed("child", all, &[]);
    let key = owner.open(0);
    // The agent says both answers in its own session.
    owner.until(|it| {
        let said = it.get(key).unwrap().conversation().entries().last();
        said.is_some_and(|it| format!("{it:?}").contains("action"))
    });
    let (its, session) = owner.sessions.children(key).next().unwrap();
    let conversation = owner.sessions.get(key).unwrap().conversation();
    let EntryKind::SessionMessage(message) = conversation.entries()[0].kind() else {
        panic!("not a message between sessions");
    };
    assert_eq!(owner.sessions.way_of(key, message), Way::To(Some(its)));
    assert!(session.waiting() == 0 && !session.can_stop());
    assert_eq!(session.activity().kind, ActivityKind::Unknown);
    assert_eq!(
        (session.title(), session.child().unwrap().title()),
        (None, Some("Kid"))
    );
    assert_eq!(session.options().iter().count(), 0);
    owner.sessions.cancel_with_children(key);
    assert_eq!(owner.told(), json!(["load a"]));

    owner.open(1);
    owner.until_state(key, SessionState::Idle);
    let expected = ["plan: one", "plan: two", "t: Cancelled", "q: Cancelled"];
    assert_eq!(owner.lines(its), expected);
    assert!(!owner.sessions.is_busy(key));
    let is_history = |owner: &Owner| {
        let session = owner.sessions.get(its).unwrap();
        session.child().unwrap().is_history()
    };
    assert!(is_history(&owner));
    // What is said now counts.
    owner.run(key, &child("c", was("running")));
    let session = owner.sessions.get(its).unwrap();
    assert_eq!(session.activity().kind, ActivityKind::Running);
    assert!(session.can_stop() && owner.sessions.is_busy(key));
    assert!(!is_history(&owner));
}

#[test]
fn subagents_of_before_make_room_for_those_of_now() {
    let all = |from: usize| -> String {
        let some = (from..from + 1001).map(|it| child(&format!("c{it}"), json!({})));
        some.collect()
    };
    let mut owner = listed("many", json!([kept("a", &all(0))]), &[]);
    let key = owner.open_whole(0);
    let session = owner.sessions.get(key).unwrap();
    assert!(!session.leaves_out_children());
    assert_eq!(session.children_let_go(), 1);
    // Those that the agent says something of now stay, as nobody knows what they do.
    owner.run(key, &(child("c5", json!({})) + &all(2000)));
    let session = owner.sessions.get(key).unwrap();
    assert!(session.leaves_out_children());
    assert_eq!(session.children_let_go(), 1000);
}

#[test]
fn no_tool_is_used_while_a_session_is_opened() {
    let tool = Tool {
        name: "look".into(),
        title: "Look".into(),
        description: "Looks.".into(),
        input: json!({"type": "object"}),
        only_reads: true,
    };
    let set = ToolSet {
        name: "look".into(),
        tools: vec![tool],
    };
    let mut owner = listed("tools", json!([kept("a", "use look")]), &["--tools"]);
    let past = owner.past(0);
    let key = owner.sessions.open_past(&past, vec![set]).unwrap();
    owner.until_state(key, SessionState::Idle);
    assert!(owner.sessions.take_tool_requests().is_empty());
    assert!(owner.lines(key)[0].contains("not open yet"));
    assert!(owner.prompt(key, "use look"));
    while owner.sessions.take_tool_requests().is_empty() {
        owner.receive();
    }
}

#[test]
fn a_session_is_called_what_the_agent_says() {
    let said = |said: Value| update("session_info_update", said);
    let script = said(json!({"title": "Then", "updatedAt": "2026-12-27T10:00:00Z"}));
    let all = json!([kept("a", &script), kept("b", "")]);
    let mut owner = listed("names", all.clone(), &[]);
    let key = owner.open_whole(0);
    let (a, b) = (owner.past(0), owner.past(1));
    let titles = |owner: &Owner| {
        let session = owner.sessions.get(key).unwrap().title();
        [owner.past(0).title(), session].map(|it| it.map(str::to_owned))
    };
    let both = |title: &str| [Some(title.to_owned()), Some(title.to_owned())];
    assert_eq!(titles(&owner), both("Then"));
    assert_eq!(a.updated().unwrap().to_string(), "2026-12-27T10:00:00Z");
    // What is not said stays, and what is null goes.
    owner.run(key, &said(json!({"title": "Then"})));
    assert!(owner.past(0).updated().is_some());
    owner.sessions.take_changes();
    owner.run(key, &said(json!({"updatedAt": null})));
    assert_eq!(owner.past(0).updated(), None);
    assert!(owner.sessions.take_changes().contains(&Change::Past));
    assert_eq!(titles(&owner), both("Then"));
    owner.run(key, &said(json!({"title": null})));
    assert!(owner.sessions.take_changes().contains(&Change::Past));
    assert_eq!(titles(&owner), [None, None]);

    owner.sessions.take_changes();
    assert!(owner.sessions.rename_past(&a, "  New "));
    assert_eq!(owner.sessions.past().work(&a), Some(&PastWork::Renaming));
    assert!(!owner.sessions.rename_past(&a, "Other"), "one at a time");
    owner.until(|it| it.past().work(&a).is_none());
    assert_eq!(titles(&owner), both("New"));
    let changes = [Change::Session(key), Change::Past];
    assert_eq!(owner.sessions.take_changes(), changes.into());
    // One that the agent refuses stays as it was, and is there still.
    assert!(owner.sessions.rename_past(&a, " "));
    owner.sessions.take_changes();
    owner.until(|it| matches!(it.past().work(&a), Some(PastWork::NotRenamed(_))));
    assert_eq!(owner.sessions.take_changes(), [Change::Past].into());
    assert_eq!(titles(&owner), both("New"));
    // As is one that the agent does not have any more: only deleting it makes it go.
    assert!(owner.sessions.delete_past(&b));
    owner.until(|it| it.past().work(&b).is_none());
    assert!(owner.sessions.rename_past(&b, "B"));
    owner.until(|it| it.past().work(&b) != Some(&PastWork::Renaming));
    let failed = owner.sessions.past().work(&b);
    assert!(matches!(
        failed,
        Some(PastWork::NotRenamed(Failure::Refused(_)))
    ));
    assert!(owner.sessions.past().found().len() == 1);

    // It is known also in a new list that one is being renamed.
    assert!(owner.sessions.rename_past(&a, "Last"));
    assert!(owner.sessions.list_past(&owner.folder.clone()));
    assert_eq!(owner.sessions.past().work(&a), Some(&PastWork::Renaming));
    owner.until(|it| it.past().work(&a).is_none() && !it.past().is_asking());
    assert_eq!(titles(&owner), both("Last"));
}

#[test]
fn a_hundred_thousand_pieces_do_not_hold_who_draws() {
    let script = user("x") + "pieces 100000 word, ";
    let mut owner = listed("long", json!([kept("a", &script)]), &[]);
    owner.sessions.take_changes();
    let key = owner.open(0);
    let mut longest = Duration::ZERO;
    while owner.sessions.get(key).unwrap().is_loading() {
        let news = owner.news.recv_timeout(WAIT).unwrap();
        let started = Instant::now();
        owner.sessions.receive(news);
        longest = longest.max(started.elapsed());
    }
    let session = owner.sessions.get(key).unwrap();
    assert!(!session.conversation().is_full());
    assert_eq!(owner.lines(key)[1].len(), 600_000);
    // Each is short, and all are drawn once.
    assert!(longest < Duration::from_millis(500), "{longest:?}");
    let expected = [
        Change::Session(key),
        Change::Entry(key, 0),
        Change::Entry(key, 1),
    ];
    assert_eq!(owner.sessions.take_changes(), expected.into());
}

#[test]
fn what_is_said_before_a_resumed_session_is_open_is_of_now() {
    let can = json!({"capabilities": {"cancel": {}}, "state": {"state": "running"}});
    let script = [
        child("c", can),
        inside("c", "tool_call", json!({"toolCallId": "t", "title": "t"})),
        format!(
            "also {}\n",
            json!({"toolCallId": "q", "title": "q", "sessionId": "c",
                "options": [{"optionId": "y", "name": "Yes", "kind": "allow_once"}]})
        ),
        "hold".into(),
    ];
    let all = json!([kept("a", &script.concat()), kept("b", "go 1")]);
    let mut owner = listed("resumed-child", all, &["--resume"]);
    let key = owner.open(0);
    owner.until(|it| {
        let its = it.children(key).next();
        its.is_some_and(|(_, it)| it.conversation().entries().len() == 2)
    });
    let (its, _) = owner.sessions.children(key).next().unwrap();
    // It is not told to stop before the agent has opened what it is under.
    owner.sessions.cancel_with_children(its);
    owner.sessions.cancel(its);
    assert!(!owner.sessions.get(its).unwrap().was_stopped());
    assert_eq!(owner.told(), json!(["resume a"]));
    let other = owner.open(1);
    owner.until_state(other, SessionState::Idle);
    owner.until_state(key, SessionState::Idle);
    let session = owner.sessions.get(its).unwrap();
    assert_eq!(owner.lines(its), ["t: Pending", "q: Pending"]);
    assert_eq!(session.waiting(), 1);
    assert!(session.can_stop() && owner.sessions.is_busy(key));
    owner.sessions.cancel_with_children(key);
    assert_eq!(
        owner.told(),
        json!(["resume a", "resume b", "cancel a", "cancel c"])
    );
}

#[test]
fn what_the_agent_does_by_itself_after_opening_one_can_be_stopped() {
    let modes = json!([{"id": "m", "name": "M", "type": "select", "currentValue": "x",
        "options": [{"value": "x", "name": "X"}, {"value": "y", "name": "Y"}]}]);
    let modes = update("config_option_update", json!({"configOptions": modes}));
    let script = child("c", json!({})) + &modes + "say old\nhold\n";
    let all = json!([kept("a", &script), kept("b", "go 1")]);
    let mut owner = listed("by-itself", all, &[]);
    let key = owner.open(0);
    owner.until_said(key, 1);
    let session = owner.sessions.get(key).unwrap();
    assert!(!session.may_go_on());
    // Nor is another value asked for before it is open.
    let mode = session.options().iter().next().unwrap().id.clone();
    assert!(!owner.sessions.set_option(key, &mode, "y"));
    let session = owner.sessions.get(key).unwrap();
    assert!(session.options().asked(&mode).is_none());
    let other = owner.open(1);
    owner.until_state(key, SessionState::Idle);
    owner.until_state(other, SessionState::Idle);
    assert!(!owner.sessions.get(key).unwrap().may_go_on());
    // As when a subagent that worked all the time comes back to it.
    owner.run(
        other,
        &inside(
            "a",
            "agent_message_chunk",
            json!({"content": {"type": "text", "text": "new"}}),
        ),
    );
    assert_eq!(owner.lines(key).concat(), "oldnew");
    assert!(owner.sessions.get(key).unwrap().may_go_on());
}
