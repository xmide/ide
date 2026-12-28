//! The sessions that an agent makes for its subagents, with the fake agent of `../fake_agent/`: a
//! prompt says what it tells of them.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use xm_agents::{
    ActivityKind, AgentEvent, AgentSpec, Change, Content, ElicitationAnswer, EntryKind, Failure,
    News, SessionKey, SessionState, Sessions, StopReason, Tool, ToolContent, ToolRequest, ToolSet,
    Way, Work,
};

const WAIT: Duration = Duration::from_secs(20);

/// Who owns the sessions, as a view does.
struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
    /// What was not about a session.
    events: Vec<AgentEvent>,
}

/// The folder of one test: two that share one could be taken for one another.
fn folder(name: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("children-{name}"));
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

fn start(name: &str, arguments: &[&str], subagents: bool) -> Owner {
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args: arguments.iter().map(ToString::to_string).collect(),
        cwd: folder(name),
        subagents,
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

/// The fake agent, told that its subagents are followed, with a session that is ready: `fake-1`.
fn connect(name: &str, arguments: &[&str]) -> (Owner, SessionKey) {
    let mut owner = start(name, arguments, true);
    let key = owner.sessions.create(&folder(name));
    owner.until_idle(key);
    (owner, key)
}

/// The line of a script that says something of the child `id` in the session `parent`.
fn told_in(parent: &str, id: &str, mut said: Value) -> String {
    said["sessionUpdate"] = "subagent_update".into();
    said["sessionId"] = id.into();
    format!("in {parent} {said}\n")
}

/// The same, in the session that is prompted.
fn told(id: &str, said: Value) -> String {
    told_in("fake-1", id, said)
}

/// What a child says that it does.
fn work(id: &str, state: &str) -> String {
    told(id, json!({"state": {"state": state}}))
}

fn says(id: &str, text: &str) -> String {
    let content = json!({"type": "text", "text": text});
    let said = json!({"sessionUpdate": "agent_message_chunk", "content": content});
    format!("in {id} {said}\n")
}

fn asks(id: &str) -> String {
    format!(
        "also {}\n",
        json!({"sessionId": id, "toolCallId": "1", "title": id})
    )
}

fn stoppable() -> Value {
    json!({"title": "Tester", "capabilities": {"cancel": {}}, "state": {"state": "running"}})
}

impl Owner {
    fn receive(&mut self) {
        let news = self.news.recv_timeout(WAIT);
        let news = news.expect("the agent does something");
        self.events.extend(self.sessions.receive(news));
    }

    /// Until its prompt is answered: all that the script said before is here then.
    fn until_idle(&mut self, key: SessionKey) {
        while self.sessions.get(key).unwrap().state() != SessionState::Idle {
            self.receive();
        }
    }

    fn prompt(&mut self, key: SessionKey, script: &str) {
        let content = vec![Content::Text(script.into())];
        assert!(self.sessions.prompt(key, content), "not taken");
    }

    fn run(&mut self, key: SessionKey, script: &str) {
        self.prompt(key, script);
        self.until_idle(key);
    }

    /// The keys of the children of a session.
    fn children(&self, key: SessionKey) -> Vec<SessionKey> {
        self.sessions.children(key).map(|(key, _)| key).collect()
    }

    fn titles(&self, key: SessionKey) -> Vec<Option<&str>> {
        let children = self.sessions.children(key);
        children
            .map(|(_, it)| it.child().unwrap().title())
            .collect()
    }

    fn activity(&self, key: SessionKey) -> (ActivityKind, bool) {
        let activity = self.sessions.get(key).unwrap().activity();
        (activity.kind, activity.is_said)
    }

    fn waiting(&self, key: SessionKey) -> usize {
        self.sessions.get(key).unwrap().waiting()
    }

    /// The conversation, a line for each entry but the prompts.
    fn lines(&self, key: SessionKey) -> Vec<String> {
        let entries = self.sessions.get(key).unwrap().conversation().entries();
        let lines = entries.iter().filter_map(|entry| match entry.kind() {
            EntryKind::Message(message) if message.sent => None,
            EntryKind::Message(message) => match &message.content[..] {
                [Content::Text(text)] => Some(text.clone()),
                other => panic!("{other:?}"),
            },
            EntryKind::ToolCall(call) => Some(format!("{}: {:?}", call.title, call.status)),
            EntryKind::SessionMessage(message) => {
                let name = |key: Option<SessionKey>| match key.map(|it| self.sessions.get(it)) {
                    Some(other) => match other.unwrap().child() {
                        Some(child) => child.title().unwrap_or("untitled").to_owned(),
                        None => "root".into(),
                    },
                    None => "?".into(),
                };
                let way = match self.sessions.way_of(key, message) {
                    Way::To(other) => format!("to {}", name(other)),
                    Way::From(other) => format!("from {}", name(other)),
                    Way::Unknown => "between".into(),
                };
                let texts = message.content.iter().map(|it| match it {
                    Content::Text(text) => &**text,
                    other => panic!("{other:?}"),
                });
                Some(format!("{way}: {}", texts.collect::<String>()))
            }
            EntryKind::Notice(it) => Some(format!("notice: {}", it.title)),
            EntryKind::Compaction(it) => Some(format!("compaction: {:?}", it.status)),
            EntryKind::Plan(_) => Some("plan".into()),
        });
        lines.collect()
    }

    /// What the agent answers to one of its own requests.
    fn ask(&self, method: &str, params: Value) -> Value {
        let (sender, answer) = channel();
        let agent = self.sessions.agent();
        agent.request(method, params, move |result| {
            let _ = sender.send(result);
        });
        answer.recv_timeout(WAIT).unwrap().unwrap()
    }

    /// What the agent was told to cancel and to close.
    fn told(&self) -> Value {
        self.ask("_told", Value::Null)
    }

    /// What is answered to a request that the agent sends.
    fn answer_to(&mut self, method: &str, params: Value) -> Value {
        self.ask("_ask", json!({"method": method, "params": params}));
        loop {
            match self.events.pop() {
                Some(AgentEvent::Notification { method, params }) if method == "_answer" => {
                    return params;
                }
                _ => self.receive(),
            }
        }
    }
}

const CANCELLED: &str = "cancelled";

/// How the outcomes of permission requests are told, in order.
fn outcomes(owner: &Owner) -> Vec<String> {
    let outcomes = owner.ask("_outcomes", Value::Null);
    let outcomes = outcomes.as_array().unwrap().iter().map(|it| {
        let outcome = &it["outcome"];
        let said = outcome["optionId"].as_str().or(outcome["outcome"].as_str());
        said.or(it["action"].as_str()).unwrap().to_owned()
    });
    outcomes.collect()
}

#[test]
fn an_agent_is_told_that_subagents_are_followed_only_by_who_does() {
    let script = told("b", stoppable()) + &says("b", "x");
    for (name, subagents, expected) in [("told", true, json!({})), ("untold", false, Value::Null)] {
        let mut owner = start(name, &[], subagents);
        let key = owner.sessions.create(&folder(name));
        owner.until_idle(key);
        let greeting = &owner.ask("_start", Value::Null)["greeting"];
        assert_eq!(greeting["clientCapabilities"]["subagents"], expected);
        // One that tells of them all the same is not heard: nobody would answer them.
        owner.run(key, &script);
        assert_eq!(owner.children(key).len(), usize::from(subagents));
        assert_eq!(owner.sessions.is_busy(key), subagents);
        let asked = json!({"sessionId": "b", "toolCall": {"toolCallId": "1"}, "options": []});
        let answer = owner.answer_to("session/request_permission", asked);
        assert_eq!(answer["error"].is_null(), subagents, "{answer}");
    }
}

#[test]
fn children_are_under_who_started_them_with_the_names_the_agent_gives() {
    let (mut owner, key) = connect("tree", &[]);
    owner.sessions.take_changes();
    let script = [
        told(
            "b",
            json!({"title": "Tester", "description": "Runs the tests"}),
        ),
        told("c", json!({"title": "Tester"})),
        told_in("b", "d", json!({})),
        told_in("d", "e", json!({"title": "Deep"})),
        told("f", Value::Object(Default::default())),
    ];
    owner.run(key, &script.concat());
    let children = owner.children(key);
    assert_eq!(owner.titles(key), [Some("Tester"), Some("Tester"), None]);
    let [b, c, f] = children[..] else { panic!() };
    let [d] = owner.children(b)[..] else { panic!() };
    let [e] = owner.children(d)[..] else { panic!() };
    assert_eq!(owner.sessions.descendants(key), [b, c, d, e, f].into());
    assert_eq!(owner.sessions.descendants(b), [d, e].into());
    assert_eq!(owner.sessions.descendants(e), [].into());
    let child = |owner: &Owner, key| {
        let child = owner.sessions.get(key).unwrap().child().unwrap();
        (child.parent(), child.description().map(str::to_owned))
    };
    assert_eq!(child(&owner, b), (key, Some("Runs the tests".into())));
    assert_eq!(child(&owner, e), (d, None));
    // Those that were asked for are told apart from them.
    let asked_for: Vec<_> = owner.sessions.iter().map(|(key, _)| key).collect();
    assert_eq!(asked_for, [key]);
    assert!(owner.sessions.get(key).unwrap().child().is_none());

    // A session is drawn again with what is under it, and nothing beside it.
    owner.sessions.take_changes();
    let news = json!({"sessionId": "d", "update": {"sessionUpdate": "subagent_update",
        "sessionId": "e", "title": "Deeper"}});
    owner.ask("_tell", json!({"method": "session/update", "params": news}));
    while owner.titles(d) != [Some("Deeper")] {
        owner.receive();
    }
    let expected = [key, b, d, e].map(Change::Session);
    assert_eq!(owner.sessions.take_changes(), expected.into());
}

#[test]
fn what_is_said_of_a_child_changes_only_what_it_names() {
    let (mut owner, key) = connect("patch", &[]);
    owner.run(key, &told("b", stoppable()));
    let [b] = owner.children(key)[..] else {
        panic!()
    };
    let now = |owner: &Owner| {
        let session = owner.sessions.get(b).unwrap();
        let child = session.child().unwrap();
        (
            child.title().map(str::to_owned),
            session.can_stop(),
            child.is_cut(),
        )
    };
    // As it is, also when it has signs that are not seen: it is for who draws it to say so.
    let title = "Te\u{202e}st\u{200b}er";
    for (said, expected) in [
        (json!({"description": "x"}), (Some("Tester"), true, false)),
        (
            json!({"title": title, "capabilities": {}}),
            (Some(title), false, false),
        ),
        (
            json!({"title": 3, "capabilities": {"cancel": null}}),
            (Some(title), false, false),
        ),
        (
            json!({"title": " ", "capabilities": {"cancel": {}}}),
            (None, true, false),
        ),
        (
            json!({"title": "x", "capabilities": null}),
            (Some("x"), false, false),
        ),
        (json!({"title": null}), (None, false, false)),
    ] {
        owner.run(key, &told("b", said.clone()));
        let expected = (expected.0.map(str::to_owned), expected.1, expected.2);
        assert_eq!(now(&owner), expected, "{said}");
    }
    // One that is very long is cut where a letter ends, and it is said.
    let long = "\u{e9}".repeat(100_000);
    owner.run(key, &told("b", json!({"title": format!("x{long}")})));
    let (title, _, is_cut) = now(&owner);
    assert_eq!((title.unwrap().len(), is_cut), (999, true));
    owner.run(key, &told("b", json!({"title": "x"})));
    assert!(!now(&owner).2);
    owner.run(key, &told("b", json!({"description": long})));
    assert!(now(&owner).2);
}

#[test]
fn a_child_works_in_the_folder_of_its_parent_unless_it_has_its_own() {
    let (mut owner, key) = connect("folders", &[]);
    let script = told("b", json!({})) + &told_in("b", "c", json!({}));
    owner.run(key, &script);
    let keys: Vec<_> = owner.sessions.descendants(key).into_iter().collect();
    let project = folder("folders").to_str().unwrap().to_owned();
    let folders = |owner: &Owner| {
        let folders = keys
            .iter()
            .map(|key| owner.sessions.get(*key).unwrap().folder());
        folders
            .map(|it| it.to_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let cwd = |parent, id, cwd: Value| told_in(parent, id, json!({"cwd": cwd}));
    for (script, b, c) in [
        ("say x".into(), &*project, &*project),
        (cwd("fake-1", "b", "/one".into()), "/one", "/one"),
        (cwd("b", "c", "/two".into()), "/one", "/two"),
        (cwd("fake-1", "b", "not/whole".into()), "/one", "/two"),
        (
            cwd("fake-1", "b", format!("/{}", "x".repeat(9000)).into()),
            "/one",
            "/two",
        ),
        (cwd("b", "c", Value::Null), "/one", "/one"),
        (cwd("fake-1", "b", Value::Null), &project, &project),
    ] {
        owner.run(key, &script);
        assert_eq!(folders(&owner), [b, c], "{script}");
    }
}

#[test]
fn a_session_is_busy_while_a_child_works_and_what_is_not_known_is_not_guessed() {
    use ActivityKind::{Idle, Running, Unknown, Waiting};
    let (mut owner, key) = connect("states", &[]);
    owner.run(key, &told("b", json!({"title": "Tester"})));
    let [b] = owner.children(key)[..] else {
        panic!()
    };
    assert_eq!(owner.activity(b), (Unknown, false));
    assert_eq!(owner.activity(key), (Idle, false));
    assert!(!owner.sessions.is_busy(key));
    let state = |state: Value| told("b", json!({"state": state}));
    let ended = |reason: &str| state(json!({"state": "idle", "stopReason": reason}));
    for (script, expected, work, answer) in [
        (
            work("b", "running"),
            (Running, true),
            Some(Work::Running),
            None,
        ),
        (
            work("b", "unknown"),
            (Unknown, true),
            Some(Work::Unknown),
            None,
        ),
        (
            work("b", "running"),
            (Running, true),
            Some(Work::Running),
            None,
        ),
        // Something else is said of it.
        (
            told("b", json!({"title": "x"})),
            (Running, true),
            Some(Work::Running),
            None,
        ),
        (
            work("b", "requires_action"),
            (Waiting, true),
            Some(Work::NeedsUser),
            None,
        ),
        (work("b", "idle"), (Idle, true), Some(Work::Idle), None),
        (
            ended("end_turn"),
            (Idle, true),
            Some(Work::Idle),
            Some(Ok(StopReason::EndTurn)),
        ),
        (
            work("b", "unknown"),
            (Unknown, true),
            Some(Work::Unknown),
            None,
        ),
        (
            work("b", "_new"),
            (Unknown, false),
            Some(Work::Other("_new".into())),
            None,
        ),
        (
            ended("refusal"),
            (Idle, true),
            Some(Work::Idle),
            Some(Ok(StopReason::Refusal)),
        ),
        (state(Value::Null), (Unknown, false), None, None),
    ] {
        // Its parent takes a prompt whatever it does.
        owner.run(key, &script);
        assert_eq!(owner.activity(b), expected, "{script}");
        let session = owner.sessions.get(b).unwrap();
        assert_eq!(session.child().unwrap().work(), work.as_ref(), "{script}");
        assert_eq!(session.last_answer(), answer.as_ref(), "{script}");
        let is_busy = matches!(expected.0, Running | Waiting);
        assert_eq!(owner.sessions.is_busy(key), is_busy, "{script}");
        assert_eq!(owner.activity(key), (Idle, false));
    }
    let error = json!({"state": "idle", "stopReason": "error",
        "error": {"code": -32000, "message": "Sign in"}});
    owner.run(key, &state(error));
    let Some(Err(error)) = owner.sessions.get(b).unwrap().last_answer() else {
        panic!("it did not fail");
    };
    assert_eq!((error.code, &*error.message), (-32000, "Sign in"));
    // Words of any length are kept up to one.
    let long = "x".repeat(100_000);
    owner.run(key, &work("b", &long));
    let work = owner.sessions.get(b).unwrap().child().unwrap().work();
    assert!(matches!(work, Some(Work::Other(word)) if word.len() == 1000));
    owner.run(key, &ended(&long));
    let answer = owner.sessions.get(b).unwrap().last_answer();
    assert!(matches!(answer, Some(Ok(StopReason::Other(word))) if word.len() == 1000));
    let error = json!({"state": "idle", "stopReason": "error", "error": {"message": long}});
    owner.run(key, &state(error));
    let answer = owner.sessions.get(b).unwrap().last_answer();
    assert!(matches!(answer, Some(Err(error)) if error.message.len() == 8 * 1024));
    // Also one far below.
    let script = told_in("b", "c", json!({})) + &told_in("c", "d", stoppable());
    owner.run(key, &script);
    assert!(owner.sessions.is_busy(key));
}

#[test]
fn each_child_has_a_conversation_of_its_own() {
    let (mut owner, key) = connect("conversations", &[]);
    let call = |status: &str| {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "1", "title": status,
            "status": status})
    };
    let script = [
        told("b", stoppable()),
        told("c", stoppable()),
        format!("update {}\n", call("completed")),
        format!("in b {}\n", call("in_progress")),
        format!("in c {}\n", call("failed")),
        says("b", "one"),
        says("c", "two"),
        "say three\n".into(),
        says("b", ", more"),
        "answer\n".into(),
        // After the prompt was answered too.
        says("c", ", late"),
        "say , last".into(),
    ];
    owner.run(key, &script.concat());
    let [b, c] = owner.children(key)[..] else {
        panic!()
    };
    while owner.lines(key).last().unwrap() != "three, last" {
        owner.receive();
    }
    assert_eq!(owner.lines(key), ["completed: Completed", "three, last"]);
    assert_eq!(owner.lines(b), ["in_progress: InProgress", "one, more"]);
    assert_eq!(owner.lines(c), ["failed: Failed", "two, late"]);
}

#[test]
fn what_makes_no_sense_of_a_child_changes_nothing() {
    let (mut owner, key) = connect("nonsense", &[]);
    let other = owner.sessions.create(&folder("nonsense"));
    owner.until_idle(other);
    let script = told("b", json!({"title": "b"})) + &told_in("b", "c", json!({"title": "c"}));
    owner.run(key, &script);
    let [b] = owner.children(key)[..] else {
        panic!()
    };
    let bad = json!({"title": "bad", "state": {"state": "running"}});
    let script = [
        // Under itself, under one that is under it, under another, and one that is no child.
        told_in("b", "b", bad.clone()),
        told_in("c", "b", bad.clone()),
        told("c", bad.clone()),
        told_in("fake-2", "b", bad.clone()),
        told("fake-1", bad.clone()),
        told("fake-2", bad.clone()),
        told_in("b", "fake-1", bad.clone()),
        // Under one that is not known, and one without a name.
        told_in("z", "y", bad.clone()),
        format!(
            "update {}\n",
            json!({"sessionUpdate": "subagent_update", "title": "bad"})
        ),
        // Told before it is said to be there.
        says("late", "lost"),
        told("late", json!({"title": "late"})),
    ];
    owner.run(key, &script.concat());
    assert_eq!(owner.titles(key), [Some("b"), Some("late")]);
    assert_eq!(owner.titles(b), [Some("c")]);
    assert!(owner.children(other).is_empty());
    assert_eq!(owner.sessions.descendants(key).len(), 3);
    assert!(!owner.sessions.is_busy(key) && !owner.sessions.is_busy(other));
    assert!(owner.lines(owner.children(key)[1]).is_empty());
    let asked = json!({"sessionId": "y", "toolCall": {"toolCallId": "1"}});
    let answer = owner.answer_to("session/request_permission", asked);
    assert_eq!(answer["error"]["message"], "unknown session");
}

#[test]
fn a_session_has_so_many_children_and_says_that_there_are_more() {
    let (mut owner, key) = connect("many", &[]);
    let other = owner.sessions.create(&folder("many"));
    owner.until_idle(other);
    let more = |owner: &Owner, key| owner.sessions.get(key).unwrap().leaves_out_children();
    // Those under a child count for the session too.
    let many = (1..1000).map(|id| told_in("c0", &format!("c{id}"), json!({})));
    let script = told("c0", json!({})) + &many.collect::<String>();
    owner.run(key, &script);
    assert_eq!(owner.sessions.descendants(key).len(), 1000);
    assert!(!more(&owner, key));
    let script = told_in("c5", "more", stoppable()) + &says("more", "x") + &work("c0", "running");
    owner.run(key, &script);
    assert_eq!(owner.sessions.descendants(key).len(), 1000);
    assert!(more(&owner, key));
    // Those that are there are still heard.
    assert!(owner.sessions.is_busy(key));
    let asked = json!({"sessionId": "more", "toolCall": {"toolCallId": "1"}});
    let answer = owner.answer_to("session/request_permission", asked);
    assert_eq!(answer["error"]["message"], "unknown session");
    // Another session has its own.
    owner.run(other, &told_in("fake-2", "d", json!({})));
    assert!(!more(&owner, other));
    owner.run(other, &told_in("fake-2", &"d".repeat(1001), json!({})));
    assert_eq!(owner.children(other).len(), 1);
    assert!(more(&owner, other));
}

#[test]
fn what_a_child_asks_is_of_the_child_and_answered_to_it() {
    let (mut owner, key) = connect("asked", &[]);
    let page = json!({"sessionId": "c", "mode": "url", "message": "Sign in",
        "elicitationId": "in", "url": "https://example.com/"});
    let script = [
        told("b", stoppable()),
        told("c", json!({"state": {"state": "idle"}})),
        asks("b"),
        asks("c"),
        format!("also-elicit {page}\n"),
    ];
    owner.run(key, &script.concat());
    let [b, c] = owner.children(key)[..] else {
        panic!()
    };
    assert_eq!([key, b, c].map(|key| owner.waiting(key)), [0, 1, 2]);
    assert_eq!(owner.sessions.get(key).unwrap().state(), SessionState::Idle);
    // Its agent did not say that it waits.
    assert_eq!(owner.activity(b), (ActivityKind::Waiting, false));
    owner.run(key, &work("b", "requires_action"));
    assert_eq!(owner.activity(b), (ActivityKind::Waiting, true));
    let asked = |key| owner.sessions.get(key).unwrap().permissions()[0].clone();
    let (of_b, of_c) = (asked(b), asked(c));
    assert_eq!((&*of_b.call.title, &*of_c.call.title), ("b", "c"));
    let page = owner.sessions.get(c).unwrap().elicitations()[0].id;
    // Not through another session.
    owner.sessions.answer(key, of_b.id, Some("allow-once"));
    owner.sessions.answer(c, of_b.id, Some("allow-once"));
    assert!(
        !owner
            .sessions
            .answer_elicitation(b, page, ElicitationAnswer::Accept)
    );
    assert_eq!([key, b, c].map(|key| owner.waiting(key)), [0, 1, 2]);
    owner.sessions.answer(c, of_c.id, Some("allow-always"));
    owner.sessions.answer(b, of_b.id, Some("reject-once"));
    assert!(
        owner
            .sessions
            .answer_elicitation(c, page, ElicitationAnswer::Accept)
    );
    assert_eq!([key, b, c].map(|key| owner.waiting(key)), [0; 3]);
    assert_eq!(outcomes(&owner), ["allow-always", "reject-once", "accept"]);
}

#[test]
fn a_child_is_stopped_alone_if_the_agent_says_that_it_can() {
    let (mut owner, key) = connect("stopped", &[]);
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "9", "title": "Build"});
    let script = [
        told("b", stoppable()),
        told("c", json!({"state": {"state": "running"}})),
        format!("in b {call}\nin c {call}\n"),
        asks("b"),
        asks("c"),
    ];
    owner.run(key, &script.concat());
    let [b, c] = owner.children(key)[..] else {
        panic!()
    };
    let can_stop = |owner: &Owner| [key, b, c].map(|it| owner.sessions.get(it).unwrap().can_stop());
    assert_eq!(can_stop(&owner), [true, true, false]);
    // Nothing is done to one that is not.
    owner.sessions.cancel(c);
    assert_eq!((owner.told(), owner.waiting(c)), (json!([]), 1));
    owner.sessions.cancel(b);
    assert_eq!(
        (owner.told(), outcomes(&owner)),
        (json!(["cancel b"]), vec![CANCELLED.into()])
    );
    assert_eq!([b, c].map(|key| owner.waiting(key)), [0, 1]);
    assert_eq!(owner.lines(b), ["Build: Cancelled", "b: Cancelled"]);
    // It works until the agent says that it does not, and asks nothing more.
    assert!(owner.sessions.get(b).unwrap().is_cancelling());
    assert_eq!(owner.activity(b), (ActivityKind::Running, true));
    let late = json!({"sessionId": "b", "toolCall": {"toolCallId": "2"},
        "options": [{"optionId": "yes", "name": "Yes", "kind": "allow_once"}]});
    let answer = owner.answer_to("session/request_permission", late);
    assert_eq!(answer["result"]["outcome"]["outcome"], CANCELLED);
    let idle = |id| {
        told(
            id,
            json!({"state": {"state": "idle", "stopReason": "cancelled"}}),
        )
    };
    owner.run(key, &idle("b"));
    assert!(!owner.sessions.get(b).unwrap().is_cancelling());
    let answer = owner.sessions.get(b).unwrap().last_answer();
    assert_eq!(answer, Some(&Ok(StopReason::Cancelled)));
    // Given more work, what it left before is not of that.
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "8", "title": "Look"});
    let left = json!({"sessionUpdate": "tool_call_update", "toolCallId": "9",
        "status": "in_progress"});
    let script = [
        work("b", "running"),
        format!("in b {left}\nin b {call}\n"),
        idle("b"),
    ];
    owner.run(key, &script.concat());
    let lines = owner.lines(b);
    assert_eq!(
        (&*lines[0], &*lines[3]),
        ("Build: InProgress", "Look: Cancelled")
    );
    // The agent can take it back.
    owner.run(key, &told("b", json!({"capabilities": null})));
    owner.sessions.cancel(b);
    assert_eq!(owner.told(), json!(["cancel b"]));
}

