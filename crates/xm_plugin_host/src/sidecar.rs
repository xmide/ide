//! Sidecars: the processes the host runs for plugins (language servers, debug adapters, build
//! tools). A plugin never starts a process itself (decision-1); the host starts it, reads what
//! it prints on background threads and hands that over as [`SidecarEvent`]s. What is written
//! to it is handed to a thread too, so a sidecar that does not read holds nobody up. A
//! sidecar is stopped together with the processes it started.
//!
//! This module only runs processes. Which plugin may ask for one, and how the events reach
//! it, is decided by its users.

use std::{
    collections::HashMap,
    fmt,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// Identifies a sidecar among those of one [`Sidecars`]. Never reused.
pub type SidecarId = u64;

/// How much of a sidecar's output one [`SidecarEvent::Output`] carries at most.
const CHUNK: usize = 8 * 1024;

use xm_process::ask::{self, Listener, QuestionKind, Reply, Waiting};
use xm_process::{Program, Programs};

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

/// Something that a sidecar asks the user, or a process that it started.
#[derive(Debug)]
pub struct SidecarQuestion {
    /// Never used again, by any sidecar of any [`Sidecars`].
    pub id: u64,
    /// The number of the process, the same for all that it asks and never used by another.
    pub process: u64,
    /// In its words.
    pub text: String,
    pub kind: QuestionKind,
    /// Where the answer goes, and nowhere else. Dropped, it is none.
    pub reply: Reply,
}

/// What a sidecar has to do with the user.
#[derive(Debug)]
pub enum SidecarAsks {
    Question(SidecarQuestion),
    /// Nobody waits for the answer to the question with this id: it was given, or whoever asked
    /// ended.
    Over(u64),
    /// The process of this number asks nothing more, as it ended. Of one that never asked it is
    /// not said.
    NoMore(u64),
}

/// The id of the next question.
static NEXT_QUESTION: AtomicU64 = AtomicU64::new(1);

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

/// The process of a sidecar: a child of the IDE, or what stands here for a program of
/// another machine.
enum Process {
    Here(Child),
    There(Program),
}

impl Process {
    /// Asks it and what it started to end, where it runs.
    fn interrupt(&self) {
        match self {
            Self::Here(child) => xm_process::interrupt_tree(child),
            Self::There(program) => program.interrupt(),
        }
    }

    /// Ends it and what it started, where it runs.
    fn kill(&mut self) {
        match self {
            Self::Here(child) => xm_process::kill_tree(child),
            Self::There(program) => program.kill(),
        }
    }
}

struct Running {
    child: Process,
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
        xm_process::own_session(&mut command);
        let mut child = command.spawn().map_err(|error| SidecarError::Start {
            program: spec.program.clone(),
            reason: error.to_string(),
        })?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        Ok(self.started(Process::Here(child), pipes))
    }

    /// [`Self::start`], for a process that may ask the user something: each of the variables
    /// `ask_with` tells it that `asker` is the program to ask with, which is this one, xmide.
    /// What it asks goes to `on_ask`, on a background thread, and that it is over.
    ///
    /// # Errors
    /// [`SidecarError::Start`] if the program cannot be run, or its questions not be heard.
    pub fn start_asking(
        &mut self,
        spec: &SidecarSpec,
        (asker, ask_with): (&Path, &[String]),
        on_ask: impl Fn(SidecarAsks) + Send + 'static,
    ) -> Result<SidecarId, SidecarError> {
        let cannot = |error: std::io::Error| SidecarError::Start {
            program: spec.program.clone(),
            reason: format!("its questions cannot be heard: {error}"),
        };
        let folder = tempfile::Builder::new().prefix("xmide-ask-").tempdir();
        let folder = folder.map_err(cannot)?;
        ask::private_folder(folder.path()).map_err(cannot)?;
        let socket = folder.path().join("ask");
        let listener = Listener::at(&socket).map_err(cannot)?;
        let mut spec = spec.clone();
        let asker = asker.to_string_lossy();
        let names = ask_with.iter();
        spec.env
            .extend(names.map(|name| (name.clone(), asker.to_string())));
        let socket = socket.to_string_lossy().into_owned();
        spec.env.push((ask::SOCKET.to_owned(), socket));
        let id = self.start(&spec)?;
        // The socket goes with it, and its folder.
        let heard = move || {
            let _ = &folder;
            listener.question()
        };
        self.hear(id, heard, on_ask);
        Ok(id)
    }

    /// Gives `on_ask` what `question` hears, while the sidecar `id` runs, and that it is over.
    fn hear(
        &self,
        id: SidecarId,
        question: impl Fn() -> Option<(String, String, Reply)> + Send + 'static,
        on_ask: impl Fn(SidecarAsks) + Send + 'static,
    ) {
        let running = self.running.clone();
        thread::spawn(move || {
            let mut asked: Vec<(u64, Waiting)> = Vec::new();
            // The id of the first question is the number of the process, as no other has it.
            let mut process = None;
            loop {
                let is_running = lock(&running).contains_key(&id);
                asked.retain(|(id, waiting)| {
                    let is_over = !is_running || waiting.is_over();
                    if is_over {
                        on_ask(SidecarAsks::Over(*id));
                    }
                    !is_over
                });
                if !is_running {
                    if let Some(process) = process {
                        on_ask(SidecarAsks::NoMore(process));
                    }
                    break;
                }
                let Some((hint, text, reply)) = question() else {
                    thread::sleep(EXIT_POLL);
                    continue;
                };
                // Not to be heard, it is not asked.
                let Ok(waiting) = reply.waiting() else {
                    continue;
                };
                let id = NEXT_QUESTION.fetch_add(1, Ordering::Relaxed);
                asked.push((id, waiting));
                on_ask(SidecarAsks::Question(SidecarQuestion {
                    id,
                    process: *process.get_or_insert(id),
                    kind: ask::kind_of(&hint, &text),
                    text,
                    reply,
                }));
            }
        });
    }

    /// [`Self::start_through`], for a process that may ask the user something, as
    /// [`Self::start_asking`]: what it asks with is there too.
    ///
    /// # Errors
    /// [`SidecarError::Start`] if it cannot be started, or its questions not be heard.
    pub fn start_asking_through(
        &mut self,
        programs: &Arc<dyn Programs>,
        spec: &SidecarSpec,
        ask_with: &[String],
        on_ask: impl Fn(SidecarAsks) + Send + 'static,
    ) -> Result<SidecarId, SidecarError> {
        let folder = spec.cwd.as_deref().unwrap_or(Path::new("."));
        let program = (&*spec.program, &*spec.args);
        let started = ask::start_asking_there(programs, program, &spec.env, folder, ask_with);
        let (program, pipes, listener) = started.map_err(|error| SidecarError::Start {
            program: spec.program.clone(),
            reason: error.reason,
        })?;
        let pipes = (Some(pipes.stdin), Some(pipes.stdout), Some(pipes.stderr));
        let id = self.started(Process::There(program), pipes);
        self.hear(id, move || listener.question(), on_ask);
        Ok(id)
    }

    /// [`Self::start`] on another machine, through `programs`: the folder of the spec is
    /// one of that machine, and the program is looked up in its `PATH`.
    ///
    /// # Errors
    /// [`SidecarError::Start`] if it cannot be started.
    pub fn start_through(
        &mut self,
        programs: &dyn Programs,
        spec: &SidecarSpec,
    ) -> Result<SidecarId, SidecarError> {
        let folder = spec.cwd.as_deref().unwrap_or(Path::new("."));
        let started = programs.start(&spec.program, &spec.args, &spec.env, folder);
        let (program, pipes) = started.map_err(|error| SidecarError::Start {
            program: error.program,
            reason: error.reason,
        })?;
        let pipes = (Some(pipes.stdin), Some(pipes.stdout), Some(pipes.stderr));
        Ok(self.started(Process::There(program), pipes))
    }

    /// Keeps a process that was started, and reports what it prints and its end.
    fn started(
        &mut self,
        child: Process,
        (stdin, stdout, stderr): (Option<ChildStdin>, Option<ChildStdout>, Option<ChildStderr>),
    ) -> SidecarId {
        let id = self.next_id;
        self.next_id += 1;
        let readers = [
            stdout.map(|out| self.read(id, OutputStream::Stdout, out)),
            stderr.map(|out| self.read(id, OutputStream::Stderr, out)),
        ];
        let stdin = stdin.map(write_from_a_thread);
        lock(&self.running).insert(id, Running { child, stdin });

        let (running, emit) = (self.running.clone(), self.emit.clone());
        thread::spawn(move || {
            // Both streams end when the process does, so its exit comes after its output.
            for reader in readers.into_iter().flatten() {
                let _ = reader.join();
            }
            let (code, left) = wait(id, &running);
            if let Some(left) = left {
                // Who started it shows what it printed last, or how it ended.
                emit(SidecarEvent::Output {
                    id,
                    stream: OutputStream::Stderr,
                    bytes: format!("{left}\n").into_bytes(),
                });
            }
            emit(SidecarEvent::Exited { id, code });
        });
        id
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

    /// Asks a sidecar and the processes it started to end, as Ctrl-C does in a terminal: it
    /// can write what it has first, or go on. Nothing happens if it already ended.
    pub fn interrupt(&self, id: SidecarId) {
        if let Some(running) = lock(&self.running).get(&id) {
            running.child.interrupt();
        }
    }

    /// Kills a sidecar and the processes it started. Its exit is still reported. Nothing
    /// happens if it already ended.
    pub fn kill(&self, id: SidecarId) {
        if let Some(running) = lock(&self.running).get_mut(&id) {
            running.child.kill();
        }
    }

    /// Kills every sidecar still running, each with the processes it started. Their exits
    /// are still reported.
    pub fn kill_all(&self) {
        for running in lock(&self.running).values_mut() {
            running.child.kill();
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

/// Waits for a sidecar whose output has ended, forgets it and returns its exit code, and what
/// the user is to know if it could not be ended where it runs ([`xm_process::Exit::left`]). The
/// table is only held for a moment at a time, so the sidecar can still be killed if it
/// closed its output and went on running.
fn wait(id: SidecarId, running: &Table) -> (Option<i32>, Option<String>) {
    loop {
        let mut table = lock(running);
        let child = match table.get_mut(&id).map(|it| &mut it.child) {
            Some(Process::Here(child)) => child,
            // Its output ended, which there is its end; one that goes on is ended.
            Some(Process::There(program)) => {
                let program = program.clone();
                table.remove(&id);
                drop(table);
                return (program.wait_for_code(), program.left());
            }
            None => return (None, None),
        };
        match child.try_wait() {
            Ok(None) => {}
            Ok(Some(status)) => {
                table.remove(&id);
                return (status.code(), None);
            }
            Err(_) => {
                table.remove(&id);
                return (None, None);
            }
        }
        drop(table);
        thread::sleep(EXIT_POLL);
    }
}
