//! A debug adapter: a process, and the conversation with it from its first message to its
//! last.
//!
//! [`DebugAdapter::start`] runs the program and greets it as the protocol says: an
//! `initialize` request saying how this client counts lines and names files, answered with
//! what the adapter can do, then `launch` or `attach` with the configuration of what to
//! debug. When the adapter is ready to be told the breakpoints it says so
//! ([`AdapterEvent::Initialized`]); whoever owns it sends them and then calls
//! [`DebugAdapter::configuration_done`], and the program runs ([`AdapterEvent::Started`]).
//! [`DebugAdapter::stop`] takes leave of it properly, `terminate` where that is possible
//! and then `disconnect`, and ends it by force if it stays.
//!
//! However it ends (asked to, by itself, killed), [`AdapterEvent::Exited`] is the last
//! event, with what is known of why. What the adapter prints on its standard error is
//! reported as it arrives ([`AdapterEvent::Stderr`]).
//!
//! The messages are not typed: what the adapter can do is kept as the JSON it answered,
//! and asked about by name ([`DebugAdapter::supports`]).
//!
//! Events are reported on threads of the adapter's connection: the callback should hand
//! them over to whoever wants them rather than work there.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use std::{fmt, thread};

use serde_json::{Value, json};

use crate::{Connection, Incoming, RequestError, RequestId, ResponseError, platform};

/// How long an adapter has to end after it was told to ([`DebugAdapter::stop`]) before it
/// is ended by force.
pub const STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// How long an adapter that stopped talking (it closed its output) has to end by itself.
const SILENT_TIMEOUT: Duration = Duration::from_secs(1);

/// How often an adapter that is expected to end is looked at.
const EXIT_POLL: Duration = Duration::from_millis(10);

/// How the adapter gets the program to debug.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Start {
    /// It starts the program, and ends it when the session ends.
    #[default]
    Launch,
    /// It joins a program that is running, and leaves it running.
    Attach,
}

impl Start {
    /// The request that asks for it.
    pub fn command(self) -> &'static str {
        match self {
            Self::Launch => "launch",
            Self::Attach => "attach",
        }
    }
}

/// What to run as a debug adapter, and what to tell it at the start.
#[derive(Clone, Debug, Default)]
pub struct AdapterSpec {
    /// A path, or a name looked up in `PATH`.
    pub program: String,
    pub args: Vec<String>,
    /// The folder the adapter runs in.
    pub cwd: PathBuf,
    /// Variables set on top of the IDE's own environment, which the adapter inherits.
    pub env: Vec<(String, String)>,
    /// The name the adapter knows itself by, which some check.
    pub adapter_id: String,
    pub start: Start,
    /// What to debug and how, in the adapter's own terms: the arguments of `launch` or
    /// `attach`, passed as they are.
    pub configuration: Value,
}

/// What an adapter did.
#[derive(Debug)]
pub enum AdapterEvent {
    /// The adapter takes its configuration now: [`DebugAdapter::capabilities`] has what it
    /// can do, the breakpoints may be sent, and [`DebugAdapter::configuration_done`] says
    /// that they all were.
    Initialized,
    /// The adapter did launch the program, or attach to it.
    Started,
    /// A request of the adapter's, to be answered with [`DebugAdapter::respond`].
    Request {
        id: RequestId,
        command: String,
        arguments: Value,
    },
    /// Any other event of the protocol: `stopped`, `output`, `terminated`...
    Event { event: String, body: Value },
    /// The adapter printed this on its standard error. It is split wherever it happened to
    /// be read, though never inside a character, and comes on a thread of its own: in order,
    /// but not ordered with what the adapter sends.
    Stderr(String),
    /// The adapter's process ended. Nothing comes after this: what it printed last comes
    /// before, unless a process it started holds its standard error open.
    Exited(Exit),
}

