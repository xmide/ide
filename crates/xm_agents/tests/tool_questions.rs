//! What the user is asked before a tool of xmide does something, for the fake agent of
//! `../fake_agent/`. It uses a tool that only these tests have, over its connection and through a
//! program that it starts. No test waits for time to pass: the clock is a number here.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use xm_agents::{
    AgentEvent, AgentSpec, Asked, Change, Content, News, PATIENCE, Session, SessionKey,
    SessionState, Sessions, Tool, ToolQuestion, ToolRequest, ToolRequestId, ToolSet, ToolsDoor,
};

const WAIT: Duration = Duration::from_secs(20);
const FAKE: &str = env!("CARGO_BIN_EXE_xm-agents-fake-agent");

/// How the agent uses the tool.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Connection,
    Program,
}

const BOTH: [Way; 2] = [Way::Connection, Way::Program];

/// What the test hears, in one line so that it waits for one thing.
enum Heard {
    News(News),
    /// What the program was answered.
    Carried(Value),
}

/// Who owns the sessions, as a view does, and does what the tool is for.
struct Owner {
    way: Way,
    sessions: Sessions,
    heard: (Sender<Heard>, Receiver<Heard>),
    key: SessionKey,
    server: Value,
    door: ToolsDoor,
    /// How many calls came here.
    calls: usize,
    /// What the calls were answered and nobody looked at yet: what came out, or why nothing did.
    answers: Vec<Result<String, String>>,
    now: Instant,
    /// How often the tool did something.
    acted: usize,
}

fn folder() -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("tool_questions");
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

fn act() -> ToolSet {
    ToolSet {
        name: "test".into(),
        tools: vec![Tool {
            name: "act".into(),
            title: "Act".into(),
            description: "Counts how often it is used".into(),
            input: json!({"type": "object", "properties": {"on": {"type": "string"}}}),
            only_reads: false,
        }],
    }
}

/// What a call was answered: the result of the tool, or the error of the message.
fn read(answer: &Value) -> Result<String, String> {
    if let Some(error) = answer.get("error") {
        return Err(error.to_string());
    }
    let result = &answer["result"];
    let texts = result["content"].as_array().unwrap().iter();
    let text = texts.map(|it| it["text"].as_str().unwrap());
    let text = text.collect::<Vec<_>>().join("|");
    match result["isError"] == true {
        true => Err(text),
        false => Ok(text),
    }
}

fn connect(way: Way) -> Owner {
    let how = match way {
        Way::Connection => "--tools",
        Way::Program => "--programs",
    };
    let spec = AgentSpec {
        program: FAKE.into(),
        args: vec![how.into()],
        cwd: folder(),
        subagents: true,
        ..AgentSpec::default()
    };
    let (sender, receiver) = channel();
    let news = sender.clone();
    let send = move |it| drop(news.send(Heard::News(it)));
    let mut sessions = Sessions::start(&spec, send).expect("the fake agent starts");
    let door = ToolsDoor::new(Path::new(FAKE)).unwrap();
    sessions.reach_tools_by(door.clone());
    let key = sessions.create_with_tools(&folder(), vec![act()]);
    let mut owner = Owner {
        way,
        sessions,
        heard: (sender, receiver),
        key,
        server: Value::Null,
        door,
        calls: 0,
        answers: Vec::new(),
        now: Instant::now(),
        acted: 0,
    };
    owner.until(|it| it.session().state() == SessionState::Idle);
    let (sender, made) = channel();
    let agent = owner.sessions.agent();
    agent.request("_sessions", Value::Null, move |it| {
        let _ = sender.send(it.unwrap());
    });
    let made = made.recv_timeout(WAIT).unwrap();
    owner.server = made[0]["mcpServers"][0]["serverId"].clone();
    owner
}

impl Owner {
    /// Takes in what comes next, and asks the user about each use of the tool.
    fn receive(&mut self) {
        match self.heard.1.recv_timeout(WAIT).expect("something comes") {
            Heard::Carried(answers) => {
                let answers = answers.as_array().into_iter().flatten();
                self.answers.extend(answers.map(read));
            }
            Heard::News(news) => {
                if let Some(AgentEvent::Notification { method, params }) =
                    self.sessions.receive(news)
                    && method == "_answer"
                    && params["id"].as_str().unwrap().starts_with("call")
                {
                    self.answers.push(read(match params.get("result") {
                        Some(result) => result,
                        None => &params,
                    }));
                }
            }
        }
        for request in self.sessions.take_tool_requests() {
            self.calls += 1;
            self.sessions.ask_user(request, self.now);
        }
    }

