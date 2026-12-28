//! The tools of one session: which sets it was given, and what the agent asked of them and was
//! not answered yet.

use std::path::PathBuf;

use serde_json::Value;
use xm_process::rpc::{RequestId, ResponseError};

use crate::mcp::{self, Reply};
use crate::mcp_over_acp::{self as binding, Envelope};
use crate::sessions::SessionKey;
use crate::tools::{ToolRequest, ToolRequestId, ToolSet};

/// How many requests of a session may wait for their tools. More are refused, for the agent to
/// ask again.
pub(crate) const MAX_WAITING: usize = 64;

#[derive(Default)]
pub(crate) struct Served {
    servers: Vec<Server>,
    waiting: Vec<Waiting>,
}

/// A set, by the id that only this session was told: what comes with it is of this session, also
/// before the agent has given that a name.
struct Server {
    id: String,
    set: ToolSet,
}

/// A tool is used, and the agent waits.
struct Waiting {
    id: ToolRequestId,
    /// The message to answer.
    message: RequestId,
    server: String,
    /// The agent's name for the request.
    request: String,
    /// The session that asks.
    session: SessionKey,
    /// What is asked, until whoever does it has taken it.
    asked: Option<ToolRequest>,
}

impl Served {
    /// `key` makes the ids of the servers different from those of the other sessions.
    pub fn new(key: SessionKey, sets: Vec<ToolSet>) -> Self {
        let server = |set: ToolSet| Server {
            id: format!("{}:{}", set.name, key.number()),
            set,
        };
        Self {
            servers: sets.into_iter().map(server).collect(),
            waiting: Vec::new(),
        }
    }

    /// What the session is asked for with.
    pub fn declarations(&self) -> impl Iterator<Item = Value> {
        let servers = self.servers.iter();
        servers.map(|it| binding::declare(&it.id, &it.set.name))
    }

    /// The names that the agent knows the sets by.
    pub fn names(&self) -> Vec<String> {
        self.servers.iter().map(|it| it.set.name.clone()).collect()
    }

    pub fn has(&self, server: &str) -> bool {
        self.servers.iter().any(|it| it.id == server)
    }

    /// Whether an answer is owed to this session.
    pub fn is_waited_for_by(&self, session: SessionKey) -> bool {
        self.waiting.iter().any(|it| it.session == session)
    }

    /// The agent asks something of one of the servers of the session `lent_to`, in `message`. The
    /// answer, or `None` if a tool is used first: the request is then `id`. No tool is used if it
    /// is not known which session asks, and in which folder, or it may not: the `asker`, or why.
    pub fn ask(
        &mut self,
        (lent_to, asker): (SessionKey, Result<(SessionKey, PathBuf), &str>),
        id: ToolRequestId,
        message: &RequestId,
        envelope: Envelope,
    ) -> Option<Result<Value, ResponseError>> {
        let mut servers = self.servers.iter();
        let Some(server) = servers.find(|it| it.id == envelope.server) else {
            return Some(Err(binding::unknown_server()));
        };
        let is_same = |it: &Waiting| it.server == server.id && it.request == envelope.request;
        if self.waiting.iter().any(is_same) {
            return Some(Err(binding::wrong("requestId is of another request")));
        }
        let spoken = mcp::WITHOUT_GREETING;
        let reply = mcp::reply(&server.set, spoken, &envelope.method, envelope.params);
        let (tool, arguments) = match reply {
            Reply::Now(outcome) => return Some(Ok(binding::carry(outcome))),
            Reply::Use { tool, arguments } => (tool, arguments),
        };
        let (session, folder) = match asker {
            Ok(asker) => asker,
            Err(why) => return Some(Err(binding::wrong(why))),
        };
        if self.waiting.len() >= MAX_WAITING {
            return Some(Err(binding::overloaded()));
        }
        self.waiting.push(Waiting {
            id,
            message: message.clone(),
            server: envelope.server,
            request: envelope.request,
            session,
            asked: Some(ToolRequest {
                id,
                session,
                folder,
                lent_to,
                set: server.set.name.clone(),
                tool,
                arguments,
            }),
        });
        None
    }

    /// What was asked and nobody has taken yet.
    pub fn take_asked(&mut self) -> impl Iterator<Item = ToolRequest> {
        self.waiting.iter_mut().filter_map(|it| it.asked.take())
    }

    /// Takes out a request that is going to be answered: the message to answer.
    pub fn take(&mut self, id: ToolRequestId) -> Option<RequestId> {
        self.take_where(|it| it.id == id)
    }

    /// The same, by the message.
    pub fn take_message(&mut self, message: &RequestId) -> Option<RequestId> {
        self.take_where(|it| it.message == *message)
    }

    fn take_where(&mut self, is_it: impl Fn(&Waiting) -> bool) -> Option<RequestId> {
        let at = self.waiting.iter().position(is_it)?;
        Some(self.waiting.remove(at).message)
    }

    /// Nothing is served any more. The messages that are owed an answer.
    pub fn stop(&mut self) -> Vec<RequestId> {
        self.servers.clear();
        self.waiting.drain(..).map(|it| it.message).collect()
    }
}
