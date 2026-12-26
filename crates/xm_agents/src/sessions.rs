//! The sessions of an agent: several conversations at a time with one process.
//!
//! [`Sessions`] is the model that a view draws, and is owned by one thread, that of the user
//! interface. Nothing here waits. What the agent says arrives on threads of its connection, as
//! [`News`], which the function given to [`Sessions::start`] hands over to the thread of the
//! model, in the order they came: the sender of a channel does. There:
//!
//! 1. Each is given to [`Sessions::receive`], which gives back what is not about a session: that
//!    the agent is ready, what it printed, how it ended.
//! 2. [`Sessions::take_changes`] says what is to be drawn again: the state of a session, or an
//!    entry of its conversation. What changed several times is said once, so whoever draws takes
//!    all that is in the channel first and draws then. A text that arrives in thousands of
//!    pieces is so drawn as often as the screen is, and not for each piece.
//!
//! What the user does (a prompt, a cancellation, an answer) changes the model at once, and is
//! said by the same changes.
//!
//! When the application quits, the owner calls [`Agent::end`] for each agent that has not exited,
//! those that were told to end too: so it keeps a [`Sessions`] until [`AgentEvent::Exited`].
//!
//! What an agent asks of the user is held until it is answered ([`Session::permissions`] and
//! [`Session::elicitations`]). The model answers by itself only what is cancelled, and what leaves
//! nothing to choose; whoever owns it answers the rest, with [`Sessions::answer`],
//! [`Sessions::answer_elicitation`] and [`Sessions::fill`] or, without asking, with
//! [`Sessions::refuse`].
//!
//! What an agent asks of the tools it was lent ([`Sessions::create_with_tools`]) is answered here
//! too, but for using one: whoever owns the model does that. It takes what is asked after each
//! [`Sessions::receive`], or after several ([`Sessions::take_tool_requests`]), and answers now or
//! later ([`Sessions::answer_tool`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use xm_process::rpc::{RequestError, RequestId, ResponseError};
use xm_process::{Exit, LocalPrograms, Programs, StartError};

use crate::agent::{Agent, AgentEvent, AgentSpec, ELICIT, REQUEST_PERMISSION};
use crate::content::{Content, take, take_list, take_text};
use crate::conversation::EntryKind;
use crate::early::EarlyUpdates;
use crate::elicitation::{Elicitation, ElicitationAnswer, ElicitationId, Wanted};
use crate::form::Filled;
use crate::mcp;
use crate::mcp_over_acp::{self, Envelope};
use crate::served::Served;
use crate::session::{
    Failure, Over, Permission, PermissionId, PermissionKind, PermissionOption, Session,
    SessionState, StopReason, Turn,
};
use crate::tool_call::ToolCallUpdate;
use crate::tools::{ToolRequest, ToolRequestId, ToolSet};

/// The code of an answer to a request that makes no sense.
const INVALID_PARAMS: i64 = -32602;

/// How many things a session asks may wait for the user. The rest are answered as cancelled.
const MAX_ASKED: usize = 100;

/// How many answers a question may have, and how much they may take in bytes. One with more is
/// answered as cancelled: with some of them left out, the one the user wants may be missing.
const MAX_OPTIONS: usize = 50;
const MAX_OPTIONS_SIZE: usize = 64 * 1024;

/// Something that arrived from the agent, for [`Sessions::receive`].
#[derive(Debug)]
pub struct News(Kind);

#[derive(Debug)]
enum Kind {
    Agent(AgentEvent),
    /// The answer to `session/new`.
    Created(SessionKey, Result<Value, RequestError>),
    /// The answer to `session/prompt`.
    Answered(SessionKey, Result<Value, RequestError>),
}

/// Names a session here, from before the agent has made it. Never given twice by one
/// [`Sessions`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionKey(u64);

impl SessionKey {
    pub(crate) fn number(self) -> u64 {
        self.0
    }
}

/// Something to be drawn again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    /// What a session says of itself other than its entries: its state, what it asks, how the
    /// last prompt ended.
    Session(SessionKey),
    /// The entry with this index, which may be a new one: they come at the end, in order.
    Entry(SessionKey, usize),
}