    fn session(&self) -> &Session {
        self.sessions.get(self.key).unwrap()
    }

    fn until(&mut self, is_so: impl Fn(&Self) -> bool) {
        while !is_so(self) {
            self.receive();
        }
    }

    /// What the user is asked about for the chat.
    fn asked(&self) -> Vec<String> {
        let all = self.session().tool_questions().map(ToolQuestion::request);
        all.map(|it| it.arguments["on"].as_str().unwrap().into())
            .collect()
    }

    fn first(&self) -> ToolRequestId {
        let mut all = self.session().tool_questions();
        all.next().expect("a question").request().id
    }

    fn carry(&self, lines: &Value, count: usize) {
        let carried = self.heard.0.clone();
        let params = json!({"lines": lines, "count": count});
        let agent = self.sessions.agent();
        agent.request("_carry", params, move |answers| {
            let _ = carried.send(Heard::Carried(answers.unwrap_or_default()));
        });
    }

    /// Has the agent use the tool for its session that is called so, as its call `id`.
    fn send(&mut self, session: &str, id: usize, on: &str) {
        let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {}, "ai.opencode/sessionID": session});
        let params = json!({"name": "act", "arguments": {"on": on}, "_meta": meta});
        if self.way == Way::Program {
            let call =
                json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params});
            return self.carry(&json!([call]), 0);
        }
        let message = json!({"serverId": self.server, "sessionId": session,
            "requestId": id.to_string(), "method": "tools/call", "params": params});
        let asked = json!({"method": "mcp/message", "params": message, "id": format!("call-{id}")});
        self.sessions.agent().request("_ask", asked, |_| {});
    }

    /// The same for the chat, until it is heard here.
    fn call(&mut self, id: usize, on: &str) {
        let before = self.calls;
        self.send("fake-1", id, on);
        self.until(|it| it.calls > before);
    }

    /// The next call, about which the user is not asked yet.
    fn taken(&mut self) -> ToolRequest {
        loop {
            if let Some(request) = self.sessions.take_tool_requests().pop() {
                return request;
            }
            let heard = self.heard.1.recv_timeout(WAIT).expect("something comes");
            if let Heard::News(news) = heard {
                self.sessions.receive(news);
            }
        }
    }

    /// The agent does not want the answer to a call any more.
    fn cancel(&mut self, id: usize) {
        if self.way == Way::Program {
            let cancelled = json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
                "params": {"requestId": id}});
            return self.carry(&json!([cancelled]), 0);
        }
        let cancelled = json!({"method": "$/cancel_request",
            "params": {"requestId": format!("call-{id}")}});
        self.sessions.agent().request("_tell", cancelled, |_| {});
    }

    /// What the next call that is answered is told.
    fn answer(&mut self) -> Result<String, String> {
        if self.way == Way::Program && self.answers.is_empty() {
            self.carry(&json!([]), 1);
        }
        self.until(|it| !it.answers.is_empty());
        self.answers.remove(0)
    }

    fn is_told(&mut self, why: &str) {
        let answer = self.answer().unwrap_err();
        assert!(answer.contains(why), "{why} is not in {answer}");
    }

    /// The user says yes, and it is done if it may be.
    fn yes(&mut self, id: ToolRequestId) {
        if let Some(request) = self.sessions.allow_tool(id) {
            self.acted += 1;
            let done = format!("done {}", self.acted);
            let answer = Ok(vec![Content::Text(done)]);
            assert!(self.sessions.answer_tool(request.id, answer));
        }
    }

    fn pass(&mut self, time: Duration) {
        self.now += time;
        self.sessions.tell_late(self.now);
    }

    /// When the next call has waited long enough.
    fn late_at(&mut self) -> Option<Instant> {
        self.sessions.tell_late(self.now)
    }

    fn prompt(&mut self, script: &str) {
        let content = vec![Content::Text(script.into())];
        assert!(self.sessions.prompt(self.key, content), "not taken");
    }
}

#[test]
fn a_tool_acts_after_a_yes_and_once() {
    for way in BOTH {
        let mut owner = connect(way);
        owner.call(1, "a");
        assert_eq!(owner.asked(), ["a"]);
        let session = owner.session();
        assert_eq!(
            (session.state(), session.waiting()),
            (SessionState::WaitingForUser, 1)
        );
        assert!(matches!(session.asked_first(), Some(Asked::Tool(_))));
        assert_eq!(owner.late_at(), Some(owner.now + PATIENCE));

        // The same again is the same question, and another is another.
        owner.call(2, "a");
        owner.call(3, "b");
        assert_eq!(owner.asked(), ["a", "b"]);
        let id = owner.first();
        owner.yes(id);
        owner.yes(id);
        assert_eq!(owner.acted, 1);
        assert_eq!(owner.answer().unwrap(), "done 1");
        assert_eq!(owner.answer().unwrap(), "done 1");
        assert_eq!(owner.asked(), ["b"]);
        // It was for what was asked: later it is a new question.
        owner.call(4, "a");
        assert_eq!(owner.asked(), ["b", "a"]);
    }
}

