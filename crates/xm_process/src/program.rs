//! A program the IDE talks to while it runs: a language server, a debug adapter.
//!
//! [`Program::start`] runs it and hands over its input and output, for the conversation,
//! which is the caller's. What is the same whatever is said is here: the program's standard
//! error is read as text ([`Program::read_stderr`]), its end is waited for and described
//! ([`Program::wait_for_exit`]), and one that does not end is ended by force, with the
//! processes it started ([`Program::kill`]).

use std::collections::VecDeque;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use std::{fmt, thread};

use crate::ending::{Ending, is_over};
use crate::{has_ended, interrupt_tree, kill_tree, own_group};

/// How long a program has to end after it was told to before it is ended by force
/// ([`Program::kill_later`]).
pub const STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a program that stopped talking (it closed its output) has to end by itself.
const SILENT_TIMEOUT: Duration = Duration::from_secs(1);

/// How often a program that is expected to end is looked at.
pub(crate) const EXIT_POLL: Duration = Duration::from_millis(10);

/// How a program ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exit {
    /// Its exit code; `None` if it was killed.
    pub code: Option<i32>,
    /// Whether it was told to stop. Otherwise it ended by itself, or failed.
    pub requested: bool,
    /// What went wrong, when something is known: it refused the greeting, or sent
    /// something that is not a message.
    pub error: Option<String>,
    /// It may go on somewhere else, where it could not be ended: a sentence for the user, who
    /// may not know, as it is over here. Then this is what went wrong, if nothing did before.
    pub left: Option<String>,
}

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            Some(code) => write!(f, "exited with code {code}")?,
            None => write!(f, "was killed")?,
        }
        let error = self.error.as_ref().filter(|_| self.error != self.left);
        if let Some(error) = error {
            write!(f, ": {error}")?;
        }
        // Whoever writes this ends the sentence.
        match self.left.as_deref().map(|it| it.trim_end_matches('.')) {
            Some(left) if error.is_some() => write!(f, ". {left}"),
            Some(left) => write!(f, ": {left}"),
            None => Ok(()),
        }
    }
}

/// The program could not be started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartError {
    pub program: String,
    pub reason: String,
    /// Whether that is because the program is not there. Known only of one of this machine:
    /// one of another ends at once instead, with what a shell answers (127).
    pub not_found: bool,
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot start {}: {}", self.program, self.reason)
    }
}

impl std::error::Error for StartError {}

/// The ends of a program's pipes that are the IDE's.
pub struct Pipes {
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    /// For [`Program::read_stderr`].
    pub stderr: ChildStderr,
}

/// A running program. Its clones are the same program; dropping them does not end it.
#[derive(Clone)]
pub struct Program {
    shared: Arc<Shared>,
}

struct Shared {
    process: Mutex<Process>,
    /// Its standard error is closed: all of it was read.
    stderr_read: AtomicBool,
    /// It was told to stop.
    stopping: AtomicBool,
    /// What went wrong, for [`Exit::error`]. The first thing that did.
    failure: Mutex<Option<String>>,
    /// Why it could not be ended there, for [`Exit::left`].
    left: Mutex<Option<String>>,
    /// What ends it where it really runs, if that is not here.
    there: Option<There>,
}

struct There {
    end: EndThere,
    asked: Mutex<Asked>,
}

/// What a program somewhere else was asked, which one thread at a time does, in order.
#[derive(Default)]
struct Asked {
    next: VecDeque<End>,
    is_at_work: bool,
    /// Once is enough, and nothing comes after it.
    by_force: bool,
}

/// How a program is ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// It is asked to, as with Ctrl-C ([`Program::interrupt`]).
    Interrupt,
    /// By force ([`Program::kill`]).
    Kill,
}

