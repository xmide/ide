//! A debug adapter from its start to its end, with the fake adapter of `../fake_adapter/`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use xm_dap::{AdapterEvent, AdapterSpec, DebugAdapter, Exit, STOP_TIMEOUT, Start, StartError};
use xm_process::{LocalPrograms, Pipes, Program, Programs};

const WAIT: Duration = Duration::from_secs(20);

/// The folder the adapters of these tests run in, as the system names it.
fn folder() -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("a project #1");
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
}

fn spec(arguments: &[&str], start: Start) -> AdapterSpec {
    AdapterSpec {
        program: env!("CARGO_BIN_EXE_xm-dap-fake-adapter").into(),
        args: arguments.iter().map(ToString::to_string).collect(),
        cwd: folder(),
        adapter_id: "fake".into(),
        start,
        configuration: json!({"program": "app", "stopOnEntry": true}),
        ..AdapterSpec::default()
    }
}

/// The programs of this machine, with something to do before one of them is killed, on the
/// thread that kills it.
struct BeforeKilling<F>(F);

impl<F: Fn() + Clone + Send + Sync + 'static> Programs for BeforeKilling<F> {
    fn start(
        &self,
        program: &str,
        args: &[String],
        _env: &[(String, String)],
        folder: &Path,
    ) -> Result<(Program, Pipes), StartError> {
        let mut command = Command::new(program);
        command.args(args).current_dir(folder);
        let first = self.0.clone();
        let there = move |_| {
            first();
            Ok(())
        };
        Program::start_command(command, program, Some(Box::new(there)))
    }
}

/// For a program that ends by itself once told to: on a busy machine that can take longer
/// than `STOP_TIMEOUT`, and it is not to be killed while the test still waits for it.
fn patient() -> impl Programs {
    BeforeKilling(|| thread::sleep(WAIT))
}

/// Starts the fake adapter, told to misbehave as `arguments` say.
fn start(arguments: &[&str], start: Start) -> (DebugAdapter, Receiver<AdapterEvent>) {
    start_through(&LocalPrograms, arguments, start)
}

fn start_through(
    programs: &dyn Programs,
    arguments: &[&str],
    start: Start,
) -> (DebugAdapter, Receiver<AdapterEvent>) {
    let (sender, events) = channel();
    let adapter = DebugAdapter::start_through(programs, spec(arguments, start), move |event| {
        let _ = sender.send(event);
    });
    (adapter.expect("the fake adapter starts"), events)
}

/// What the adapter did next, other than print on its standard error.
fn next(events: &Receiver<AdapterEvent>) -> AdapterEvent {
    loop {
        let event = events.recv_timeout(WAIT);
        match event.expect("the adapter does something") {
            AdapterEvent::Stderr(_) => {}
            event => return event,
        }
    }
}

/// The adapter's end, which must be the next event and the last.
fn exit(events: &Receiver<AdapterEvent>) -> Exit {
    let AdapterEvent::Exited(exit) = next(events) else {
        panic!("the adapter did something else first");
    };
    // The callback is dropped with the connection's thread: nothing more can come.
    assert!(
        events.recv_timeout(WAIT).is_err(),
        "something after the end"
    );
    exit
}

/// Takes the adapter from its greeting to the program running.
fn configure(adapter: &DebugAdapter, events: &Receiver<AdapterEvent>) {
    assert!(matches!(next(events), AdapterEvent::Initialized));
    adapter.configuration_done();
    assert!(matches!(next(events), AdapterEvent::Started));
}

fn event(events: &Receiver<AdapterEvent>) -> (String, Value) {
    match next(events) {
        AdapterEvent::Event { event, body } => (event, body),
        other => panic!("not an event: {other:?}"),
    }
}

fn ended(code: Option<i32>, requested: bool) -> Exit {
    Exit {
        code,
        requested,
        error: None,
    }
}