#[test]
fn a_call_is_told_in_time_to_come_again_and_the_question_stays() {
    for way in BOTH {
        let mut owner = connect(way);
        owner.prompt("hold");
        owner.call(1, "a");
        let id = owner.first();
        owner.pass(PATIENCE - Duration::from_millis(1));
        assert!(owner.late_at().is_some());
        for (call, why) in [(2, "call again"), (3, "call again"), (4, "End your turn")] {
            owner.pass(PATIENCE);
            owner.is_told(why);
            assert_eq!(owner.late_at(), None);
            assert_eq!((owner.asked().len(), owner.first()), (1, id), "{call}");
            owner.call(call, "a");
        }
        owner.pass(PATIENCE);
        owner.is_told("End your turn");
        owner.sessions.cancel(owner.key);
        owner.until(|it| it.session().last_answer().is_some());
        assert_eq!(owner.asked(), Vec::<String>::new(), "it was stopped");

        // It stays when the agent ends its turn, and when the user writes instead of answering.
        owner.prompt("nothing");
        owner.call(5, "a");
        owner.pass(PATIENCE);
        owner.is_told("call again");
        owner.until(|it| it.session().last_answer().is_some());
        owner.prompt("nothing");
        assert_eq!(owner.asked(), ["a"]);
        // The calls are counted from there.
        for call in [6, 7] {
            owner.call(call, "a");
            owner.pass(PATIENCE);
            owner.is_told("call again");
        }
        // A yes that no call waits for: what came out is for the next one, which reads when it did.
        let id = owner.first();
        owner.yes(id);
        assert_eq!((owner.acted, owner.asked().len()), (1, 0));
        assert_eq!(owner.session().waiting(), 0);
        owner.now += PATIENCE - Duration::from_millis(1);
        owner.call(8, "a");
        let answer = owner.answer().unwrap();
        assert!(answer.starts_with("This was started before") && answer.ends_with("|done 1"));
        owner.call(9, "a");
        assert_eq!((owner.acted, owner.asked().len()), (1, 1));
    }
}

#[test]
fn what_came_out_is_not_told_once_files_can_be_others() {
    type Later = fn(&mut Owner);
    let later: [Later; 2] = [
        |it| it.now += PATIENCE,
        |it| {
            it.until(|it| it.session().last_answer().is_some());
            it.prompt("nothing");
        },
    ];
    for way in BOTH {
        for later in later {
            let mut owner = connect(way);
            owner.prompt("nothing");
            owner.call(1, "a");
            owner.pass(PATIENCE);
            owner.is_told("call again");
            let id = owner.first();
            owner.yes(id);
            assert_eq!(owner.acted, 1);
            later(&mut owner);
            owner.call(2, "a");
            // It is a question again, of another id.
            assert_eq!(owner.asked(), ["a"]);
            assert_ne!(owner.first(), id);
            owner.yes(id);
            assert_eq!(owner.acted, 1);
        }
    }
}

#[test]
fn who_joins_what_is_being_done_reads_that_it_began_before() {
    for way in BOTH {
        let mut owner = connect(way);
        owner.prompt("nothing");
        owner.call(1, "a");
        let id = owner.first();
        owner.sessions.allow_tool(id).unwrap();
        owner.pass(PATIENCE);
        owner.is_told("it is being done");
        owner.until(|it| it.session().last_answer().is_some());
        // The agent can have changed something for what the user writes.
        owner.prompt("nothing");
        owner.call(2, "a");
        assert!(owner.asked().is_empty());
        let done = Ok(vec![Content::Text("done".into())]);
        assert!(owner.sessions.answer_tool(id, done));
        let answer = owner.answer().unwrap();
        assert!(answer.starts_with("This was started before") && answer.ends_with("|done"));
    }
}

