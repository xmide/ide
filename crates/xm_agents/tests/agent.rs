//! An agent from its start to its end, with the fake agent of `../fake_agent/`.

use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use xm_agents::{
    Agent, AgentEvent, AgentSpec, AuthKind, Exit, RequestError, RequestId, ResponseError,
    STOP_TIMEOUT,
};

const WAIT: Duration = Duration::from_secs(20);

/// The folder the agents of these tests run in, as the system names it.
fn folder() -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("a project #1");
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

/// Starts the fake agent, told to misbehave as `arguments` say.
fn start(arguments: &[&str]) -> (Agent, Receiver<AgentEvent>) {
    let spec = AgentSpec {
        program: env!("CARGO_BIN_EXE_xm-agents-fake-agent").into(),
        args: arguments.iter().map(ToString::to_string).collect(),
        env: vec![("FAKE".into(), "yes".into())],
        cwd: folder(),
        subagents: false,
        provider: None,
    };
    let (sender, events) = channel();
    let agent = Agent::start(&spec, move |event| {
        let _ = sender.send(event);
    });
    (agent.expect("the fake agent starts"), events)
}

/// The same, and it is ready.
fn connect(arguments: &[&str]) -> (Agent, Receiver<AgentEvent>) {
    let (agent, events) = start(arguments);
    assert!(matches!(next(&events), AgentEvent::Ready));
    (agent, events)
}

/// What the agent did next, other than print on its standard error.
fn next(events: &Receiver<AgentEvent>) -> AgentEvent {
    loop {
        let event = events.recv_timeout(WAIT);
        match event.expect("the agent does something") {
            AgentEvent::Stderr(_) => {}
            event => return event,
        }
    }
}

/// The agent's end, which must be the next event and the last.
fn exit(events: &Receiver<AgentEvent>) -> Exit {
    let event = next(events);
    let AgentEvent::Exited(exit) = event else {
        panic!("the agent did something else first: {event:?}");
    };
    // The callback is dropped: nothing more can come.
    let after = events.recv_timeout(WAIT);
    assert!(after.is_err(), "something after the end");
    exit
}

fn ended(code: Option<i32>, requested: bool, error: Option<&str>) -> Exit {
    Exit {
        code,
        requested,
        error: error.map(str::to_string),
        left: None,
    }
}

/// A request whose answer can be waited for.
fn ask(agent: &Agent, method: &str, params: Value) -> Receiver<Result<Value, RequestError>> {
    let (sender, answer) = channel();
    agent.request(method, params, move |result| {
        let _ = sender.send(result);
    });
    answer
}

/// The next event, a request to be answered: its id and what it is.
fn asked(events: &Receiver<AgentEvent>) -> (RequestId, String, Value) {
    match next(events) {
        AgentEvent::Request { id, method, params } => (id, method, params),
        other => panic!("not a request: {other:?}"),
    }
}

/// The next event, what the agent was answered to a request of its own.
fn answered(events: &Receiver<AgentEvent>) -> Value {
    match next(events) {
        AgentEvent::Notification { method, params } if method == "_answer" => params,
        other => panic!("not an answer: {other:?}"),
    }
}

#[test]
fn an_agent_is_started_in_its_folder_greeted_and_closed() {
    let (agent, events) = start(&[]);
    assert!(matches!(next(&events), AgentEvent::Ready));
    let details = agent.details().unwrap();
    assert!(details.supports("loadSession") && details.supports("sessionCapabilities.list"));
    let info = details.info.as_ref().unwrap();
    assert_eq!((&*info.name, &*info.version), ("fake", "0.1"));
    assert_eq!(info.title.as_deref(), Some("Fake Agent"));
    let kinds: Vec<_> = details.auth_methods.iter().map(|it| &it.kind).collect();
    let login = AuthKind::Terminal {
        args: vec!["login".into()],
        env: Vec::new(),
    };
    assert_eq!(kinds, [&AuthKind::Agent, &login]);

    let started = ask(&agent, "_start", Value::Null);
    let client = json!({"name": "xmide", "title": "xmide", "version": env!("CARGO_PKG_VERSION")});
    let can = json!({"auth": {"terminal": true}, "elicitation": {"form": {}, "url": {}},
        "session": {"configOptions": {"boolean": {}}, "notices": {}, "compaction": {},
            "cursors": {}},
        "_meta": {"terminal_output_delta": true}});
    let greeting = json!({"protocolVersion": 1, "clientCapabilities": can, "clientInfo": client});
    let expected = json!({"folder": folder(), "variable": "yes", "greeting": greeting});
    assert_eq!(started.recv_timeout(WAIT).unwrap(), Ok(expected));

    // Told to end, it does by itself.
    assert!(!agent.is_closing());
    agent.close();
    agent.close();
    assert!(agent.is_closing());
    assert_eq!(exit(&events), ended(Some(0), true, None));
    // Asked too late.
    let late = ask(&agent, "_echo", Value::Null);
    assert_eq!(late.try_recv().unwrap(), Err(RequestError::Closed));
}