#[test]
fn an_adapter_is_started_in_its_folder_greeted_configured_talked_to_and_stopped() {
    let (adapter, events) = start_through(&patient(), &[], Start::Launch);
    assert!(adapter.capabilities().is_none());
    assert!(!adapter.supports("supportsConfigurationDoneRequest"));

    // It waits for the configuration before it says the program was launched.
    assert!(matches!(next(&events), AdapterEvent::Initialized));
    assert!(adapter.supports("supportsConfigurationDoneRequest"));
    assert!(!adapter.supports("supportsTerminateRequest"));
    assert!(!adapter.supports("supportsStepBack"));
    assert!(adapter.capabilities().unwrap().is_object());
    assert!(events.recv_timeout(Duration::from_millis(200)).is_err());
    adapter.configuration_done();
    assert!(matches!(next(&events), AdapterEvent::Started));

    // It runs in the folder, was greeted as the protocol says, and got the configuration.
    let (name, body) = event(&events);
    assert_eq!(name, "output");
    assert_eq!(body["output"].as_str(), folder().to_str());
    let greeting = json!({"clientID": "xmide", "clientName": "xmide", "adapterID": "fake",
        "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path",
        "supportsVariableType": true});
    let expected = json!({"command": "launch", "greeting": greeting,
        "arguments": {"program": "app", "stopOnEntry": true}});
    assert_eq!(body["data"], expected);

    // Its requests are answered, and it answers ours.
    let AdapterEvent::Request {
        id,
        command,
        arguments,
    } = next(&events)
    else {
        panic!("not a request");
    };
    assert_eq!(command, "runInTerminal");
    assert_eq!(arguments, json!({"args": ["ls"]}));
    adapter.respond(&id, Ok(json!({"processId": 7})));
    assert_eq!(event(&events), ("answer".into(), json!({"processId": 7})));
    let (sender, echo) = channel();
    adapter.request("echo", json!({"say": "hi"}), move |answer| {
        let _ = sender.send(answer);
    });
    assert_eq!(echo.recv_timeout(WAIT).unwrap(), Ok(json!({"say": "hi"})));

    // Told to stop, it is told to end the program it launched and exits by itself: killed,
    // it would have no code.
    adapter.stop();
    adapter.stop();
    assert_eq!(exit(&events), ended(Some(0), true));
}

#[test]
fn what_it_can_do_may_change_after_it_answered() {
    let (adapter, events) = start_through(&patient(), &["--back"], Start::Launch);
    assert!(matches!(next(&events), AdapterEvent::Initialized));
    // Said with an event, once it knew what it is to debug. What it said before holds.
    assert_eq!(event(&events).0, "capabilities");
    assert!(adapter.supports("supportsStepBack"));
    assert!(adapter.supports("supportsConfigurationDoneRequest"));
    adapter.stop();
}