#[test]
fn what_takes_long_after_a_yes_is_told_too() {
    let mut owner = connect(Way::Connection);
    owner.call(1, "a");
    let id = owner.first();
    assert!(!owner.sessions.is_tool_allowed(id));
    let request = owner.sessions.allow_tool(id).unwrap();
    assert!(owner.sessions.is_tool_allowed(id));
    // Neither once more, and it is too late for a no.
    assert_eq!(owner.sessions.allow_tool(id), None);
    owner.sessions.refuse_tool(id);
    owner.pass(PATIENCE);
    owner.is_told("it is being done");
    // It joins what is done already, and gives that up without ending it.
    owner.call(2, "a");
    assert!(owner.asked().is_empty());
    owner.cancel(2);
    owner.is_told("-32800");
    let done = Ok(vec![Content::Text("done".into())]);
    assert!(owner.sessions.answer_tool(request.id, done.clone()));
    assert!(!owner.sessions.answer_tool(request.id, done));
    assert!(!owner.sessions.is_tool_allowed(id));
    owner.call(3, "a");
    assert!(owner.answer().unwrap().ends_with("|done"));
}

#[test]
fn a_no_counts_until_the_user_writes_again() {
    for way in BOTH {
        let mut owner = connect(way);
        owner.call(1, "a");
        let id = owner.first();
        owner.sessions.refuse_tool(id);
        owner.is_told("said no");
        owner.yes(id);
        owner.call(2, "a");
        owner.is_told("said no");
        assert!(owner.asked().is_empty());
        owner.prompt("nothing");
        owner.call(3, "a");
        assert_eq!(owner.asked(), ["a"]);

        // One that no call waited for is told to the next, though the user wrote before that.
        owner.pass(PATIENCE);
        owner.is_told("call again");
        let id = owner.first();
        owner.sessions.refuse_tool(id);
        owner.until(|it| it.session().last_answer().is_some());
        owner.prompt("nothing");
        owner.call(4, "a");
        owner.is_told("said no");
        assert_eq!(owner.acted, 0);
    }
}

#[test]
fn nothing_is_done_once_the_question_is_gone() {
    type End = fn(&mut Owner);
    let ends: [(&str, End); 7] = [
        ("stopped", |it| it.sessions.cancel_with_children(it.key)),
        ("not trusted", |it| it.sessions.take_tools_back()),
        ("closed", |it| drop(it.sessions.close(it.key))),
        ("ended", |it| it.sessions.agent().end()),
        ("given up", |it| it.cancel(1)),
        ("xmide quits", |it| it.door.close()),
        ("not lent any more", |it| {
            let id = it.first();
            let why = Err("switched off".to_owned());
            assert!(it.sessions.answer_tool(id, why));
        }),
    ];
    for way in BOTH {
        for (name, end) in ends {
            // Whoever is on the connection is not cut off with the door.
            if (way, name) == (Way::Connection, "xmide quits") {
                continue;
            }
            for is_late in [false, true] {
                // Nobody waits then who could give it up, or be cut off.
                if is_late && ["given up", "xmide quits"].contains(&name) {
                    continue;
                }
                let mut owner = connect(way);
                owner.call(1, "a");
                let id = owner.first();
                if is_late {
                    owner.pass(PATIENCE);
                    owner.is_told("call again");
                }
                owner.sessions.take_changes();
                end(&mut owner);
                let is_gone = |it: &Owner| {
                    let session = it.sessions.get(it.key);
                    session.is_none_or(|it| it.waiting() == 0)
                };
                owner.until(is_gone);
                owner.yes(id);
                assert_eq!(owner.acted, 0, "{way:?}, {name}");
                assert_eq!(owner.late_at(), None);
                let is_there = owner.sessions.get(owner.key).is_some();
                let change = Change::Session(owner.key);
                assert_eq!(owner.sessions.take_changes().contains(&change), is_there);
            }
        }
    }
}

#[test]
fn stop_ends_each_call_that_waits_and_those_that_come_after() {
    for way in BOTH {
        let mut owner = connect(way);
        owner.prompt(
            "stubborn
hold
hold",
        );
        owner.call(1, "a");
        // One that no user is asked about, which its owner does not answer yet.
        owner.send("fake-1", 2, "b");
        owner.taken();
        owner.sessions.cancel(owner.key);
        for _ in 0..2 {
            owner.is_told("the user stopped");
        }
        assert!(owner.session().is_cancelling());
        owner.send("fake-1", 3, "a");
        owner.is_told("the user stopped");
        assert!(owner.asked().is_empty());
    }
}