/// How an adapter ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exit {
    /// Its exit code; `None` if it was killed.
    pub code: Option<i32>,
    /// Whether it was told to stop. Otherwise it ended by itself, or failed.
    pub requested: bool,
    /// What went wrong, when something is known: it refused a request of the greeting, or sent
    /// something that is not a message.
    pub error: Option<String>,
}

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            Some(code) => write!(f, "exited with code {code}")?,
            None => write!(f, "was killed")?,
        }
        match &self.error {
            Some(error) => write!(f, ": {error}"),
            None => Ok(()),
        }
    }
}

/// The program could not be started.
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

/// A running debug adapter. Dropping it ends the adapter by force, unless it was told to
/// stop: then it is given its time.
pub struct DebugAdapter {
    inner: Arc<Inner>,
}

/// What the adapter's handle, the threads of its connection and those that watch it share.
struct Inner {
    process: Mutex<Process>,
    /// Set right after the process is started, before anything is sent.
    connection: OnceLock<Connection>,
    start: Start,
    /// What the adapter answered to `initialize`.
    capabilities: OnceLock<Value>,
    /// Its standard error is closed: all of it was read.
    stderr_read: AtomicBool,
    /// It was told to stop.
    stopping: AtomicBool,
    /// It was sent `disconnect`.
    disconnecting: AtomicBool,
    /// What went wrong, for [`Exit::error`]. The first thing that did.
    failure: Mutex<Option<String>>,
    emit: Mutex<Box<dyn FnMut(AdapterEvent) + Send>>,
}

struct Process {
    child: Child,
    /// It ended and was waited for: its id is no longer its own.
    exited: bool,
}

impl DebugAdapter {
    /// Starts the adapter and greets it. Returns once the process runs; the rest is
    /// reported to `on_event`: [`AdapterEvent::Initialized`], [`AdapterEvent::Started`],
    /// and [`AdapterEvent::Exited`] at the end, also if the adapter refuses the greeting
    /// or to launch.
    ///
    /// # Errors
    /// If the program is not found or cannot be run.
    pub fn start(
        spec: AdapterSpec,
        on_event: impl FnMut(AdapterEvent) + Send + 'static,
    ) -> Result<Self, StartError> {
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .envs(spec.env.iter().map(|(name, value)| (name, value)))
            .current_dir(&spec.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        platform::own_group(&mut command);
        let mut child = command.spawn().map_err(|error| StartError {
            program: spec.program.clone(),
            reason: error.to_string(),
        })?;
        // All three were asked for just above.
        let (stdin, stdout, stderr) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (stdin, stdout) = (stdin.expect("piped"), stdout.expect("piped"));

        let inner = Arc::new(Inner {
            process: Mutex::new(Process {
                child,
                exited: false,
            }),
            connection: OnceLock::new(),
            start: spec.start,
            capabilities: OnceLock::new(),
            stderr_read: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            disconnecting: AtomicBool::new(false),
            failure: Mutex::default(),
            emit: Mutex::new(Box::new(on_event)),
        });
        if let Some(stderr) = stderr {
            let inner = inner.clone();
            thread::spawn(move || inner.report_stderr(stderr));
        }
        let incoming = inner.clone();
        let connection = Connection::new(stdout, stdin, move |event| incoming.incoming(event));
        let connection = inner.connection.get_or_init(|| connection);

        let greeted = inner.clone();
        let arguments = json!({
            "clientID": "xmide",
            "clientName": "xmide",
            "adapterID": spec.adapter_id,
            "linesStartAt1": true,
            "columnsStartAt1": true,
            "pathFormat": "path",
        });
        let configuration = spec.configuration;
        connection.request("initialize", arguments, move |answer| {
            greeted.clone().greeted(answer, configuration);
        });
        Ok(Self { inner })
    }

    /// The id of the adapter's process, as the system knows it.
    pub fn process_id(&self) -> u32 {
        lock(&self.inner.process).child.id()
    }

    /// What the adapter can do, as it answered `initialize`. `None` until then.
    pub fn capabilities(&self) -> Option<&Value> {
        self.inner.capabilities.get()
    }

    /// Whether the adapter said it has this capability, by its name in the protocol
    /// (`supportsConditionalBreakpoints`...). Not before it answered `initialize`.
    pub fn supports(&self, capability: &str) -> bool {
        self.inner.supports(capability)
    }

    /// Says that the adapter has its whole configuration, in answer to
    /// [`AdapterEvent::Initialized`]: the program may run.
    pub fn configuration_done(&self) {
        // An adapter that does not know the request does not wait for it.
        if self.supports("supportsConfigurationDoneRequest") {
            let connection = self.inner.connection();
            connection.request("configurationDone", Value::Null, |_| {});
        }
    }

    /// Sends the adapter a request; see [`Connection::request`].
    pub fn request(
        &self,
        command: &str,
        arguments: Value,
        on_response: impl FnOnce(Result<Value, RequestError>) + Send + 'static,
    ) {
        let connection = self.inner.connection();
        connection.request(command, arguments, on_response);
    }

    /// Answers a request of the adapter's.
    pub fn respond(&self, id: &RequestId, result: Result<Value, ResponseError>) {
        self.inner.connection().respond(id, result);
    }

    /// Tells the adapter to end. A program it launched is first asked to end by itself
    /// (`terminate`), where the adapter can do that; then, or at once, the adapter is told
    /// to let go of it (`disconnect`), which ends a launched program and leaves one it
    /// attached to running. Returns at once. An adapter that is still there after
    /// [`STOP_TIMEOUT`] is ended by force, with the processes it started.
    /// [`AdapterEvent::Exited`] follows either way.
    pub fn stop(&self) {
        if self.inner.stopping.swap(true, Ordering::AcqRel) {
            return;
        }
        let inner = &self.inner;
        if inner.start == Start::Launch && inner.supports("supportsTerminateRequest") {
            let refused = inner.clone();
            // When the program has ended the adapter says `terminated`, which is answered
            // with `disconnect`. If it cannot be asked, that comes now.
            inner
                .connection()
                .request("terminate", Value::Null, move |answer| {
                    if answer.is_err() {
                        refused.disconnect();
                    }
                });
            inner.clone().kill_later();
        } else {
            inner.clone().disconnect();
        }
    }
}

impl Drop for DebugAdapter {
    fn drop(&mut self) {
        // Told to stop, it ends by itself or is ended when its time is over.
        if !self.inner.stopping.load(Ordering::Acquire) {
            self.inner.kill();
        }
    }
}

impl Inner {
    fn connection(&self) -> &Connection {
        self.connection.get().expect("set when the adapter starts")
    }