/// An agent and its sessions. Dropping it ends the agent by force, unless it was told to end.
pub struct Sessions {
    agent: Agent,
    send: Arc<dyn Fn(News) + Send + Sync>,
    ready: bool,
    exit: Option<Exit>,
    sessions: BTreeMap<SessionKey, Session>,
    /// The number of the last session, question or request for a tool.
    last_number: u64,
    /// The updates of sessions that are not known, while one is being made: they may be of that
    /// one.
    early: EarlyUpdates,
    changes: BTreeSet<Change>,
}

impl Sessions {
    /// Starts an agent. `send` is called on threads of its connection with what it says, to be
    /// handed over to [`Self::receive`]; it may also be called on the thread of the model, from
    /// inside its methods, so it must not call them.
    ///
    /// # Errors
    /// If the program is not found or cannot be run.
    pub fn start(
        spec: &AgentSpec,
        send: impl Fn(News) + Send + Sync + 'static,
    ) -> Result<Self, StartError> {
        Self::start_through(&LocalPrograms, spec, send)
    }

    /// The same, the agent being one of `programs`: of this machine, or of another one.
    ///
    /// # Errors
    /// If the program cannot be started.
    pub fn start_through(
        programs: &dyn Programs,
        spec: &AgentSpec,
        send: impl Fn(News) + Send + Sync + 'static,
    ) -> Result<Self, StartError> {
        let send: Arc<dyn Fn(News) + Send + Sync> = Arc::new(send);
        let events = send.clone();
        let agent = Agent::start_through(programs, spec, move |event| {
            events(News(Kind::Agent(event)));
        })?;
        Ok(Self {
            agent,
            send,
            ready: false,
            exit: None,
            sessions: BTreeMap::new(),
            last_number: 0,
            early: EarlyUpdates::default(),
            changes: BTreeSet::new(),
        })
    }

    /// The agent, to be asked what it can do, told to end ([`Agent::close`]), or ended when the
    /// application quits ([`Agent::end`]).
    pub fn agent(&self) -> &Agent {
        &self.agent
    }

    /// A session that was not closed.
    pub fn get(&self, key: SessionKey) -> Option<&Session> {
        self.sessions.get(&key)
    }

    /// The sessions that were not closed, those that are over too, in the order they were made.
    pub fn iter(&self) -> impl Iterator<Item = (SessionKey, &Session)> {
        self.sessions.iter().map(|(key, session)| (*key, session))
    }

    /// What is to be drawn again since this was last asked, the sessions in order and the
    /// entries of each too.
    pub fn take_changes(&mut self) -> BTreeSet<Change> {
        std::mem::take(&mut self.changes)
    }

    /// Asks the agent for a session that works in `folder`, now or as soon as it is ready. The
    /// user has accepted that the agent works there (decision-121).
    pub fn create(&mut self, folder: &Path) -> SessionKey {
        self.create_with_tools(folder, Vec::new())
    }

    /// The same, for a session that is lent `sets`, if the agent says that it takes them on this
    /// connection. One that does not is not told of them (TASK-294).
    pub fn create_with_tools(&mut self, folder: &Path, sets: Vec<ToolSet>) -> SessionKey {
        self.last_number += 1;
        let key = SessionKey(self.last_number);
        let mut session = Session::new(folder);
        session.served = Served::new(key, sets);
        let mut is_asked_for = false;
        if let Some(exit) = &self.exit {
            session.over = Some(over(exit));
        } else if !folder.is_absolute() || folder.to_str().is_none() {
            let reason = format!("an agent cannot be told to work in {}", folder.display());
            session.over = Some(Over::Failed(Failure::Broken(reason)));
        } else {
            is_asked_for = self.ready;
        }
        self.sessions.insert(key, session);
        if is_asked_for {
            self.ask_for(key);
        }
        self.changes.insert(Change::Session(key));
        key
    }

    fn ask_for(&mut self, key: SessionKey) {
        let details = self.agent.details();
        let takes_tools = details.is_some_and(|it| it.supports(mcp_over_acp::CAPABILITY));
        let Some(session) = self.sessions.get_mut(&key) else {
            return;
        };
        if !takes_tools {
            session.served.stop();
        }
        let (send, folder) = (self.send.clone(), session.folder.to_str());
        let params = json!({"cwd": folder, "mcpServers": session.served.declarations()});
        self.agent.request("session/new", params, move |answer| {
            send(News(Kind::Created(key, answer)));
        });
    }