#[test]
fn stopping_a_session_leaves_a_child_that_goes_on_or_stops_those_it_can() {
    let (mut owner, key) = connect("parent-stopped", &[]);
    let script = [
        told("b", stoppable()),
        told("c", json!({"state": {"state": "running"}})),
        told_in("c", "d", stoppable()),
        asks("b"),
        asks("c"),
        asks("d"),
        "hold\n".into(),
    ];
    owner.prompt(key, &script.concat());
    while owner.sessions.descendants(key).len() < 3 || {
        let under = owner.sessions.descendants(key);
        under.iter().any(|it| owner.waiting(*it) == 0)
    } {
        owner.receive();
    }
    let keys: Vec<_> = owner.sessions.descendants(key).into_iter().collect();
    let waiting = |owner: &Owner| keys.iter().map(|it| owner.waiting(*it)).collect::<Vec<_>>();
    owner.sessions.cancel(key);
    owner.until_idle(key);
    // They go on, and can still be answered: the agent did not say that they stopped.
    assert_eq!(
        (owner.told(), waiting(&owner)),
        (json!(["cancel fake-1"]), vec![1, 1, 1])
    );
    assert!(owner.sessions.is_busy(key));
    // What it stopped with the session is told by it.
    let idle = json!({"state": {"state": "idle", "stopReason": "cancelled"}});
    owner.run(key, &told("c", idle));
    assert_eq!(waiting(&owner), [1, 0, 1]);
    assert_eq!(owner.lines(keys[1]), ["c: Cancelled"]);
    // One that has done its work keeps what it asked for something else.
    owner.run(key, &work("b", "idle"));
    assert_eq!(waiting(&owner), [1, 0, 1]);

    owner.sessions.cancel_with_children(key);
    let expected = json!(["cancel fake-1", "cancel fake-1", "cancel b", "cancel d"]);
    assert_eq!((owner.told(), waiting(&owner)), (expected, vec![0, 0, 0]));
    assert_eq!(outcomes(&owner), [CANCELLED; 3]);
}

