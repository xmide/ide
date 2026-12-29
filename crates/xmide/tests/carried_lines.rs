//! What an agent starts carries lines to the xmide that started the agent, and nobody else's does:
//! with the real xmide as the program, and a shell as the agent.
#![cfg(unix)]

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use xm_process::carry::{Caller, Door, Hears, Pass, WORD};
use xm_process::{Pipes, Program};

const XMIDE: &str = env!("CARGO_BIN_EXE_xmide");

/// What the agent of most tests does: it starts the program and gives its code.
const STARTS: &str = r#""$0" "$1"; exit $?"#;

/// How long what comes at once is waited for, also when the machine is busy. Less than anything here
/// waits for by itself, but for the door until it is given the secret.
const LONG: Duration = Duration::from_secs(20);

/// An agent, which is told on its input what is in a pass and then does `script`: there `$0` is
/// xmide and `$1` the word. One that is still there after a while is ended.
fn agent(script: &str) -> (Program, Pipes) {
    let script = format!(
        "read -r XMIDE_TOOLS_SOCKET; read -r XMIDE_TOOLS_KEY; \
         export XMIDE_TOOLS_SOCKET XMIDE_TOOLS_KEY; {script}"
    );
    let args = ["-c", &script, XMIDE, WORD].map(String::from);
    let (program, pipes) = Program::start("sh", &args, &[], Path::new("/")).unwrap();
    let late = program.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(60));
        late.kill();
    });
    (program, pipes)
}

fn tell(pipes: &mut Pipes, env: &[(String, String)]) {
    let values: Vec<_> = env.iter().map(|(_, it)| format!("{it}\n")).collect();
    pipes.stdin.write_all(values.concat().as_bytes()).unwrap();
}

/// A pass that gives each line back, and tells of each caller.
fn echoes(door: &Door, agent: &Program) -> (Pass, Receiver<Caller>) {
    echoes_or_tells(door, agent, || {})
}

/// The same, and `refused` is told of one that was turned away.
fn echoes_or_tells(
    door: &Door,
    agent: &Program,
    refused: impl Fn() + Send + Sync + 'static,
) -> (Pass, Receiver<Caller>) {
    let (called, calls) = channel();
    let hears = move |caller: Caller| -> Hears {
        called.send(caller.clone()).unwrap();
        Box::new(move |line| caller.say(format!("<{}>", String::from_utf8(line).unwrap())))
    };
    let pass = door.lend(agent.id(), hears, refused);
    (pass.unwrap(), calls)
}

/// What an agent and what it started wrote from now to their end, and the code it ended with. Its
/// input stays open, and it has to end all the same: one that does not is killed. How soon is not
/// looked at, as it is still to start. Each that failed says why in a line, apart.
fn rest(program: &Program, pipes: Pipes) -> (String, Option<i32>) {
    let Pipes {
        stdin,
        mut stdout,
        mut stderr,
    } = pipes;
    let mut all = String::new();
    let mut why = String::new();
    stdout.read_to_string(&mut all).unwrap();
    stderr.read_to_string(&mut why).unwrap();
    assert!(is_said_once(&why, "no tools for the agent"), "{why}");
    let code = program.wait_for_code();
    drop(stdin);
    (all, code)
}

/// Whether that is the only line on the output for errors.
fn is_said_once(all: &str, why: &str) -> bool {
    all.starts_with(&format!("xmide: {why}: ")) && all.lines().count() == 1
}