    /// Sends the agent what the user says, which becomes an entry of the conversation. Returns
    /// whether it did: only a session that the agent made and that works on no other prompt
    /// takes one, and what it holds must be of the kinds that can be sent.
    #[must_use]
    pub fn prompt(&mut self, key: SessionKey, content: Vec<Content>) -> bool {
        let blocks: Option<Vec<_>> = content.iter().map(Content::write).collect();
        let Some(blocks) = blocks.filter(|it| !it.is_empty()) else {
            return false;
        };
        let session = self.sessions.get_mut(&key);
        let Some(session) = session.filter(|it| it.over.is_none() && it.turn.is_none()) else {
            return false;
        };
        let Some(id) = &session.id else {
            return false;
        };
        let params = json!({"sessionId": id, "prompt": blocks});
        session.turn = Some(Turn::default());
        session.last_answer = None;
        session.conversation.start_turn();
        let entry = session.conversation.send(content);
        self.changes
            .extend([Change::Session(key), Change::Entry(key, entry)]);
        let send = self.send.clone();
        self.agent.request("session/prompt", params, move |answer| {
            send(News(Kind::Answered(key, answer)));
        });
        true
    }

    /// Tells the agent to stop what it does in a session, also what goes on after a prompt was
    /// answered. What it asked is answered as cancelled, and the tool calls that were not
    /// finished are taken for cancelled at once. A prompt ends when the agent answers it.
    pub fn cancel(&mut self, key: SessionKey) {
        let Some(session) = self.sessions.get_mut(&key).filter(|it| it.over.is_none()) else {
            return;
        };
        let Some(id) = &session.id else {
            return;
        };
        self.agent
            .notify("session/cancel", json!({"sessionId": id}));
        if let Some(turn) = &mut session.turn {
            turn.cancelled = true;
        }
        for permission in std::mem::take(&mut session.permissions) {
            session.conversation.release(permission.held);
            self.agent.respond(&permission.request, Ok(cancelled()));
        }
        for asked in std::mem::take(&mut session.elicitations) {
            session.conversation.release(asked.size());
            let answer = ElicitationAnswer::Cancel.write();
            self.agent.respond(&asked.request, Ok(answer));
        }
        let entries = session.conversation.cancel_tool_calls(false);
        self.changed(key, entries);
    }

    /// Ends a session, whatever it is doing, and gives back what it was. The agent forgets it if
    /// it can, and is told to stop working on it if not.
    pub fn close(&mut self, key: SessionKey) -> Option<Session> {
        let mut session = self.sessions.remove(&key)?;
        if session.over.is_none() {
            self.stop_serving(&mut session.served);
            for permission in &session.permissions {
                self.agent.respond(&permission.request, Ok(cancelled()));
            }
            for asked in &session.elicitations {
                let answer = ElicitationAnswer::Cancel.write();
                self.agent.respond(&asked.request, Ok(answer));
            }
            if let Some(id) = &session.id {
                self.leave(id);
            }
            session.end(Over::Ended);
        }
        self.forget_early();
        // Nobody can draw what is not here.
        self.changes.retain(|change| {
            let (Change::Session(of) | Change::Entry(of, _)) = change;
            *of != key
        });
        Some(session)
    }

    fn leave(&self, id: &str) {
        let params = json!({"sessionId": id});
        let details = self.agent.details();
        if details.is_some_and(|it| it.supports("sessionCapabilities.close")) {
            // Whatever it answers, the session is not used again.
            self.agent.request("session/close", params, |_| {});
        } else {
            self.agent.notify("session/cancel", params);
        }
    }

    /// Answers what the agent asked with one of the options it gave, by its id. Without one, or
    /// with one that is not among them, it is answered as cancelled.
    pub fn answer(&mut self, key: SessionKey, id: PermissionId, option: Option<&str>) {
        let Some(session) = self.sessions.get_mut(&key) else {
            return;
        };
        let Some(permission) = session.take_permission(id) else {
            return;
        };
        let option = option.filter(|id| permission.options.iter().any(|it| it.id == *id));
        let outcome = option.map_or_else(
            cancelled,
            |id| json!({"outcome": {"outcome": "selected", "optionId": id}}),
        );
        self.agent.respond(&permission.request, Ok(outcome));
        self.changes.insert(Change::Session(key));
    }

