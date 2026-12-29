//! The tools that xmide lends to an agent that knows servers only as programs: the fake agent of
//! `../fake_agent/` starts them. The program is the fake agent too, which carries lines with the
//! same code as xmide does.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use xm_agents::{
    AgentSpec, Content, Failure, News, SessionKey, SessionState, Sessions, Tool, ToolRequest,
    ToolSet, ToolsDoor,
};
use xm_process::LocalPrograms;

const WAIT: Duration = Duration::from_secs(20);
const FAKE: &str = env!("CARGO_BIN_EXE_xm-agents-fake-agent");

/// Who owns the sessions, as a view does.
struct Owner {
    sessions: Sessions,
    news: Receiver<News>,
    /// All that came, as it would be printed.
    printed: String,
    /// What the program answered, once it did as often as was waited for.
    carried: (Sender<Value>, Receiver<Value>),
    since: Instant,
}

enum Next {
    Asked(ToolRequest),
    Answers(Value),
    Nothing,
}

fn folder() -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("carried");
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

fn door() -> ToolsDoor {
    ToolsDoor::new(Path::new(FAKE)).unwrap()
}

fn sets() -> Vec<ToolSet> {
    let set = |name: &str| ToolSet {
        name: name.into(),
        tools: vec![Tool {
            name: "look".into(),
            title: "Look".into(),
            description: "For the tests".into(),
            input: json!({"type": "object"}),
            only_reads: true,
        }],
    };
    vec![set("near"), set("far")]
}

fn spec(arguments: &[&str]) -> AgentSpec {
    let kept = json!([{"sessionId": "old", "title": "Old", "cwd": folder()}]);
    let mut args = vec![format!("--kept={kept}"), "--programs".into()];
    args.extend(arguments.iter().map(ToString::to_string));
    AgentSpec {
        program: FAKE.into(),
        args,
        cwd: folder(),
        subagents: true,
        ..AgentSpec::default()
    }
}

fn start(arguments: &[&str]) -> Owner {
    let (sender, news) = channel();
    let send = move |news| drop(sender.send(news));
    Owner {
        sessions: Sessions::start(&spec(arguments), send).expect("the fake agent starts"),
        news,
        printed: String::new(),
        carried: channel(),
        since: Instant::now(),
    }
}

/// An agent with a session that has the sets, by this door.
fn connect(door: &ToolsDoor) -> (Owner, SessionKey) {
    let mut owner = start(&[]);
    owner.sessions.reach_tools_by(door.clone());
    let key = owner.session();
    (owner, key)
}

fn call(id: impl Into<Value>, meta: Value) -> Value {
    let params = json!({"name": "look", "arguments": {}, "_meta": meta});
    json!({"jsonrpc": "2.0", "id": id.into(), "method": "tools/call", "params": params})
}

fn cancel(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id}})
}

/// Which session it is for, as OpenCode says it.
fn of(session: &str) -> Value {
    json!({"ai.opencode/sessionID": session})
}

fn text(text: &str) -> Vec<Content> {
    vec![Content::Text(text.into())]
}

impl Owner {
    fn receive(&mut self) {
        let news = self.news.recv_timeout(WAIT).expect("something comes");
        self.printed += &format!("{news:?}\n");
        self.sessions.receive(news);
    }

    fn made(&mut self, key: SessionKey) -> SessionKey {
        while self.sessions.get(key).unwrap().state() == SessionState::Starting {
            self.receive();
        }
        key
    }

    fn session(&mut self) -> SessionKey {
        let key = self.sessions.create_with_tools(&folder(), sets());
        self.made(key)
    }

    /// The servers that each session that is open was asked for with.
    fn servers(&self) -> Vec<Value> {
        let (sender, answer) = channel();
        let agent = self.sessions.agent();
        agent.request("_sessions", Value::Null, move |result| {
            let _ = sender.send(result);
        });
        let sessions = answer.recv_timeout(WAIT).unwrap().unwrap();
        let mut sessions = sessions.as_array().unwrap().clone();
        sessions
            .iter_mut()
            .map(|it| it["mcpServers"].take())
            .collect()
    }

    /// Has the agent write lines to the program of its last session, and wait for so many answers.
    fn write(&self, lines: &[Value], count: usize) {
        self.write_in(Value::Null, lines, count);
    }

