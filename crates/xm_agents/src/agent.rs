//! A coding agent: a process, and the conversation with it from its first message to its last.
//!
//! [`Agent::start`] runs the program and greets it (`initialize`). When it has answered,
//! [`AgentEvent::Ready`] is reported, [`Agent::details`] has what it said of itself, and it can
//! be asked things. Before that it is given the provider of models that it is to have, if any
//! (`provider.rs`). One that does not take that, or that speaks another version of the protocol, is
//! disconnected. [`Agent::close`] takes leave of it.
//!
//! However it ends (told to, by itself, killed), [`AgentEvent::Exited`] is the last event, with
//! what is known of why. What the agent prints on its standard error is reported as it arrives
//! ([`AgentEvent::Stderr`]), and so is a line that is not a message
//! ([`AgentEvent::BrokenLine`]), after which the conversation goes on.
//!
//! The messages are not typed: they are the JSON of the protocol.
//!
//! Events are reported on threads of the agent's connection, and answers to requests too: the
//! callbacks should hand them over to whoever wants them rather than work there.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::{fmt, thread};

use serde_json::{Value, json};
use xm_process::rpc::{Connection, Incoming, RequestError, RequestId, ResponseError};
use xm_process::{Exit, Framing, LocalPrograms, Program, Programs, StartError};

use crate::greeting::{self, AgentDetails};
use crate::mcp_over_acp;
use crate::provider::{self, Provider};
use crate::secrets::Secrets;

/// The requests of an agent that whoever owns it answers. Any other is answered here, as a
/// method that is not known.
const ANSWERED: [&str; 3] = [REQUEST_PERMISSION, ELICIT, mcp_over_acp::MESSAGE];

/// Asks the user whether a tool may be used.
pub(crate) const REQUEST_PERMISSION: &str = "session/request_permission";

/// Asks the user for something else.
pub(crate) const ELICIT: &str = "elicitation/create";

/// Says, in both directions, that the answer to a request is no longer wanted.
const CANCEL: &str = "$/cancel_request";

/// What to run as an agent.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AgentSpec {
    /// A path, or a name looked up in `PATH`.
    pub program: String,
    pub args: Vec<String>,
    /// Variables set on top of the IDE's own environment, which the agent inherits.
    pub env: Vec<(String, String)>,
    /// The folder the agent runs in. Its sessions each have their own.
    pub cwd: PathBuf,
    /// Whether it is told that its subagents are followed, each as a session of its own
    /// ([`Child`](crate::Child)). It then shows them nowhere else, and asks for them what the user
    /// has to answer: only for who draws them, and what the sessions say to each other
    /// ([`SessionMessage`](crate::SessionMessage)), as the task of a child is said nowhere else.
    pub subagents: bool,
    /// What it is to use in place of the user's account with it, for all its sessions. Without one
    /// it is not asked about that at all.
    pub provider: Option<Provider>,
}

/// Without the values of the variables: a key of the user can be one.
impl fmt::Debug for AgentSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.env.iter().map(|(name, _)| name).collect();
        f.debug_struct("AgentSpec")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("env", &names)
            .field("cwd", &self.cwd)
            .field("subagents", &self.subagents)
            .field("provider", &self.provider)
            .finish()
    }
}