#[test]
fn what_goes_on_after_all_was_stopped_asks_nothing_until_the_user_goes_on() {
    let (mut owner, key) = connect("stopped-all", &[]);
    let page = |id: &str| {
        let page = json!({"sessionId": id, "mode": "url", "elicitationId": id,
            "url": "https://example.com", "message": "m"});
        format!("also-elicit {page}\n")
    };
    let running = json!({"state": {"state": "running"}});
    // `b` is not stopped alone and `c` has no state. What follows `hold` is done once it is
    // stopped: `d` was on its way then.
    let script = [
        told("b", running.clone()),
        told("c", json!({})),
        "stubborn\nanswer\n".into(),
        asks("b") + &page("c") + "hold\n",
        told_in("b", "d", running),
        asks("b") + &asks("c") + &asks("d") + &page("c") + &asks("fake-1"),
        // It says that it does not know, and then that it goes on.
        work("b", "unknown") + &work("b", "running") + &asks("b"),
        told("b", json!({"title": "Last"})),
    ];
    owner.prompt(key, &script.concat());
    let [mut b, mut c] = [key; 2];
    while [b, c].contains(&key) || owner.waiting(b) + owner.waiting(c) < 2 {
        owner.receive();
        if let [first, second] = owner.children(key)[..] {
            (b, c) = (first, second);
        }
    }
    owner.sessions.cancel_with_children(b);
    let was_stopped = |owner: &Owner, key| owner.sessions.get(key).unwrap().was_stopped();
    assert!(!was_stopped(&owner, b) && owner.waiting(b) == 1);
    owner.sessions.cancel_with_children(key);
    // Nothing that it does is said to be cancelled: it may go on.
    assert_eq!([b, c].map(|it| owner.waiting(it)), [0, 0]);
    assert!(was_stopped(&owner, key) && owner.sessions.is_busy(key));
    assert_eq!(
        [b, c].map(|it| owner.lines(it).concat().contains("Cancelled")),
        [false; 2]
    );
    while owner.titles(key)[0] != Some("Last") {
        owner.receive();
        let all = owner.sessions.descendants(key);
        let asked: usize = all.iter().map(|it| owner.waiting(*it)).sum();
        assert_eq!((asked, owner.waiting(key)), (0, 0));
    }
    assert_eq!(owner.sessions.descendants(key).len(), 3);
    assert_eq!(owner.activity(b), (ActivityKind::Running, true));

    owner.run(key, &(asks("b") + &asks("d")));
    assert!(!was_stopped(&owner, key) && owner.waiting(b) == 1);
}