    /// The same of the session that the agent calls so.
    fn write_in(&self, session: Value, lines: &[Value], count: usize) {
        let carried = self.carried.0.clone();
        let params = json!({"session": session, "lines": lines, "count": count});
        self.sessions
            .agent()
            .request("_carry", params, move |answer| {
                let _ = carried.send(answer.unwrap());
            });
    }

    fn read(&self) -> Vec<Value> {
        let answers = self.carried.1.recv_timeout(WAIT).expect("it answers");
        answers.as_array().unwrap().clone()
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

    /// What comes first: that a tool is to be used, or what the program answers, as when it is
    /// refused. Neither is news by itself.
    fn next(&mut self) -> Next {
        assert!(self.since.elapsed() < 3 * WAIT, "nothing comes");
        if let Some(asked) = self.sessions.take_tool_requests().pop() {
            return Next::Asked(asked);
        }
        if let Ok(answers) = self.carried.1.try_recv() {
            return Next::Answers(answers);
        }
        if let Ok(news) = self.news.recv_timeout(Duration::from_millis(5)) {
            self.sessions.receive(news);
        }
        Next::Nothing
    }

    /// Uses the tool, and does it if it may be used. Who asked, or what the model reads.
    fn look(&mut self, meta: Value) -> Result<ToolRequest, String> {
        self.write(&[call(1, meta)], 1);
        let answer = loop {
            match self.next() {
                Next::Asked(asked) => {
                    assert!(self.sessions.answer_tool(asked.id, Ok(text("a tree"))));
                    assert!(!self.sessions.answer_tool(asked.id, Ok(text("again"))));
                    let answer = self.read().remove(0);
                    let content = json!([{"type": "text", "text": "a tree"}]);
                    let expected = json!({"content": content, "isError": false});
                    assert_eq!(answer["result"], expected);
                    return Ok(asked);
                }
                Next::Answers(answers) => {
                    assert_ne!(answers, json!([]), "the program ended before it answered");
                    break answers[0].clone();
                }
                Next::Nothing => {}
            }
        };
        assert_eq!(answer["result"]["isError"], true, "{answer}");
        Err(answer["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .into())
    }

    /// The program of the last session was cut off: it reads the end.
    fn is_cut_off(&self) -> bool {
        self.write(&[call(1, Value::Null)], 1);
        self.read().is_empty()
    }
}

/// The variables of the first server of a session.
fn env(servers: &Value) -> [String; 2] {
    let text = |at: usize| servers[0]["env"][at]["value"].as_str().unwrap().to_owned();
    [text(0), text(1)]
}

#[test]
fn an_agent_that_knows_only_programs_is_given_each_set_as_one() {
    let door = door();
    let (mut owner, key) = connect(&door);
    let servers = owner.servers().remove(0);
    let names: Vec<_> = servers
        .as_array()
        .unwrap()
        .iter()
        .map(|it| &it["name"])
        .collect();
    assert_eq!(names, ["near", "far"]);
    for server in servers.as_array().unwrap() {
        assert_eq!(server.get("type"), None);
        assert_eq!(server["command"], FAKE);
        // The secret is only in the variables.
        assert_eq!(server["args"], json!(["--carry-tools"]));
    }
    let list = json!({"jsonrpc": "2.0", "id": 5, "method": "tools/list"});
    owner.write(&[list], 1);
    let list = owner.read().remove(0);
    assert_eq!(list["result"]["tools"][0]["name"], "look");

    let asked = owner.look(Value::Null).unwrap();
    assert_eq!((asked.session, asked.lent_to), (key, key));
    assert_eq!((&*asked.set, &*asked.tool), ("near", "look"));
    assert_eq!(asked.folder, folder());
    // It is not served on the connection too, not even if it guesses.
    let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {}});
    let message = json!({"serverId": "near:1", "requestId": "a",
        "method": "tools/call", "params": {"name": "look", "_meta": meta}});
    let asked = json!({"method": "mcp/message", "params": message});
    owner.sessions.agent().request("_ask", asked, |_| {});
    while !owner.printed.contains("no such server") {
        owner.receive();
    }
    assert!(owner.sessions.take_tool_requests().is_empty());
}

#[test]
fn one_that_takes_them_on_its_connection_is_given_no_program() {
    let mut owner = start(&["--tools"]);
    owner.sessions.reach_tools_by(door());
    owner.session();
    for server in owner.servers()[0].as_array().unwrap() {
        assert_eq!(server["type"], "acp");
        assert_eq!((server.get("command"), server.get("env")), (None, None));
    }
}

#[test]
fn an_agent_of_another_machine_is_given_none() {
    let (sender, news) = channel();
    let send = move |news| drop(sender.send(news));
    let sessions = Sessions::start_through(&LocalPrograms, &spec(&[]), send).unwrap();
    let mut owner = Owner {
        sessions,
        news,
        printed: String::new(),
        carried: channel(),
        since: Instant::now(),
    };
    owner.sessions.reach_tools_by(door());
    owner.session();
    assert_eq!(owner.servers(), [json!([])]);
    assert_eq!(owner.sessions.take_tools_problem(), None);
}

#[test]
fn the_tools_are_for_the_session_that_is_named_or_one_under_it() {
    let door = door();
    let (mut owner, key) = connect(&door);
    assert_eq!(owner.look(of("fake-1")).unwrap().session, key);
    let is_not_its = |why: String| why.starts_with("the tools are not for the session that asks");
    for other in [of("other"), json!({"ai.opencode/sessionID": 3})] {
        assert!(is_not_its(owner.look(other).unwrap_err()));
    }

    let child = json!({"sessionUpdate": "subagent_update", "sessionId": "b", "cwd": "/b"});
    let said = json!({"method": "session/update",
        "params": {"sessionId": "fake-1", "update": child}});
    owner.sessions.agent().request("_tell", said, |_| {});
    while owner.sessions.children(key).next().is_none() {
        owner.receive();
    }
    let asked = owner.look(of("b")).unwrap();
    let (child, _) = owner.sessions.children(key).next().unwrap();
    assert_eq!((asked.session, asked.lent_to), (child, key));
    assert_eq!(asked.folder, Path::new("/b"));
    assert_eq!(owner.look(of("fake-1")).unwrap().session, key);
    let why = owner.look(Value::Null).unwrap_err();
    assert!(why.contains("any of them can ask"), "{why}");

    // One session is not another, though the agent is the same.
    let second = owner.session();
    assert!(is_not_its(owner.look(of("fake-1")).unwrap_err()));
    assert_eq!(owner.look(of("fake-2")).unwrap().session, second);
}

#[test]
fn more_than_can_wait_are_told_so_and_a_cancelled_call_has_no_answer() {
    let door = door();
    let (mut owner, _) = connect(&door);
    let calls: Vec<_> = (0..70).map(|it| call(it, Value::Null)).collect();
    owner.write(&calls, 6);
    let asked = owner.asked(64);
    for (at, refused) in owner.read().iter().enumerate() {
        assert_eq!(refused["id"], 64 + at);
        let why = refused["result"]["content"][0]["text"].as_str().unwrap();
        assert!(why.starts_with("Too many requests"), "{why}");
    }
    // There is no room either for what comes in place of one that is cancelled and not done yet.
    owner.write(&[cancel(0), call(70, Value::Null)], 1);
    let answer = loop {
        match owner.next() {
            Next::Answers(answers) => break answers[0].clone(),
            Next::Asked(asked) => panic!("there was room: {asked:?}"),
            Next::Nothing => {}
        }
    };
    assert_eq!(
        (&answer["id"], &answer["result"]["isError"]),
        (&json!(70), &json!(true))
    );
    owner.write(&[], 63);
    for (at, it) in asked.iter().enumerate() {
        let is_wanted = owner.sessions.answer_tool(it.id, Ok(text("done")));
        assert_eq!(is_wanted, at > 0);
    }
    let answers = owner.read();
    let ids: Vec<_> = answers
        .iter()
        .map(|it| it["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, (1..64).collect::<Vec<_>>());
    assert!(owner.look(Value::Null).is_ok());
}

#[test]
fn the_programs_go_with_what_they_were_lent_for() {
    let end = |what: &dyn Fn(&mut Owner, SessionKey, &ToolsDoor)| {
        let door = door();
        let (mut owner, key) = connect(&door);
        // One that waits is not heard of again.
        owner.write(&[call(7, Value::Null)], 1);
        let asked = owner.asked(1).remove(0);
        what(&mut owner, key, &door);
        assert!(owner.read().is_empty());
        let is_closed = owner.sessions.answer_tool(asked.id, Ok(text("late")));
        (owner, is_closed)
    };
    let (mut owner, was_wanted) = end(&|owner, key, _| drop(owner.sessions.close(key)));
    assert!(!was_wanted && owner.is_cut_off());
    // The door is still there for another, with another secret.
    owner.session();
    assert!(owner.look(Value::Null).is_ok());

    let (owner, was_wanted) = end(&|owner, _, _| owner.sessions.take_tools_back());
    assert!(!was_wanted && owner.is_cut_off());

    let (mut owner, _) = end(&|_, _, door| door.close());
    assert!(owner.is_cut_off());
    owner.session();
    assert_eq!(owner.servers()[1], json!([]));
    assert_eq!(owner.sessions.take_tools_problem().unwrap(), "xmide ends");
}

/// Has the agent do what the script says, and waits for its answer.
fn say(owner: &mut Owner, key: SessionKey, script: &str) {
    assert!(owner.sessions.prompt(key, text(script)));
    while owner.sessions.get(key).unwrap().last_answer().is_none() {
        owner.receive();
    }
}

fn seen(owner: &Owner, key: SessionKey) -> (Option<bool>, bool) {
    let session = owner.sessions.get(key).unwrap();
    (session.starts_tools(), session.has_answered_without_tools())
}

#[test]
fn whether_the_program_was_started_by_itself_is_known() {
    let door = door();
    let (mut owner, key) = connect(&door);
    // It came before the session was made, and is told of on a thread of its own.
    while seen(&owner, key).0.is_none() {
        owner.receive();
    }
    say(&mut owner, key, "say done");
    assert_eq!(seen(&owner, key), (Some(true), false));

    let mut owner = start(&["--programs-while=/nowhere"]);
    owner.sessions.reach_tools_by(door.clone());
    let key = owner.session();
    assert_eq!(seen(&owner, key), (None, false));
    say(&mut owner, key, "say done");
    assert_eq!(seen(&owner, key), (None, true));
    // Only the first answer says it, and one that comes later is one that was needed.
    say(&mut owner, key, "say more");
    assert_eq!(seen(&owner, key), (None, false));
    say(&mut owner, key, "start");
    while seen(&owner, key).0.is_none() {
        owner.receive();
    }
    assert_eq!(seen(&owner, key), (Some(false), false));
    // One that came while the first prompt was worked on may have been needed or not.
    let key = owner.session();
    say(&mut owner, key, "start\nsay done");
    assert!(owner.look(Value::Null).is_ok());
    assert_eq!(seen(&owner, key), (None, false));

    // Nothing is said of an agent that was given none.
    let key = owner.sessions.create(&folder());
    owner.made(key);
    say(&mut owner, key, "say done");
    assert_eq!(seen(&owner, key), (None, false));
}

/// This test has the secret, and the agent did not start it.
#[test]
fn a_program_that_is_turned_away_is_told_once() {
    let door = door();
    let mut owner = start(&["--programs-while=/nowhere"]);
    owner.sessions.reach_tools_by(door.clone());
    let key = owner.session();
    let env = env(&owner.servers()[0]);
    for is_first in [true, false] {
        let mut program = std::process::Command::new(FAKE);
        let program = program
            .arg("--carry-tools")
            .stdin(std::process::Stdio::piped());
        let program = program.stderr(std::process::Stdio::null());
        let names = ["XMIDE_TOOLS_SOCKET", "XMIDE_TOOLS_KEY"];
        let mut program = program.envs(names.iter().zip(&env)).spawn().unwrap();
        // Its end is not that of its input.
        let input = program.stdin.take();
        assert!(!program.wait().unwrap().success());
        drop(input);
        owner.receive();
        assert_eq!(owner.sessions.take_refused_tools(), is_first);
    }
    say(&mut owner, key, "say done");
    assert_eq!(seen(&owner, key), (None, false));
}

#[test]
fn what_was_said_before_the_end_is_ignored_after_it() {
    let door = door();
    let (mut owner, key) = connect(&door);
    owner.write(&[call(7, Value::Null)], 1);
    // It is on its way when the session is closed.
    let news = loop {
        let news = owner.news.recv_timeout(WAIT).unwrap();
        if format!("{news:?}").contains("Used") {
            break news;
        }
        owner.sessions.receive(news);
    };
    owner.sessions.take_tools_back();
    owner.sessions.receive(news);
    assert!(owner.sessions.take_tool_requests().is_empty());
    assert!(owner.read().is_empty());
    assert!(owner.sessions.get(key).is_some());
}

#[test]
fn a_session_opened_again_is_given_another_secret() {
    let door = door();
    let mut owner = start(&[]);
    owner.sessions.reach_tools_by(door.clone());
    while owner.sessions.past_abilities().is_none() {
        owner.receive();
    }
    owner.sessions.list_past(&folder());
    while owner.sessions.past().found().is_empty() {
        owner.receive();
    }
    let past = owner.sessions.past().found()[0].clone();
    let (mut keys, mut sockets) = (Vec::new(), Vec::new());
    for _ in 0..2 {
        let key = owner.sessions.open_past(&past, sets()).unwrap();
        owner.made(key);
        assert_eq!(owner.look(of("old")).unwrap().session, key);
        let [socket, secret] = env(owner.servers().last().unwrap());
        assert!(Path::new(&socket).exists());
        keys.push(secret);
        sockets.push(socket);
        owner.sessions.close(key);
        assert!(owner.is_cut_off());
        while owner.sessions.holds(&past) {
            owner.receive();
        }
    }
    assert_ne!(keys[0], keys[1]);
    door.close();
    assert!(!sockets.iter().any(|it| Path::new(it).exists()));
}

#[test]
fn the_secret_is_not_read_in_what_the_agent_refuses_nor_in_what_is_printed() {
    for how in ["--quote", "--quote-later"] {
        let door = door();
        let mut owner = start(&[how]);
        owner.sessions.reach_tools_by(door.clone());
        let key = owner.session();
        if how == "--quote-later" {
            assert!(owner.sessions.prompt(key, text("hello")));
            while owner.sessions.get(key).unwrap().last_answer().is_none() {
                owner.receive();
            }
        }
        let session = owner.sessions.get(key).unwrap();
        let refused = match (session.failure(), session.last_answer()) {
            (Some(Failure::Refused(error)), _) | (_, Some(Err(error))) => format!("{error:?}"),
            other => panic!("not refused: {other:?}"),
        };
        for said in [&refused, &owner.printed] {
            assert!(said.contains("[hidden]"), "{said}");
            // No run of letters is as long as a secret.
            let is_secret =
                |it: &str| it.len() >= 32 && it.chars().all(|it| it.is_ascii_hexdigit());
            let mut words = said.split(|it: char| !it.is_ascii_alphanumeric());
            assert!(!words.any(is_secret), "{said}");
        }
    }
}

#[test]
fn a_door_whose_folder_was_cleared_has_another_after_it() {
    let door = door();
    let (mut owner, _) = connect(&door);
    let [first, _] = env(&owner.servers()[0]);
    std::fs::remove_dir_all(Path::new(&first).parent().unwrap()).unwrap();
    owner.session();
    let [second, _] = env(&owner.servers()[1]);
    assert_ne!(first, second);
    assert!(owner.look(Value::Null).is_ok());
    // Who came before goes on.
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    owner.write_in("fake-1".into(), &[ping], 1);
    assert_eq!(owner.read().len(), 1);
    // And there it stays.
    owner.session();
    assert_eq!(env(&owner.servers()[2])[0], second);
}

#[test]
fn a_program_that_is_not_there_any_more_is_not_given_to_the_agent() {
    /// Taken away with the test, however it ends.
    struct Moved(PathBuf);
    impl Drop for Moved {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    // Each run has one of its own, and always a new file: macOS can kill a program that was written
    // over one it ran before, and goes on to until the file is another.
    let moved = Moved(folder().join(format!("moved-{}", std::process::id())));
    let program = &moved.0;
    let _ = std::fs::remove_file(program);
    std::fs::copy(FAKE, program).unwrap();
    let door = ToolsDoor::new(program).unwrap();
    let (mut owner, _) = connect(&door);
    assert_eq!(owner.sessions.take_tools_problem(), None);
    assert!(owner.look(Value::Null).is_ok());
    assert!(ToolsDoor::new(Path::new("moved")).is_none());
    std::fs::remove_file(program).unwrap();
    // It works as one without tools, and why is said once.
    let key = owner.session();
    assert_eq!(owner.sessions.get(key).unwrap().state(), SessionState::Idle);
    assert_eq!(owner.servers()[1], json!([]));
    let why = owner.sessions.take_tools_problem().unwrap();
    let gone = format!("{} is not there any more", program.display());
    assert!(why.contains(&gone), "{why}");
    assert_eq!(owner.sessions.take_tools_problem(), None);
    // Another is at its place, as after a build: that one is started.
    std::fs::copy(FAKE, program).unwrap();
    owner.session();
    assert!(owner.look(Value::Null).is_ok());
}
