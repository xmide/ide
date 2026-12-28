//! Running a program for the user: what a run configuration starts.
//!
//! [`Running::start`] starts a program in a folder, reads what it prints on background
//! threads and reports it, and then its end, as [`RunEvent`]s. It can be killed, with the
//! processes it started, and is when it is dropped. The program gets no input.
//!
//! This crate only runs the process. What there is to run, and where its output is shown,
//! is decided by its users.

use std::{
    fmt,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
    time::Duration,
};

/// How much of the output one [`RunEvent::Output`] carries at most.
const CHUNK: usize = 8 * 1024;

/// How often a program that closed its output without ending is looked at again.
const EXIT_POLL: Duration = Duration::from_millis(20);

/// What to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunSpec {
    /// A name looked for in the `PATH`, or a path, from `cwd` if it is not absolute.
    pub program: String,
    pub args: Vec<String>,
    /// The folder to start it in.
    pub cwd: PathBuf,
    /// Variables added to the environment of this process, or replacing those of the same
    /// name.
    pub env: Vec<(String, String)>,
}

/// What a running program does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunEvent {
    /// It printed this, on its standard output or its standard error: bytes, split
    /// anywhere.
    Output(Vec<u8>),
    /// It ended, after everything it printed: with this exit code, or without one if it
    /// was killed. Nothing follows.
    Exited(Option<i32>),
}

/// The program could not be started: it was not found, or cannot be run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartError {
    pub program: String,
    pub reason: String,
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot start {}: {}", self.program, self.reason)
    }
}

impl std::error::Error for StartError {}

struct Process {
    child: Child,
    /// It was waited for: its id may be another process's by now.
    ended: bool,
}

/// A panic while holding the lock leaves nothing half done worth refusing.
fn lock(process: &Mutex<Process>) -> MutexGuard<'_, Process> {
    process.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A program that was started. Dropping it kills it if it is still running.
pub struct Running {
    process: Started,
}

/// How it was started: as a process of this machine, or through
/// [`Programs`](xm_process::Programs), which may be those of another.
enum Started {
    Here(Arc<Mutex<Process>>),
    Through(xm_process::Program),
}

impl Running {
    /// Starts the program. `on_event` is called on background threads for what it prints
    /// and, once, for its end; it should only hand the event over to the thread that
    /// wants it.
    ///
    /// # Errors
    /// [`StartError`] if the program is not found or cannot be run.
    pub fn start(
        spec: &RunSpec,
        on_event: impl Fn(RunEvent) + Send + Sync + 'static,
    ) -> Result<Self, StartError> {
        // The system would take a relative path from this process's folder, or from the
        // new one, depending on which system it is.
        let named = Path::new(&spec.program);
        let by_path = named.components().count() > 1 && named.is_relative();
        let program = match by_path {
            true => spec.cwd.join(named),
            false => named.to_path_buf(),
        };
        let mut command = Command::new(program);
        command
            .args(&spec.args)
            .envs(spec.env.iter().map(|(name, value)| (name, value)))
            .current_dir(&spec.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        xm_process::own_group(&mut command);
        let mut child = command.spawn().map_err(|error| StartError {
            program: spec.program.clone(),
            reason: error.to_string(),
        })?;

        let emit: Arc<dyn Fn(RunEvent) + Send + Sync> = Arc::new(on_event);
        let readers = [
            child.stdout.take().map(|out| read(out, emit.clone())),
            child.stderr.take().map(|out| read(out, emit.clone())),
        ];
        let ended = false;
        let process = Arc::new(Mutex::new(Process { child, ended }));
        let waited = process.clone();
        thread::spawn(move || {
            // Both streams end when the process does, so its end comes after its output.
            for reader in readers.into_iter().flatten() {
                let _ = reader.join();
            }
            emit(RunEvent::Exited(wait(&waited)));
        });
        Ok(Self {
            process: Started::Here(process),
        })
    }

    /// Starts the program as one of `programs`: for a folder that is on another machine.
    /// It is reported as in [`Self::start`]; if it could not be ended where it runs, its
    /// last output says so. `spec.program` is taken as it is: a path is one of there.
    ///
    /// # Errors
    /// [`StartError`] if the program cannot be started.
    pub fn start_through(
        programs: &dyn xm_process::Programs,
        spec: &RunSpec,
        on_event: impl Fn(RunEvent) + Send + Sync + 'static,
    ) -> Result<Self, StartError> {
        let started = programs.start(&spec.program, &spec.args, &spec.env, &spec.cwd);
        let (program, pipes) = started.map_err(|error| StartError {
            program: error.program,
            reason: error.reason,
        })?;
        // It has no input, as a program of this machine has none.
        drop(pipes.stdin);
        let emit: Arc<dyn Fn(RunEvent) + Send + Sync> = Arc::new(on_event);
        let output = read(pipes.stdout, emit.clone());
        let (errors, said) = (program.clone(), emit.clone());
        let errors = thread::spawn(move || {
            let report = |text: String| said(RunEvent::Output(text.into_bytes()));
            errors.read_stderr(pipes.stderr, report);
        });
        let waited = program.clone();
        thread::spawn(move || {
            let _ = (output.join(), errors.join());
            let exit = waited.wait_for_exit();
            if let Some(error) = exit.error {
                emit(RunEvent::Output(format!("{error}\n").into_bytes()));
            }
            emit(RunEvent::Exited(exit.code));
        });
        Ok(Self {
            process: Started::Through(program),
        })
    }

    /// Kills the program and the processes it started. Its end is still reported. Nothing
    /// happens if it already ended. One of another machine is ended while this goes on.
    pub fn kill(&self) {
        match &self.process {
            Started::Here(process) => {
                let mut process = lock(process);
                if !process.ended {
                    xm_process::kill_tree(&mut process.child);
                }
            }
            Started::Through(program) => program.kill(),
        }
    }
}

impl Running {
    /// Whether it is ended somewhere else, and so not yet when [`Self::kill`] returns.
    pub fn takes_time_to_kill(&self) -> bool {
        matches!(self.process, Started::Through(_))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Reads one output of the program to its end on a new thread, reporting what arrives.
fn read(
    mut output: impl Read + Send + 'static,
    emit: Arc<dyn Fn(RunEvent) + Send + Sync>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = [0; CHUNK];
        loop {
            match output.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => emit(RunEvent::Output(buffer[..read].to_vec())),
            }
        }
    })
}

