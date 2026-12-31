//! Sidecars, with real processes. The programs used (`sh`, `cat`) exist on every Unix.

// Tests make the folders they work on, on this disk (see clippy.toml).
#![allow(clippy::disallowed_methods)]
#![cfg(unix)]

use std::{
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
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

/// The host reads what the program says itself, so nobody else is waited for.
#[test]
fn the_end_of_a_program_elsewhere_is_told_at_once_after_its_output() {
    let (mut sidecars, events) = sidecars();
    let spec = SidecarSpec {
        cwd: Some(std::env::temp_dir()),
        ..shell("echo out; echo oops >&2; exit 3")
    };
    let mut took = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        let id = sidecars
            .start_through(&xm_process::LocalPrograms, &spec)
            .unwrap();
        let said = run_to_end(id, &events);
        assert_eq!(said, ("out\n".to_owned(), "oops\n".to_owned(), Some(3)));
        took.push(started.elapsed());
    }
    // The fastest: the machine may be busy.
    let fastest = took.iter().min().unwrap();
    assert!(*fastest < Duration::from_millis(900), "{took:?}");
}

/// Programs somewhere else that cannot be ended there.
struct Endless;

impl xm_process::Programs for Endless {
    fn start(
        &self,
        program: &str,
        args: &[String],
        _: &[(String, String)],
        _: &std::path::Path,
    ) -> Result<(xm_process::Program, xm_process::Pipes), xm_process::StartError> {
        let mut command = Command::new(program);
        command.args(args);
        let there = |_| Err("It may go on.".to_owned());
        xm_process::Program::start_command(command, program, Some(Box::new(there)))
    }
}