#[test]
fn one_that_was_stopped_asks_again_when_it_is_given_work() {
    let (mut owner, key) = connect("stopped-one", &[]);
    let under = told_in("b", "c", json!({"state": {"state": "running"}}));
    let other = told("d", stoppable());
    owner.run(key, &(told("b", stoppable()) + &under + &other));
    let b = owner.children(key)[0];
    owner.sessions.cancel_with_children(b);
    let waiting = |owner: &Owner| {
        let all = owner.sessions.descendants(key).into_iter();
        all.map(|it| owner.waiting(it)).collect::<Vec<_>>()
    };
    // Its parent goes on, and with a prompt so does the user.
    assert!(!owner.sessions.get(key).unwrap().was_stopped());
    owner.run(key, &asks("c"));
    assert_eq!(waiting(&owner), [0, 1, 0]);
    let script = [
        "stubborn\nanswer\nhold\n".into(),
        asks("b") + &asks("c") + &asks("d"),
        work("b", "idle") + &work("b", "running") + &asks("b") + &asks("c"),
        told("d", json!({"title": "Last"})),
    ];
    owner.run(key, &script.concat());
    owner.sessions.cancel_with_children(b);
    owner.sessions.cancel(key);
    while owner.titles(key)[1] != Some("Last") {
        owner.receive();
    }
    assert_eq!(waiting(&owner), [1, 1, 1]);
    assert_eq!(outcomes(&owner), [CANCELLED; 3]);
    // Of one that did not stop the user is asked too, once they go on.
    owner.sessions.cancel_with_children(key);
    let is_stopping = |owner: &Owner| owner.sessions.get(b).unwrap().is_cancelling();
    assert!(is_stopping(&owner));
    owner.until_idle(key);
    owner.run(key, &asks("b"));
    assert!(!is_stopping(&owner) && owner.waiting(b) == 1);
}