/// What an agent did.
#[derive(Debug)]
pub enum AgentEvent {
    /// The agent answered the greeting, and has its provider if it is to have one:
    /// [`Agent::details`] is there, and requests may be sent.
    Ready,
    /// A request of the agent's, to be answered with [`Agent::respond`], from any thread and
    /// whenever the answer is known.
    Request {
        id: RequestId,
        method: String,
        params: Value,
    },
    /// The agent no longer wants the answer to this request of its own. It is still owed one.
    Cancelled(RequestId),
    Notification {
        method: String,
        params: Value,
    },
    /// The agent sent a line that is not a message, which was skipped. A request that was in it
    /// is not answered.
    BrokenLine {
        /// The line, or how it starts if it is long.
        line: String,
        reason: String,
    },
    /// The agent printed this on its standard error, as it is: who shows it takes the key and the
    /// other secrets out ([`Sessions::without_secrets`](crate::Sessions::without_secrets)), which
    /// cannot be done here, as one can be split over two of these. It is split wherever it happened to be
    /// read, though never inside a character, and comes on a thread of its own: in order, but
    /// not ordered with what the agent sends.
    Stderr(String),
    /// The agent's process ended, and those it started with it. Nothing comes after this: what
    /// it printed last comes before.
    ///
    /// It is noticed by the end of the agent's output: as long as a process that the agent
    /// started holds that open, it is not reported.
    Exited(Exit),
}

/// A request sent to an agent, to cancel it by ([`Agent::cancel`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call(pub(crate) u64);

/// A running agent. Dropping it ends the agent by force, unless it was told to end: then it is
/// given its time, if the IDE runs for that long (see [`Agent::end`]).
pub struct Agent {
    inner: Arc<Inner>,
}

/// What the agent's handle, the threads of its connection and those that watch it share.
struct Inner {
    program: Program,
    /// Set right after the process is started. What the agent sends before that waits for it.
    connection: OnceLock<Connection>,
    details: OnceLock<AgentDetails>,
    /// The key of its provider.
    secrets: Arc<Secrets>,
    emit: Mutex<Box<dyn FnMut(AgentEvent) + Send>>,
}

impl Agent {
    /// Starts the agent and greets it. Returns once the process runs; the rest is reported to
    /// `on_event`: [`AgentEvent::Ready`], and [`AgentEvent::Exited`] at the end, also if the
    /// agent cannot be talked to.
    ///
    /// # Errors
    /// If the program is not found or cannot be run.
    pub fn start(
        spec: &AgentSpec,
        on_event: impl FnMut(AgentEvent) + Send + 'static,
    ) -> Result<Self, StartError> {
        Self::start_through(&LocalPrograms, spec, on_event)
    }

    /// The same, the agent being one of `programs`: of this machine, or of another one.
    ///
    /// # Errors
    /// If the program cannot be started.
    pub fn start_through(
        programs: &dyn Programs,
        spec: &AgentSpec,
        on_event: impl FnMut(AgentEvent) + Send + 'static,
    ) -> Result<Self, StartError> {
        let environment = spec.provider.as_ref().and_then(Provider::environment);
        let (env, without) =
            environment.map_or_else(|| (spec.env.clone(), &[][..]), |it| it.over(&spec.env));
        let (program, pipes) =
            programs.start_without(without, &spec.program, &spec.args, &env, &spec.cwd)?;
        let secret = spec.provider.as_ref().map(Provider::secret);
        let inner = Arc::new(Inner {
            program,
            connection: OnceLock::new(),
            details: OnceLock::new(),
            secrets: Arc::new(Secrets::default().with(secret.into_iter())),
            emit: Mutex::new(Box::new(on_event)),
        });
        let (printed, stderr) = (inner.clone(), pipes.stderr);
        thread::spawn(move || {
            let report = |text| printed.emit(AgentEvent::Stderr(text));
            printed.program.read_stderr(stderr, report);
        });
        let incoming = inner.clone();
        let connection = Connection::new(Framing::Lines, pipes.stdout, pipes.stdin, move |event| {
            incoming.incoming(event);
        });
        let connection = inner.connection.get_or_init(|| connection);

        let (greeted, provider) = (inner.clone(), spec.provider.clone());
        connection.request(
            "initialize",
            greeting::params(spec.subagents),
            move |answer| {
                greeted.greeted(answer, provider);
            },
        );
        Ok(Self { inner })
    }

    /// The id of the agent's process, as the system knows it.
    pub fn process_id(&self) -> u32 {
        self.inner.program.id()
    }