/// A run of tests is one: what it printed is shown, and so is this.
#[test]
fn one_that_could_not_be_ended_elsewhere_says_so_last() {
    let (mut sidecars, events) = sidecars();
    let killed = sidecars.start_through(&Endless, &shell("exec sleep 100"));
    let killed = killed.unwrap();
    sidecars.kill(killed);
    let (out, err, code) = run_to_end(killed, &events);
    assert_eq!((&*out, &*err, code), ("", "It may go on.\n", None));
    // Not of one that ended by itself.
    let ended = sidecars.start_through(&Endless, &shell("echo it"));
    let said = run_to_end(ended.unwrap(), &events);
    assert_eq!(said, ("it\n".to_owned(), String::new(), Some(0)));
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

#[test]
fn a_sidecar_that_is_interrupted_can_go_on_until_it_is_killed() {
    let (mut sidecars, events) = sidecars();
    let printed = |events: &Receiver<SidecarEvent>| match events.recv_timeout(TIMEOUT) {
        Ok(SidecarEvent::Output { bytes, .. }) => String::from_utf8(bytes).unwrap(),
        other => panic!("{other:?}"),
    };
    let deaf = "trap 'echo no' INT; echo ready; while kill -0 $PPID; do sleep 0.05; done";
    let id = sidecars.start(&shell(deaf)).unwrap();
    assert_eq!(printed(&events), "ready\n");
    sidecars.interrupt(id);
    assert_eq!(printed(&events), "no\n");
    sidecars.kill(id);
    assert_eq!(run_to_end(id, &events).2, None);
    // It ended: there is nobody to ask.
    sidecars.interrupt(id);
}

/// Whether a process with this id exists.
fn alive(pid: &str) -> bool {
    let probe = std::process::Command::new("kill")
        .args(["-0", pid])
        .output();
    probe.expect("kill runs").status.success()
}

/// Whether a process that was killed is gone, once the system has had time to forget it.
fn gone(pid: &str) -> bool {
    let waited = std::time::Instant::now();
    while alive(pid) && waited.elapsed() < TIMEOUT {
        std::thread::sleep(Duration::from_millis(10));
    }
    !alive(pid)
}

#[test]
fn the_processes_a_sidecar_started_end_with_it() {
    let (mut sidecars, events) = sidecars();
    // A shell that starts another process, says its id and waits for it. That process has
    // the shell's outputs, so while it lives the sidecar's output has not ended.
    let script = "sleep 600 & echo $!; wait";
    let mut start = || {
        let id = sidecars.start(&shell(script)).unwrap();
        match events.recv_timeout(TIMEOUT).expect("the id is printed") {
            SidecarEvent::Output { bytes, .. } => (id, String::from_utf8(bytes).unwrap()),
            other => panic!("{other:?}"),
        }
    };
    let (first, first_child) = start();
    let (second, second_child) = start();
    let (first_child, second_child) = (first_child.trim(), second_child.trim());
    assert!(alive(first_child) && alive(second_child));

    // Killed: its exit is reported, which needs the other process gone too.
    sidecars.kill(first);
    assert_eq!(run_to_end(first, &events).2, None);
    assert!(gone(first_child));
    assert!(alive(second_child));

    // The same when the manager goes.
    drop(sidecars);
    assert_eq!(run_to_end(second, &events).2, None);
    assert!(gone(second_child));
}

#[test]
fn a_write_to_a_sidecar_that_is_not_reading_returns_and_is_delivered_later() {
    let (mut sidecars, events) = sidecars();
    let go = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("sidecar-go");
    let _ = std::fs::remove_file(&go);
    // Reads nothing until the file is there, then counts the bytes of its input.
    let script = format!(
        "while [ ! -e '{}' ] && kill -0 $PPID; do sleep 0.05; done; wc -c",
        go.display()
    );
    let id = sidecars.start(&shell(&script)).unwrap();

    // Far more than a pipe holds: written whole, this would wait for the reader.
    let chunk = vec![b'x'; 64 * 1024];
    for _ in 0..32 {
        sidecars.write(id, &chunk).unwrap();
    }
    sidecars.write(id, b"end").unwrap();
    // Closed after what was written, not instead of it.
    sidecars.close_stdin(id);
    assert!(matches!(
        sidecars.write(id, b"more"),
        Err(SidecarError::Write { .. })
    ));

    std::fs::write(&go, "").unwrap();
    let (counted, _, code) = run_to_end(id, &events);
    assert_eq!((counted.trim(), code), ("2097155", Some(0)));

    // A sidecar that is killed while bytes wait for it ends all the same.
    let _ = std::fs::remove_file(&go);
    let id = sidecars.start(&shell(&script)).unwrap();
    for _ in 0..32 {
        sidecars.write(id, &chunk).unwrap();
    }
    sidecars.kill(id);
    assert_eq!(run_to_end(id, &events).2, None);
}

#[test]
fn a_sidecar_has_no_terminal_also_if_the_ide_was_started_from_one() {
    // `script` runs a program in a terminal: here the test below.
    let mut inside = vec![std::env::current_exe().unwrap().display().to_string()];
    inside.extend(["--ignored", "--exact", "inside_a_terminal"].map(String::from));
    let mut script = Command::new("script");
    if cfg!(target_os = "macos") {
        script.args(["-q", "/dev/null"]).args(inside);
    } else {
        script.args(["-qec", &inside.join(" "), "/dev/null"]);
    }
    let output = script.stdin(Stdio::null()).output().unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(printed.contains("1 passed"), "{printed}");
}

#[test]
#[ignore = "run by the test above, in a terminal"]
fn inside_a_terminal() {
    std::fs::File::open("/dev/tty").expect("this test is run in a terminal");
    let (mut sidecars, events) = sidecars();
    // Neither it nor one that it starts.
    let look = "(: </dev/tty) 2>/dev/null && echo a terminal || echo none";
    let id = sidecars
        .start(&shell(&format!("{look}; sh -c '{look}'")))
        .unwrap();
    let (out, ..) = run_to_end(id, &events);
    assert_eq!(out, "none\nnone\n");
}
