//! The tools that xmide lends to an agent, asked for by the fake agent of `../fake_agent/` over
//! its connection.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use xm_agents::{
    AgentEvent, AgentSpec, Content, News, SessionKey, SessionState, Sessions, Tool, ToolRequest,
    ToolSet,
};

const WAIT: Duration = Duration::from_secs(20);

/// Who owns the sessions, as a view does.
struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
    /// What the agent was answered, by the number of its request.
    answers: Vec<(String, Value)>,
    /// How many requests it was told to send.
    sent: usize,
}

fn folder() -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("tools");
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

/// A set with a tool of the same name.
fn set(name: &str) -> ToolSet {
    ToolSet {
        name: name.into(),
        tools: vec![Tool {
            name: name.into(),
            title: name.into(),
            description: "For the tests".into(),
            input: json!({"type": "object"}),
            only_reads: true,
        }],
    }
}

fn start(arguments: &[&str]) -> Owner {
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args: arguments.iter().map(ToString::to_string).collect(),
        cwd: folder(),
        ..AgentSpec::default()
    };
    let (sender, news) = channel();
    let sessions = Sessions::start(&spec, move |news| {
        let _ = sender.send(news);
    });
    Owner {
        sessions: sessions.expect("the fake agent starts"),
        news,
        answers: Vec::new(),
        sent: 0,
    }
}

/// An agent that takes tools, with a session that has the set `look`, and its server.
fn connect() -> (Owner, SessionKey, String) {
    let mut owner = start(&["--tools"]);
    let (key, server) = owner.session("look");
    (owner, key, server)
}

fn meta() -> Value {
    json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {}})
}

/// The message that uses the tool `look`, as the request `request` of the agent.
fn look(server: &str, request: &str) -> Value {
    json!({"serverId": server, "requestId": request, "method": "tools/call",
        "params": {"name": "look", "arguments": {"at": request}, "_meta": meta()}})
}

impl Owner {
    fn receive(&mut self) {
        let news = self.news.recv_timeout(WAIT).expect("something comes");
        if let Some(AgentEvent::Notification { method, params }) = self.sessions.receive(news)
            && method == "_answer"
        {
            let id = params["id"].as_str().unwrap().to_owned();
            self.answers.push((id, params));
        }
    }

    /// A session with the set `name`, once the agent asked for its tools, and its server.
    fn session(&mut self, name: &str) -> (SessionKey, String) {
        let key = self.sessions.create_with_tools(&folder(), vec![set(name)]);
        while self.sessions.get(key).unwrap().state() == SessionState::Starting {
            self.receive();
        }
        self.sent += 1;
        let list = self.answer(self.sent);
        assert_eq!(list["result"]["result"]["tools"][0]["name"], name);
        let servers = &self.declared().pop().unwrap()["mcpServers"];
        assert_eq!(
            (&servers[0]["type"], &servers[0]["name"]),
            (&json!("acp"), &json!(name))
        );
        assert_eq!(servers.as_array().unwrap().len(), 1);
        (key, servers[0]["serverId"].as_str().unwrap().into())
    }

    /// What each session that is open was asked for with.
    fn declared(&self) -> Vec<Value> {
        let (sender, answer) = channel();
        let agent = self.sessions.agent();
        agent.request("_sessions", Value::Null, move |result| {
            let _ = sender.send(result);
        });
        let sessions = answer.recv_timeout(WAIT).unwrap().unwrap();
        sessions.as_array().unwrap().clone()
    }

    /// Has the agent send a message to a server. Its number.
    fn send(&mut self, message: &Value, cancel: bool) -> usize {
        let asked = json!({"method": "mcp/message", "params": message, "cancel": cancel});
        self.sessions.agent().request("_ask", asked, |_| {});
        self.sent += 1;
        self.sent
    }

    /// What the agent is answered to its request with this number. It gets one answer.
    fn answer(&mut self, number: usize) -> Value {
        let id = format!("ask-{number}");
        loop {
            if let Some(at) = self.answers.iter().position(|(it, _)| *it == id) {
                return self.answers.remove(at).1;
            }
            self.receive();
        }
    }

    fn ask(&mut self, message: &Value) -> Value {
        let number = self.send(message, false);
        self.answer(number)
    }

    /// The code that a message is refused with.
    fn refusal(&mut self, message: &Value) -> i64 {
        self.ask(message)["error"]["code"].as_i64().unwrap()
    }

    /// The next `count` requests for tools.
    fn asked(&mut self, count: usize) -> Vec<ToolRequest> {
        let mut asked = self.sessions.take_tool_requests();
        while asked.len() < count {
            self.receive();
            asked.extend(self.sessions.take_tool_requests());
        }
        assert_eq!(asked.len(), count);
        asked
    }
}

