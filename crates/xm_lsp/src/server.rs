//! A language server: a process, and the conversation with it from its first message to
//! its last.
//!
//! [`LanguageServer::start`] runs the program in the folder it is to work on and greets it
//! as the protocol says: an `initialize` request carrying what this client can do, answered
//! with what the server can do, then an `initialized` notification. From then on
//! ([`ServerEvent::Ready`]) the server may be asked things. [`LanguageServer::stop`] takes
//! leave of it properly, `shutdown` then `exit`, and ends it by force if it stays.
//!
//! However it ends (asked to, by itself, killed), [`ServerEvent::Exited`] is the last event,
//! with what is known of why. What the server prints on its standard error, where servers
//! log, is reported as it arrives ([`ServerEvent::Stderr`]).
//!
//! Events are reported on threads of the server's connection: the callback should hand them
//! over to whoever wants them rather than work there.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use std::{fmt, thread};

use lsp_types::{
    ClientCapabilities, ClientInfo, InitializeParams, InitializeResult, ServerCapabilities, Uri,
    WorkspaceFolder,
};
use serde_json::Value;

use crate::{Connection, Incoming, RequestError, RequestId, ResponseError, platform};

/// How long a server has to end after it was told to ([`LanguageServer::stop`]) before it
/// is ended by force.
pub const STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a server that stopped talking (it closed its output) has to end by itself.
const SILENT_TIMEOUT: Duration = Duration::from_secs(1);

/// How often a server that is expected to end is looked at.
const EXIT_POLL: Duration = Duration::from_millis(10);

/// What to run as a language server, and what to tell it at the start.
#[derive(Clone, Debug, Default)]
pub struct ServerSpec {
    /// A path, or a name looked up in `PATH`.
    pub program: String,
    pub args: Vec<String>,
    /// The folder the server runs in and works on: the root of a project.
    pub root: PathBuf,
    /// Variables set on top of the IDE's own environment, which the server inherits.
    pub env: Vec<(String, String)>,
    /// What this client can do, so the server knows what it may send.
    pub capabilities: ClientCapabilities,
    /// Settings of the server's own, passed as they are.
    pub initialization_options: Option<Value>,
}

/// What a server did.
#[derive(Debug)]
pub enum ServerEvent {
    /// The greeting is done: [`LanguageServer::capabilities`] has what the server can do,
    /// and it may be sent requests and notifications.
    Ready,
    /// A request of the server's, to be answered with [`LanguageServer::respond`].
    Request {
        id: RequestId,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// The server printed this on its standard error. It is split wherever it happened to
    /// be read, though never inside a character, and comes on a thread of its own: in order,
    /// but not ordered with what the server sends.
    Stderr(String),
    /// The server's process ended. Nothing comes after this: what it printed last comes
    /// before, unless a process it started holds its standard error open.
    Exited(Exit),
}

/// How a server ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exit {
    /// Its exit code; `None` if it was killed.
    pub code: Option<i32>,
    /// Whether it was told to stop. Otherwise it ended by itself, or failed.
    pub requested: bool,
    /// What went wrong, when something is known: it refused the greeting, or sent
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

/// A running language server. Dropping it ends the server by force, unless it was told to
/// stop: then it is given its time.
pub struct LanguageServer {
    inner: Arc<Inner>,
}

/// What the server's handle, the threads of its connection and those that watch it share.
struct Inner {
    process: Mutex<Process>,
    /// Set right after the process is started, before anything is sent.
    connection: OnceLock<Connection>,
    /// What the server answered to `initialize`.
    initialized: OnceLock<InitializeResult>,
    /// Its standard error is closed: all of it was read.
    stderr_read: AtomicBool,
    /// It was told to stop.
    stopping: AtomicBool,
    /// What went wrong, for [`Exit::error`]. The first thing that did.
    failure: Mutex<Option<String>>,
    emit: Mutex<Box<dyn FnMut(ServerEvent) + Send>>,
}

struct Process {
    child: Child,
    /// It ended and was waited for: its id is no longer its own.
    exited: bool,
}

impl LanguageServer {
    /// Starts the server and greets it. Returns once the process runs; the rest is
    /// reported to `on_event`: [`ServerEvent::Ready`] when the greeting is done, and
    /// [`ServerEvent::Exited`] at the end, also if the server refuses the greeting.
    ///
    /// # Errors
    /// If the program is not found or cannot be run.
    pub fn start(
        spec: ServerSpec,
        on_event: impl FnMut(ServerEvent) + Send + 'static,
    ) -> Result<Self, StartError> {
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .envs(spec.env.iter().map(|(name, value)| (name, value)))
            .current_dir(&spec.root)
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
            initialized: OnceLock::new(),
            stderr_read: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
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
        let params = serde_json::to_value(initialize_params(&spec)).unwrap_or_default();
        connection.request("initialize", params, move |answer| greeted.greeted(answer));
        Ok(Self { inner })
    }