#[test]
fn lines_go_both_ways_until_the_input_ends() {
    let door = Door::open().unwrap();
    let (program, mut pipes) = agent(STARTS);
    let (pass, calls) = echoes(&door, &program);
    tell(&mut pipes, pass.env());
    let Pipes {
        mut stdin,
        mut stdout,
        mut stderr,
    } = pipes;
    let large = "x".repeat(1024 * 1024);
    let lines = ["{\"a\": 1}", "\u{f1} two", &large, "last"];
    let sent = format!("{}\n", lines.join("\n"));
    let writes = thread::spawn(move || {
        stdin.write_all(sent.as_bytes()).unwrap();
        stdin
    });
    let expected = lines.map(|it| format!("<{it}>\n")).concat();
    let mut heard = vec![0; expected.len()];
    stdout.read_exact(&mut heard).unwrap();
    assert!(heard == expected.as_bytes());
    // It came in once, and what xmide says by itself goes there too.
    calls.recv().unwrap().say("by itself".into());
    assert!(calls.try_recv().is_err());
    let mut more = [0; 10];
    stdout.read_exact(&mut more).unwrap();
    assert_eq!(&more, b"by itself\n");

    // What is said last is still answered, and then nothing more is written.
    let mut stdin = writes.join().unwrap();
    stdin.write_all(b"at the end\n").unwrap();
    let since = Instant::now();
    drop(stdin);
    let mut all = String::new();
    stdout.read_to_string(&mut all).unwrap();
    stderr.read_to_string(&mut all).unwrap();
    assert_eq!(
        (&*all, program.wait_for_code()),
        ("<at the end>\n", Some(0))
    );
    assert!(since.elapsed() < LONG);
}

/// The program and the door can be of different versions of xmide, so what they say to each other is
/// never changed (`carry.rs` of xm_process). All of it is written out here, for that reason: if
/// this fails, it is not the test that is to be mended.
#[test]
fn another_version_of_xmide_is_understood() {
    let (word, key) = ("a".repeat(64), "b".repeat(64));
    // The door of another version.
    let folder = std::env::temp_dir().join(format!("xmide-door-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let socket = folder.join("door");
    let listener = UnixListener::bind(&socket).unwrap();
    let mut program = Command::new(XMIDE);
    program.arg("--carry-tools");
    program
        .env("XMIDE_TOOLS_SOCKET", &socket)
        .env("XMIDE_TOOLS_KEY", &key);
    program.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut program = program.spawn().unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut door = loop {
        if let Ok((door, _)) = listener.accept() {
            break door;
        }
        assert_eq!(program.try_wait().unwrap(), None, "it does not come");
        thread::sleep(Duration::from_millis(5));
    };
    door.set_nonblocking(false).unwrap();
    door.set_read_timeout(Some(LONG)).unwrap();
    door.write_all(word.as_bytes()).unwrap();
    let mut stdin = program.stdin.take().unwrap();
    stdin.write_all(b"one\n").unwrap();
    let expected = format!("{word}{key}one\n");
    let mut said = vec![0; expected.len()];
    door.read_exact(&mut said).unwrap();
    assert_eq!(String::from_utf8(said).unwrap(), expected);
    door.write_all(b"two\n").unwrap();
    let mut answer = [0; 4];
    let mut stdout = program.stdout.take().unwrap();
    stdout.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"two\n");
    drop(stdin);
    assert_eq!(program.wait().unwrap().code(), Some(0));
    std::fs::remove_dir_all(&folder).unwrap();

    // The program of another version, which this test is, as an agent that starts itself.
    let door = Door::open().unwrap();
    let hears = |caller: Caller| -> xm_process::carry::Hears {
        Box::new(move |line| caller.say(format!("<{}>", String::from_utf8(line).unwrap())))
    };
    let pass = door.lend(std::process::id(), hears, || {}).unwrap();
    let [(socket, at), (name, key)] = pass.env() else {
        panic!("another variable");
    };
    assert_eq!(
        (&**socket, &**name),
        ("XMIDE_TOOLS_SOCKET", "XMIDE_TOOLS_KEY")
    );
    let mut program = UnixStream::connect(at).unwrap();
    program.set_read_timeout(Some(LONG)).unwrap();
    let mut word = [0; 64];
    program.read_exact(&mut word).unwrap();
    program.write_all(&word).unwrap();
    program.write_all(format!("{key}one\n").as_bytes()).unwrap();
    let mut answer = [0; 6];
    program.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"<one>\n");
}