#[test]
fn only_its_parent_gives_a_child_work_and_a_new_prompt_does_not_wait_for_it() {
    let options = json!({"configOptions": [{"id": "model", "type": "select", "currentValue": "a",
        "options": [{"value": "a", "name": "A"}, {"value": "b", "name": "B"}]}]});
    let (mut owner, key) = connect("work", &[&format!("--options={options}")]);
    let mut update = options;
    update["sessionUpdate"] = "config_option_update".into();
    owner.run(key, &(told("b", stoppable()) + &format!("in b {update}\n")));
    let [b] = owner.children(key)[..] else {
        panic!()
    };
    let option = owner
        .sessions
        .get(b)
        .unwrap()
        .options()
        .iter()
        .next()
        .unwrap()
        .id
        .clone();
    assert!(owner.sessions.set_option(key, &option, "b"));
    assert!(!owner.sessions.set_option(b, &option, "b"));
    owner.run(key, &work("b", "idle"));
    assert!(!owner.sessions.prompt(b, vec![Content::Text("x".into())]));
    assert!(owner.sessions.close(b).is_none());
    assert_eq!(owner.told(), json!([]));
    // A prompt is taken while it works, and it goes on.
    owner.run(key, &work("b", "running"));
    owner.run(key, "say here");
    assert_eq!(owner.lines(key).last().unwrap(), "here");
    assert!(owner.sessions.is_busy(key));
    assert_eq!(owner.activity(b), (ActivityKind::Running, true));
}

