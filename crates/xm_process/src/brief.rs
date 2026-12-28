//! A program that is run for what it prints and is gone then: a shell asked for its `PATH`, a
//! tool asked for its version, a command of docker.
//!
//! What such a program does is not known: it may ask something, print without end or never
//! end. So it has no terminal to ask in, and is only waited for as long as is said; then it is
//! ended, with those it started.

use std::io::{self, Read, Write};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::ending::{Ending, is_over};
use crate::{has_ended, kill_tree, own_session};

/// How often it is looked whether the program has ended.
const POLL: Duration = Duration::from_millis(5);

/// How long the rest of the output of a program that ended is waited for, when a process it
/// left behind, out of reach, holds it open. That one may go on printing.
const REST: Duration = Duration::from_millis(500);

/// [`REST`] for what must be whole, as a file is: only the time to read what is in the pipe.
const WHOLE_REST: Duration = Duration::from_secs(5);

/// How much is given to a program at once: little, so that a slow one is seen to take it.
const PIECE: usize = 4 * 1024;

/// What a program printed on its standard output, and how it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Printed {
    /// The start of it, if it printed more than it might.
    pub stdout: Vec<u8>,
    pub ended: Ended,
}

/// How a program of [`run_briefly`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// By itself, with this code; `None` if somebody else killed it.
    Itself(Option<i32>),
    /// By force, as its time was over.
    TooLong,
    /// By force, as it printed too much.
    TooMuch,
}

/// How long a program of [`run_whole`] is waited for.
pub enum Patience<'a> {
    /// So long in all.
    Time(Duration),
    /// As long as it takes what it is given or prints something. After so long without either
    /// it is asked whether to go on: a program can work for long and say nothing of it.
    Silence(Duration, &'a dyn Fn() -> bool),
}

/// Runs `command` for at most `time`, and until it has printed `most` bytes, with nothing in
/// its standard input and its standard error thrown away. The processes it started end with
/// it, except those that left its group.
///
/// Not for the UI thread: it returns when the program has ended.
///
/// # Errors
/// If the program cannot be started.
pub fn run_briefly(mut command: Command, time: Duration, most: usize) -> io::Result<Printed> {
    command.stderr(Stdio::null());
    let (said, status, forced) = run(command, None, &Patience::Time(time), most, REST)?;
    let [stdout, _] = said.texts;
    let ended = forced.unwrap_or(Ended::Itself(status.code()));
    Ok(Printed { stdout, ended })
}

/// Runs `command` with `input` to read, or nothing, for all that it prints, and with its end as
/// that of [`run_briefly`].
///
/// # Errors
/// If the program cannot be started, or ended well without reading its input; and
/// [`io::ErrorKind::TimedOut`] if it was ended as `patience` was over.
pub fn run_whole(
    mut command: Command,
    input: Option<Vec<u8>>,
    patience: &Patience,
) -> io::Result<Output> {
    command.stderr(Stdio::piped());
    let (said, status, forced) = run(command, input, patience, usize::MAX, WHOLE_REST)?;
    let [stdout, stderr] = said.texts;
    match said.not_read {
        _ if forced.is_some() => Err(io::ErrorKind::TimedOut.into()),
        Some(error) if status.success() => Err(error),
        _ => Ok(Output {
            status,
            stdout,
            stderr,
        }),
    }
}

/// What is heard of a program: more of its output (0) or of its errors (1), nothing more as it
/// took some of its input, or why it did not take all of that.
type Heard = io::Result<(usize, Vec<u8>)>;

#[derive(Default)]
struct Said {
    texts: [Vec<u8>; 2],
    not_read: Option<io::Error>,
}

impl Said {
    fn add(&mut self, heard: Heard) {
        match heard {
            Ok((which, more)) => self.texts[which].extend(more),
            Err(error) => self.not_read = Some(error),
        }
    }
}

