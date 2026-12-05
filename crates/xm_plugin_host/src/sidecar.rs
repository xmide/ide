//! Sidecars: the processes the host runs for plugins (language servers, debug adapters, build
//! tools). A plugin never starts a process itself (decision-1); the host starts it, reads what
//! it prints on background threads and hands that over as [`SidecarEvent`]s.
//!
//! This module only runs processes. Which plugin may ask for one, and how the events reach
//! it, is decided by its users.

use std::{
    collections::HashMap,
    fmt,
    io::{Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle},
    time::Duration,
};

/// Identifies a sidecar among those of one [`Sidecars`]. Never reused.
pub type SidecarId = u64;

/// How much of a sidecar's output one [`SidecarEvent::Output`] carries at most.
const CHUNK: usize = 8 * 1024;

/// How often a sidecar that closed its output without ending is looked at again.
const EXIT_POLL: Duration = Duration::from_millis(20);

/// What to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidecarSpec {
    /// A path, or a name looked up in `PATH`.
    pub program: String,
    pub args: Vec<String>,
    /// The folder it runs in; the IDE's own if `None`.
    pub cwd: Option<PathBuf>,
    /// Variables set on top of the IDE's own environment, which the sidecar inherits.
    pub env: Vec<(String, String)>,
}

/// Which of a sidecar's outputs some bytes came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

/// What a sidecar did. Reported on background threads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidecarEvent {
    /// The sidecar printed something. The bytes of one stream arrive in order, split wherever
    /// they happened to be read; the two streams are not ordered with each other.
    Output {
        id: SidecarId,
        stream: OutputStream,
        bytes: Vec<u8>,
    },
    /// The sidecar ended: the last event for this id, after all of its output. `code` is its
    /// exit code, or `None` if it was killed.
    Exited { id: SidecarId, code: Option<i32> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidecarError {
    /// The program could not be started.
    Start { program: String, reason: String },
    /// No sidecar with this id is running.
    NotRunning(SidecarId),
    /// The bytes could not be written: its stdin is closed.
    Write { id: SidecarId, reason: String },
}

impl fmt::Display for SidecarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start { program, reason } => write!(f, "cannot start {program}: {reason}"),
            Self::NotRunning(id) => write!(f, "process {id} is not running"),
            Self::Write { id, reason } => write!(f, "cannot write to process {id}: {reason}"),
        }
    }
}

impl std::error::Error for SidecarError {}

type Emit = Arc<dyn Fn(SidecarEvent) + Send + Sync>;

/// `None` once closed. Apart from the table so a slow write does not hold the table.
type Stdin = Arc<Mutex<Option<ChildStdin>>>;

struct Running {
    child: Child,
    stdin: Stdin,
}

type Table = Arc<Mutex<HashMap<SidecarId, Running>>>;

/// A panic while holding one of these locks leaves nothing half done worth refusing.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A set of running sidecars. Dropping it kills those still running.
pub struct Sidecars {
    running: Table,
    next_id: SidecarId,
    emit: Emit,
}

impl Sidecars {
    /// `on_event` is called on background threads for everything the sidecars do; it should
    /// only hand the event over to the thread that wants it.
    pub fn new(on_event: impl Fn(SidecarEvent) + Send + Sync + 'static) -> Self {
        Self {
            running: Table::default(),
            next_id: 1,
            emit: Arc::new(on_event),
        }
    }