    /// What the agent said of itself. `None` until it is ready.
    pub fn details(&self) -> Option<&AgentDetails> {
        self.inner.details.get()
    }

    /// What it was given that is not to be read, as in what it prints. Not in its errors any more.
    pub(crate) fn secrets(&self) -> Arc<Secrets> {
        self.inner.secrets.clone()
    }

    /// Whether it was told to end.
    pub fn is_closing(&self) -> bool {
        self.inner.program.is_stopping()
    }

    /// Sends the agent a request. Returns at once; `on_response` is called once, with the
    /// result, the agent's error, or the news that the conversation ended first: this comes here
    /// and now, on the caller's thread, if it is over already. Only once it is ready.
    pub fn request(
        &self,
        method: &str,
        params: Value,
        on_response: impl FnOnce(Result<Value, RequestError>) + Send + 'static,
    ) -> Call {
        let connection = self.inner.connection();
        let secrets = self.inner.secrets.clone();
        Call(connection.request(method, params, move |answer| {
            on_response(secrets.hide_in(answer));
        }))
    }

    /// Says that the answer to a request is no longer wanted, unless it is there already. The
    /// agent still answers: with [`ResponseError::CANCELLED`], or as if it had not been told,
    /// which it may.
    pub fn cancel(&self, call: Call) {
        let connection = self.inner.connection();
        if self.is_waiting(call) {
            connection.notify(CANCEL, json!({"requestId": call.0}));
        }
    }

    /// Whether a request was not answered yet.
    pub(crate) fn is_waiting(&self, call: Call) -> bool {
        self.inner.connection().is_waiting(call.0)
    }

    /// Sends the agent a notification. Only once it is ready.
    pub fn notify(&self, method: &str, params: Value) {
        self.inner.connection().notify(method, params);
    }

    /// Answers a request of the agent's.
    pub fn respond(&self, id: &RequestId, result: Result<Value, ResponseError>) {
        self.inner.connection().respond(id, result);
    }

    /// Tells the agent to end, which is said by closing its input: the protocol has no message
    /// for it. Returns at once. One that is still there after
    /// [`STOP_TIMEOUT`](crate::STOP_TIMEOUT) is ended by force, or a second after it closed its
    /// own output, if it does that before. The processes it started end with it either way, and
    /// [`AgentEvent::Exited`] follows.
    pub fn close(&self) {
        if self.inner.program.set_stopping() {
            return;
        }
        self.inner.connection().finish();
        self.inner.program.kill_later();
    }

    /// Ends the agent and the processes it started by force, also one that was told to end and
    /// has not yet. They are gone when this returns, which takes some milliseconds;
    /// [`AgentEvent::Exited`] follows, if there is still somebody to hear it.
    ///
    /// For when the IDE quits: that drops nothing, and who would end an agent after its time
    /// goes with the IDE. So whoever owns an agent keeps it until it has exited, also after
    /// [`Self::close`], and calls this for each that is left when the application quits.
    pub fn end(&self) {
        self.inner.program.set_stopping();
        self.inner.program.kill();
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        // Told to end, it does by itself or is ended when its time is over.
        if !self.inner.program.is_stopping() {
            self.inner.program.kill();
        }
    }
}

impl Inner {
    fn connection(&self) -> &Connection {
        self.connection.wait()
    }

    fn emit(&self, event: AgentEvent) {
        (lock(&self.emit))(event);
    }