    /// Says no to what the agent asked, this time only. If it gave no such option it is answered
    /// as cancelled, which is no yes either.
    pub fn refuse(&mut self, key: SessionKey, id: PermissionId) {
        let asked = self.get(key).into_iter().flat_map(Session::permissions);
        let options = asked.filter(|it| it.id == id).flat_map(|it| &it.options);
        let mut no = options.filter(|it| it.kind == PermissionKind::RejectOnce);
        let no = no.next().map(|it| it.id.clone());
        self.answer(key, id, no.as_deref());
    }

    /// Answers what else the agent asked. Returns whether it still waited for that: only then is
    /// the page to be opened.
    pub fn answer_elicitation(
        &mut self,
        key: SessionKey,
        id: ElicitationId,
        answer: ElicitationAnswer,
    ) -> bool {
        self.answer_asked(key, id, |wanted| match (wanted, answer) {
            // Nobody filled it in.
            (Wanted::Form(_), ElicitationAnswer::Accept) => ElicitationAnswer::Cancel.write(),
            _ => answer.write(),
        })
    }

    /// Sends the agent a form that it asked for, `filled` in. Returns whether it still waited for
    /// that. Nothing of it is kept.
    pub fn fill(&mut self, key: SessionKey, id: ElicitationId, filled: Filled) -> bool {
        self.answer_asked(
            key,
            id,
            |_| json!({"action": "accept", "content": filled.0}),
        )
    }

    fn answer_asked(
        &mut self,
        key: SessionKey,
        id: ElicitationId,
        answer: impl FnOnce(&Wanted) -> Value,
    ) -> bool {
        let session = self.sessions.get_mut(&key);
        let Some(asked) = session.and_then(|it| it.take_elicitation(id)) else {
            return false;
        };
        self.agent
            .respond(&asked.request, Ok(answer(&asked.wanted)));
        self.changes.insert(Change::Session(key));
        true
    }

    /// What the agent asked of the tools it was lent since this was last asked, in the order it
    /// did for each session. Each is owed an answer.
    pub fn take_tool_requests(&mut self) -> Vec<ToolRequest> {
        let sessions = self.sessions.values_mut();
        sessions.flat_map(|it| it.served.take_asked()).collect()
    }

    /// Answers a request for a tool: with what came out, of the kinds that a prompt can have too,
    /// or with why nothing did, for the model to read. Returns whether that was still wanted: not
    /// if the agent cancelled it, or if the session is over.
    pub fn answer_tool(&mut self, id: ToolRequestId, answer: Result<Vec<Content>, String>) -> bool {
        let mut sessions = self.sessions.values_mut();
        let Some(message) = sessions.find_map(|it| it.served.take(id)) else {
            return false;
        };
        let answer = mcp_over_acp::carry(Ok(mcp::used(answer)));
        self.agent.respond(&message, Ok(answer));
        true
    }

    /// Takes in what arrived from the agent. Gives back what is not about a session, for
    /// whoever shows the agent: when it is ready, what it printed, how it ended. The sessions
    /// know that already.
    pub fn receive(&mut self, news: News) -> Option<AgentEvent> {
        match news.0 {
            Kind::Created(key, answer) => self.created(key, answer),
            Kind::Answered(key, answer) => self.answered(key, answer),
            Kind::Agent(AgentEvent::Notification { method, params })
                if method == "session/update" =>
            {
                self.update(params);
            }
            Kind::Agent(AgentEvent::Notification { method, params })
                if method == "elicitation/complete" =>
            {
                self.completed(&params);
            }
            Kind::Agent(AgentEvent::Request { id, method, params })
                if method == REQUEST_PERMISSION =>
            {
                if let Err(error) = self.asked(&id, params) {
                    self.agent.respond(&id, Err(error));
                }
            }
            Kind::Agent(AgentEvent::Request { id, method, params }) if method == ELICIT => {
                if let Some(answer) = self.elicited(&id, params) {
                    self.agent.respond(&id, answer);
                }
            }
            Kind::Agent(AgentEvent::Request { id, method, params })
                if method == mcp_over_acp::MESSAGE =>
            {
                if let Some(answer) = self.asked_of_tools(&id, params) {
                    self.agent.respond(&id, answer);
                }
            }
            Kind::Agent(AgentEvent::Cancelled(id)) => self.withdrawn(&id),
            Kind::Agent(event) => {
                match &event {
                    AgentEvent::Ready => {
                        self.ready = true;
                        let sessions = self.sessions.iter();
                        let wanted = sessions.filter(|(_, session)| session.over.is_none());
                        let wanted: Vec<_> = wanted.map(|(key, _)| *key).collect();
                        for key in wanted {
                            self.ask_for(key);
                        }
                    }
                    AgentEvent::Exited(exit) => self.ended(exit),
                    _ => {}
                }
                return Some(event);
            }
        }
        None
    }

