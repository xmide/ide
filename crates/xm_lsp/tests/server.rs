//! A language server from its start to its end, with the fake server of `../fake_server/`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use xm_lsp::{Exit, LanguageServer, STOP_TIMEOUT, ServerEvent, ServerSpec, StartError, file_uri};
use xm_process::{LocalPrograms, Pipes, Program, Programs};

const WAIT: Duration = Duration::from_secs(20);

/// The folder the servers of these tests run in, as the system names it.
fn root() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("a project #1");
    std::fs::create_dir_all(&root).unwrap();
    root.canonicalize().unwrap()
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
        let before_kill = move || {
            first();
            Ok(())
        };
        Program::start_command(command, program, Some(Box::new(before_kill)))
    }
}

/// For a program that ends by itself once told to: on a busy machine that can take longer
/// than `STOP_TIMEOUT`, and it is not to be killed while the test still waits for it.
fn patient() -> impl Programs {
    BeforeKilling(|| thread::sleep(WAIT))
}

/// Starts the fake server, told to misbehave as `arguments` say.
fn start(arguments: &[&str]) -> (LanguageServer, Receiver<ServerEvent>) {
    start_through(&LocalPrograms, arguments)
}

fn start_through(
    programs: &dyn Programs,
    arguments: &[&str],
) -> (LanguageServer, Receiver<ServerEvent>) {
    let spec = ServerSpec {
        program: env!("CARGO_BIN_EXE_xm-lsp-fake-server").into(),
        args: arguments.iter().map(ToString::to_string).collect(),
        root: root(),
        ..ServerSpec::default()
    };
    let (sender, events) = channel();
    let server = LanguageServer::start_through(programs, spec, move |event| {
        let _ = sender.send(event);
    });
    (server.expect("the fake server starts"), events)
}

/// What the server did next, other than print on its standard error.
fn next(events: &Receiver<ServerEvent>) -> ServerEvent {
    loop {
        let event = events.recv_timeout(WAIT);
        match event.expect("the server does something") {
            ServerEvent::Stderr(_) => {}
            event => return event,
        }
    }
}

/// The server's end, which must be the next event and the last.
fn exit(events: &Receiver<ServerEvent>) -> Exit {
    let ServerEvent::Exited(exit) = next(events) else {
        panic!("the server did something else first");
    };
    // The callback is dropped with the connection's thread: nothing more can come.
    assert!(
        events.recv_timeout(WAIT).is_err(),
        "something after the end"
    );
    exit
}

fn ready(events: &Receiver<ServerEvent>) {
    assert!(matches!(next(events), ServerEvent::Ready));
}

#[test]
fn a_server_is_started_in_its_folder_greeted_talked_to_and_stopped() {
    let (server, events) = start_through(&patient(), &[]);
    assert!(server.capabilities().is_none());
    ready(&events);
    let capabilities = server.capabilities().expect("known once ready");
    assert!(capabilities.hover_provider.is_some());
    assert!(capabilities.completion_provider.is_some());
    assert!(capabilities.definition_provider.is_some());
    assert!(capabilities.references_provider.is_some());
    assert!(capabilities.color_provider.is_none());
    // The fake server gives the folder it runs in as its version.
    let info = server.initialized().unwrap().server_info.clone().unwrap();
    assert_eq!(info.name, "fake");
    assert_eq!(info.version.as_deref(), root().to_str());

    // It was told the folder, and that the greeting was over.
    let ServerEvent::Notification { method, params } = next(&events) else {
        panic!("not a notification");
    };
    assert_eq!(method, "test/hello");
    let uri = file_uri(&root()).unwrap();
    assert!(uri.as_str().ends_with("/a%20project%20%231"), "{uri:?}");
    assert_eq!(params, json!({"root": uri.as_str(), "initialized": {}}));

    // Its requests are answered, and it answers ours.
    let ServerEvent::Request { id, method, params } = next(&events) else {
        panic!("not a request");
    };
    assert_eq!((method.as_str(), params), ("test/question", json!([1, 2])));
    server.respond(&id, Ok(json!("three")));
    let ServerEvent::Notification { method, params } = next(&events) else {
        panic!("not a notification");
    };
    assert_eq!((method.as_str(), params), ("test/answer", json!("three")));
    let (sender, echo) = channel();
    server.request("test/echo", json!({"say": "hi"}), move |answer| {
        let _ = sender.send(answer);
    });
    assert_eq!(echo.recv_timeout(WAIT).unwrap(), Ok(json!({"say": "hi"})));

    // Told to stop, it is shut down and exits by itself: killed, it would have no code.
    server.stop();
    server.stop();
    let expected = Exit {
        code: Some(0),
        requested: true,
        error: None,
    };
    assert_eq!(exit(&events), expected);
}

