//! Sidecars: the processes the host runs for plugins (language servers, debug adapters, build
//! tools). A plugin never starts a process itself (decision-1); the host starts it, reads what
//! it prints on background threads and hands that over as [`SidecarEvent`]s. What is written
//! to it is handed to a thread too, so a sidecar that does not read holds nobody up. A
//! sidecar is stopped together with the processes it started.
//!
//! This module only runs processes. Which plugin may ask for one, and how the events reach
//! it, is decided by its users.

use crate::platform;
use std::{
    collections::HashMap,
    fmt,
    io::{Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Sender},
    },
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

struct Running {
    child: Child,
    /// Where the bytes for its stdin are handed to the thread that writes them, in order.
    /// `None` once closed: the thread closes the stdin after writing what it was handed.
    stdin: Option<Sender<Vec<u8>>>,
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
        platform::own_group(&mut command);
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
        let stdin = child.stdin.take().map(write_from_a_thread);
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

    /// Writes to a sidecar's stdin. Returns at once: the bytes are written by another
    /// thread, after the ones given before, as fast as the sidecar reads them. They are kept
    /// in memory until then.
    ///
    /// # Errors
    /// [`SidecarError::NotRunning`] if it ended; [`SidecarError::Write`] if its stdin is
    /// closed: by [`Self::close_stdin`], or by the sidecar, which is only known once a write
    /// has failed, so the bytes of that write were lost without an error.
    pub fn write(&self, id: SidecarId, bytes: &[u8]) -> Result<(), SidecarError> {
        let running = lock(&self.running);
        let running = running.get(&id).ok_or(SidecarError::NotRunning(id))?;
        let handed = running
            .stdin
            .as_ref()
            .map(|stdin| stdin.send(bytes.to_vec()));
        match handed {
            Some(Ok(())) => Ok(()),
            _ => Err(SidecarError::Write {
                id,
                reason: "its standard input is closed".into(),
            }),
        }
    }

    /// Closes a sidecar's stdin once what was written so far has reached it, which tells it
    /// there is no more input. Nothing happens if it ended or its stdin is already closed.
    pub fn close_stdin(&self, id: SidecarId) {
        if let Some(running) = lock(&self.running).get_mut(&id) {
            running.stdin.take();
        }
    }

    /// Kills a sidecar and the processes it started. Its exit is still reported. Nothing
    /// happens if it already ended.
    pub fn kill(&self, id: SidecarId) {
        if let Some(running) = lock(&self.running).get_mut(&id) {
            platform::kill_tree(&mut running.child);
        }
    }

    /// Kills every sidecar still running, each with the processes it started. Their exits
    /// are still reported.
    pub fn kill_all(&self) {
        for running in lock(&self.running).values_mut() {
            platform::kill_tree(&mut running.child);
        }
    }
}

/// Starts the thread that writes to a sidecar's stdin what it is handed, in order, and
/// closes it when there is no more to come or the sidecar no longer takes it.
fn write_from_a_thread(mut stdin: ChildStdin) -> Sender<Vec<u8>> {
    let (sender, handed) = mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        for bytes in handed {
            if stdin
                .write_all(&bytes)
                .and_then(|()| stdin.flush())
                .is_err()
            {
                break;
            }
        }
    });
    sender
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