fn text(text: &str) -> Vec<Content> {
    vec![Content::Text(text.into())]
}

#[test]
fn an_agent_that_takes_tools_is_given_them_and_uses_one() {
    let (mut owner, key, server) = connect();
    let number = owner.send(&look(&server, "a"), false);
    let asked = owner.asked(1).remove(0);
    assert_eq!(
        (asked.session, &*asked.set, &*asked.tool),
        (key, "look", "look")
    );
    assert_eq!(asked.arguments["at"], "a");
    assert!(owner.sessions.take_tool_requests().is_empty(), "taken once");
    assert!(owner.sessions.answer_tool(asked.id, Ok(text("a tree"))));
    assert!(!owner.sessions.answer_tool(asked.id, Ok(text("again"))));
    let answer = owner.answer(number);
    let result = &answer["result"]["result"];
    assert_eq!(
        result["content"],
        json!([{"type": "text", "text": "a tree"}])
    );
    assert_eq!(
        (&result["resultType"], &result["isError"]),
        (&json!("complete"), &json!(false))
    );

    // Its name is free again. What went wrong is for the model.
    let number = owner.send(&look(&server, "a"), false);
    let asked = owner.asked(1).remove(0);
    owner
        .sessions
        .answer_tool(asked.id, Err("It is dark.".into()));
    let answer = owner.answer(number);
    let result = &answer["result"]["result"];
    assert_eq!(
        (&result["content"][0]["text"], &result["isError"]),
        (&json!("It is dark."), &json!(true))
    );
}

#[test]
fn an_agent_that_does_not_take_them_works_as_before() {
    let mut owner = start(&[]);
    let key = owner
        .sessions
        .create_with_tools(&folder(), vec![set("look")]);
    while owner.sessions.get(key).unwrap().state() == SessionState::Starting {
        owner.receive();
    }
    assert_eq!(
        owner.declared(),
        [json!({"cwd": folder(), "mcpServers": []})]
    );
    // Not even if it guesses.
    assert_eq!(owner.refusal(&look("look:1", "a")), -32002);
    assert!(owner.sessions.prompt(key, text("hello")));
}

#[test]
fn what_makes_no_sense_is_refused_and_the_rest_goes_on() {
    let (mut owner, key, server) = connect();
    let with = |name: &str, value: Value| {
        let mut message = look(&server, "x");
        message[name] = value;
        message
    };
    let huge = json!({"name": "look", "arguments": {"at": "x".repeat(2 * 1024 * 1024)}});
    for (message, code) in [
        (Value::Null, -32602),
        (json!({}), -32602),
        (with("requestId", Value::Null), -32602),
        (with("serverId", json!("other")), -32002),
        (with("sessionId", json!("other")), -32602),
        (with("params", huge), -32602),
    ] {
        assert_eq!(owner.refusal(&message), code);
    }
    // Errors of the server are not of the message.
    let sudo = json!({"name": "sudo", "_meta": meta()});
    for (message, code) in [
        (with("params", sudo), -32602),
        (with("params", Value::Null), -32602),
        (with("method", json!("tools/burn")), -32601),
    ] {
        let answer = owner.ask(&message);
        assert_eq!(answer["result"]["error"]["code"], code, "{answer}");
    }
    // An agent cannot greet here, so it is not told of the versions that do.
    let found = owner.ask(&with("method", json!("server/discover")));
    let spoken = &found["result"]["result"]["supportedVersions"];
    assert_eq!(*spoken, json!(["2026-07-28"]));
    assert!(owner.sessions.take_tool_requests().is_empty());

    let number = owner.send(&with("sessionId", json!("fake-1")), false);
    let asked = owner.asked(1).remove(0);
    assert_eq!(asked.session, key);
    // While it waits, its name is taken.
    assert_eq!(owner.refusal(&look(&server, "x")), -32602);
    owner.sessions.answer_tool(asked.id, Ok(text("fine")));
    assert!(owner.answer(number)["result"]["result"].is_object());
}

#[test]
fn a_request_that_is_cancelled_is_answered_once() {
    let (mut owner, _, server) = connect();
    // Before anybody took it, or after.
    let number = owner.send(&look(&server, "a"), true);
    assert_eq!(owner.answer(number)["error"]["code"], -32800);
    assert!(owner.sessions.take_tool_requests().is_empty());

    let number = owner.send(&look(&server, "a"), true);
    let asked = owner.asked(1).remove(0);
    assert_eq!(owner.answer(number)["error"]["code"], -32800);
    assert!(!owner.sessions.answer_tool(asked.id, Ok(text("late"))));
    // Cancelled when it has its answer already.
    let list = json!({"serverId": server, "requestId": "b", "method": "tools/list",
        "params": {"_meta": meta()}});
    let number = owner.send(&list, true);
    assert!(owner.answer(number)["result"]["result"].is_object());
    assert_eq!(owner.refusal(&json!({})), -32602);
    assert!(owner.answers.is_empty(), "{:?}", owner.answers);
}

