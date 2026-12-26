//! A program that is run for what it prints and is gone in a moment: a shell asked for its
//! `PATH`, a tool asked for its version.
//!
//! What such a program does is not known: it may ask something, print without end or never
//! end. So it gets nothing to read and no terminal to ask in, and only so much time and so
//! much to say; then it is ended, with those it started.

use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::{has_ended, kill_tree, own_session};

/// How often it is looked whether the program has ended.
const POLL: Duration = Duration::from_millis(5);

/// How long the rest of the output of a program that ended is waited for, when a process it
/// left behind, out of reach, holds it open. That one may go on printing.
const REST: Duration = Duration::from_millis(500);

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

/// Runs `command` for at most `time`, and until it has printed `most` bytes, with nothing in
/// its standard input and its standard error thrown away. The processes it started end with
/// it, except those that left its group.
///
/// Not for the UI thread: it returns when the program has ended.
///
/// # Errors
/// If the program cannot be started.
pub fn run_briefly(mut command: Command, time: Duration, most: usize) -> io::Result<Printed> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    own_session(&mut command);
    let mut child = command.spawn()?;
    let deadline = Instant::now() + time;

    // Read on a thread of its own: a process that got away can hold the pipe open for as long
    // as it likes. The thread then ends when that one ends or prints.
    let mut pipe = child.stdout.take().expect("piped");
    let (send, chunks) = sync_channel::<Vec<u8>>(4);
    thread::spawn(move || {
        let mut chunk = [0; 8 * 1024];
        while let Ok(count @ 1..) = pipe.read(&mut chunk) {
            if send.send(chunk[..count].to_vec()).is_err() {
                break;
            }
        }
    });

    let mut stdout = Vec::new();
    let forced = loop {
        match chunks.recv_timeout(POLL) {
            Ok(chunk) => stdout.extend(chunk),
            Err(RecvTimeoutError::Timeout) => {}
            // It closed its output, and may go on.
            Err(RecvTimeoutError::Disconnected) => thread::sleep(POLL),
        }
        if stdout.len() > most {
            break Some(Ended::TooMuch);
        }
        if has_ended(&mut child) {
            break None;
        }
        if Instant::now() >= deadline {
            break Some(Ended::TooLong);
        }
    };
    // Also when it ended by itself: it may have left some behind.
    kill_tree(&mut child);
    let status = child.wait()?;
    let ended = forced.unwrap_or_else(|| Ended::Itself(status.code()));
    let until = Instant::now() + REST;
    while stdout.len() <= most {
        let left = until.saturating_duration_since(Instant::now());
        match chunks.recv_timeout(left) {
            Ok(chunk) if !left.is_zero() => stdout.extend(chunk),
            _ => break,
        }
    }
    stdout.truncate(most);
    Ok(Printed { stdout, ended })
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