#[test]
fn a_program_is_asked_to_end_where_that_can_be_done_and_left_running_if_attached_to() {
    // Launched by an adapter that can ask the program to end: asked first, and let go of
    // once the program has ended.
    let (adapter, events) = start_through(&patient(), &["--terminate"], Start::Launch);
    configure(&adapter, &events);
    assert!(adapter.supports("supportsTerminateRequest"));
    adapter.stop();
    let stopped = loop {
        match next(&events) {
            AdapterEvent::Event { event, .. } if event == "terminated" => {}
            AdapterEvent::Event { .. } | AdapterEvent::Request { .. } => {}
            AdapterEvent::Exited(exit) => break exit,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert_eq!(stopped, ended(Some(0), true));

    // Attached to: the program is not asked to end, and is left running.
    let (adapter, events) = start_through(&patient(), &["--terminate"], Start::Attach);
    configure(&adapter, &events);
    let (_, body) = event(&events);
    assert_eq!(body["data"]["command"], "attach");
    assert!(matches!(next(&events), AdapterEvent::Request { .. }));
    adapter.stop();
    assert_eq!(exit(&events), ended(Some(4), true));

    // An adapter that says nothing of what it can do is not waited for, nor told what to
    // do with the program.
    let (adapter, events) = start_through(&patient(), &["--plain"], Start::Launch);
    assert!(matches!(next(&events), AdapterEvent::Initialized));
    assert!(matches!(next(&events), AdapterEvent::Started));
    adapter.configuration_done();
    adapter.stop();
    while !matches!(next(&events), AdapterEvent::Request { .. }) {}
    assert_eq!(exit(&events), ended(Some(5), true));
}

#[test]
fn when_the_program_ends_by_itself_the_adapter_is_let_go() {
    let (adapter, events) = start_through(&patient(), &[], Start::Launch);
    configure(&adapter, &events);
    while !matches!(next(&events), AdapterEvent::Request { .. }) {}
    adapter.request("finish", Value::Null, |_| {});
    assert_eq!(event(&events).0, "terminated");
    // Nobody asked for it.
    assert_eq!(exit(&events), ended(Some(0), false));
}

#[test]
fn an_adapter_that_does_not_stop_is_killed_when_its_time_is_over() {
    let (adapter, events) = start(&["--deaf", "--terminate"], Start::Launch);
    configure(&adapter, &events);
    while !matches!(next(&events), AdapterEvent::Request { .. }) {}
    let asked = Instant::now();
    adapter.stop();
    assert_eq!(exit(&events), ended(None, true));
    assert!(asked.elapsed() >= STOP_TIMEOUT);
}

#[test]
fn an_adapter_dropped_without_a_word_is_killed_at_once() {
    let (killer, killers) = channel();
    let programs = BeforeKilling(move || {
        let _ = killer.send(thread::current().id());
    });
    let (adapter, events) = start_through(&programs, &["--deaf"], Start::Launch);
    configure(&adapter, &events);
    while !matches!(next(&events), AdapterEvent::Request { .. }) {}
    assert!(killers.try_recv().is_err(), "killed before it was dropped");
    drop(adapter);
    // At once is before `drop` returns, on its own thread: one that is given time is killed
    // by another. No clock says so, as a busy machine makes any time pass.
    assert_eq!(killers.try_recv(), Ok(thread::current().id()));
    assert_eq!(exit(&events), ended(None, false));
}

#[test]
fn an_adapter_that_fails_is_reported_with_the_reason() {
    let failed = |code, error: &str| Exit {
        code,
        requested: false,
        error: Some(error.into()),
    };
    // It refuses the greeting: nothing can be done with it.
    let (_adapter, events) = start(&["--refuse"], Start::Launch);
    assert_eq!(
        exit(&events),
        failed(None, "it refused initialize: not today")
    );

    // It cannot launch the program: the reason is the text it gives for a person.
    let (adapter, events) = start(&["--refuse-start"], Start::Launch);
    assert!(matches!(next(&events), AdapterEvent::Initialized));
    adapter.configuration_done();
    let expected = failed(None, "it refused launch: no program called app");
    assert_eq!(exit(&events), expected);

    // It dies: its exit code, and what it printed last comes before its end.
    let (sender, events) = channel();
    let _adapter = DebugAdapter::start(spec(&["--crash"], Start::Launch), move |event| {
        let _ = sender.send(event);
    })
    .unwrap();
    let mut printed = String::new();
    let died = loop {
        match events.recv_timeout(WAIT).unwrap() {
            AdapterEvent::Stderr(text) => printed.push_str(&text),
            AdapterEvent::Exited(exit) => break exit,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert_eq!(printed, "the fake adapter crashes\n");
    assert_eq!(died, ended(Some(3), false));

    // It sends something that is not a message: the conversation is over, and so is it.
    let (adapter, events) = start(&["--garbage"], Start::Launch);
    configure(&adapter, &events);
    let Exit { code, error, .. } = exit(&events);
    assert_eq!(code, None);
    assert!(error.unwrap().starts_with("malformed message"));

    // It cannot be started at all.
    let mut missing = spec(&[], Start::Launch);
    missing.program = "/nowhere/xm-dap-missing-adapter".into();
    let Err(error) = DebugAdapter::start(missing, |_| {}) else {
        panic!("it started");
    };
    assert_eq!(error.program, "/nowhere/xm-dap-missing-adapter");
    assert!(
        error
            .to_string()
            .starts_with("cannot start /nowhere/xm-dap-missing-adapter: ")
    );
}