    /// The answer to `initialize` arrived, or will never.
    fn greeted(self: &Arc<Self>, answer: Result<Value, RequestError>, provider: Option<Provider>) {
        let Some(answer) = self.unless_refused("initialize", answer) else {
            return;
        };
        let details = AgentDetails::read(&answer);
        let Some(details) = self.unless_wrong(details) else {
            return;
        };
        let Some(provider) = provider else {
            return self.ready(details);
        };
        if self.unless_wrong(provider.check_agent(&details)).is_none() {
            return;
        }
        if provider.environment().is_some() {
            return self.ready(details);
        }
        let (say, take) = ("to say its provider of models", "the provider of models");
        self.ask(provider::LIST, json!({}), say, move |this, list| {
            let Some(params) = this.unless_wrong(provider.params(&list)) else {
                return;
            };
            this.ask(provider::SET, params, take, move |this, _| {
                // One that says yes and goes on as before would do it with the user's account.
                this.ask(provider::LIST, json!({}), say, move |this, list| {
                    if this.unless_wrong(provider.check_used(&list)).is_some() {
                        this.ready(details);
                    }
                });
            });
        });
    }

    /// Asks it for something without which nothing more is asked of it.
    fn ask(
        self: &Arc<Self>,
        method: &str,
        params: Value,
        what: &'static str,
        then: impl FnOnce(&Arc<Self>, Value) + Send + 'static,
    ) {
        let this = self.clone();
        self.connection().request(method, params, move |answer| {
            if let Some(answer) = this.unless_refused(what, answer) {
                then(&this, answer);
            }
        });
    }

    fn ready(&self, details: AgentDetails) {
        let _ = self.details.set(details);
        if !self.program.is_stopping() {
            self.emit(AgentEvent::Ready);
        }
    }

    /// What it answered. If it refused `what`, nothing more is asked of it.
    fn unless_refused(&self, what: &str, answer: Result<Value, RequestError>) -> Option<Value> {
        let answer = match self.secrets.hide_in(answer) {
            Ok(answer) => Ok(answer),
            Err(RequestError::Response(error)) => Err(format!("it refused {what}: {error}")),
            // It ended first: that is reported as its end.
            Err(RequestError::Closed) => return None,
        };
        self.unless_wrong(answer)
    }

    /// Nothing can be done with an agent that cannot be understood, or that would work with the
    /// account of the user where it is not to.
    fn unless_wrong<T>(&self, answer: Result<T, String>) -> Option<T> {
        answer
            .map_err(|reason| {
                self.program.fail(reason);
                self.program.kill();
            })
            .ok()
    }

    /// Something arrived from the agent, on the reading thread of its connection.
    fn incoming(&self, incoming: Incoming) {
        match incoming {
            Incoming::Request { id, method, params } => {
                // Here and not where it is answered, which is no place to let go of megabytes.
                if method == mcp_over_acp::MESSAGE
                    && let Err(error) = mcp_over_acp::check_size(&id, &params)
                {
                    self.connection().respond(&id, Err(error));
                } else if ANSWERED.contains(&method.as_str()) {
                    self.emit(AgentEvent::Request { id, method, params });
                } else {
                    let unknown = ResponseError::method_not_found(&method);
                    self.connection().respond(&id, Err(unknown));
                }
            }
            Incoming::Notification { method, mut params } if method == CANCEL => {
                // Without an id it is about nothing.
                let id = params.get_mut("requestId").map(Value::take);
                if let Some(id) = id.and_then(RequestId::from_value) {
                    self.emit(AgentEvent::Cancelled(id));
                }
            }
            Incoming::Notification { method, params } => {
                self.emit(AgentEvent::Notification { method, params });
            }
            Incoming::Broken { line, reason } => {
                self.emit(AgentEvent::BrokenLine { line, reason });
            }
            // It closed its output, which it does by ending. This is the one place its end is
            // reported from, so that it comes after everything it sent.
            Incoming::Closed(reason) => {
                if let Some(reason) = reason {
                    self.program.fail(reason.to_string());
                }
                // The commands an agent runs, and the servers it started, do not always end with
                // it.
                self.program.end_all();
                let exit = self.program.wait_for_exit();
                let mut emit = lock(&self.emit);
                emit(AgentEvent::Exited(exit));
                // Nothing comes after: the callback, and what it holds, is let go.
                *emit = Box::new(|_| {});
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing is left half done under these locks, whatever happened to their holder.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