#[test]
fn requests_are_answered_in_both_directions_and_from_any_thread() {
    let (agent, events) = connect(&[]);
    let text = json!({"text": "two\nlines, caf\u{e9}"});
    let echo = ask(&agent, "_echo", text.clone());
    assert_eq!(echo.recv_timeout(WAIT).unwrap(), Ok(text));
    let unknown = ask(&agent, "_nothing", Value::Null);
    let Err(RequestError::Response(error)) = unknown.recv_timeout(WAIT).unwrap() else {
        panic!("answered");
    };
    assert_eq!(error.code, ResponseError::METHOD_NOT_FOUND);

    // Two questions of the agent's, answered in the other order and on another thread.
    let agent = Arc::new(agent);
    for number in 1..=2 {
        let question = json!({"method": "session/request_permission", "params": number});
        ask(&agent, "_ask", question);
    }
    let (first, method, params) = asked(&events);
    assert_eq!(
        (method.as_str(), params),
        ("session/request_permission", json!(1))
    );
    let (second, ..) = asked(&events);
    let answering = agent.clone();
    let answers = thread::spawn(move || {
        answering.respond(&second, Ok(json!("b")));
        answering.respond(&first, Ok(json!("a")));
    });
    answers.join().unwrap();
    for (id, result) in [("ask-2", "b"), ("ask-1", "a")] {
        let expected = json!({"jsonrpc": "2.0", "id": id, "result": result});
        assert_eq!(answered(&events), expected);
    }

    // What this client does not do is said without asking anybody.
    for method in ["fs/read_text_file", "terminal/create", "_extension"] {
        ask(&agent, "_ask", json!({"method": method}));
        let error = &answered(&events)["error"];
        assert_eq!(error["code"], ResponseError::METHOD_NOT_FOUND, "{method}");
    }
}

#[test]
fn a_request_is_cancelled_in_both_directions() {
    let (agent, events) = connect(&[]);
    let (sender, answer) = channel();
    let call = agent.request("_wait", Value::Null, move |result| {
        let _ = sender.send(result);
    });
    let echo = ask(&agent, "_echo", json!(1));
    assert_eq!(echo.recv_timeout(WAIT).unwrap(), Ok(json!(1)));
    assert!(
        answer.try_recv().is_err(),
        "answered before it was cancelled"
    );
    agent.cancel(call);
    let Err(RequestError::Response(error)) = answer.recv_timeout(WAIT).unwrap() else {
        panic!("answered");
    };
    assert_eq!(error.code, ResponseError::CANCELLED);
    // It has its answer: nothing is sent.
    agent.cancel(call);

    let question = json!({"method": "session/request_permission", "cancel": true});
    ask(&agent, "_ask", question);
    let (id, ..) = asked(&events);
    let AgentEvent::Cancelled(cancelled) = next(&events) else {
        panic!("not cancelled");
    };
    assert_eq!(cancelled, id);
    let outcome = json!({"outcome": {"outcome": "cancelled"}});
    agent.respond(&id, Ok(outcome.clone()));
    assert_eq!(answered(&events)["result"], outcome);
}

#[test]
fn an_agent_that_cannot_be_talked_to_is_disconnected_with_the_reason() {
    let (agent, events) = start(&["--version=2"]);
    let reason = "it speaks version 2 of the protocol, and xmide speaks version 1";
    assert_eq!(exit(&events), ended(None, false, Some(reason)));
    assert!(agent.details().is_none());

    let (_agent, events) = start(&["--refuse"]);
    let reason = "it refused initialize: not today (code -32603)";
    assert_eq!(exit(&events), ended(None, false, Some(reason)));

    let (_agent, events) = start(&["--long-line"]);
    let reason = "malformed message: a line of more than 67108864 bytes";
    assert_eq!(exit(&events), ended(None, false, Some(reason)));

    let missing = AgentSpec {
        program: "/nowhere/xm-missing-agent".into(),
        cwd: folder(),
        ..AgentSpec::default()
    };
    let error = Agent::start(&missing, |_| {}).err().expect("not started");
    assert!(error.not_found);
    assert_eq!(error.program, "/nowhere/xm-missing-agent");
}