#[test]
fn a_question_goes_with_the_last_call_that_the_agent_gives_up() {
    for way in BOTH {
        let mut owner = connect(way);
        owner.call(1, "a");
        owner.call(2, "a");
        owner.call(3, "b");
        owner.cancel(1);
        owner.cancel(3);
        owner.until(|it| it.asked() == ["a"]);
        let id = owner.first();
        owner.yes(id);
        let answers: Vec<_> = match way {
            // There each one is owed an answer.
            Way::Connection => (0..3).map(|_| owner.answer().is_ok()).collect(),
            Way::Program => vec![owner.answer().is_ok()],
        };
        assert_eq!(answers.iter().filter(|it| **it).count(), 1);
        assert_eq!(owner.acted, 1);
    }
}

#[test]
fn the_user_is_not_asked_about_what_is_given_up_already() {
    for way in BOTH {
        let mut owner = connect(way);
        owner.send("fake-1", 1, "a");
        let request = owner.taken();
        owner.cancel(1);
        // It is heard when the call that comes after it is.
        owner.call(2, "b");
        owner.sessions.ask_user(request, owner.now);
        assert_eq!(owner.asked(), ["b"]);
    }
}

#[test]
fn only_so_many_wait_for_the_user_in_a_chat() {
    let mut owner = connect(Way::Connection);
    for id in 1..=5 {
        owner.call(id, &id.to_string());
    }
    owner.call(6, "6");
    owner.is_told("too many questions");
    let first = owner.first();
    // One that is asked already is not one more.
    owner.call(7, "5");
    assert_eq!(owner.asked().len(), 5);
    owner.yes(first);
    assert_eq!(owner.answer().unwrap(), "done 1");
    owner.call(8, "6");
    assert_eq!(owner.asked(), ["2", "3", "4", "5", "6"]);
}

#[test]
fn nobody_is_asked_until_they_give_in() {
    let mut owner = connect(Way::Connection);
    for id in 1..=5 {
        owner.call(id, &"a".repeat(id));
        let id = owner.first();
        owner.sessions.refuse_tool(id);
        owner.is_told("said no");
    }
    owner.call(6, "aaaaaa");
    owner.is_told("said no to as many");
    assert!(owner.asked().is_empty());
    // They write, and may be asked again.
    owner.prompt("nothing");
    owner.call(7, "aaaaaa");
    assert_eq!(owner.asked(), ["aaaaaa"]);
}

#[test]
fn a_subagent_asks_for_itself_and_is_stopped_with_the_chat() {
    for way in BOTH {
        let mut owner = connect(way);
        let update = json!({"sessionUpdate": "subagent_update", "sessionId": "b"});
        owner.prompt(&format!("update {update}"));
        owner.until(|it| it.sessions.children(it.key).next().is_some());
        let (child, _) = owner.sessions.children(owner.key).next().unwrap();
        owner.send("b", 1, "a");
        owner.until(|it| it.calls == 1);
        owner.call(2, "a");
        let id = owner.first();
        let its = |it: &Owner| {
            let mut all = it.sessions.get(child).unwrap().tool_questions();
            Some(all.next()?.request().id)
        };
        assert!(its(&owner).is_some_and(|it| it != id), "two that ask");
        // The first of all, wherever it was asked.
        let first = owner.sessions.get(child).unwrap().asked_first();
        let other = owner.session().asked_first();
        assert!(first.unwrap().number() < other.unwrap().number());

        owner.sessions.cancel_with_children(owner.key);
        for _ in 0..2 {
            owner.is_told("the user stopped");
        }
        assert_eq!((its(&owner), owner.asked().len()), (None, 0));

        // A no to it counts until the user writes, as one to the chat.
        owner.until(|it| it.session().last_answer().is_some());
        for (call, is_new) in [(3, true), (4, false), (5, true)] {
            if is_new {
                owner.prompt("nothing");
            }
            let before = owner.calls;
            owner.send("b", call, "a");
            owner.until(|it| it.calls > before);
            assert_eq!(its(&owner).is_some(), is_new);
            if let Some(id) = its(&owner) {
                owner.sessions.refuse_tool(id);
            }
            owner.is_told("said no");
            owner.until(|it| it.session().last_answer().is_some());
        }
    }
}

#[test]
fn it_is_in_one_line_with_what_the_agent_asks() {
    let mut owner = connect(Way::Connection);
    let ask = |id: &str| format!("also {}\n", json!({"toolCallId": id, "title": id}));
    owner.prompt(&(ask("before") + "hold"));
    owner.until(|it| it.session().waiting() == 1);
    owner.call(1, "a");
    let is_first = |it: &Owner| matches!(it.session().asked_first(), Some(Asked::Tool(_)));
    assert!(!is_first(&owner) && owner.session().waiting() == 2);
    let before = owner.session().permissions()[0].id;
    owner.sessions.answer(owner.key, before, None);
    assert!(is_first(&owner));
}