#[test]
fn it_ends_with_its_xmide_or_with_what_it_was_lent() {
    for is_door in [true, false] {
        for is_full in [false, true] {
            let mut door = Some(Door::open().unwrap());
            let (program, mut pipes) = agent(STARTS);
            let (pass, calls) = echoes(door.as_ref().unwrap(), &program);
            tell(&mut pipes, pass.env());
            let caller = calls.recv().unwrap();
            if is_full {
                // The agent reads none of it, so the program cannot write.
                caller.say("x".repeat(1024 * 1024));
                thread::sleep(Duration::from_millis(300));
            }
            let since = Instant::now();
            let mut pass = Some(pass);
            match is_door {
                true => drop(door.take()),
                false => drop(pass.take()),
            }
            assert!(since.elapsed() < LONG, "closing does not wait");
            // Its end is looked for before anything is read.
            assert_eq!(program.wait_for_code(), Some(1), "{is_door} {is_full}");
            assert!(since.elapsed() < LONG);
        }
    }
}

#[test]
fn it_ends_when_nobody_reads_it_any_more() {
    let door = Door::open().unwrap();
    let (program, mut pipes) = agent(STARTS);
    let (pass, calls) = echoes(&door, &program);
    tell(&mut pipes, pass.env());
    let caller = calls.recv().unwrap();
    drop(pipes.stdout);
    let since = Instant::now();
    // More than once: what another test starts in that moment has the pipe too for an instant, and
    // then the first is still taken.
    thread::spawn(move || {
        for _ in 0..50 {
            caller.say("to nobody".into());
            thread::sleep(Duration::from_millis(20));
        }
    });
    assert_eq!(program.wait_for_code(), Some(1));
    assert!(since.elapsed() < LONG);
}

#[test]
fn only_what_the_agent_of_the_pass_started_is_let_in() {
    let door = Door::open().unwrap();
    // One that starts nothing: it is there until its input ends.
    let (lent, mut lent_to) = agent("read -r it");
    let (turned, turned_away) = channel();
    let tells = move || turned.send(()).unwrap();
    let (pass, calls) = echoes_or_tells(&door, &lent, tells);
    tell(&mut lent_to, pass.env());
    let refused = |script: &str, env: &[(String, String)]| {
        let (program, mut pipes) = agent(script);
        // It was lent something too, so it is known here, and nothing came of it.
        let (_own, own_calls) = echoes(&door, &program);
        tell(&mut pipes, env);
        assert_eq!(rest(&program, pipes), (String::new(), Some(1)), "{script}");
        assert!(calls.try_recv().is_err() && own_calls.try_recv().is_err());
    };
    // The agent of another chat, with the right secret.
    refused(STARTS, pass.env());
    let is_told = || turned_away.recv_timeout(LONG) == Ok(());
    assert!(is_told());
    // One that no agent started, as what this test starts, is only asked for whom it is there.
    let mut other = Command::new(XMIDE);
    other.arg(WORD).envs(pass.env().iter().cloned());
    other
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut other = other.spawn().unwrap();
    // Its end is not that of its input.
    let input = other.stdin.take();
    let output = other.wait_with_output().unwrap();
    drop(input);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(calls.try_recv().is_err());
    assert!(is_told());

    let wrong = |env: &[(String, String)]| {
        let mut env = env.to_vec();
        let last = env[1].1.pop().unwrap();
        env[1].1.push(if last == '0' { '1' } else { '0' });
        env
    };
    refused(STARTS, &wrong(pass.env()));
    // It is not known for whom that was there.
    assert!(turned_away.try_recv().is_err());
    // Under the agent, and through others that are there still.
    let through =
        r#"sh -c 'sh -c "\"\$0\" \"\$1\"; exit \$?" "$0" "$1"; exit $?' "$0" "$1"; exit $?"#;
    for is_right in [true, false] {
        let (program, mut pipes) = agent(through);
        let (own, calls) = echoes(&door, &program);
        let env = own.env().to_vec();
        tell(&mut pipes, &if is_right { env } else { wrong(&env) });
        if is_right {
            calls.recv_timeout(Duration::from_secs(30)).unwrap();
            drop(own);
        }
        assert_eq!(rest(&program, pipes), (String::new(), Some(1)));
        assert!(calls.try_recv().is_err());
    }
    // It is of nobody any more once the one that started it is gone. It says how it ended.
    let left = r#"(sh -c 'sleep 0.5; "$0" "$1"; echo "ended $?"' "$0" "$1" <&3 &) 3<&0; sleep 2"#;
    let (program, mut pipes) = agent(left);
    let (refused, told) = channel();
    let tells = move || refused.send(()).unwrap();
    let (own, calls) = echoes_or_tells(&door, &program, tells);
    tell(&mut pipes, own.env());
    assert_eq!(rest(&program, pipes), ("ended 1\n".into(), Some(0)));
    assert_eq!(told.recv_timeout(LONG), Ok(()));
    assert!(calls.try_recv().is_err());
    drop(lent_to);
    lent.wait_for_code();
}