#[test]
fn an_agent_that_ends_by_itself_is_reported_with_what_it_printed() {
    for how in ["--crash", "--slow-crash"] {
        let (agent, events) = start(&[how]);
        let mut printed = String::new();
        let died = loop {
            match events.recv_timeout(WAIT).unwrap() {
                AgentEvent::Stderr(text) => printed.push_str(&text),
                AgentEvent::Exited(exit) => break exit,
                AgentEvent::Ready => {}
                other => panic!("unexpected {other:?}"),
            }
        };
        assert_eq!(printed, "the fake agent crashes\n");
        assert_eq!(died, ended(Some(3), false, None));
        let late = ask(&agent, "_echo", Value::Null);
        assert_eq!(late.recv_timeout(WAIT).unwrap(), Err(RequestError::Closed));
    }
}

#[cfg(unix)]
#[test]
fn an_agent_that_closed_its_output_can_finish_what_it_does() {
    let file = folder().join(format!("saved-{}", std::process::id()));
    let (agent, events) = connect(&[&format!("--save={}", file.display())]);
    agent.close();
    assert_eq!(exit(&events), ended(Some(0), true, None));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "saved\n");
    std::fs::remove_file(file).unwrap();
}

#[test]
fn the_values_of_its_variables_are_not_shown() {
    let spec = AgentSpec {
        env: vec![("API_KEY".into(), "secret".into())],
        ..AgentSpec::default()
    };
    let shown = format!("{spec:?}");
    assert!(
        shown.contains("API_KEY") && !shown.contains("secret"),
        "{shown}"
    );
}

#[test]
fn lines_that_are_not_messages_are_reported_and_the_agent_goes_on() {
    let (agent, events) = start(&["--stray"]);
    for expected in [
        "Fake agent is starting...",
        r#"{"level":"info","text":"ready"}"#,
    ] {
        let AgentEvent::BrokenLine { line, .. } = next(&events) else {
            panic!("not reported");
        };
        assert_eq!(line, expected);
    }
    assert!(matches!(next(&events), AgentEvent::Ready));
    let echo = ask(&agent, "_echo", json!(1));
    assert_eq!(echo.recv_timeout(WAIT).unwrap(), Ok(json!(1)));

    // One that prints nothing else is no agent.
    let (_agent, events) = start(&["--noise"]);
    let exit = loop {
        match next(&events) {
            AgentEvent::BrokenLine { line, .. } => assert_eq!(line, "y"),
            AgentEvent::Exited(exit) => break exit,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(
        exit.error
            .unwrap()
            .starts_with("malformed message: not JSON")
    );
}

/// The fake agent, and a connection that a process it started holds open.
fn with_child(arguments: &[&str]) -> (Agent, Receiver<AgentEvent>, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let child = format!("--child={}", listener.local_addr().unwrap());
    let mut all = vec![child.as_str()];
    all.extend(arguments);
    let (agent, events) = connect(&all);
    let (held, _) = listener.accept().unwrap();
    held.set_read_timeout(Some(WAIT)).unwrap();
    (agent, events, held)
}

/// Whether the process that held it ended: the system closes it then.
fn is_let_go(mut held: TcpStream) -> bool {
    match held.read(&mut [0]) {
        Ok(read) => read == 0,
        // Reset is also closed; not so that nothing was read in time.
        Err(error) => error.kind() == std::io::ErrorKind::ConnectionReset,
    }
}

#[test]
fn closing_ends_the_agent_and_the_processes_it_started() {
    // It ends by itself, and leaves the process it started.
    let (agent, events, held) = with_child(&[]);
    agent.close();
    assert_eq!(exit(&events), ended(Some(0), true, None));
    assert!(is_let_go(held));

    // It does not end when it is told to.
    let (agent, events, held) = with_child(&["--stay"]);
    let told = Instant::now();
    agent.close();
    assert_eq!(exit(&events), ended(None, true, None));
    assert!(told.elapsed() >= STOP_TIMEOUT);
    assert!(is_let_go(held));

    // The IDE quits before its time is over, or without having told it: it is not waited for.
    for told_before in [true, false] {
        let (agent, events, held) = with_child(&["--stay"]);
        let told = Instant::now();
        if told_before {
            agent.close();
        }
        agent.end();
        assert!(is_let_go(held));
        assert_eq!(exit(&events), ended(None, true, None));
        assert!(told.elapsed() < STOP_TIMEOUT);
        // It has ended already.
        agent.end();
    }

    // Dropped without a word.
    let (agent, events, held) = with_child(&["--stay"]);
    drop(agent);
    assert_eq!(exit(&events), ended(None, false, None));
    assert!(is_let_go(held));
}
