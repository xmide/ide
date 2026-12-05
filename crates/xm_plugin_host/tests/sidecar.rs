//! Sidecars, with real processes. The programs used (`sh`, `cat`) exist on every Unix.
#![cfg(unix)]

use std::{
    sync::mpsc::{self, Receiver},
    time::Duration,
};

use xm_plugin_host::{OutputStream, SidecarError, SidecarEvent, SidecarId, SidecarSpec, Sidecars};

/// Generous: only reached when something is wrong.
const TIMEOUT: Duration = Duration::from_secs(20);

fn sidecars() -> (Sidecars, Receiver<SidecarEvent>) {
    let (sender, events) = mpsc::channel();
    let sidecars = Sidecars::new(move |event| drop(sender.send(event)));
    (sidecars, events)
}

fn shell(script: &str) -> SidecarSpec {
    SidecarSpec {
        program: "sh".into(),
        args: vec!["-c".into(), script.into()],
        ..SidecarSpec::default()
    }
}

/// What a sidecar did until it ended: its stdout, its stderr and its exit code. Fails if an
/// event for it arrives after its exit.
fn run_to_end(id: SidecarId, events: &Receiver<SidecarEvent>) -> (String, String, Option<i32>) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = loop {
        match events.recv_timeout(TIMEOUT).expect("the sidecar ends") {
            SidecarEvent::Output { id: from, .. } if from != id => {}
            SidecarEvent::Exited { id: from, .. } if from != id => {}
            SidecarEvent::Output { stream, bytes, .. } => match stream {
                OutputStream::Stdout => out.extend(bytes),
                OutputStream::Stderr => err.extend(bytes),
            },
            SidecarEvent::Exited { code, .. } => break code,
        }
    };
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(out), text(err), code)
}

#[test]
fn a_sidecar_runs_where_and_how_it_is_told_and_its_output_comes_before_its_exit() {
    let (mut sidecars, events) = sidecars();
    let folder = std::env::temp_dir().canonicalize().unwrap();
    let spec = SidecarSpec {
        cwd: Some(folder.clone()),
        env: vec![("XM_GREETING".into(), "hello".into())],
        ..shell("echo \"$XM_GREETING from $(pwd -P)\"; echo oops >&2; exit 3")
    };
    let id = sidecars.start(&spec).unwrap();

    let (out, err, code) = run_to_end(id, &events);
    assert_eq!(out, format!("hello from {}\n", folder.display()));
    assert_eq!(err, "oops\n");
    assert_eq!(code, Some(3));
    // Nothing follows the exit, and the sidecar is forgotten.
    assert!(events.try_recv().is_err());
    assert_eq!(
        sidecars.write(id, b"late"),
        Err(SidecarError::NotRunning(id))
    );
    sidecars.kill(id);
}

#[test]
fn a_program_that_cannot_be_started_is_an_error_naming_it() {
    let (mut sidecars, events) = sidecars();
    let spec = SidecarSpec {
        program: "xm-no-such-program".into(),
        ..SidecarSpec::default()
    };
    let error = sidecars.start(&spec).unwrap_err();
    assert!(
        matches!(&error, SidecarError::Start { program, .. } if program == "xm-no-such-program"),
        "{error:?}"
    );
    assert!(
        error
            .to_string()
            .starts_with("cannot start xm-no-such-program: ")
    );
    assert!(events.try_recv().is_err());
}

#[test]
fn stdin_is_written_and_closed() {
    let (mut sidecars, events) = sidecars();
    let cat = SidecarSpec {
        program: "cat".into(),
        ..SidecarSpec::default()
    };
    let id = sidecars.start(&cat).unwrap();
    sidecars.write(id, b"one\n").unwrap();
    sidecars.write(id, b"two\n").unwrap();
    // `cat` ends when its input does.
    sidecars.close_stdin(id);
    assert!(matches!(
        sidecars.write(id, b"three\n"),
        Err(SidecarError::Write { .. })
    ));
    sidecars.close_stdin(id);

    assert_eq!(
        run_to_end(id, &events),
        ("one\ntwo\n".into(), String::new(), Some(0))
    );
}

#[test]
fn a_sidecar_is_killed_on_request_and_the_rest_when_the_manager_is_dropped() {
    let (mut sidecars, events) = sidecars();
    let first = sidecars
        .start(&shell("echo ready; exec sleep 600"))
        .unwrap();
    let second = sidecars.start(&shell("exec sleep 600")).unwrap();
    assert_ne!(first, second);

    // Once it is surely running: killed, it reports no exit code.
    let ready = SidecarEvent::Output {
        id: first,
        stream: OutputStream::Stdout,
        bytes: b"ready\n".to_vec(),
    };
    assert_eq!(events.recv_timeout(TIMEOUT), Ok(ready));
    sidecars.kill(first);
    assert_eq!(run_to_end(first, &events).2, None);

    drop(sidecars);
    assert_eq!(run_to_end(second, &events).2, None);
}