/// By the order and not by the clock: one that came before and says nothing is still waited for.
/// Those are of no agent, as this test starts none of them.
#[test]
fn strangers_have_room_of_their_own_and_take_none_from_an_agent() {
    let door = Door::open().unwrap();
    let (program, mut pipes) = agent(STARTS);
    let (pass, calls) = echoes(&door, &program);
    let since = Instant::now();
    let mut strangers: Vec<_> = (0..70)
        .map(|_| UnixStream::connect(&pass.env()[0].1).unwrap())
        .collect();
    let is_asked = |it: &mut UnixStream| it.read_exact(&mut [0; 64]).is_ok();
    let asked = strangers
        .iter_mut()
        .filter_map(|it| is_asked(it).then_some(()));
    let asked = asked.count();
    // After five seconds there is room again.
    assert!(
        asked == 64 || since.elapsed() > Duration::from_secs(4),
        "{asked}"
    );
    tell(&mut pipes, pass.env());
    assert!(calls.recv_timeout(LONG).is_ok());
    drop(pass);
    program.wait_for_code();
}

#[test]
fn who_is_refused_is_told_at_once() {
    let door = Door::open().unwrap();
    // This test is the agent, which starts itself.
    let pass = door.lend(std::process::id(), |_| panic!("it is let in"), || {});
    let pass = pass.unwrap();
    let mut word = [0; 64];
    let mut connect = || {
        let mut stream = UnixStream::connect(&pass.env()[0].1).unwrap();
        stream.set_read_timeout(Some(LONG)).unwrap();
        stream.read_exact(&mut word).unwrap();
        (stream, word)
    };
    let (mut silent, _) = connect();
    let (mut wrong, word) = connect();
    wrong.write_all(&word).unwrap();
    wrong.write_all("0".repeat(64).as_bytes()).unwrap();
    assert_eq!(wrong.read(&mut [0]).unwrap(), 0);
    silent.set_nonblocking(true).unwrap();
    let still = silent.read(&mut [0]).unwrap_err();
    assert_eq!(still.kind(), ErrorKind::WouldBlock);
}

#[test]
fn it_is_never_the_ide() {
    let gone = std::env::temp_dir().join("xmide-tools-none/door");
    // If it were the IDE after all, it is not to touch what the user has.
    let home = std::env::temp_dir().join(format!("xmide-never-the-ide-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let gone = gone.to_str().unwrap();
    let (socket, key) = (("XMIDE_TOOLS_SOCKET", gone), ("XMIDE_TOOLS_KEY", "0"));
    for (args, env) in [
        // There is no door there.
        (&[WORD][..], &[socket, key][..]),
        // It was not told all, or by somebody who does not know the word.
        (&[WORD], &[]),
        (&[WORD], &[socket]),
        (&[WORD], &[key]),
        (&["--carry-tool"], &[socket, key]),
        (&["/"], &[socket, key]),
        (&[], &[key]),
    ] {
        let mut command = Command::new(XMIDE);
        command.args(args).envs(env.iter().copied());
        command.env("HOME", &home).current_dir(&home);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
        let since = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if since.elapsed() > LONG {
                child.kill().unwrap();
            }
            thread::sleep(Duration::from_millis(5));
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?} {env:?}");
        assert!(output.stdout.is_empty());
        let why = String::from_utf8(output.stderr).unwrap();
        let is_whole = args == [WORD] && env.len() == 2;
        let says = match is_whole {
            true => "no tools for the agent",
            false => "not started as the IDE",
        };
        assert!(is_said_once(&why, says), "{why}");
    }
    // Nothing was written: only an empty folder can be removed so.
    std::fs::remove_dir(&home).unwrap();
}