#[test]
fn children_go_with_their_session() {
    for (name, arguments, expected) in [
        ("closed", &[][..], json!(["close fake-1"])),
        (
            "left",
            &["--no-close"],
            json!(["cancel b", "cancel fake-1"]),
        ),
    ] {
        let (mut owner, key) = connect(name, arguments);
        let other = owner.sessions.create(&folder(name));
        owner.until_idle(other);
        owner.run(other, &told_in("fake-2", "z", stoppable()));
        let script = [
            told("b", stoppable()),
            told_in("b", "c", json!({})),
            asks("b"),
            asks("c"),
        ];
        owner.run(key, &script.concat());
        let under = owner.sessions.descendants(key);
        let closed = owner.sessions.close(key).unwrap();
        assert_eq!(closed.state(), SessionState::Ended);
        assert!(under.iter().all(|it| owner.sessions.get(*it).is_none()));
        let changes = owner.sessions.take_changes();
        let is_there = |it: &Change| match it {
            Change::Session(key) | Change::Entry(key, _) => owner.sessions.get(*key).is_some(),
            Change::Auth | Change::Quota | Change::Past => true,
        };
        assert!(changes.iter().all(is_there), "{changes:?}");
        assert_eq!(
            (owner.told(), outcomes(&owner)),
            (expected, vec![CANCELLED.into(); 2])
        );
        // What is said of them is of nobody, and the other session has its own still.
        owner.run(other, &(work("b", "running") + &says("b", "x")));
        assert_eq!(owner.sessions.descendants(other).len(), 1);
        assert!(owner.sessions.is_busy(other));
    }
}

#[test]
fn nothing_goes_on_in_a_child_when_the_agent_ends() {
    let (mut owner, key) = connect("ended", &[]);
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "Build"});
    let script = told("b", stoppable()) + &asks("b") + &format!("update {call}");
    owner.run(key, &script);
    let [b] = owner.children(key)[..] else {
        panic!()
    };
    owner.prompt(key, "exit");
    while !matches!(owner.events.last(), Some(AgentEvent::Exited(_))) {
        owner.receive();
    }
    let session = owner.sessions.get(b).unwrap();
    assert!(matches!(session.failure(), Some(Failure::AgentEnded(_))));
    assert_eq!((session.waiting(), session.can_stop()), (0, false));
    assert_eq!(owner.activity(b), (ActivityKind::Ended, false));
    // How the work of a child ended is not known, and not said.
    assert_eq!(owner.lines(key), ["Build: Cancelled"]);
    assert_eq!(owner.lines(b), ["b: Pending"]);
    assert!(!owner.sessions.is_busy(key));
}

/// A session that was lent the tool `look`, and what the agent calls its server.
fn lent(name: &str) -> (Owner, SessionKey, Value) {
    let mut owner = start(name, &["--tools"], true);
    let set = ToolSet {
        name: "look".into(),
        tools: vec![Tool {
            name: "look".into(),
            title: "Look".into(),
            description: "For the tests".into(),
            input: json!({"type": "object"}),
            only_reads: true,
        }],
    };
    let key = owner.sessions.create_with_tools(&folder(name), vec![set]);
    owner.until_idle(key);
    let server = owner.ask("_sessions", Value::Null)[0]["mcpServers"][0]["serverId"].clone();
    // It asks for the list by itself.
    let is_answer = |it: &AgentEvent| match it {
        AgentEvent::Notification { method, .. } => method == "_answer",
        _ => false,
    };
    while !owner.events.iter().any(is_answer) {
        owner.receive();
    }
    owner.events.clear();
    (owner, key, server)
}

/// What the agent asks of the server, for the session that it names, if it does.
fn asked_of(server: &Value, session: Value, method: &str) -> Value {
    let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {}});
    json!({"serverId": server, "sessionId": session, "requestId": format!("{method} {session}"),
        "method": method, "params": {"name": "look", "_meta": meta}})
}

impl Owner {
    /// Has the agent use the tool, for the session that it names. What is asked here.
    fn uses(&mut self, server: &Value, session: &str) -> ToolRequest {
        let asked = asked_of(server, session.into(), "tools/call");
        self.ask("_ask", json!({"method": "mcp/message", "params": asked}));
        loop {
            if let Some(asked) = self.sessions.take_tool_requests().pop() {
                return asked;
            }
            self.receive();
        }
    }
}

#[test]
fn a_child_uses_what_a_session_above_it_was_lent_and_no_other() {
    let (mut owner, key, server) = lent("lent");
    let other = owner.sessions.create(&folder("lent"));
    owner.until_idle(other);
    let script = [
        told("b", json!({})),
        told_in("b", "c", json!({})),
        told_in("fake-2", "z", json!({})),
    ];
    owner.run(key, &script.concat());
    for (session, is_let_in) in [("fake-1", true), ("c", true), ("z", false), ("y", false)] {
        let asked = asked_of(&server, session.into(), "tools/list");
        let answer = owner.answer_to("mcp/message", asked);
        assert_eq!(answer["error"].is_null(), is_let_in, "{session}: {answer}");
    }
}

#[test]
fn a_tool_is_used_by_the_session_that_says_so_in_the_folder_it_has_then() {
    let (mut owner, key, server) = lent("asker");
    let cwd = |path: &str| told("b", json!({"cwd": path}));
    owner.run(key, &(cwd("/worktree") + &told("c", json!({}))));
    let [b, c] = owner.children(key)[..] else {
        panic!()
    };
    let shared = folder("asker");
    for (name, of, its) in [
        ("b", b, PathBuf::from("/worktree")),
        ("c", c, shared.clone()),
        ("fake-1", key, shared),
    ] {
        let asked = owner.uses(&server, name);
        assert_eq!((asked.session, asked.lent_to), (of, key));
        assert_eq!(asked.folder, its);
        // It has another task by when it is answered.
        owner.run(key, &cwd("/another"));
        assert_eq!(asked.folder, its);
        assert!(owner.sessions.answer_tool(asked.id, Ok(Vec::new())));
        owner.run(key, &cwd("/worktree"));
    }
}

