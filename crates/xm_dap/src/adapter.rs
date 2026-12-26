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

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;

use serde_json::{Value, json};
use xm_process::{Exit, LocalPrograms, Program, Programs, StartError};

use crate::{Connection, Incoming, RequestError, RequestId, ResponseError};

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

/// A running debug adapter. Dropping it ends the adapter by force, unless it was told to
/// stop: then it is given its time.
pub struct DebugAdapter {
    inner: Arc<Inner>,
}

/// What the adapter's handle, the threads of its connection and those that watch it share.
struct Inner {
    program: Program,
    /// Set right after the process is started, before anything is sent.
    connection: OnceLock<Connection>,
    start: Start,
    /// What the adapter answered to `initialize`, with what it said since.
    capabilities: Mutex<Option<Value>>,
    /// It was sent `disconnect`.
    disconnecting: AtomicBool,
    emit: Mutex<Box<dyn FnMut(AdapterEvent) + Send>>,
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
        Self::start_through(&LocalPrograms, spec, on_event)
    }

    /// The same, the adapter being one of `programs`: of this machine, or of another one.
    ///
    /// # Errors
    /// If the program cannot be started.
    pub fn start_through(
        programs: &dyn Programs,
        spec: AdapterSpec,
        on_event: impl FnMut(AdapterEvent) + Send + 'static,
    ) -> Result<Self, StartError> {
        let (program, pipes) = programs.start(&spec.program, &spec.args, &spec.env, &spec.cwd)?;
        let inner = Arc::new(Inner {
            program,
            connection: OnceLock::new(),
            start: spec.start,
            capabilities: Mutex::new(None),
            disconnecting: AtomicBool::new(false),
            emit: Mutex::new(Box::new(on_event)),
        });
        let (printed, stderr) = (inner.clone(), pipes.stderr);
        thread::spawn(move || {
            let report = |text| printed.emit(AdapterEvent::Stderr(text));
            printed.program.read_stderr(stderr, report);
        });
        let incoming = inner.clone();
        let connection = Connection::new(pipes.stdout, pipes.stdin, move |event| {
            incoming.incoming(event)
        });
        let connection = inner.connection.get_or_init(|| connection);

        let greeted = inner.clone();
        let arguments = json!({
            "clientID": "xmide",
            "clientName": "xmide",
            "adapterID": spec.adapter_id,
            "linesStartAt1": true,
            "columnsStartAt1": true,
            "pathFormat": "path",
            "supportsVariableType": true,
        });
        let configuration = spec.configuration;
        connection.request("initialize", arguments, move |answer| {
            greeted.clone().greeted(answer, configuration);
        });
        Ok(Self { inner })
    }

    /// The id of the adapter's process, as the system knows it.
    pub fn process_id(&self) -> u32 {
        self.inner.program.id()
    }

    /// What the adapter can do, as it answered `initialize`, and as it changed it later with
    /// an event `capabilities`. `None` until it answered.
    pub fn capabilities(&self) -> Option<Value> {
        lock(&self.inner.capabilities).clone()
    }

    /// Whether it was told to stop.
    pub fn is_stopping(&self) -> bool {
        self.inner.program.is_stopping()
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
    /// [`STOP_TIMEOUT`](crate::STOP_TIMEOUT) is ended by force, with the processes it
    /// started. [`AdapterEvent::Exited`] follows either way.
    pub fn stop(&self) {
        if self.inner.program.set_stopping() {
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
            inner.program.kill_later();
        } else {
            inner.clone().disconnect();
        }
    }
}

impl Drop for DebugAdapter {
    fn drop(&mut self) {
        // Told to stop, it ends by itself or is ended when its time is over.
        if !self.inner.program.is_stopping() {
            self.inner.program.kill();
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
        let capabilities = lock(&self.capabilities);
        let said = capabilities.as_ref().map(|it| &it[capability]);
        said.is_some_and(|said| said == true)
    }

    /// The answer to `initialize` arrived, or will never: next the adapter is told what to
    /// debug.
    fn greeted(self: Arc<Self>, answer: Result<Value, RequestError>, configuration: Value) {
        match answer {
            Ok(capabilities) => {
                *lock(&self.capabilities) = Some(capabilities);
                // Told to stop meanwhile, it was sent `disconnect` already.
                if !self.program.is_stopping() {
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
            self.program.fail(format!("it refused {command}: {error}"));
            self.program.kill();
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
        self.program.kill_later();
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
                // Some know only with what they are to debug whether they can do a thing: go
                // back, if it is a recording.
                if event == "capabilities"
                    && let Some(known) = lock(&self.capabilities).as_mut()
                    && let (Some(known), Some(changed)) =
                        (known.as_object_mut(), body["capabilities"].as_object())
                {
                    known.extend(changed.clone());
                }
                self.emit(AdapterEvent::Event { event, body });
                if over {
                    self.clone().disconnect();
                }
            }
            // It closed its output, which it does by ending. This is the one place its end
            // is reported from, so that it comes after everything it sent.
            Incoming::Closed(reason) => {
                if let Some(reason) = reason {
                    self.program.fail(reason.to_string());
                }
                self.emit(AdapterEvent::Exited(self.program.wait_for_exit()));
                // Nothing comes after: the callback, and what it holds, is let go.
                *lock(&self.emit) = Box::new(|_| {});
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing is left half done under these locks, whatever happened to their holder.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