/// Runs `command`, whose standard error is set, and waits `rest` at most for what it printed
/// last. What it said, how it ended, and why, if it was by force.
fn run(
    mut command: Command,
    input: Option<Vec<u8>>,
    patience: &Patience,
    most: usize,
    rest: Duration,
) -> io::Result<(Said, ExitStatus, Option<Ended>)> {
    let stdin = input.as_ref().map_or_else(Stdio::null, |_| Stdio::piped());
    command.stdin(stdin).stdout(Stdio::piped());
    own_session(&mut command);
    // The IDE does not quit and leave it.
    let _held = Ending::Brief.hold();
    let mut child = command.spawn()?;
    let mut since = Instant::now();

    // On threads of their own: a process that got away can hold a pipe open for as long as it
    // likes. A thread then ends when that one ends or prints.
    let (send, heard) = sync_channel(4);
    if let Some(pipe) = child.stdout.take() {
        tell(pipe, 0, send.clone());
    }
    if let Some(pipe) = child.stderr.take() {
        tell(pipe, 1, send.clone());
    }
    if let Some((mut pipe, input)) = child.stdin.take().zip(input) {
        let send = send.clone();
        thread::spawn(move || {
            for piece in input.chunks(PIECE) {
                let took = pipe.write_all(piece);
                let failed = took.is_err();
                let told = send.send(took.map(|()| (0, Vec::new())));
                if failed || told.is_err() {
                    break;
                }
            }
        });
    }
    drop(send);

    let (mut said, mut given_up) = (Said::default(), false);
    let forced = loop {
        let anything = match heard.recv_timeout(POLL) {
            Ok(more) => {
                said.add(more);
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            // It closed its output, and may go on.
            Err(RecvTimeoutError::Disconnected) => {
                thread::sleep(POLL);
                false
            }
        };
        if said.texts[0].len() > most {
            break Some(Ended::TooMuch);
        }
        if has_ended(&mut child) {
            break None;
        }
        match patience {
            _ if is_over() => break Some(Ended::TooLong),
            Patience::Time(time) if since.elapsed() >= *time => break Some(Ended::TooLong),
            Patience::Silence(..) if anything => (since, given_up) = (Instant::now(), false),
            Patience::Silence(..) if given_up => break Some(Ended::TooLong),
            Patience::Silence(time, goes_on) if since.elapsed() >= *time => {
                // If not, one more look: it may have said something while that was asked.
                given_up = !goes_on();
                since = Instant::now();
            }
            _ => {}
        }
    };
    // Also when it ended by itself: it may have left some behind.
    kill_tree(&mut child);
    let status = child.wait()?;
    // What is said last by one that was ended is hardly missed, and an ssh of a shared connection
    // leaves its pipes with that, which holds them open.
    let rest = match forced {
        None => rest,
        Some(_) if is_over() => Duration::ZERO,
        Some(_) => REST,
    };
    let until = Instant::now() + rest;
    while said.texts[0].len() <= most {
        let left = until.saturating_duration_since(Instant::now());
        match heard.recv_timeout(left) {
            Ok(more) if !left.is_zero() => said.add(more),
            _ => break,
        }
    }
    said.texts[0].truncate(most);
    Ok((said, status, forced))
}

/// Tells what comes out of `pipe`, on a thread, until nobody listens.
fn tell(mut pipe: impl Read + Send + 'static, which: usize, to: SyncSender<Heard>) {
    thread::spawn(move || {
        let mut chunk = [0; 8 * 1024];
        loop {
            let read = match pipe.read(&mut chunk) {
                Ok(count @ 1..) => (which, chunk[..count].to_vec()),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                _ => break,
            };
            if to.send(Ok(read)).is_err() {
                break;
            }
        }
    });
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// More than any of these takes.
    const LONG: Duration = Duration::from_secs(60);

    fn run(script: &str, time: Duration, most: usize) -> (String, Ended) {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        let printed = run_briefly(command, time, most).unwrap();
        let text = String::from_utf8(printed.stdout).unwrap();
        (text, printed.ended)
    }

    #[test]
    fn what_it_prints_is_returned_with_how_it_ended() {
        let said = run("echo one; echo no >&2; echo two; exit 3", LONG, 100);
        assert_eq!(said, ("one\ntwo\n".into(), Ended::Itself(Some(3))));
        // All of what fits, however long.
        let (text, ended) = run("head -c 300000 /dev/zero | tr '\\0' x", LONG, 300_000);
        assert_eq!((text.len(), ended), (300_000, Ended::Itself(Some(0))));

        let nothing = Command::new("/no/such/program");
        let error = run_briefly(nothing, LONG, 100).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    fn run_all(script: &str, input: &[u8], patience: &Patience) -> io::Result<Output> {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        run_whole(command, Some(input.to_vec()), patience)
    }

    #[test]
    fn all_that_it_says_is_returned_and_it_reads_what_it_is_given() {
        let input: Vec<u8> = (0..300_000u32).map(|it| it as u8).collect();
        // It answers while it is still being given more.
        let said = run_all("tee /dev/stderr; exit 3", &input, &Patience::Time(LONG)).unwrap();
        assert_eq!(said.status.code(), Some(3));
        assert!(said.stdout == input && said.stderr == input);

        // One that says all is well and did not read is not believed.
        let unread = run_all("exec <&-; sleep 0.05", &input, &Patience::Time(LONG));
        assert_eq!(unread.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        let failed = run_all("echo no >&2; exit 1", &input, &Patience::Time(LONG)).unwrap();
        assert_eq!(failed.stderr, b"no\n");
    }

    #[test]
    fn one_that_is_silent_is_ended_unless_there_is_reason_to_wait() {
        let time = Duration::from_millis(50);
        let ended = |patience: &Patience| {
            let ended = run_all("sleep 100", b"", patience).unwrap_err();
            assert_eq!(ended.kind(), io::ErrorKind::TimedOut);
        };
        let started = Instant::now();
        ended(&Patience::Time(time));
        ended(&Patience::Silence(time, &|| false));

        // Its word comes while it is given up, and it goes on; then there is reason to wait.
        let folder = std::env::temp_dir().join(crate::token());
        std::fs::create_dir(&folder).unwrap();
        let (at, asked) = (|name: &str| folder.join(name), std::cell::Cell::new(0));
        let goes_on = || {
            asked.set(asked.get() + 1);
            if asked.get() == 1 {
                std::fs::write(at("speak"), "").unwrap();
                while !at("spoke").exists() && started.elapsed() < LONG / 2 {
                    thread::sleep(POLL);
                }
            }
            if asked.get() == 4 {
                std::fs::write(at("end"), "").unwrap();
            }
            asked.get() > 1
        };
        let script = "wait_for() { i=0; until [ -e $1 ] || [ $i -gt 3000 ]; do sleep 0.01; \
                      i=$((i + 1)); done; }
                      cd $(cat); wait_for speak; echo one; : > spoke; wait_for end; echo two";
        let input = folder.to_str().unwrap().as_bytes();
        let before = Instant::now();
        let said = run_all(script, input, &Patience::Silence(time, &goes_on));
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(said.unwrap().stdout, b"one\ntwo\n");
        assert!(asked.get() >= 4, "{}", asked.get());
        // Each time only after it was silent for as long again.
        assert!(before.elapsed() >= 4 * time);
        assert!(started.elapsed() < LONG / 2);
    }

    #[test]
    fn one_that_was_ended_is_not_waited_for_when_another_holds_its_output() {
        let script = "if (my $it = fork) { setpgrp($it, 0); print \"$it\"; close STDOUT; sleep 100 } \
                      sleep 8";
        let mut command = Command::new("perl");
        command.args(["-e", script]);
        let started = Instant::now();
        let said = run_whole(command, None, &Patience::Time(Duration::from_millis(500)));
        assert_eq!(said.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < WHOLE_REST, "{:?}", started.elapsed());
    }

    #[test]
    fn what_comes_a_little_after_its_end_is_returned_too() {
        // One out of reach prints it, half a second after the program ended.
        let script = "if (my $it = fork) { setpgrp($it, 0); print \"one\"; exit } \
                      select(undef, undef, undef, 0.5); print \"two\"";
        let mut command = Command::new("perl");
        command.args(["-e", script]);
        let said = run_whole(command, None, &Patience::Time(LONG)).unwrap();
        assert_eq!(said.stdout, b"onetwo");
    }

    #[test]
    fn one_that_goes_on_printing_or_taking_is_not_silent() {
        // For a second at least: silent, it would be asked about four times. Once may be right,
        // before a machine with much to do has started it.
        let asked = std::cell::Cell::new(0);
        let goes_on = || asked.replace(asked.get() + 1) < 100;
        let silence = Patience::Silence(Duration::from_millis(250), &goes_on);
        let prints = "$| = 1; for (1 .. 100) { print '.'; select(undef, undef, undef, 0.01) }";
        let said = run_all(&format!("exec perl -e \"{prints}\""), b"", &silence).unwrap();
        assert_eq!(said.stdout.len(), 100);
        assert!(asked.replace(0) <= 1);
        // Some of its input at a time, and not a word.
        let takes =
            "for (1 .. 100) { sysread STDIN, $it, 4096; select(undef, undef, undef, 0.01) }";
        let said = run_all(&format!("exec perl -e '{takes}'"), &[0; 409_600], &silence);
        assert!(said.unwrap().status.success());
        assert!(asked.get() <= 1);
    }

    #[test]
    fn it_has_nothing_to_read_and_no_terminal_to_ask_in() {
        let script = "read it || echo nothing; (read it </dev/tty) 2>/dev/null || echo nobody";
        let said = run(script, LONG, 100);
        assert_eq!(said, ("nothing\nnobody\n".into(), Ended::Itself(Some(0))));
    }

    #[test]
    fn one_that_does_not_end_or_prints_without_end_is_ended() {
        let started = Instant::now();
        let time = Duration::from_millis(300);
        let said = run("echo one; sleep 100; echo two", time, 100);
        assert_eq!(said, ("one\n".into(), Ended::TooLong));
        // One that closes its output is not gone.
        let said = run("echo one; exec >&-; sleep 100", time, 100);
        assert_eq!(said, ("one\n".into(), Ended::TooLong));
        let (text, ended) = run("while :; do echo again; done", LONG, 20);
        assert_eq!((&*text, ended), ("again\nagain\nagain\nag", Ended::TooMuch));
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn one_it_leaves_behind_is_ended_and_not_waited_for() {
        let started = Instant::now();
        let (text, ended) = run("sleep 100 & echo $!", LONG, 100);
        assert_eq!(ended, Ended::Itself(Some(0)));
        assert!(started.elapsed() < Duration::from_secs(30));
        // Ended, it is there until the system has taken note.
        let is_there = || {
            let asked = Command::new("kill").args(["-0", text.trim()]).output();
            asked.unwrap().status.success()
        };
        while is_there() {
            assert!(started.elapsed() < Duration::from_secs(30), "it goes on");
            thread::sleep(POLL);
        }
    }

    #[test]
    fn one_out_of_reach_that_goes_on_printing_is_not_waited_for() {
        // It is put in a group of its own before the program ends, and prints for a minute.
        let script = "$| = 1; if (my $it = fork) { setpgrp($it, 0); print \"<$it>\"; exit } \
                      for (1 .. 3000) { print '.'; select(undef, undef, undef, 0.02) }";
        let mut command = Command::new("perl");
        command.args(["-e", script]);
        let started = Instant::now();
        let printed = run_briefly(command, LONG, 1_000_000).unwrap();
        let took = started.elapsed();
        let text = String::from_utf8(printed.stdout).unwrap();
        let (_, rest) = text.split_once('<').unwrap();
        let (left, _) = rest.split_once('>').unwrap();
        // It ends by itself too, as nobody reads what it prints any more.
        let _ = Command::new("kill").arg(left).output();
        assert_eq!(printed.ended, Ended::Itself(Some(0)));
        assert!(
            took < Duration::from_secs(30),
            "it was waited for: {took:?}"
        );
    }
}