    fn emit(&self, event: AdapterEvent) {
        (lock(&self.emit))(event);
    }

    fn supports(&self, capability: &str) -> bool {
        let capabilities = self.capabilities.get();
        capabilities.is_some_and(|capabilities| capabilities[capability] == true)
    }

    /// Remembers what went wrong, unless something else did before.
    fn fail(&self, reason: String) {
        lock(&self.failure).get_or_insert(reason);
    }

    /// The answer to `initialize` arrived, or will never: next the adapter is told what to
    /// debug.
    fn greeted(self: Arc<Self>, answer: Result<Value, RequestError>, configuration: Value) {
        match answer {
            Ok(capabilities) => {
                let _ = self.capabilities.set(capabilities);
                // Told to stop meanwhile, it was sent `disconnect` already.
                if !self.stopping.load(Ordering::Acquire) {
                    let started = self.clone();
                    let command = self.start.command();
                    self.connection()
                        .request(command, configuration, move |answer| {
                            started.started(answer);
                        });
                }
            }
            Err(error) => self.refused("initialize", error),
        }
    }

    /// The answer to `launch` or `attach` arrived, or will never.
    fn started(&self, answer: Result<Value, RequestError>) {
        match answer {
            Ok(_) => self.emit(AdapterEvent::Started),
            Err(error) => self.refused(self.start.command(), error),
        }
    }

