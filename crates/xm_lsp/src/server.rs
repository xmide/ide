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

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;

use lsp_types::{
    ClientCapabilities, ClientInfo, InitializeParams, InitializeResult, ServerCapabilities, Uri,
    WorkspaceFolder,
};
use serde_json::Value;
use xm_process::{Exit, Framing, LocalPrograms, Program, Programs, StartError};

use crate::{Connection, Incoming, RequestError, RequestId, ResponseError};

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
    /// Whether the server runs on another machine: the id of this process, which a
    /// server watches to end when its client is gone, means nothing there.
    pub elsewhere: bool,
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

/// A running language server. Dropping it ends the server by force, unless it was told to
/// stop: then it is given its time.
pub struct LanguageServer {
    inner: Arc<Inner>,
}

/// What the server's handle, the threads of its connection and those that watch it share.
struct Inner {
    program: Program,
    /// Set right after the process is started, before anything is sent.
    connection: OnceLock<Connection>,
    /// What the server answered to `initialize`.
    initialized: OnceLock<InitializeResult>,
    /// What it said it can do, as it said it: with what the types of the protocol used
    /// here do not know of.
    raw_capabilities: OnceLock<Value>,
    emit: Mutex<Box<dyn FnMut(ServerEvent) + Send>>,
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
        Self::start_through(&LocalPrograms, spec, on_event)
    }

    /// The same, the server being one of `programs`: of this machine, or of the one the
    /// folder is on.
    ///
    /// # Errors
    /// If the program cannot be started.
    pub fn start_through(
        programs: &dyn Programs,
        spec: ServerSpec,
        on_event: impl FnMut(ServerEvent) + Send + 'static,
    ) -> Result<Self, StartError> {
        let (program, pipes) = programs.start(&spec.program, &spec.args, &spec.env, &spec.root)?;
        let inner = Arc::new(Inner {
            program,
            connection: OnceLock::new(),
            initialized: OnceLock::new(),
            raw_capabilities: OnceLock::new(),
            emit: Mutex::new(Box::new(on_event)),
        });
        let (printed, stderr) = (inner.clone(), pipes.stderr);
        thread::spawn(move || {
            let report = |text| printed.emit(ServerEvent::Stderr(text));
            printed.program.read_stderr(stderr, report);
        });
        let incoming = inner.clone();
        let connection =
            Connection::new(Framing::Headers, pipes.stdout, pipes.stdin, move |event| {
                incoming.incoming(event)
            });
        let connection = inner.connection.get_or_init(|| connection);

        let greeted = inner.clone();
        let params = serde_json::to_value(initialize_params(&spec)).unwrap_or_default();
        connection.request("initialize", params, move |answer| greeted.greeted(answer));
        Ok(Self { inner })
    }

    /// The id of the server's process, as the system knows it.
    pub fn process_id(&self) -> u32 {
        self.inner.program.id()
    }

    /// What the server can do, once it is ready.
    pub fn capabilities(&self) -> Option<&ServerCapabilities> {
        self.initialized().map(|result| &result.capabilities)
    }

    /// What the server can do as it said it, once it is ready: for what
    /// [`Self::capabilities`] leaves out.
    pub fn raw_capabilities(&self) -> Option<&Value> {
        self.inner.raw_capabilities.get()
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
    /// once. A server that is still there after [`STOP_TIMEOUT`](crate::STOP_TIMEOUT) is
    /// ended by force, with the processes it started. [`ServerEvent::Exited`] follows
    /// either way.
    pub fn stop(&self) {
        if self.inner.program.set_stopping() {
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
        self.inner.program.kill_later();
    }
}

impl Drop for LanguageServer {
    fn drop(&mut self) {
        // Told to stop, it ends by itself or is ended when its time is over.
        if !self.inner.program.is_stopping() {
            self.inner.program.kill();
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

    /// The answer to `initialize` arrived, or will never.
    fn greeted(&self, answer: Result<Value, RequestError>) {
        let result = match answer {
            Ok(result) => {
                let _ = self.raw_capabilities.set(result["capabilities"].clone());
                serde_json::from_value::<InitializeResult>(result)
                    .map_err(|error| format!("its answer to initialize cannot be read: {error}"))
            }
            Err(RequestError::Response(error)) => Err(format!("it refused initialize: {error}")),
            // It ended first: that is reported as its end.
            Err(RequestError::Closed) => return,
        };
        match result {
            Ok(result) => {
                let _ = self.initialized.set(result);
                // Told to stop meanwhile, it was sent `exit` already.
                if !self.program.is_stopping() {
                    self.connection()
                        .notify("initialized", serde_json::json!({}));
                    self.emit(ServerEvent::Ready);
                }
            }
            Err(reason) => {
                // Nothing can be done with a server that was not greeted.
                self.program.fail(reason);
                self.program.kill();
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
            // Not with this framing: what is not a message ends the conversation.
            Incoming::Broken { .. } => {}
            // It closed its output, which it does by ending. This is the one place its end
            // is reported from, so that it comes after everything it sent.
            Incoming::Closed(reason) => {
                if let Some(reason) = reason {
                    self.program.fail(reason.to_string());
                }
                self.emit(ServerEvent::Exited(self.program.wait_for_exit()));
                // Nothing comes after: the callback, and what it holds, is let go.
                *lock(&self.emit) = Box::new(|_| {});
            }
        }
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
        process_id: (!spec.elsewhere).then(std::process::id),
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
}