#[test]
fn a_tool_is_not_used_when_any_of_several_may_ask() {
    // One that is not even kept can ask too.
    for (name, child) in [("nameless", "b".to_owned()), ("unkept", "b".repeat(1001))] {
        let (mut owner, key, server) = lent(name);
        let used = asked_of(&server, Value::Null, "tools/call");
        owner.ask("_ask", json!({"method": "mcp/message", "params": used}));
        let mut asked = Vec::new();
        while asked.is_empty() {
            owner.receive();
            asked = owner.sessions.take_tool_requests();
        }
        // There was no other then.
        assert_eq!((asked[0].session, asked[0].lent_to), (key, key));
        owner.sessions.answer_tool(asked[0].id, Ok(Vec::new()));
        owner.run(key, &told(&child, json!({})));
        owner.events.clear();
        // What the tools are is the same for all.
        let list = asked_of(&server, Value::Null, "tools/list");
        assert!(owner.answer_to("mcp/message", list)["error"].is_null());
        assert_eq!(
            owner.answer_to("mcp/message", used)["error"]["code"],
            -32602
        );
        assert!(owner.sessions.take_tool_requests().is_empty());
    }
}

#[test]
fn no_tool_is_used_after_all_was_stopped_until_the_user_goes_on() {
    let (mut owner, key, server) = lent("tools-stopped");
    owner.run(key, &work("b", "running"));
    owner.sessions.cancel_with_children(key);
    for name in ["b", "fake-1"] {
        let used = asked_of(&server, name.into(), "tools/call");
        let answer = owner.answer_to("mcp/message", used);
        assert_eq!(answer["error"]["code"], -32602, "{answer}");
        let list = asked_of(&server, name.into(), "tools/list");
        assert!(owner.answer_to("mcp/message", list)["error"].is_null());
    }
    assert!(owner.sessions.take_tool_requests().is_empty());
    owner.run(key, "nothing");
    let b = owner.children(key)[0];
    assert_eq!(owner.uses(&server, "b").session, b);
}

/// The children `c<n>` of these numbers, each with a word and then without work.
fn one_after_the_other(numbers: std::ops::Range<usize>) -> String {
    let each = numbers.map(|it| {
        let id = format!("c{it}");
        told(&id, json!({"title": id, "state": {"state": "running"}}))
            + &says(&id, "found")
            + &told(
                &id,
                json!({"state": {"state": "idle", "stopReason": "end_turn"}}),
            )
    });
    each.collect()
}

#[test]
fn children_come_one_after_the_other_and_one_that_was_let_go_comes_back() {
    let (mut owner, key, server) = lent("after");
    let one = |owner: &Owner, name: &str| {
        let mut all = owner.sessions.children(key);
        all.find(|(_, it)| it.child().unwrap().title() == Some(name))
            .map(|(key, _)| key)
    };
    let gone = |owner: &Owner| {
        let session = owner.sessions.get(key).unwrap();
        assert!(!session.leaves_out_children());
        assert_eq!(owner.children(key).len(), 1000);
        session.children_let_go()
    };
    let lost = told("c0", json!({"cwd": "/worktree"})) + &told("c1", json!({"cwd": "/two"}));
    owner.run(key, &(lost + &one_after_the_other(0..2500)));
    assert_eq!(gone(&owner), 1500);
    assert_eq!(one(&owner, "c1499"), None);
    let last = owner.children(key)[999];
    assert_eq!(owner.lines(last), ["found"]);
    assert!(
        !owner
            .sessions
            .get(last)
            .unwrap()
            .child()
            .unwrap()
            .was_let_go()
    );
    // Nobody is told of what is not there.
    let changes = owner.sessions.take_changes();
    let is_there = |it: &Change| match it {
        Change::Session(key) | Change::Entry(key, _) => owner.sessions.get(*key).is_some(),
        Change::Auth | Change::Quota | Change::Past => true,
    };
    assert!(changes.iter().all(is_there));

    // It has work again: it is what it was, but for what it wrote.
    owner.run(key, &work("c0", "running"));
    let c0 = one(&owner, "c0").unwrap();
    let session = owner.sessions.get(c0).unwrap();
    assert_eq!(session.folder(), Path::new("/worktree"));
    assert!(session.child().unwrap().was_let_go() && owner.lines(c0).is_empty());
    assert_eq!((gone(&owner), one(&owner, "c1500")), (1500, None));
    // It asks for a tool, or the user.
    let asked = owner.uses(&server, "c1");
    assert_eq!(asked.folder, Path::new("/two"));
    assert_eq!(one(&owner, "c1"), Some(asked.session));
    let page = json!({"sessionId": "c3", "mode": "url", "message": "", "elicitationId": "e",
        "url": "https://example.com"});
    owner.run(key, &(asks("c2") + &format!("also-elicit {page}\n")));
    for name in ["c2", "c3"] {
        assert_eq!(owner.waiting(one(&owner, name).unwrap()), 1, "{name}");
    }
    owner.run(key, &says("c4", "more"));
    assert_eq!(owner.lines(one(&owner, "c4").unwrap()), ["more"]);
    assert_eq!(gone(&owner), 1500);
}

#[test]
fn a_child_that_somebody_needs_is_not_let_go() {
    let (mut owner, key, server) = lent("needed");
    let page = json!({"sessionId": "url", "mode": "url", "message": "", "elicitationId": "e",
        "url": "https://example.com"});
    let needed = [
        "over", "read", "user", "said", "none", "asks", "url", "tool", "parent", "busy",
    ];
    let states = needed.map(|id| match id {
        "said" => work(id, "unknown"),
        "user" => work(id, "requires_action"),
        "none" => told(id, json!({})),
        "busy" => work(id, "running"),
        _ => work(id, "idle"),
    });
    let script = [
        states.concat(),
        told_in("over", "under", json!({"state": {"state": "running"}})),
        asks("asks"),
        format!("also-elicit {page}\n"),
    ];
    owner.run(key, &script.concat());
    let all = owner.children(key);
    owner.sessions.keep(Some(all[1]));
    let asked = owner.uses(&server, "tool");
    assert_eq!(asked.session, all[7]);
    // These are the last to have said something, and the only ones that can go.
    let busy = (0..987).map(|it| work(&format!("c{it}"), "running"));
    owner.run(
        key,
        &(busy.collect::<String>() + &work("d", "idle") + &work("e", "idle")),
    );
    let under = owner.sessions.descendants(key);
    assert_eq!(under.len(), 1000);
    let more = |id: &str| told_in("parent", id, json!({"state": {"state": "running"}}));
    let gone = |owner: &Owner| {
        let session = owner.sessions.get(key).unwrap();
        let now = owner.sessions.descendants(key);
        assert_eq!(now.len(), 1000);
        let gone: Vec<_> = under.difference(&now).copied().collect();
        assert_eq!(gone.len(), session.children_let_go());
        (gone, session.leaves_out_children())
    };
    let last: Vec<_> = under.iter().rev().take(2).rev().copied().collect();
    owner.run(key, &(more("f") + &more("g")));
    assert_eq!(gone(&owner), (last.clone(), false));
    owner.run(key, &more("h"));
    assert_eq!(gone(&owner), (last.clone(), true));
    // The one that has no room is not kept: it is not known either when it asks.
    let ask = json!({"sessionId": "d", "toolCall": {"toolCallId": "1"}});
    let answer = owner.answer_to("session/request_permission", ask);
    assert_eq!(answer["error"]["message"], "unknown session");
    // The user has read it, and the tool was used.
    owner.sessions.keep(None);
    assert!(owner.sessions.answer_tool(asked.id, Ok(Vec::new())));
    owner.run(key, &(more("h") + &more("i") + &more("j")));
    let expected = [all[1], all[7], last[0], last[1]];
    assert_eq!(gone(&owner), (expected.to_vec(), true));
}