/// Ends a program that runs somewhere else, for which a process stands here, with those it
/// started. By force, it is done before the process here is ended, and why it could not be
/// is what went wrong ([`Exit::left`]). It may take its time, but not for ever: it is not called
/// on the thread that asks for it.
pub type EndThere = Box<dyn Fn(End) -> Result<(), String> + Send + Sync>;

/// Where programs are started: this machine ([`LocalPrograms`]), or another one that is
/// reached through a program of this one. Whatever starts a program of the user's
/// folder asks one of these, so that it runs where the folder is.
pub trait Programs: Send + Sync {
    /// Starts `program`, a path or a name looked up in `PATH` there, in `folder`, with
    /// the environment programs have there and the variables of `env` on top.
    ///
    /// # Errors
    /// If the program cannot be started.
    fn start(
        &self,
        program: &str,
        args: &[String],
        env: &[(String, String)],
        folder: &Path,
    ) -> Result<(Program, Pipes), StartError>;

    /// The same, but that the program has none of the variables of `without` that programs have there.
    ///
    /// # Errors
    /// If the program cannot be started, or not without them.
    fn start_without(
        &self,
        without: &[String],
        program: &str,
        args: &[String],
        env: &[(String, String)],
        folder: &Path,
    ) -> Result<(Program, Pipes), StartError> {
        if without.is_empty() {
            return self.start(program, args, env, folder);
        }
        Err(StartError {
            program: program.to_string(),
            reason: "its variables cannot be taken away there".to_string(),
            not_found: false,
        })
    }
}

/// The programs of this machine.
pub struct LocalPrograms;

impl Programs for LocalPrograms {
    fn start(
        &self,
        program: &str,
        args: &[String],
        env: &[(String, String)],
        folder: &Path,
    ) -> Result<(Program, Pipes), StartError> {
        Program::start(program, args, env, folder)
    }

    fn start_without(
        &self,
        without: &[String],
        program: &str,
        args: &[String],
        env: &[(String, String)],
        folder: &Path,
    ) -> Result<(Program, Pipes), StartError> {
        Program::start_without(without, program, args, env, folder)
    }
}

struct Process {
    child: Child,
    /// It ended and was waited for: its id is no longer its own.
    exited: bool,
}

impl Program {
    /// Starts `program`, a path or a name looked up in `PATH`, in `folder`. It inherits the
    /// IDE's own environment, with the variables of `env` set on top.
    ///
    /// # Errors
    /// If the program is not found or cannot be run.
    pub fn start(
        program: &str,
        args: &[String],
        env: &[(String, String)],
        folder: &Path,
    ) -> Result<(Self, Pipes), StartError> {
        Self::start_without(&[], program, args, env, folder)
    }

    /// The same without those variables of the IDE's own environment.
    fn start_without(
        without: &[String],
        program: &str,
        args: &[String],
        env: &[(String, String)],
        folder: &Path,
    ) -> Result<(Self, Pipes), StartError> {
        let mut command = Command::new(program);
        for name in without {
            command.env_remove(name);
        }
        command
            .args(args)
            .envs(env.iter().map(|(name, value)| (name, value)))
            .current_dir(folder);
        Self::start_command(command, program, None)
    }

