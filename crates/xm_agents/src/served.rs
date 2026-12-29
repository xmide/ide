//! The tools of one session: which sets it was given, and what the agent asked of them and was
//! not answered yet.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use xm_process::rpc::{RequestId, ResponseError};

use crate::carried::{Carried, Lent, OwedLine, ToolsDoor, Used};
use crate::mcp::{self, Reply};
use crate::mcp_over_acp::{self as binding, Envelope};
use crate::sessions::SessionKey;
use crate::tools::{ToolRequest, ToolRequestId, ToolSet};

/// How many requests of a session may wait for their tools. More are refused, for the agent to
/// ask again.
pub(crate) const MAX_WAITING: usize = 64;

/// What a program is told then, for the model to read.
pub(crate) const TOO_MANY: &str = "Too many requests wait for an answer. Try again later.";

#[derive(Default)]
pub(crate) struct Served {
    servers: Vec<Server>,
    waiting: Vec<Waiting>,
    /// The first program that came for a set.
    pub came: Option<Came>,
}

/// When the first of the programs came that the agent was given, or that it was turned away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Came {
    /// Before the agent was asked anything.
    First,
    /// While it worked on the first prompt.
    Meanwhile,
    AfterAnswer,
    Refused,
}

/// A set, by the id that only this session was told: what comes with it is of this session, also
/// before the agent has given that a name.
struct Server {
    id: String,
    set: ToolSet,
    /// The program that the agent is given for it, if it does not ask over its connection: then
    /// nothing is served there.
    lent: Option<Lent>,
}

/// A tool is used, and the agent waits.
struct Waiting {
    id: ToolRequestId,
    owed: Owed,
    /// The session that asks.
    session: SessionKey,
    /// What is asked, until whoever does it has taken it.
    asked: Option<ToolRequest>,
}

/// Where an answer goes.
pub(crate) enum Owed {
    /// To a message on the connection with the agent.
    Message {
        message: RequestId,
        server: String,
        /// The agent's name for the request.
        request: String,
    },
    Line(OwedLine),
}

impl Served {
    /// `key` makes the ids of the servers different from those of the other sessions.
    pub fn new(key: SessionKey, sets: Vec<ToolSet>) -> Self {
        let server = |set: ToolSet| Server {
            id: format!("{}:{}", set.name, key.number()),
            set,
            lent: None,
        };
        Self {
            servers: sets.into_iter().map(server).collect(),
            ..Self::default()
        }
    }

    /// Makes each set a program for the agent whose process is `agent`, in place of serving it on
    /// the connection. `tell` is told what comes of them. All of them or none.
    pub fn carry(
        &mut self,
        door: &ToolsDoor,
        agent: u32,
        tell: &Arc<dyn Fn(Carried) + Send + Sync>,
    ) -> io::Result<()> {
        for server in &mut self.servers {
            server.lent = Some(door.lend(agent, &server.set, tell.clone())?);
        }
        Ok(())
    }

    /// What the session is asked for with.
    pub fn declarations(&self) -> impl Iterator<Item = Value> {
        let servers = self.servers.iter();
        servers.map(|it| match &it.lent {
            Some(lent) => lent.server.declare(),
            None => binding::declare(&it.id, &it.set.name),
        })
    }

    /// What nobody is to read of that.
    pub fn secrets(&self) -> impl Iterator<Item = &str> {
        let lent = self.servers.iter().filter_map(|it| it.lent.as_ref());
        lent.flat_map(|it| it.server.values())
    }

    /// The names that the agent knows the sets by.
    pub fn names(&self) -> Vec<String> {
        self.servers.iter().map(|it| it.set.name.clone()).collect()
    }

    /// Whether this server is served on the connection.
    pub fn has(&self, server: &str) -> bool {
        let mut servers = self.servers.iter();
        servers.any(|it| it.id == server && it.lent.is_none())
    }

    /// Whether the agent was given a program for this set.
    pub fn carries(&self, set: &str) -> bool {
        let mut servers = self.servers.iter();
        servers.any(|it| it.set.name == set && it.lent.is_some())
    }

    /// Whether the agent was given a program for any.
    pub fn is_carried(&self) -> bool {
        self.servers.iter().any(|it| it.lent.is_some())
    }

    /// Whether an answer is owed to this session.
    pub fn is_waited_for_by(&self, session: SessionKey) -> bool {
        self.waiting.iter().any(|it| it.session == session)
    }

    /// Whether an answer to `id` is still of use to the agent.
    pub fn is_wanted(&self, id: ToolRequestId) -> bool {
        let mut waiting = self.waiting.iter().filter(|it| it.id == id);
        waiting.any(|it| match &it.owed {
            Owed::Message { .. } => true,
            Owed::Line(line) => line.is_wanted(),
        })
    }

    /// The requests of this session that wait.
    pub fn calls_of(&self, session: SessionKey) -> impl Iterator<Item = ToolRequestId> {
        let its = self.waiting.iter().filter(move |it| it.session == session);
        its.map(|it| it.id)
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
        let is_same = |it: &Waiting| match &it.owed {
            Owed::Message {
                server: its,
                request,
                ..
            } => *its == server.id && *request == envelope.request,
            Owed::Line(_) => false,
        };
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
            owed: Owed::Message {
                message: message.clone(),
                server: envelope.server,
                request: envelope.request,
            },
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

    /// The same of a program that the session `lent_to` was given. It is told at once if the tool is
    /// not used.
    pub fn use_carried(
        &mut self,
        (lent_to, asker): (SessionKey, Result<(SessionKey, PathBuf), &str>),
        id: ToolRequestId,
        used: Used,
    ) {
        let asker = asker.and_then(|it| match self.waiting.len() < MAX_WAITING {
            true => Ok(it),
            false => Err(TOO_MANY),
        });
        match asker {
            Ok((session, folder)) => self.waiting.push(Waiting {
                id,
                owed: Owed::Line(used.owed),
                session,
                asked: Some(ToolRequest {
                    id,
                    session,
                    folder,
                    lent_to,
                    set: used.set,
                    tool: used.tool,
                    arguments: used.arguments,
                }),
            }),
            Err(why) => drop(used.owed.give(Err(why.into()))),
        }
    }

    /// What was asked and nobody has taken yet.
    pub fn take_asked(&mut self) -> impl Iterator<Item = ToolRequest> {
        self.waiting.iter_mut().filter_map(|it| it.asked.take())
    }

    /// Takes out a request that is going to be answered.
    pub fn take(&mut self, id: ToolRequestId) -> Option<Owed> {
        let at = self.waiting.iter().position(|it| it.id == id)?;
        Some(self.waiting.remove(at).owed)
    }

    /// Takes out the one that came in this message. Whether there was one.
    pub fn withdraw(&mut self, message: &RequestId) -> bool {
        let before = self.waiting.len();
        self.waiting
            .retain(|it| !matches!(&it.owed, Owed::Message { message: its, .. } if its == message));
        self.waiting.len() < before
    }

    /// Nothing is served any more, and the programs are cut off. The messages that are owed an
    /// answer.
    pub fn stop(&mut self) -> Vec<RequestId> {
        self.servers.clear();
        let owed = self.waiting.drain(..).filter_map(|it| match it.owed {
            Owed::Message { message, .. } => Some(message),
            Owed::Line(_) => None,
        });
        owed.collect()
    }
}