    /// The id of the server's process, as the system knows it.
    pub fn process_id(&self) -> u32 {
        lock(&self.inner.process).child.id()
    }

    /// What the server can do, once it is ready.
    pub fn capabilities(&self) -> Option<&ServerCapabilities> {
        self.initialized().map(|result| &result.capabilities)
    }

    /// The whole answer to the greeting: the capabilities, and the server's name if it gave
    /// one. `None` until it is ready.
    pub fn initialized(&self) -> Option<&InitializeResult> {
        self.inner.initialized.get()
    }

    /// Sends the server a request; see [`Connection::request`]. Only once it is ready.
    pub fn request(
        &self,
        method: &str,
        params: Value,
        on_response: impl FnOnce(Result<Value, RequestError>) + Send + 'static,
    ) {
        self.inner.connection().request(method, params, on_response);
    }

    /// Sends the server a notification. Only once it is ready.
    pub fn notify(&self, method: &str, params: Value) {
        self.inner.connection().notify(method, params);
    }

    /// Answers a request of the server's.
    pub fn respond(&self, id: &RequestId, result: Result<Value, ResponseError>) {
        self.inner.connection().respond(id, result);
    }

    /// Tells the server to end: `shutdown`, then `exit` when it has answered. Returns at
    /// once. A server that is still there after [`STOP_TIMEOUT`] is ended by force, with
    /// the processes it started. [`ServerEvent::Exited`] follows either way.
    pub fn stop(&self) {
        if self.inner.stopping.swap(true, Ordering::AcqRel) {
            return;
        }
        let connection = self.inner.connection();
        if self.inner.initialized.get().is_some() {
            let inner = self.inner.clone();
            // Whatever it answers, and also if it is gone already.
            connection.request("shutdown", Value::Null, move |_| {
                inner.connection().notify("exit", Value::Null);
            });
        } else {
            // Before the greeting is done only `exit` may be sent.
            connection.notify("exit", Value::Null);
        }
        let inner = self.inner.clone();
        thread::spawn(move || {
            thread::sleep(STOP_TIMEOUT);
            inner.kill();
        });
    }
}

impl Drop for LanguageServer {
    fn drop(&mut self) {
        // Told to stop, it ends by itself or is ended when its time is over.
        if !self.inner.stopping.load(Ordering::Acquire) {
            self.inner.kill();
        }
    }
}

impl Inner {
    fn connection(&self) -> &Connection {
        self.connection.get().expect("set when the server starts")
    }

    fn emit(&self, event: ServerEvent) {
        (lock(&self.emit))(event);
    }

    /// Remembers what went wrong, unless something else did before.
    fn fail(&self, reason: String) {
        lock(&self.failure).get_or_insert(reason);
    }