    /// Starts `command`, which is known to the user as `program`, with pipes for its
    /// input and output. `there` is for a command that stands for a program somewhere
    /// else.
    ///
    /// # Errors
    /// If the command cannot be run.
    pub fn start_command(
        mut command: Command,
        program: &str,
        there: Option<EndThere>,
    ) -> Result<(Self, Pipes), StartError> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        own_group(&mut command);
        let mut child = command.spawn().map_err(|error| StartError {
            program: program.to_string(),
            reason: error.to_string(),
            // The system says the same of a folder that is not there; and what is missing
            // of a command that stands for the program is not the program.
            not_found: error.kind() == ErrorKind::NotFound
                && there.is_none()
                && command.get_current_dir().is_none_or(Path::is_dir),
        })?;
        // All three were asked for just above.
        let pipes = Pipes {
            stdin: child.stdin.take().expect("piped"),
            stdout: child.stdout.take().expect("piped"),
            stderr: child.stderr.take().expect("piped"),
        };
        let shared = Arc::new(Shared {
            process: Mutex::new(Process {
                child,
                exited: false,
            }),
            stderr_read: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            failure: Mutex::default(),
            left: Mutex::default(),
            there: there.map(|end| There {
                end,
                asked: Mutex::default(),
            }),
        });
        Ok((Self { shared }, pipes))
    }

    /// The id of the process, as the system knows it.
    pub fn id(&self) -> u32 {
        lock(&self.shared.process).child.id()
    }

    /// Remembers that the program is being told to stop, for [`Exit::requested`]. Returns
    /// whether it was told before.
    pub fn set_stopping(&self) -> bool {
        self.shared.stopping.swap(true, Ordering::AcqRel)
    }

    /// Whether the program was told to stop.
    pub fn is_stopping(&self) -> bool {
        self.shared.stopping.load(Ordering::Acquire)
    }

    /// Remembers what went wrong, for [`Exit::error`], unless something else did before.
    pub fn fail(&self, reason: String) {
        lock(&self.shared.failure).get_or_insert(reason);
    }

    /// Asks the process and those it started to end, as Ctrl-C does in a terminal, if it is
    /// still running: it can write what it has first, or go on. One that runs somewhere else
    /// is asked there, by another thread.
    pub fn interrupt(&self) {
        if !self.end_there(End::Interrupt) {
            let process = lock(&self.shared.process);
            if !process.exited {
                interrupt_tree(&process.child);
            }
        }
    }

    /// Ends the process and those it started, if it is still running. Its output closes
    /// with it, which is how its end gets noticed.
    ///
    /// One of this machine is gone when this returns. One that runs somewhere else is ended
    /// there by another thread, whatever becomes of this, and [`finish_ending`] waits for that.
    ///
    /// [`finish_ending`]: crate::finish_ending
    pub fn kill(&self) {
        if !self.end_there(End::Kill) {
            self.kill_here();
        }
    }

    /// [`Self::kill`], and waits also for one that runs somewhere else.
    fn kill_and_wait(&self) {
        self.kill();
        self.wait_there();
    }

    /// Waits until what the program was asked somewhere else is done.
    fn wait_there(&self) {
        if let Some(there) = &self.shared.there {
            while lock(&there.asked).is_at_work {
                thread::sleep(EXIT_POLL);
            }
        }
    }

    fn kill_here(&self) {
        let mut process = lock(&self.shared.process);
        if !process.exited {
            kill_tree(&mut process.child);
        }
    }

    fn has_exited(&self) -> bool {
        lock(&self.shared.process).exited
    }

    /// Has a program that runs somewhere else ended there, after what it was asked before.
    /// Whether it is one.
    fn end_there(&self, end: End) -> bool {
        let Some(there) = &self.shared.there else {
            return false;
        };
        let mut asked = lock(&there.asked);
        if asked.by_force || self.has_exited() {
            return true;
        }
        asked.by_force = end == End::Kill;
        asked.next.push_back(end);
        if std::mem::replace(&mut asked.is_at_work, true) {
            return true;
        }
        drop(asked);
        let (program, held) = (self.clone(), Ending::Program.hold());
        let started = thread::Builder::new().spawn(move || {
            program.ask_there();
            drop(held);
        });
        // Too many threads: here, then.
        if started.is_err() {
            self.ask_there();
        }
        true
    }

    /// Does what the program was asked, until there is nothing more.
    fn ask_there(&self) {
        let Some(there) = &self.shared.there else {
            return;
        };
        loop {
            let end = {
                let mut asked = lock(&there.asked);
                let Some(end) = asked.next.pop_front() else {
                    asked.is_at_work = false;
                    return;
                };
                end
            };
            // Also if what stands here for it has ended since: what it started there may go on. No
            // lock is held.
            let done = (there.end)(end);
            if end == End::Kill {
                if let Err(why) = done {
                    *lock(&self.shared.left) = Some(why.clone());
                    self.fail(why);
                }
                self.kill_here();
            }
        }
    }

    /// Returns at once, and ends the process by force if it is still there after
    /// [`STOP_TIMEOUT`], or when the IDE has waited long enough to quit.
    pub fn kill_later(&self) {
        let (program, held) = (self.clone(), Ending::Program.hold());
        thread::spawn(move || {
            let deadline = Instant::now() + STOP_TIMEOUT;
            while !program.has_exited() && Instant::now() < deadline && !is_over() {
                thread::sleep(EXIT_POLL);
            }
            program.kill_and_wait();
            drop(held);
        });
    }

    /// Reads the program's standard error to its end, giving `report` the text as it
    /// arrives: split wherever it happened to be read, though never inside a character.
    pub fn read_stderr(&self, mut stderr: ChildStderr, mut report: impl FnMut(String)) {
        let mut chunk = [0; 8 * 1024];
        // What was read and not reported yet: the start of a character, at most.
        let mut pending = Vec::new();
        loop {
            match stderr.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    pending.extend(&chunk[..count]);
                    let whole = whole_characters(&pending);
                    let text = String::from_utf8_lossy(&pending[..whole]).into_owned();
                    pending.drain(..whole);
                    if !text.is_empty() {
                        report(text);
                    }
                }
            }
        }
        if !pending.is_empty() {
            report(String::from_utf8_lossy(&pending).into_owned());
        }
        self.shared.stderr_read.store(true, Ordering::Release);
    }

    /// Gives a program that closed its output a moment to end by itself, then ends by force what
    /// is left: the program, and the processes it started, which may go on after it. To be
    /// called before [`Self::wait_for_exit`], which cannot find those any more, and still says
    /// how the program itself ended.
    pub fn end_all(&self) {
        let deadline = Instant::now() + SILENT_TIMEOUT;
        while Instant::now() < deadline {
            let mut process = lock(&self.shared.process);
            if process.exited || has_ended(&mut process.child) {
                break;
            }
            drop(process);
            thread::sleep(EXIT_POLL);
        }
        self.kill_and_wait();
    }

    /// Waits for the end of a program that closed its output, which it does by ending: one
    /// that goes on is ended by force in a moment. Returns once [`Program::read_stderr`] has
    /// reported what the program printed last, unless a process it started holds its
    /// standard error open; and, for one that is being ended somewhere else, once that is done.
    pub fn wait_for_exit(&self) -> Exit {
        let code = self.wait(SILENT_TIMEOUT);
        self.wait_there();
        // What it printed last is part of why it ended; it is there in a moment.
        let deadline = Instant::now() + SILENT_TIMEOUT;
        while !self.shared.stderr_read.load(Ordering::Acquire) && Instant::now() < deadline {
            thread::sleep(EXIT_POLL);
        }
        Exit {
            code,
            requested: self.is_stopping(),
            error: lock(&self.shared.failure).take(),
            left: self.left(),
        }
    }

    /// [`Exit::left`], for who does not ask for the whole [`Exit`]. Waits for its end there, if it
    /// is being ended.
    pub fn left(&self) -> Option<String> {
        self.wait_there();
        lock(&self.shared.left).clone()
    }

    /// [`Self::wait_for_exit`] for who read both outputs to their end without
    /// [`Self::read_stderr`], which nothing waits for then: its exit code, if it has one.
    pub fn wait_for_code(&self) -> Option<i32> {
        self.wait(SILENT_TIMEOUT)
    }

    /// Waits for the process to end, for `patience` at most, then ends it. Returns its exit
    /// code, if it has one.
    fn wait(&self, patience: Duration) -> Option<i32> {
        let deadline = Instant::now() + patience;
        loop {
            {
                let mut process = lock(&self.shared.process);
                let status = match process.child.try_wait() {
                    Ok(None) if Instant::now() < deadline => None,
                    Ok(None) => {
                        kill_tree(&mut process.child);
                        Some(process.child.wait().ok())
                    }
                    Ok(Some(status)) => Some(Some(status)),
                    // The system does not know it (any more).
                    Err(_) => Some(None),
                };
                if let Some(status) = status {
                    process.exited = true;
                    return status.and_then(|status| status.code());
                }
            }
            thread::sleep(EXIT_POLL);
        }
    }
}