#[test]
fn a_server_that_does_not_stop_is_killed_when_its_time_is_over() {
    let (server, events) = start(&["--deaf"]);
    ready(&events);
    while !matches!(next(&events), ServerEvent::Request { .. }) {}
    let asked = Instant::now();
    server.stop();
    // Dropped meanwhile, it still gets its time.
    drop(server);
    let killed = exit(&events);
    assert!(asked.elapsed() >= STOP_TIMEOUT);
    assert!(killed.requested && killed.error.is_none());
    #[cfg(unix)]
    assert_eq!(
        (killed.code, killed.to_string().as_str()),
        (None, "was killed")
    );
}

#[test]
fn a_server_dropped_without_a_word_is_killed_at_once() {
    let (killer, killers) = channel();
    let programs = BeforeKilling(move || {
        let _ = killer.send(thread::current().id());
    });
    let (server, events) = start_through(&programs, &[]);
    ready(&events);
    assert!(killers.try_recv().is_err(), "killed before it was dropped");
    drop(server);
    // At once is before `drop` returns, on its own thread: one that is given time is killed
    // by another. No clock says so, as a busy machine makes any time pass.
    assert_eq!(killers.try_recv(), Ok(thread::current().id()));
    let exit = loop {
        if let ServerEvent::Exited(exit) = next(&events) {
            break exit;
        }
    };
    assert!(!exit.requested);
    #[cfg(unix)]
    assert_eq!(exit.code, None);
}

#[test]
fn a_server_that_dies_is_reported_with_its_code_after_its_last_words() {
    let (server, events) = start(&["--flood", "--crash"]);
    // Everything it printed is reported, in order, before its end.
    let mut log = String::new();
    let mut is_ready = false;
    let exit = loop {
        match events
            .recv_timeout(WAIT)
            .expect("the server does something")
        {
            ServerEvent::Stderr(text) => log.push_str(&text),
            // It answered the greeting before dying.
            ServerEvent::Ready => is_ready = true,
            ServerEvent::Exited(exit) => break exit,
            ServerEvent::Request { .. } | ServerEvent::Notification { .. } => {}
        }
    };
    assert!(is_ready);
    assert!(
        events.recv_timeout(WAIT).is_err(),
        "something after the end"
    );
    let expected = Exit {
        code: Some(3),
        requested: false,
        error: None,
    };
    assert_eq!(exit, expected);
    assert_eq!(expected.to_string(), "exited with code 3");
    let line = "a line of the log that nobody will read\n";
    let flood = line.repeat(100 * 1024 / line.len());
    assert_eq!(log.len(), flood.len() + "the fake server crashes\n".len());
    assert!(log.starts_with(&flood) && log.ends_with("the fake server crashes\n"));

    // Asked after its end, a request is answered at once, and stopping does nothing.
    let (sender, late) = channel::<Result<Value, _>>();
    server.request("test/echo", Value::Null, move |answer| {
        let _ = sender.send(answer);
    });
    assert!(late.try_recv().unwrap().is_err());
    server.stop();
}

#[test]
fn a_server_that_refuses_the_greeting_or_talks_nonsense_is_ended_with_the_reason() {
    let (server, events) = start(&["--refuse"]);
    let refused = exit(&events);
    let reason = "it refused initialize: not today (code 7)";
    assert_eq!(refused.error.as_deref(), Some(reason));
    assert!(!refused.requested && server.capabilities().is_none());

    let (_server, events) = start(&["--garbage"]);
    ready(&events);
    let killed = exit(&events);
    let reason = "malformed message: header without a colon: \"this is not a message\"";
    assert_eq!(killed.error.as_deref(), Some(reason));
    #[cfg(unix)]
    assert_eq!(killed.to_string(), format!("was killed: {reason}"));
}

#[test]
fn a_program_that_cannot_be_started_is_an_error_with_the_reason() {
    let spec = ServerSpec {
        program: "xm-lsp-no-such-server".into(),
        root: root(),
        ..ServerSpec::default()
    };
    let Err(error) = LanguageServer::start(spec, |_| {}) else {
        panic!("it started");
    };
    assert_eq!(error.program, "xm-lsp-no-such-server");
    let message = error.to_string();
    assert!(
        message.starts_with("cannot start xm-lsp-no-such-server: "),
        "{message}"
    );
    assert!(message.len() > "cannot start xm-lsp-no-such-server: ".len());
}