    /// Starts a process. Its output and its exit are reported as events with the returned id.
    ///
    /// # Errors
    /// [`SidecarError::Start`] if the program is not found or cannot be run.
    pub fn start(&mut self, spec: &SidecarSpec) -> Result<SidecarId, SidecarError> {
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .envs(spec.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(cwd) = &spec.cwd {
            command.current_dir(cwd);
        }
        let mut child = command.spawn().map_err(|error| SidecarError::Start {
            program: spec.program.clone(),
            reason: error.to_string(),
        })?;

        let id = self.next_id;
        self.next_id += 1;
        let readers = [
            child
                .stdout
                .take()
                .map(|out| self.read(id, OutputStream::Stdout, out)),
            child
                .stderr
                .take()
                .map(|out| self.read(id, OutputStream::Stderr, out)),
        ];
        let stdin = Arc::new(Mutex::new(child.stdin.take()));
        lock(&self.running).insert(id, Running { child, stdin });

        let (running, emit) = (self.running.clone(), self.emit.clone());
        thread::spawn(move || {
            // Both streams end when the process does, so its exit comes after its output.
            for reader in readers.into_iter().flatten() {
                let _ = reader.join();
            }
            let code = wait(id, &running);
            emit(SidecarEvent::Exited { id, code });
        });
        Ok(id)
    }

    /// Reads one output of a sidecar to its end on a new thread, reporting what arrives.
    fn read(
        &self,
        id: SidecarId,
        stream: OutputStream,
        mut output: impl Read + Send + 'static,
    ) -> JoinHandle<()> {
        let emit = self.emit.clone();
        thread::spawn(move || {
            let mut buffer = [0; CHUNK];
            loop {
                match output.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => emit(SidecarEvent::Output {
                        id,
                        stream,
                        bytes: buffer[..read].to_vec(),
                    }),
                }
            }
        })
    }

    /// Writes to a sidecar's stdin. Blocks while the sidecar is not reading and the pipe is
    /// full.
    ///
    /// # Errors
    /// [`SidecarError::NotRunning`] if it ended; [`SidecarError::Write`] if its stdin is
    /// closed, by [`Self::close_stdin`] or by the sidecar.
    pub fn write(&self, id: SidecarId, bytes: &[u8]) -> Result<(), SidecarError> {
        let stdin = self.stdin(id).ok_or(SidecarError::NotRunning(id))?;
        let mut stdin = lock(&stdin);
        let written = match stdin.as_mut() {
            Some(stdin) => stdin.write_all(bytes).and_then(|()| stdin.flush()),
            None => Err(std::io::ErrorKind::BrokenPipe.into()),
        };
        written.map_err(|error| SidecarError::Write {
            id,
            reason: error.to_string(),
        })
    }

    /// Closes a sidecar's stdin, which tells it there is no more input. Nothing happens if it
    /// ended or its stdin is already closed.
    pub fn close_stdin(&self, id: SidecarId) {
        if let Some(stdin) = self.stdin(id) {
            lock(&stdin).take();
        }
    }

    /// Kills a sidecar. Its exit is still reported. Nothing happens if it already ended.
    pub fn kill(&self, id: SidecarId) {
        if let Some(running) = lock(&self.running).get_mut(&id) {
            // Fails only if it has just ended by itself.
            let _ = running.child.kill();
        }
    }

    /// Kills every sidecar still running. Their exits are still reported.
    pub fn kill_all(&self) {
        for running in lock(&self.running).values_mut() {
            let _ = running.child.kill();
        }
    }

    fn stdin(&self, id: SidecarId) -> Option<Stdin> {
        lock(&self.running)
            .get(&id)
            .map(|running| running.stdin.clone())
    }
}

impl Drop for Sidecars {
    fn drop(&mut self) {
        self.kill_all();
    }
}

/// Waits for a sidecar whose output has ended, forgets it and returns its exit code. The
/// table is only held for a moment at a time, so the sidecar can still be killed if it
/// closed its output and went on running.
fn wait(id: SidecarId, running: &Table) -> Option<i32> {
    loop {
        let mut table = lock(running);
        match table.get_mut(&id)?.child.try_wait() {
            Ok(None) => {}
            Ok(Some(status)) => {
                table.remove(&id);
                return status.code();
            }
            Err(_) => {
                table.remove(&id);
                return None;
            }
        }
        drop(table);
        thread::sleep(EXIT_POLL);
    }
}