    fn created(&mut self, key: SessionKey, answer: Result<Value, RequestError>) {
        let id = match answer {
            Ok(mut answer) => match take_text(&mut answer, "sessionId") {
                Some(id) if self.key_of(&id).is_none() => Ok(id),
                Some(_) => Err("the agent gave the session the name of another one"),
                None => Err("the agent did not name the session it made"),
            }
            .map_err(|reason| Failure::Broken(reason.into())),
            Err(RequestError::Response(error)) => Err(Failure::Refused(error)),
            Err(RequestError::Closed) => return self.disconnected(),
        };
        let Some(session) = self.sessions.get_mut(&key) else {
            // Closed before it was there.
            if let Ok(id) = id {
                self.leave(&id);
            }
            return;
        };
        match id {
            Ok(id) => {
                session.id = Some(id.clone());
                for update in self.early.take(&id) {
                    self.changes.extend(session.apply(key, update));
                }
            }
            Err(failure) => {
                session.over = Some(Over::Failed(failure));
                let mut served = std::mem::take(&mut session.served);
                self.stop_serving(&mut served);
            }
        }
        self.forget_early();
        self.changes.insert(Change::Session(key));
    }

    fn answered(&mut self, key: SessionKey, answer: Result<Value, RequestError>) {
        let Some(session) = self.sessions.get_mut(&key) else {
            return;
        };
        let answer = match answer {
            Ok(answer) => Ok(StopReason::read(answer)),
            // Some fail with whatever their work failed with when it was stopped.
            Err(RequestError::Response(_)) if session.is_cancelling() => Ok(StopReason::Cancelled),
            Err(RequestError::Response(error)) => Err(error),
            Err(RequestError::Closed) => return self.disconnected(),
        };
        // It may have gone on for a while after it was told to stop.
        let was_cancelled = answer == Ok(StopReason::Cancelled);
        let entries = match was_cancelled {
            true => session.conversation.cancel_tool_calls(false),
            false => Vec::new(),
        };
        session.turn = None;
        session.last_answer = Some(answer);
        self.changed(key, entries);
    }

    /// A `session/update`.
    fn update(&mut self, mut params: Value) {
        let id = take_text(&mut params, "sessionId");
        let Some((id, update)) = id.zip(take(&mut params, "update")) else {
            return;
        };
        let session = self.key_of(&id).and_then(|key| {
            let session = self.sessions.get_mut(&key)?;
            Some((key, session))
        });
        if let Some((key, session)) = session {
            self.changes.extend(session.apply(key, update));
            // What was said of them since cannot be shown.
            let asked = session.permissions.iter();
            let lost: Vec<_> = asked.filter(|it| it.held == 0).map(|it| it.id).collect();
            for id in lost {
                self.answer(key, id, None);
            }
        } else if self.is_making_one() {
            self.early.keep(id, update);
        }
    }