    /// The answer to `initialize` arrived, or will never.
    fn greeted(&self, answer: Result<Value, RequestError>) {
        let result = match answer {
            Ok(result) => serde_json::from_value::<InitializeResult>(result)
                .map_err(|error| format!("its answer to initialize cannot be read: {error}")),
            Err(RequestError::Response(error)) => Err(format!("it refused initialize: {error}")),
            // It ended first: that is reported as its end.
            Err(RequestError::Closed) => return,
        };
        match result {
            Ok(result) => {
                let _ = self.initialized.set(result);
                // Told to stop meanwhile, it was sent `exit` already.
                if !self.stopping.load(Ordering::Acquire) {
                    self.connection()
                        .notify("initialized", serde_json::json!({}));
                    self.emit(ServerEvent::Ready);
                }
            }
            Err(reason) => {
                // Nothing can be done with a server that was not greeted.
                self.fail(reason);
                self.kill();
            }
        }
    }

    /// Something arrived from the server, on the reading thread of its connection.
    fn incoming(&self, incoming: Incoming) {
        match incoming {
            Incoming::Request { id, method, params } => {
                self.emit(ServerEvent::Request { id, method, params });
            }
            Incoming::Notification { method, params } => {
                self.emit(ServerEvent::Notification { method, params });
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
                self.emit(ServerEvent::Exited(Exit {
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

    /// Reads the server's standard error to its end, reporting what arrives.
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
                        self.emit(ServerEvent::Stderr(text));
                    }
                }
            }
        }
        if !pending.is_empty() {
            let text = String::from_utf8_lossy(&pending).into_owned();
            self.emit(ServerEvent::Stderr(text));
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

/// The first message to a server: who is asking, about which folder, able to do what.
fn initialize_params(spec: &ServerSpec) -> InitializeParams {
    let root = file_uri(&spec.root);
    let name = spec.root.file_name().unwrap_or_default();
    let folder = |uri: Uri| WorkspaceFolder {
        uri,
        name: name.to_string_lossy().into_owned(),
    };
    // The folder is said twice: older servers only read `rootUri`.
    #[allow(deprecated)]
    InitializeParams {
        process_id: Some(std::process::id()),
        root_uri: root.clone(),
        workspace_folders: root.map(|uri| vec![folder(uri)]),
        capabilities: spec.capabilities.clone(),
        initialization_options: spec.initialization_options.clone(),
        client_info: Some(ClientInfo {
            name: "xmide".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
        }),
        ..InitializeParams::default()
    }
}

/// The `file:` URI of an absolute path, as the protocol names files. `None` for a path that
/// is not absolute or not Unicode.
pub fn file_uri(path: &Path) -> Option<Uri> {
    if !path.is_absolute() {
        return None;
    }
    let path = path.to_str()?.replace(std::path::MAIN_SEPARATOR, "/");
    let mut uri = String::from("file://");
    // A Windows path starts with its drive, not with a separator.
    if !path.starts_with('/') {
        uri.push('/');
    }
    for byte in path.bytes() {
        match byte {
            // What a path of a URI may hold as it is.
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(char::from(byte));
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri.parse().ok()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing is left half done under these locks, whatever happened to their holder.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_named_as_a_file_uri() {
        let uri = |path: &str| file_uri(Path::new(path)).map(|uri| uri.as_str().to_string());
        #[cfg(unix)]
        {
            assert_eq!(uri("/work/app"), Some("file:///work/app".into()));
            let odd = uri("/my work/caf\u{e9} #1/a+b.rs");
            assert_eq!(
                odd,
                Some("file:///my%20work/caf%C3%A9%20%231/a%2Bb.rs".into())
            );
        }
        #[cfg(windows)]
        assert_eq!(uri("C:\\work\\app"), Some("file:///C%3A/work/app".into()));
        assert_eq!(uri("relative/path"), None);
    }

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
    fn the_end_of_a_server_reads_as_a_sentence() {
        let exit = |code, error: Option<&str>| Exit {
            code,
            requested: false,
            error: error.map(str::to_string),
        };
        assert_eq!(exit(Some(0), None).to_string(), "exited with code 0");
        assert_eq!(exit(None, None).to_string(), "was killed");
        let refused = exit(Some(1), Some("it refused initialize: no (code 1)"));
        let expected = "exited with code 1: it refused initialize: no (code 1)";
        assert_eq!(refused.to_string(), expected);
    }
}