#[test]
fn more_than_can_wait_are_refused() {
    let (mut owner, _, server) = connect();
    let numbers: Vec<_> = (0..70)
        .map(|it| owner.send(&look(&server, &it.to_string()), false))
        .collect();
    for number in &numbers[64..] {
        assert_eq!(owner.answer(*number)["error"]["code"], -32004);
    }
    let asked = owner.asked(64);
    let order: Vec<_> = asked.iter().map(|it| it.arguments["at"].clone()).collect();
    let expected: Vec<_> = (0..64).map(|it| json!(it.to_string())).collect();
    assert_eq!(order, expected);
    for it in &asked {
        assert!(owner.sessions.answer_tool(it.id, Ok(text("done"))));
    }
    for number in &numbers[..64] {
        assert!(owner.answer(*number)["result"]["result"].is_object());
    }
    owner.send(&look(&server, "more"), false);
    owner.asked(1);
}

#[test]
fn each_session_has_its_own_and_they_go_with_it() {
    let (mut owner, first, one) = connect();
    let (second, two) = owner.session("look");
    assert_ne!(one, two, "the sets have one name, as in xmide");
    // It is not the first that says it is the second.
    let mut message = look(&one, "a");
    message["sessionId"] = json!("fake-2");
    assert_eq!(owner.refusal(&message), -32602);

    let number = owner.send(&look(&one, "a"), false);
    let asked = owner.asked(1).remove(0);
    assert_eq!(asked.session, first);
    owner.sessions.close(first);
    assert_eq!(owner.answer(number)["error"]["code"], -32800);
    assert!(!owner.sessions.answer_tool(asked.id, Ok(text("late"))));
    assert_eq!(owner.refusal(&look(&one, "b")), -32002);

    owner.send(&look(&two, "a"), false);
    let asked = owner.asked(1).remove(0);
    assert_eq!(asked.session, second);
    // The agent is gone: nobody waits.
    owner.sessions.agent().end();
    while owner.sessions.get(second).unwrap().state() != SessionState::Ended {
        owner.receive();
    }
    assert!(!owner.sessions.answer_tool(asked.id, Ok(text("late"))));
}

#[test]
fn a_session_that_was_not_made_serves_nothing() {
    let mut owner = start(&["--tools", "--same-id"]);
    let (_, first) = owner.session("look");
    let failed = owner
        .sessions
        .create_with_tools(&folder(), vec![set("look")]);
    while owner.sessions.get(failed).unwrap().state() != SessionState::Failed {
        owner.receive();
    }
    owner.sent += 1;
    let second = owner.declared().pop().unwrap()["mcpServers"][0]["serverId"].clone();
    let mut message = look(&first, "a");
    message["serverId"] = second;
    assert_eq!(owner.refusal(&message), -32002);
    let number = owner.send(&look(&first, "a"), false);
    let asked = owner.asked(1).remove(0);
    assert!(owner.sessions.answer_tool(asked.id, Ok(text("fine"))));
    assert!(owner.answer(number)["result"]["result"].is_object());
}

#[test]
fn what_waits_is_answered_when_the_session_is_not_made() {
    let mut owner = start(&["--tools", "--eager", "--signed-out"]);
    let key = owner
        .sessions
        .create_with_tools(&folder(), vec![set("look")]);
    let asked = owner.asked(1).remove(0);
    assert_eq!(asked.session, key);
    owner.sessions.ask_user(asked.clone(), Instant::now());
    assert!(owner.answer(1)["result"]["result"].is_object());
    let refused = owner.answer(2);
    assert_eq!(refused["error"]["code"], -32800, "{refused}");
    assert_eq!(
        owner.sessions.get(key).unwrap().state(),
        SessionState::Failed
    );
    assert_eq!(owner.sessions.get(key).unwrap().waiting(), 0);
    assert_eq!(owner.sessions.allow_tool(asked.id), None);
    assert!(!owner.sessions.answer_tool(asked.id, Ok(text("late"))));
}

#[test]
fn the_id_of_a_request_counts_in_its_size() {
    let (mut owner, _, server) = connect();
    let id = "x".repeat(2 * 1024 * 1024);
    let asked = json!({"method": "mcp/message", "params": look(&server, "a"), "id": id});
    owner.sessions.agent().request("_ask", asked, |_| {});
    while owner.answers.is_empty() {
        owner.receive();
    }
    let (its, answer) = owner.answers.remove(0);
    assert!(its == id, "it is answered as it asked");
    assert_eq!(answer["error"]["code"], -32602);
    assert!(owner.sessions.take_tool_requests().is_empty());
}