    /// A permission request. The error is for the agent: it asked about nothing.
    fn asked(&mut self, request: &RequestId, mut params: Value) -> Result<(), ResponseError> {
        let key = take_text(&mut params, "sessionId").and_then(|id| self.key_of(&id));
        let key = key.ok_or_else(|| wrong("unknown session"))?;
        let call = take(&mut params, "toolCall").and_then(ToolCallUpdate::read);
        let call = call.ok_or_else(|| wrong("no tool call"))?;
        let Some(session) = self.sessions.get_mut(&key) else {
            return Err(wrong("unknown session"));
        };
        let entry = session.conversation.tool_call(call);
        let options = take_list(&mut params, "options").unwrap_or_default();
        let options = options.into_iter().filter_map(PermissionOption::read);
        let options: Vec<_> = options.take(MAX_OPTIONS + 1).collect();
        let sizes = options.iter().map(|it| it.id.len() + it.name.len());
        let size = request.to_string().len() + sizes.sum::<usize>();
        // One asked before the agent knew that it was cancelled. And the user is not asked about
        // what cannot be shown.
        let to_ask = entry.filter(|_| {
            !session.is_cancelling()
                && !session.conversation.is_full()
                && session.waiting() < MAX_ASKED
                && (1..=MAX_OPTIONS).contains(&options.len())
                && size <= MAX_OPTIONS_SIZE
        });
        // It keeps what it is about, as another may come for the same tool call.
        let call = to_ask.and_then(|entry| match session.conversation.entries()[entry].kind() {
            EntryKind::ToolCall(call) => Some((entry, call.clone())),
            _ => None,
        });
        let call = call.filter(|(_, call)| session.conversation.hold(call.whole_size()));
        match call {
            Some((entry, call)) => {
                self.last_number += 1;
                session.permissions.push(Permission {
                    id: PermissionId(self.last_number),
                    entry,
                    held: call.whole_size(),
                    call,
                    since: ToolCallUpdate::default(),
                    revision: 0,
                    options,
                    request: request.clone(),
                });
            }
            None => self.agent.respond(request, Ok(cancelled())),
        }
        self.changed(key, entry);
        Ok(())
    }

    /// The agent asks the user for something else. The answer, if the user is not asked.
    fn elicited(
        &mut self,
        request: &RequestId,
        mut params: Value,
    ) -> Option<Result<Value, ResponseError>> {
        let id = take_text(&mut params, "sessionId");
        let is_of_request = id.is_none() && !params["requestId"].is_null();
        self.last_number += 1;
        let number = ElicitationId(self.last_number);
        let asked = match Elicitation::read(number, request, params) {
            Ok(asked) => asked,
            Err(message) => return Some(Err(wrong(message))),
        };
        let cancel = Some(Ok(ElicitationAnswer::Cancel.write()));
        // Of no session, as while signing in: there is no place to ask that yet (TASK-731).
        if is_of_request {
            return cancel;
        }
        let key = id.and_then(|id| self.key_of(&id));
        let Some((key, session)) = key.and_then(|it| Some((it, self.sessions.get_mut(&it)?)))
        else {
            return Some(Err(wrong("unknown session")));
        };
        // As a permission request.
        let is_shown = !session.is_cancelling()
            && !session.conversation.is_full()
            && session.waiting() < MAX_ASKED
            && session.conversation.hold(asked.size());
        self.changes.insert(Change::Session(key));
        if !is_shown {
            return cancel;
        }
        session.elicitations.push(asked);
        None
    }

    /// What is done in a page that the agent asked to open is finished. If the user has not
    /// answered whether to open it, there is nothing to ask any more; if they have, the agent
    /// goes on by itself.
    fn completed(&mut self, params: &Value) {
        self.put_away(|it| it.is_page(&params["elicitationId"]));
    }

    /// Answers as cancelled what else was asked, where it is what `is_it` says.
    fn put_away(&mut self, is_it: impl Fn(&Elicitation) -> bool) {
        let sessions = self.sessions.iter();
        let asked = sessions.flat_map(|(key, it)| it.elicitations.iter().map(|it| (*key, it)));
        let asked = asked.filter(|(_, it)| is_it(it));
        let asked: Vec<_> = asked.map(|(key, it)| (key, it.id)).collect();
        for (key, id) in asked {
            self.answer_elicitation(key, id, ElicitationAnswer::Cancel);
        }
    }