/// How many of these bytes can be read as text now: all of them, unless they end inside a
/// character of UTF-8, which the bytes to come may complete.
fn whole_characters(bytes: &[u8]) -> usize {
    match std::str::from_utf8(bytes) {
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        _ => bytes.len(),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing is left half done under these locks, whatever happened to their holder.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_not_cut_inside_a_character() {
        let text = "caf\u{e9}".as_bytes();
        assert_eq!(whole_characters(text), 5);
        assert_eq!(whole_characters(&text[..4]), 3);
        // Bytes that are no text at all are not waited on.
        assert_eq!(whole_characters(b"a\xffb"), 3);
        assert_eq!(whole_characters(b""), 0);
    }

    #[test]
    fn a_program_that_is_not_there_is_told_from_a_folder_that_is_not() {
        let start = |program: &str, folder: &str| {
            let started = Program::start(program, &[], &[], Path::new(folder));
            started.err().expect("not started").not_found
        };
        assert!(start("xm-no-such-program", "/"));
        assert!(start("/nowhere/xm-no-such-program", "/"));
        assert!(!start("xm-no-such-program", "/nowhere"));
        // It is there, and cannot be run.
        assert!(!start("/", "/"));
    }

    #[cfg(unix)]
    #[test]
    fn one_whose_process_here_has_ended_meanwhile_is_ended_there_too() {
        let (told, asked) = std::sync::mpsc::channel();
        let there = move |end| {
            // Until what is here was waited for.
            thread::sleep(Duration::from_millis(50));
            told.send(end).unwrap();
            Err("not there".to_owned())
        };
        let (program, pipes) = elsewhere("exit 0", there);
        program.read_stderr(pipes.stderr, drop);
        program.interrupt();
        program.kill();
        let exit = program.wait_for_exit();
        assert_eq!(exit.left, exit.error);
        assert_eq!(exit.left.as_deref(), Some("not there"));
        let asked: Vec<_> = asked.try_iter().collect();
        assert_eq!(asked, [End::Interrupt, End::Kill]);
    }

    /// Whether the process here has ended. On a machine with far too much to do it takes the system
    /// a moment more to say so.
    #[cfg(unix)]
    fn is_gone(program: &Program) -> bool {
        let asked = Instant::now();
        while !has_ended(&mut lock(&program.shared.process).child) {
            if asked.elapsed() > Duration::from_secs(20) {
                return false;
            }
            thread::sleep(EXIT_POLL);
        }
        true
    }

    /// A program that sleeps here for one somewhere else, whose end is `there`.
    #[cfg(unix)]
    fn elsewhere(
        script: &str,
        there: impl Fn(End) -> Result<(), String> + Send + Sync + 'static,
    ) -> (Program, Pipes) {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        let started = Program::start_command(command, "it", Some(Box::new(there)));
        started.expect("it starts")
    }

    #[cfg(unix)]
    #[test]
    fn one_somewhere_else_is_ended_there_in_order_and_nobody_waits() {
        use std::sync::mpsc::{TryRecvError, channel};
        let (told, asked) = channel();
        let (go_on, wait) = channel::<()>();
        let wait = Mutex::new(wait);
        let there = move |end| {
            told.send(end).unwrap();
            let _ = lock(&wait).recv_timeout(Duration::from_secs(60));
            Err(format!("no {end:?}"))
        };
        let (program, _pipes) = elsewhere("exec sleep 100", there);
        // None of these waits for an answer, or this would take minutes.
        let started = Instant::now();
        program.interrupt();
        assert_eq!(asked.recv().unwrap(), End::Interrupt);
        program.kill();
        program.interrupt();
        program.kill();
        assert!(started.elapsed() < Duration::from_secs(30));
        // The first was not answered yet, and so nothing else is asked.
        assert_eq!(asked.try_recv(), Err(TryRecvError::Empty));
        assert!(!program.has_exited());
        go_on.send(()).unwrap();
        assert_eq!(asked.recv().unwrap(), End::Kill);
        // Not here before it is there.
        assert!(!has_ended(&mut lock(&program.shared.process).child));
        go_on.send(()).unwrap();
        program.kill_and_wait();
        assert!(is_gone(&program));
        let exit = program.wait_for_exit();
        // That it could not be interrupted is not what it ended of.
        assert_eq!((exit.code, exit.error), (None, Some("no Kill".into())));
        assert_eq!(exit.left.as_deref(), Some("no Kill"));
        program.kill();
        assert_eq!(asked.try_recv(), Err(TryRecvError::Empty));
    }

    #[cfg(unix)]
    #[test]
    fn what_ends_with_its_output_is_ended_there_before_its_end_is_told() {
        let there = |_| {
            thread::sleep(Duration::from_millis(50));
            Err("not there".to_owned())
        };
        let (program, _pipes) = elsewhere("exit 0", there);
        program.end_all();
        assert_eq!(program.wait_for_exit().error.as_deref(), Some("not there"));

        // As one of this machine, it is gone when it was ended.
        let args = ["-c".into(), "sleep 100 & wait".into()];
        let (program, _pipes) = Program::start("sh", &args, &[], Path::new("/")).unwrap();
        program.kill();
        assert!(is_gone(&program));
        program.wait_for_code();
    }

    #[cfg(unix)]
    #[test]
    fn what_a_program_leaves_ends_too_and_how_it_ended_itself_is_known() {
        // It does something after it closed its output. What it leaves holds its standard error.
        let script = "sleep 30 >&2 & exec >&-; sleep 0.1; echo bye >&2; exit 3";
        let args = ["-c".to_string(), script.to_string()];
        let (program, mut pipes) = Program::start("sh", &args, &[], Path::new("/")).unwrap();
        assert_eq!(pipes.stdout.read(&mut [0]).unwrap(), 0);
        let begun = Instant::now();
        program.end_all();
        let mut printed = String::new();
        pipes.stderr.read_to_string(&mut printed).unwrap();
        assert!(begun.elapsed() < Duration::from_secs(20), "one was left");
        assert_eq!(printed, "bye\n");
        assert_eq!(program.wait_for_code(), Some(3));
    }

    #[test]
    fn the_end_of_a_program_reads_as_a_sentence() {
        let exit = |code, error: Option<&str>| Exit {
            code,
            requested: false,
            error: error.map(str::to_string),
            left: None,
        };
        assert_eq!(exit(Some(0), None).to_string(), "exited with code 0");
        assert_eq!(exit(None, None).to_string(), "was killed");
        let refused = exit(Some(1), Some("it refused initialize: no (code 1)"));
        let expected = "exited with code 1: it refused initialize: no (code 1)";
        assert_eq!(refused.to_string(), expected);
        // Whoever writes it ends the sentence.
        let left = |error| Exit {
            left: Some("It may go on.".into()),
            ..exit(None, error)
        };
        for (error, expected) in [
            (None, "was killed: It may go on"),
            (Some("It may go on."), "was killed: It may go on"),
            (Some("no (code 1)"), "was killed: no (code 1). It may go on"),
        ] {
            assert_eq!(left(error).to_string(), expected);
        }
    }
}