    /// A request of the greeting got no result: nothing can be done with the adapter.
    fn refused(&self, command: &str, error: RequestError) {
        // If it ended first, that is reported as its end.
        if let RequestError::Response(error) = error {
            self.fail(format!("it refused {command}: {error}"));
            self.kill();
        }
    }

    /// Tells the adapter to let go of the program and end, once, and ends it by force if
    /// it is still there when its time is over.
    fn disconnect(self: Arc<Self>) {
        if self.disconnecting.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut arguments = json!({"restart": false});
        if self.supports("supportTerminateDebuggee") {
            arguments["terminateDebuggee"] = (self.start == Start::Launch).into();
        }
        self.connection().request("disconnect", arguments, |_| {});
        self.kill_later();
    }

    fn kill_later(self: Arc<Self>) {
        thread::spawn(move || {
            thread::sleep(STOP_TIMEOUT);
            self.kill();
        });
    }

    /// Something arrived from the adapter, on the reading thread of its connection.
    fn incoming(self: &Arc<Self>, incoming: Incoming) {
        match incoming {
            Incoming::Request {
                id,
                command,
                arguments,
            } => {
                self.emit(AdapterEvent::Request {
                    id,
                    command,
                    arguments,
                });
            }
            Incoming::Event { event, .. } if event == "initialized" => {
                self.emit(AdapterEvent::Initialized);
            }
            Incoming::Event { event, body } => {
                // The program ended, by itself or asked to: the adapter has nothing left
                // to do.
                let over = event == "terminated";
                self.emit(AdapterEvent::Event { event, body });
                if over {
                    self.clone().disconnect();
                }
            }
            // It closed its output, which it does by ending. This is the one place its end
            // is reported from, so that it comes after everything it sent.
            Incoming::Closed(reason) => {
                if let Some(reason) = reason {
                    self.fail(reason.to_string());
                }
                let code = self.wait(SILENT_TIMEOUT);
                // What it printed last is part of why it ended; it is there in a moment.
                let deadline = Instant::now() + SILENT_TIMEOUT;
                while !self.stderr_read.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::sleep(EXIT_POLL);
                }
                self.emit(AdapterEvent::Exited(Exit {
                    code,
                    requested: self.stopping.load(Ordering::Acquire),
                    error: lock(&self.failure).take(),
                }));
                // Nothing comes after: the callback, and what it holds, is let go.
                *lock(&self.emit) = Box::new(|_| {});
            }
        }
    }

    /// Waits for the process to end, for `patience` at most, then ends it. Returns its exit
    /// code, if it has one.
    fn wait(&self, patience: Duration) -> Option<i32> {
        let deadline = Instant::now() + patience;
        loop {
            {
                let mut process = lock(&self.process);
                let status = match process.child.try_wait() {
                    Ok(None) if Instant::now() < deadline => None,
                    Ok(None) => {
                        platform::kill_tree(&mut process.child);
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

    /// Ends the process and those it started, if it is still running. Its output closes
    /// with it, which is how its end gets reported.
    fn kill(&self) {
        let mut process = lock(&self.process);
        if !process.exited {
            platform::kill_tree(&mut process.child);
        }
    }

    /// Reads the adapter's standard error to its end, reporting what arrives.
    fn report_stderr(&self, mut stderr: ChildStderr) {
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
                        self.emit(AdapterEvent::Stderr(text));
                    }
                }
            }
        }
        if !pending.is_empty() {
            let text = String::from_utf8_lossy(&pending).into_owned();
            self.emit(AdapterEvent::Stderr(text));
        }
        self.stderr_read.store(true, Ordering::Release);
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
    fn the_end_of_an_adapter_reads_as_a_sentence() {
        let exit = |code, error: Option<&str>| Exit {
            code,
            requested: false,
            error: error.map(str::to_string),
        };
        assert_eq!(exit(Some(0), None).to_string(), "exited with code 0");
        assert_eq!(exit(None, None).to_string(), "was killed");
        let refused = exit(Some(1), Some("it refused launch: no program"));
        let expected = "exited with code 1: it refused launch: no program";
        assert_eq!(refused.to_string(), expected);
    }
}