/// The line of a script that says something, in the conversation of `session`, of the message `id`
/// between two sessions.
fn between(session: &str, id: &str, mut said: Value) -> String {
    said["sessionUpdate"] = "session_message".into();
    said["messageId"] = id.into();
    format!("in {session} {said}\n")
}

/// All of a message.
fn message(from: &str, to: &str, text: &str) -> Value {
    json!({"senderSessionId": from, "recipientSessionId": to,
        "content": [{"type": "text", "text": text}]})
}

/// In the form of the adapter of Claude (claude-agent-acp 0.120.1, read in its source).
#[test]
fn the_task_of_a_child_and_its_answer_are_where_the_agent_says_them() {
    let (mut owner, key) = connect("task", &[]);
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "Read"});
    let task = |of: &str| between(of, "toolu", message("fake-1", "b", "Review it"));
    let running = json!({"title": "Tester", "state": {"state": "running"}});
    let script = [
        "say I ask\n".into(),
        told("b", json!({"title": "Tester"})),
        task("fake-1"),
        task("b"),
        told("b", running),
        "say  and wait\n".into(),
        format!("in b {call}\n"),
        says("b", "It is good"),
        between(
            "fake-1",
            "toolu:reply",
            message("b", "fake-1", "It is good"),
        ),
        work("b", "idle"),
        "say Done".into(),
    ];
    owner.run(key, &script.concat());
    let [b] = owner.children(key)[..] else {
        panic!()
    };
    // Each in the order it came, and what the agent goes on to say is not of the message.
    let expected = [
        "I ask",
        "to Tester: Review it",
        " and wait",
        "from Tester: It is good",
        "Done",
    ];
    assert_eq!(owner.lines(key), expected);
    let expected = ["from root: Review it", "Read: Pending", "It is good"];
    assert_eq!(owner.lines(b), expected);
}

/// In that of Codex (codex-acp 2.18.0, read in its source): who sent it is known later, and what
/// it says may be hidden from the adapter too.
#[test]
fn a_message_is_there_before_who_sent_it_and_without_its_text() {
    let (mut owner, key) = connect("late-sender", &[]);
    let wait = json!({"sessionUpdate": "tool_call", "toolCallId": "wait", "title": "wait",
        "content": [{"type": "session", "sessionId": "b"}, {"type": "session"}]});
    let mut incoming = message("", "b", "Find it");
    incoming["senderSessionId"].take();
    let script = [
        told("b", json!({"title": "Worker"})),
        between("b", "task", incoming),
        between(
            "fake-1",
            "out",
            json!({"senderSessionId": "fake-1", "recipientSessionId": "b"}),
        ),
        format!("update {wait}\n"),
    ];
    owner.run(key, &script.concat());
    let [b] = owner.children(key)[..] else {
        panic!()
    };
    assert_eq!(owner.lines(b), ["from ?: Find it"]);
    let linked = json!({"senderSessionId": "fake-1", "senderMessageId": "out"});
    let script = between("b", "task", linked)
        + &between("fake-1", "out", json!({"recipientMessageId": "task"}));
    owner.run(key, &script);
    assert_eq!(owner.lines(b), ["from root: Find it"]);
    assert_eq!(owner.lines(key), ["to Worker: ", "wait: Pending"]);
    let entries = owner.sessions.get(key).unwrap().conversation().entries();
    let calls = entries.iter().filter_map(|it| match it.kind() {
        EntryKind::ToolCall(call) => Some(call),
        _ => None,
    });
    let content: Vec<_> = calls.flat_map(|it| it.content.iter()).collect();
    let nameless = ToolContent::Content(Content::Unsupported("session".into()));
    assert_eq!(content, [&ToolContent::Session("b".into()), &nameless]);
    assert_eq!(owner.sessions.linked(key, "b"), Some(b));
}

#[test]
fn children_write_to_each_other_and_their_pieces_do_not_mix() {
    let (mut owner, key) = connect("siblings", &[]);
    let piece = |id: &str, text: &str| {
        let content = json!({"type": "text", "text": text});
        let said = json!({"sessionUpdate": "session_message_chunk", "messageId": id,
            "content": content});
        format!("in d {said}\n")
    };
    let from = |id: &str| json!({"senderSessionId": id, "recipientSessionId": "d"});
    let script = [
        told("b", json!({"title": "B"})),
        told("c", json!({"title": "C"})),
        told_in("c", "d", json!({"title": "D"})),
        between("d", "1", from("b")),
        between("d", "2", from("c")),
        piece("1", "one"),
        piece("2", "two"),
        piece("1", ", more"),
        piece("3", "three"),
        piece("2", ", more"),
        between("b", "1", message("b", "d", "one, more")),
        // One that this session has nothing to do with, and one to itself.
        between("b", "x", message("c", "d", "?")),
        between("b", "y", message("b", "b", "?")),
    ];
    owner.run(key, &script.concat());
    let [b, c, d] = owner
        .sessions
        .descendants(key)
        .into_iter()
        .collect::<Vec<_>>()[..]
    else {
        panic!()
    };
    let expected = ["from B: one, more", "from C: two, more", "between: three"];
    assert_eq!(owner.lines(d), expected);
    let expected = ["to D: one, more", "between: ?", "between: ?"];
    assert_eq!(owner.lines(b), expected);
    // Nothing is put where it was not said.
    assert!(owner.lines(c).is_empty() && owner.lines(key).is_empty());
}

#[test]
fn what_a_child_uses_is_not_said_of_its_parent() {
    let (mut owner, key) = connect("usage", &[]);
    let used = |used: u64| json!({"sessionUpdate": "usage_update", "used": used, "size": 100});
    let script = told("b", stoppable()) + &format!("in fake-1 {}\n", used(10));
    owner.run(key, &script);
    let child = owner.children(key)[0];
    owner.sessions.take_changes();
    let context = |owner: &Owner, key| owner.sessions.get(key).unwrap().usage().context;
    owner.run(key, &format!("in b {}", used(90)));
    let changes = owner.sessions.take_changes();
    assert_eq!(context(&owner, key), Some((10, 100)));
    assert_eq!(context(&owner, child), None);
    // Nor is it drawn again for that.
    assert!(!changes.contains(&Change::Session(child)), "{changes:?}");
}