    /// The agent asks something of a server that it was told of, in the message `id`. The answer,
    /// if it is known already.
    fn asked_of_tools(
        &mut self,
        id: &RequestId,
        params: Value,
    ) -> Option<Result<Value, ResponseError>> {
        let envelope = match Envelope::read(params) {
            Ok(envelope) => envelope,
            Err(error) => return Some(Err(error)),
        };
        let mut sessions = self.sessions.iter_mut();
        let is_its = |it: &Session| it.over.is_none() && it.served.has(&envelope.server);
        let Some((key, session)) = sessions.find(|(_, it)| is_its(it)) else {
            return Some(Err(mcp_over_acp::unknown_server()));
        };
        // An agent that names another session is not to be answered for this one. The sessions of
        // subagents are to be let in here when xmide follows them.
        if envelope.session.is_some() && envelope.session != session.id {
            return Some(Err(mcp_over_acp::wrong(
                "the server is not of that session",
            )));
        }
        self.last_number += 1;
        let request = ToolRequestId(self.last_number);
        session.served.ask(*key, request, id, envelope)
    }

    /// Answers what waits for a tool as cancelled, and nothing is served from then on.
    fn stop_serving(&self, served: &mut Served) {
        for message in served.stop() {
            let cancelled = mcp_over_acp::cancelled();
            self.agent.respond(&message, Err(cancelled));
        }
    }

    /// The agent no longer wants the answer to what it asked, and is still owed one.
    fn withdrawn(&mut self, request: &RequestId) {
        let mut sessions = self.sessions.values_mut();
        if let Some(message) = sessions.find_map(|it| it.served.take_message(request)) {
            let cancelled = mcp_over_acp::cancelled();
            return self.agent.respond(&message, Err(cancelled));
        }
        let asked = self.sessions.iter().find_map(|(key, session)| {
            let mut asked = session.permissions.iter();
            Some((*key, asked.find(|it| it.request == *request)?.id))
        });
        if let Some((key, id)) = asked {
            self.answer(key, id, None);
        }
        self.put_away(|it| it.request == *request);
    }

    /// A request was not answered because nobody listens at the other side: nothing works any
    /// more. How the agent ended is said when it is known, which can take a while, as something
    /// it started may go on ([`AgentEvent::Exited`]).
    fn disconnected(&mut self) {
        let is_closing = self.agent.is_closing();
        self.end_all(|| match is_closing {
            true => Over::Ended,
            false => Over::Failed(Failure::Disconnected),
        });
    }

    fn ended(&mut self, exit: &Exit) {
        self.exit = Some(exit.clone());
        self.end_all(|| over(exit));
    }

    /// Ends the sessions that are not over, or of which it was not known why.
    fn end_all(&mut self, over: impl Fn() -> Over) {
        for (key, session) in &mut self.sessions {
            if session.over.is_none() || session.is_disconnected() {
                let entries = session.end(over()).into_iter();
                self.changes.insert(Change::Session(*key));
                self.changes
                    .extend(entries.map(|it| Change::Entry(*key, it)));
            }
        }
        self.forget_early();
    }

    fn changed(&mut self, key: SessionKey, entries: impl IntoIterator<Item = usize>) {
        self.changes.insert(Change::Session(key));
        let entries = entries.into_iter().map(|entry| Change::Entry(key, entry));
        self.changes.extend(entries);
    }

    /// The session the agent calls `id`. There are few.
    fn key_of(&self, id: &str) -> Option<SessionKey> {
        let mut sessions = self.sessions.iter();
        let found = sessions.find(|(_, it)| it.over.is_none() && it.id.as_deref() == Some(id));
        found.map(|(key, _)| *key)
    }

    fn is_making_one(&self) -> bool {
        let mut sessions = self.sessions.values();
        sessions.any(|it| it.state() == SessionState::Starting)
    }

    /// What was said of sessions that are not known is of none, once none is being made.
    fn forget_early(&mut self) {
        if !self.is_making_one() {
            self.early = EarlyUpdates::default();
        }
    }
}

/// How the sessions of an agent that ended so are over.
fn over(exit: &Exit) -> Over {
    match exit.requested {
        true => Over::Ended,
        false => Over::Failed(Failure::AgentEnded(exit.clone())),
    }
}

/// What an agent is told of a request that makes no sense.
fn wrong(message: &str) -> ResponseError {
    ResponseError {
        code: INVALID_PARAMS,
        message: message.into(),
        data: None,
    }
}

/// The answer to a permission request that nobody gives any more.
fn cancelled() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}