/// Waits for a program whose output has ended and returns its exit code. The lock is only
/// held for a moment at a time, so the program can still be killed if it closed its output
/// and went on running.
fn wait(process: &Mutex<Process>) -> Option<i32> {
    loop {
        let mut running = lock(process);
        match running.child.try_wait() {
            Ok(None) => {}
            Ok(Some(status)) => {
                running.ended = true;
                return status.code();
            }
            Err(_) => {
                running.ended = true;
                return None;
            }
        }
        drop(running);
        thread::sleep(EXIT_POLL);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc::{self, Receiver};

    fn shell(script: &str, cwd: &Path) -> RunSpec {
        RunSpec {
            program: "sh".into(),
            args: vec!["-c".into(), script.into()],
            cwd: cwd.into(),
            env: vec![("XM_RUN_TEST".into(), "set".into())],
        }
    }

    fn start(spec: &RunSpec) -> (Running, Receiver<RunEvent>) {
        let (sender, events) = mpsc::channel();
        let sender = Mutex::new(sender);
        let on_event = move |event| drop(sender.lock().unwrap().send(event));
        (Running::start(spec, on_event).unwrap(), events)
    }

    /// Everything printed until the end, and the exit code.
    fn finish(events: &Receiver<RunEvent>) -> (String, Option<i32>) {
        let mut printed = Vec::new();
        loop {
            match events.recv_timeout(Duration::from_secs(20)).unwrap() {
                RunEvent::Output(bytes) => printed.extend(bytes),
                RunEvent::Exited(code) => {
                    assert!(events.recv_timeout(Duration::from_millis(50)).is_err());
                    return (String::from_utf8(printed).unwrap(), code);
                }
            }
        }
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("xm-run-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder.canonicalize().unwrap()
    }

    #[test]
    fn a_program_runs_in_its_folder_and_its_output_comes_before_its_exit() {
        let cwd = folder("runs");
        let script = "pwd; echo $XM_RUN_TEST; echo oops >&2; exit 3";
        let (_running, events) = start(&shell(script, &cwd));
        let (printed, code) = finish(&events);
        let mut lines: Vec<&str> = printed.lines().collect();
        lines.sort_unstable();
        let mut expected = vec![cwd.to_str().unwrap(), "set", "oops"];
        expected.sort_unstable();
        assert_eq!((lines, code), (expected, Some(3)));
    }

    #[test]
    fn a_program_named_by_a_relative_path_is_taken_from_its_folder() {
        use std::os::unix::fs::PermissionsExt;
        let cwd = folder("relative");
        std::fs::create_dir(cwd.join("bin")).unwrap();
        let tool = cwd.join("bin/tool");
        std::fs::write(&tool, "#!/bin/sh\necho from the tool $1\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let spec = RunSpec {
            program: "bin/tool".into(),
            args: vec!["itself".into()],
            cwd,
            env: Vec::new(),
        };
        let (_running, events) = start(&spec);
        assert_eq!(finish(&events), ("from the tool itself\n".into(), Some(0)));
    }

    #[test]
    fn a_program_is_killed_with_what_it_started_and_its_end_is_reported() {
        let cwd = folder("killed");
        // The shell starts another process and waits for it: both must go.
        let (running, events) = start(&shell("echo started; sleep 600; echo late", &cwd));
        let first = events.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(first, RunEvent::Output(b"started\n".to_vec()));
        running.kill();
        assert_eq!(finish(&events), (String::new(), None));
        // Killing it again, or dropping it, does nothing.
        running.kill();

        // Dropped while it runs, it is killed too.
        let (running, events) = start(&shell("echo started; sleep 600", &cwd));
        assert!(matches!(events.recv().unwrap(), RunEvent::Output(_)));
        drop(running);
        assert_eq!(finish(&events), (String::new(), None));
    }

    #[test]
    fn a_program_that_cannot_be_started_is_an_error_naming_it() {
        let spec = RunSpec {
            program: "xm-no-such-program".into(),
            cwd: folder("missing"),
            ..RunSpec::default()
        };
        let Err(error) = Running::start(&spec, |_| {}) else {
            panic!("it started");
        };
        assert_eq!(error.program, "xm-no-such-program");
        assert!(
            error
                .to_string()
                .starts_with("cannot start xm-no-such-program: ")
        );
    }
}
