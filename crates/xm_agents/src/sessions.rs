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
//! later ([`Sessions::answer_tool`]). It is the same whether the agent asks over its connection or
//! through a program that it starts ([`Sessions::reach_tools_by`]).
//!
//! Before a tool that does something the user is asked ([`Sessions::ask_user`]). That is a question of
//! xmide and not of the agent, which cannot answer it.
//!
//! The agent can make sessions under those that were asked for, for its subagents. They have a key
//! and are followed, answered and stopped as the others ([`Sessions::children`]).
//!
//! An agent can keep its sessions, to be opened again another day ([`Sessions::past`]). Some can
//! copy one up to a message of the user, to go on from there in another way ([`Sessions::fork`]).
//!
//! The account of the user is of the agent and not of a session ([`Sessions::auth`]), and so is
//! what the agent asks while it signs them in ([`Sessions::asked_outside`]), and how much of what
//! it allows is used ([`Sessions::quota`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use jiff::Timestamp;
use serde_json::{Value, json};
use xm_process::rpc::{RequestError, RequestId, ResponseError};
use xm_process::{Exit, LocalPrograms, Programs, StartError};

use crate::accounts::Accounts;
use crate::agent::{Agent, AgentEvent, AgentSpec, Call, ELICIT, REQUEST_PERMISSION};
use crate::auth::{Attempt, Auth, AuthWork, SignedIn};
use crate::carried::{Carried, ToolsDoor};
use crate::content::{Content, take, take_list, take_text};
use crate::conversation::EntryKind;
use crate::early::EarlyUpdates;
use crate::elicitation::{Elicitation, ElicitationAnswer, ElicitationId, Wanted};
use crate::form::Filled;
use crate::greeting::AuthKind;
use crate::mcp;
use crate::mcp_over_acp::{self, Envelope};
use crate::options::OptionId;
use crate::past::{Page, PastSessions};
use crate::provider::{self, ProviderKind};
use crate::quota::{self, Quota, Refusal};
use crate::secrets::Secrets;
use crate::served::{Came, Owed, Served};
use crate::session::{
    Failure, Loading, Over, Permission, PermissionId, PermissionKind, PermissionOption, Session,
    SessionState, StopReason, Turn,
};
use crate::tool_call::ToolCallUpdate;
use crate::tool_question::{Answer, PATIENCE, ToolQuestions};
use crate::tools::{ToolRequest, ToolRequestId};
use crate::user_servers::{AddressKind, Given};

mod children;
mod fork;
mod let_go;
mod past;

use let_go::LetGo;

pub use children::Way;
pub(crate) use fork::Fork;
pub use fork::ForkPoint;

/// The code of an answer to a request that makes no sense.
const INVALID_PARAMS: i64 = -32602;

/// How many things a session asks may wait for the user. The rest are answered as cancelled.
const MAX_ASKED: usize = 100;

/// How much what is asked outside the sessions may take in bytes, as nothing else limits that.
const MAX_OUTSIDE_SIZE: usize = 1024 * 1024;

/// How many answers a question may have, and how much they may take in bytes. One with more is
/// answered as cancelled: with some of them left out, the one the user wants may be missing.
const MAX_OPTIONS: usize = 50;
const MAX_OPTIONS_SIZE: usize = 64 * 1024;

/// What an agent is told of what it asked for a session that the user stopped.
const STOPPED: &str = "the user stopped what this session does";

/// What an agent is told that asks for a session which is not the one of the tools, nor under it. Its
/// model can read this.
const NOT_OF_IT: &str = "the tools are not for the session that asks: xmide does not know it as the \
    one of the chat, nor as a subagent of it. Go on without them there";

/// Something that arrived from the agent, for [`Sessions::receive`].
#[derive(Debug)]
pub struct News(Kind);

#[derive(Debug)]
enum Kind {
    Agent(AgentEvent),
    /// The answer to `session/new`.
    Created(SessionKey, Result<Value, RequestError>),
    /// The answer to `session/fork`, with the agent's name for the session that was forked.
    Forked(SessionKey, String, Result<Value, RequestError>),
    /// The answer to the request to open a session of before, with the agent's name for it.
    Loaded(SessionKey, String, Result<Value, RequestError>),
    /// The agent has closed the session that it calls so, or could not.
    Left(String),
    /// A part of the list of the sessions of before, with the number of the request.
    Listed(u64, Result<Option<Page>, RequestError>),
    /// The answer to the request to delete or rename one of those, with its number and the agent's
    /// name for the session.
    PastChanged(u64, String, Result<Value, RequestError>),
    /// The answer to `session/prompt`, with its number and the agent's name for the session, and with
    /// what it says of the quota if it is refused for that: who hears of one knows the other.
    Answered(
        SessionKey,
        u64,
        String,
        Result<Value, RequestError>,
        Option<Refusal>,
    ),
    /// The answer to a request for another value of an option, with the number of that.
    OptionSet(SessionKey, u64, Result<Value, RequestError>),
    /// The answer to `authenticate` or `logout`, with the number of the attempt.
    AuthDone(u64, Result<Value, RequestError>),
    /// The answer to `auth/status`, or its update, with who the user is, which is not printed with
    /// this. With the number of the question: an update has none, as when it is another account.
    AuthStatus(SignedIn, Option<Accounts>, Option<u64>),
    /// An update of the quota, and the answer to `quota/status`, with the number it was asked with.
    /// `None` if there was an error.
    Quota(Quota),
    QuotaStatus(u64, Option<Quota>),
    /// The kinds of providers of models that it takes: the answer to `providers/list`.
    Providers(Vec<ProviderKind>),
    /// A program that this session was given is to use a tool. `None` if it does not wait any more
    /// for something that it asked.
    Carried(SessionKey, Carried),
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
    /// Whether the user is signed in, what is done about it, or what is asked outside the
    /// sessions.
    Auth,
    /// How much of what the account allows is used.
    Quota,
    /// The list of the sessions of before, or something of one of them.
    Past,
}

/// An agent and its sessions. Dropping it ends the agent by force, unless it was told to end.
pub struct Sessions {
    agent: Agent,
    send: Arc<dyn Fn(News) + Send + Sync>,
    ready: bool,
    exit: Option<Exit>,
    sessions: BTreeMap<SessionKey, Session>,
    /// The sessions by the agent's names for them.
    ids: HashMap<String, SessionKey>,
    /// Whether the agent was told that its subagents are followed.
    follows_children: bool,
    /// Whether the agent runs on this machine, and where the programs that it starts for the tools
    /// arrive then.
    is_here: bool,
    door: Option<ToolsDoor>,
    /// Why a session has no tools that it was to have.
    tools_problem: Option<String>,
    /// Whether a program for the tools was turned away, and nobody was told yet.
    refused_tools: bool,
    /// How much the children hold, as each was last counted, and how much they may.
    children_size: usize,
    children_room: usize,
    /// The children that made room for others, and the one that may not, as the user reads it.
    let_go: LetGo,
    kept: Option<SessionKey>,
    /// The number of the last session, question, request for a tool, attempt to sign in or option
    /// that was asked for.
    last_number: u64,
    /// The updates of sessions that are not known, while one is being made: they may be of that
    /// one.
    early: EarlyUpdates,
    past: PastSessions,
    /// The agent's names for the sessions that were closed here, with how many answers are still
    /// to come before it says nothing more of them.
    leaving: HashMap<String, usize>,
    auth: Auth,
    quota: quota::Known,
    provider_kinds: Option<Vec<ProviderKind>>,
    /// What the agent asks for a request that is of no session, with that request, in order.
    outside: Vec<(Call, Elicitation)>,
    changes: BTreeSet<Change>,
    /// The key of its provider, and the secrets of every session that it was asked for, also of one
    /// that was closed since.
    given: Arc<Secrets>,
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
        let mut sessions = Self::start_through(&LocalPrograms, spec, send)?;
        sessions.is_here = true;
        Ok(sessions)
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
            events(News(match event {
                AgentEvent::Notification { method, params } if method == "auth/status_update" => {
                    Kind::AuthStatus(SignedIn::read(&params), Accounts::read(&params), None)
                }
                // The same from before the protocol had it. Some agents send both, and nobody reads
                // this one: who the user is goes no further.
                AgentEvent::Notification { method, .. } if method == "_auth/status_update" => {
                    let params = Value::Null;
                    Kind::Agent(AgentEvent::Notification { method, params })
                }
                AgentEvent::Notification { method, params } if method == "quota/status_update" => {
                    Kind::Quota(Quota::read(&params))
                }
                event => Kind::Agent(event),
            }));
        })?;
        Ok(Self {
            given: agent.secrets(),
            agent,
            send,
            ready: false,
            exit: None,
            sessions: BTreeMap::new(),
            ids: HashMap::new(),
            follows_children: spec.subagents,
            is_here: false,
            door: None,
            tools_problem: None,
            refused_tools: false,
            children_size: 0,
            children_room: children::MAX_SIZE,
            let_go: LetGo::default(),
            kept: None,
            last_number: 0,
            early: EarlyUpdates::default(),
            past: PastSessions::default(),
            leaving: HashMap::new(),
            auth: Auth::default(),
            quota: quota::Known::default(),
            provider_kinds: None,
            outside: Vec::new(),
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

    /// The sessions that were asked for and not closed, those that are over too, in the order they
    /// were made. Each can have [`Self::children`].
    pub fn iter(&self) -> impl Iterator<Item = (SessionKey, &Session)> {
        let sessions = self.sessions.iter().map(|(key, session)| (*key, session));
        sessions.filter(|(_, it)| it.child.is_none())
    }

    /// The agent's names for all of them that it has made or was asked to open, the children too: as
    /// [`PastSession::id`].
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.ids.keys().map(String::as_str)
    }

    /// What is to be drawn again since this was last asked, the sessions in order and the
    /// entries of each too. A session changes with those under it, as it may be busy with them.
    pub fn take_changes(&mut self) -> BTreeSet<Change> {
        let changes = std::mem::take(&mut self.changes);
        let is_hidden = |change: &Change| match change {
            Change::Entry(key, _) => self.get(*key).is_some_and(|it| it.fork.is_some()),
            _ => false,
        };
        let mut all = changes.clone();
        all.retain(|it| !is_hidden(it));
        for change in changes {
            if let Change::Session(key) = change {
                let mut above = self.with_parents(key).skip(1);
                // Those over one that is there already come with it.
                while above
                    .next()
                    .is_some_and(|it| all.insert(Change::Session(it)))
                {}
            }
        }
        all
    }

    /// Asks the agent for a session that works in `folder`, now or as soon as it is ready. The
    /// user has accepted that the agent works there (decision-121).
    pub fn create(&mut self, folder: &Path) -> SessionKey {
        self.create_with_tools(folder, Vec::new())
    }

    /// The same, for a session that is given the tools of xmide, and the user's own servers but
    /// those that the agent would not take ([`Session::left_out`]). The tools are on this connection
    /// if the agent says that it takes them so. If not they are programs, once these have a way here
    /// ([`Self::reach_tools_by`]); without it they are left out.
    pub fn create_with_tools(&mut self, folder: &Path, given: impl Into<Given>) -> SessionKey {
        self.create_as(folder, given.into(), |_| {})
    }

    /// The same, with what `makes` it another one than a new one.
    fn create_as(
        &mut self,
        folder: &Path,
        given: Given,
        makes: impl FnOnce(&mut Session),
    ) -> SessionKey {
        self.last_number += 1;
        let key = SessionKey(self.last_number);
        let mut session = Session::new(folder);
        session.give(key, given);
        makes(&mut session);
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

    /// Where the programs arrive that an agent starts for the tools, if it does not take them on this
    /// connection. To be said before a session is asked for. Not for an agent of another machine,
    /// whose programs cannot come here: it goes on without the tools.
    pub fn reach_tools_by(&mut self, door: ToolsDoor) {
        self.door = self.is_here.then_some(door);
    }

    /// Why the last session that was asked for has no tools though it was to have them. Said once.
    pub fn take_tools_problem(&mut self) -> Option<String> {
        self.tools_problem.take()
    }

    /// Whether a program was turned away that was there for the tools of a session: its agent did not
    /// start it, or what did has ended. Said once of each session, as one may try again and again.
    pub fn take_refused_tools(&mut self) -> bool {
        std::mem::take(&mut self.refused_tools)
    }

    /// Takes back all that the sessions were lent, as when nobody is there any more to do what is
    /// asked: what waits is cancelled, and what comes later is refused or not heard.
    pub fn take_tools_back(&mut self) {
        for (key, session) in &mut self.sessions {
            session.tool_questions.clear();
            self.changes.insert(Change::Session(*key));
        }
        let sessions = self.sessions.values_mut();
        let owed: Vec<_> = sessions.flat_map(|it| it.served.stop()).collect();
        for message in owed {
            let cancelled = mcp_over_acp::cancelled();
            self.agent.respond(&message, Err(cancelled));
        }
    }

    /// Whether the agent says that it takes tools on this connection. Not before it is ready.
    pub fn takes_tools(&self) -> bool {
        let details = self.agent.details();
        details.is_some_and(|it| it.supports(mcp_over_acp::CAPABILITY))
    }

    /// What the agent printed, without the key and the values that it was given with the user's
    /// servers.
    pub fn without_secrets(&self, printed: &str) -> String {
        self.given.hide(printed)
    }

    /// Where the end of `printed` can begin that is kept, `from` there or later: not inside such a
    /// value, as the rest of it would not be known.
    pub fn after_secret(&self, printed: &str, from: usize) -> usize {
        self.given.after_one_at(printed, from)
    }

    /// Asks for a session that is new, or for one of before.
    fn ask_for(&mut self, key: SessionKey) {
        let takes_tools = self.takes_tools();
        let Some(session) = self.sessions.get_mut(&key) else {
            return;
        };
        if !takes_tools {
            let send = self.send.clone();
            let tell: Arc<dyn Fn(Carried) + Send + Sync> =
                Arc::new(move |said| send(News(Kind::Carried(key, said))));
            let agent = self.agent.process_id();
            let door = self.door.as_ref();
            let lent = door.map(|it| session.served.carry(it, agent, &tell));
            if !matches!(lent, Some(Ok(()))) {
                session.served.stop();
            }
            self.tools_problem = lent.and_then(Result::err).map(|it| it.to_string());
        }
        let details = self.agent.details();
        let takes = |kind: AddressKind| details.is_some_and(|it| kind.is_taken_by(it));
        let servers = session.choose_servers(takes, &self.given);
        let secrets = session.secrets.clone();
        self.given = secrets.clone();
        let (send, folder) = (self.send.clone(), session.folder.to_str());
        let mut params = json!({"cwd": folder, "mcpServers": servers});
        if !session.meta.is_null() {
            params["_meta"] = session.meta.clone();
        }
        if session.fork.is_some() {
            return self.ask_to_fork(key, params);
        }
        if session.loading.is_some() {
            return self.ask_to_open(key, params);
        }
        self.agent.request("session/new", params, move |answer| {
            send(News(Kind::Created(key, secrets.hide_in(answer))));
        });
    }

    /// Asks for one that the agent has: `params` are the folder and the servers.
    fn ask_to_open(&mut self, key: SessionKey, mut params: Value) {
        let Some(session) = self.sessions.get_mut(&key) else {
            return;
        };
        let (send, secrets) = (self.send.clone(), session.secrets.clone());
        if let Some(loading) = &mut session.loading {
            let id = loading.id.clone();
            params["sessionId"] = id.clone().into();
            let method = match session.lacks_history {
                true => "session/resume",
                false => "session/load",
            };
            loading.call = Some(self.agent.request(method, params, move |answer| {
                send(News(Kind::Loaded(key, id, secrets.hide_in(answer))));
            }));
        }
    }

    /// Sends the agent what the user says, which becomes an entry of the conversation. Returns
    /// whether it did: only a session that the agent made and that works on no other prompt
    /// takes one, also while its children work, and no child does. What it holds must be of the
    /// kinds that can be sent.
    #[must_use]
    pub fn prompt(&mut self, key: SessionKey, content: Vec<Content>) -> bool {
        let blocks: Option<Vec<_>> = content.iter().map(Content::write).collect();
        let Some(blocks) = blocks.filter(|it| !it.is_empty()) else {
            return false;
        };
        let session = self.sessions.get_mut(&key);
        let Some(session) =
            session.filter(|it| it.over.is_none() && it.turn.is_none() && it.child.is_none())
        else {
            return false;
        };
        let Some(id) = &session.id else {
            return false;
        };
        let params = json!({"sessionId": id, "prompt": blocks});
        let secrets = session.secrets.clone();
        session.turn = Some(Turn::default());
        (session.is_stopped, session.goes_on) = (false, false);
        session.last_answer = None;
        session.prompts += 1;
        session.options.forget_news();
        session.tool_questions.start_turn();
        session.conversation.start_turn();
        let entry = session.conversation.send(content);
        self.changes
            .extend([Change::Session(key), Change::Entry(key, entry)]);
        let id = id.clone();
        // The user goes on, so what is under it may ask again, also one that did not stop.
        for key in self.descendants(key) {
            if let Some(child) = self.sessions.get_mut(&key) {
                child.is_stopped = false;
                child.tool_questions.start_turn();
                if child.is_cancelling() {
                    child.turn = Some(Turn::default());
                    self.changes.insert(Change::Session(key));
                }
            }
        }
        self.last_number += 1;
        let (number, send) = (self.last_number, self.send.clone());
        self.agent
            .request("session/prompt", params, move |mut answer| {
                let refusal = quota::take_refusal(&mut answer);
                let answer = secrets.hide_in(answer);
                send(News(Kind::Answered(key, number, id, answer, refusal)));
            });
        true
    }

    /// Asks the agent for another value of an option of a session, by its id, whatever the session
    /// does now. The option is as it was until the agent answers ([`Session::options`]). Returns
    /// whether it was asked: not for a value that it has or was asked for already, nor for one
    /// that the agent does not give, nor in a child, which the protocol does not allow.
    pub fn set_option(&mut self, key: SessionKey, id: &OptionId, value: &str) -> bool {
        let session = self.sessions.get_mut(&key);
        let Some(session) =
            session.filter(|it| it.id.is_some() && it.over.is_none() && it.child.is_none())
        else {
            return false;
        };
        let number = self.last_number + 1;
        let asked = session.options.ask(id, value, number);
        let Some(((method, mut params), its)) = asked.zip(session.id.as_deref()) else {
            return false;
        };
        self.last_number = number;
        params["sessionId"] = its.into();
        let (send, secrets) = (self.send.clone(), session.secrets.clone());
        self.agent.request(method, params, move |answer| {
            send(News(Kind::OptionSet(key, number, secrets.hide_in(answer))));
        });
        self.changes.insert(Change::Session(key));
        true
    }

    /// The user has seen which options changed without having been asked for, or were refused.
    pub fn forget_option_news(&mut self, key: SessionKey) {
        if let Some(session) = self.sessions.get_mut(&key) {
            session.options.forget_news();
            self.changes.insert(Change::Session(key));
        }
    }

    /// Tells the agent to stop what it does in a session, also what goes on after a prompt was
    /// answered. What it asked is answered as cancelled, and the tool calls that were not
    /// finished are taken for cancelled at once. A prompt ends when the agent answers it, and the
    /// work of a child when the agent says so. Nothing is done to a child that is not stopped
    /// alone ([`Session::can_stop`]).
    ///
    /// The children of the session that go on keep what they ask, as the protocol has it. That goes
    /// when the agent says that they were stopped too ([`Self::cancel_with_children`]).
    pub fn cancel(&mut self, key: SessionKey) {
        // Nor in one that is not open yet, which the agent said of when it was asked for the other.
        let is_open = !self.is_loading(key);
        let session = self.sessions.get_mut(&key);
        let Some(session) = session.filter(|it| is_open && it.can_stop()) else {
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
        session.goes_on = false;
        self.put_down(key);
    }

    /// The work of a session is cancelled: so is what it asked, and what its tools did not finish.
    fn put_down(&mut self, key: SessionKey) {
        self.drop_asked(key);
        if let Some(session) = self.sessions.get_mut(&key) {
            let entries = session.conversation.cancel_tool_calls(false);
            self.changed(key, entries);
        }
    }

    /// Answers all that a session asked as cancelled, also of tools.
    fn drop_asked(&mut self, key: SessionKey) {
        if let Some(session) = self.sessions.get_mut(&key) {
            session.tool_questions.clear();
        }
        let sessions = self.sessions.values();
        let calls: Vec<_> = sessions.flat_map(|it| it.served.calls_of(key)).collect();
        for call in calls {
            self.answer_call(call, Err(STOPPED.into()));
        }
        let Some(session) = self.sessions.get_mut(&key) else {
            return;
        };
        for permission in std::mem::take(&mut session.permissions) {
            session.conversation.release(permission.held);
            self.agent.respond(&permission.request, Ok(cancelled()));
        }
        for asked in std::mem::take(&mut session.elicitations) {
            session.conversation.release(asked.size());
            let answer = ElicitationAnswer::Cancel.write();
            self.agent.respond(&asked.request, Ok(answer));
        }
        self.changed(key, None);
    }

    /// Ends a session, whatever it is doing, and gives back what it was. The agent forgets it if
    /// it can, and is told to stop working on it if not. Its children go with it: one is not closed
    /// by itself.
    pub fn close(&mut self, key: SessionKey) -> Option<Session> {
        if self.get(key)?.child.is_some() {
            return None;
        }
        // Before their parent: it is the agent that ends them when it closes that, if it does.
        for child in self.descendants(key) {
            if !self.can_close() {
                self.cancel(child);
            }
            self.remove(child);
        }
        let session = self.remove(key);
        self.let_go.forget(key);
        self.forget_early();
        self.forget_changes();
        session
    }

    /// Nobody can draw what is not here.
    fn forget_changes(&mut self) {
        self.changes.retain(|change| match change {
            Change::Session(of) | Change::Entry(of, _) => self.sessions.contains_key(of),
            Change::Auth | Change::Quota | Change::Past => true,
        });
    }

    /// Takes a session out and ends it.
    fn remove(&mut self, key: SessionKey) -> Option<Session> {
        let mut session = self.sessions.remove(&key)?;
        if let Some(id) = session.name()
            // Another can have it by now, if this one is over.
            && self.ids.get(id) == Some(&key)
        {
            self.ids.remove(id);
        }
        if let Some(child) = &session.child {
            self.children_size -= child.counted;
        }
        if session.over.is_none() {
            self.stop_serving(&mut session.served);
            for permission in &session.permissions {
                self.agent.respond(&permission.request, Ok(cancelled()));
            }
            for asked in &session.elicitations {
                let answer = ElicitationAnswer::Cancel.write();
                self.agent.respond(&asked.request, Ok(answer));
            }
            // One that was not asked for yet the agent knows nothing of.
            if let Some(Loading {
                id,
                call: Some(call),
            }) = session.loading.take()
            {
                self.agent.cancel(call);
                *self.leaving.entry(id.clone()).or_default() += 1;
                self.leave(&id);
            }
            if let Some(id) = session.id.as_ref().filter(|_| session.child.is_none()) {
                self.leave(id);
                if session.turn.is_some() && !self.can_close() {
                    // It goes on until it answers the prompt.
                    *self.leaving.entry(id.clone()).or_default() += 1;
                }
            }
            session.end(Over::Ended);
        }
        Some(session)
    }

    fn leave(&mut self, id: &str) {
        let params = json!({"sessionId": id});
        if self.can_close() {
            // Whatever it answers, the session is not used again, unless it is opened again.
            *self.leaving.entry(id.into()).or_default() += 1;
            let (send, id) = (self.send.clone(), id.to_owned());
            self.agent.request("session/close", params, move |_| {
                send(News(Kind::Left(id)));
            });
        } else {
            self.agent.notify("session/cancel", params);
        }
    }

    fn can_close(&self) -> bool {
        let details = self.agent.details();
        details.is_some_and(|it| it.supports("sessionCapabilities.close"))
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
        self.changed(key, None);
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

    /// Answers what else the agent asked, in this session or outside them. Returns whether it
    /// still waited for that: only then is the page to be opened.
    pub fn answer_elicitation(
        &mut self,
        key: impl Into<Option<SessionKey>>,
        id: ElicitationId,
        answer: ElicitationAnswer,
    ) -> bool {
        self.answer_asked(key.into(), id, |wanted| match (wanted, answer) {
            // Nobody filled it in.
            (Wanted::Form(_), ElicitationAnswer::Accept) => ElicitationAnswer::Cancel.write(),
            _ => answer.write(),
        })
    }

    /// Sends the agent a form that it asked for, in this session or outside them, `filled` in.
    /// Returns whether it still waited for that. Nothing of it is kept.
    pub fn fill(
        &mut self,
        key: impl Into<Option<SessionKey>>,
        id: ElicitationId,
        filled: Filled,
    ) -> bool {
        let answer = |_: &Wanted| json!({"action": "accept", "content": filled.0});
        self.answer_asked(key.into(), id, answer)
    }

    fn answer_asked(
        &mut self,
        key: Option<SessionKey>,
        id: ElicitationId,
        answer: impl FnOnce(&Wanted) -> Value,
    ) -> bool {
        let of_session = key.and_then(|it| self.sessions.get_mut(&it)?.take_elicitation(id));
        let asked = match (of_session, key) {
            (Some(asked), Some(key)) => {
                self.changed(key, None);
                asked
            }
            _ => {
                let Some(at) = self.outside.iter().position(|(_, it)| it.id == id) else {
                    return false;
                };
                self.changes.insert(Change::Auth);
                self.outside.remove(at).1
            }
        };
        self.agent
            .respond(&asked.request, Ok(answer(&asked.wanted)));
        true
    }

    /// Whether the user is signed in to the agent, and what it does about that.
    pub fn auth(&self) -> &Auth {
        &self.auth
    }

    /// What the agent has done about the account since this was last asked. After signing in, what
    /// it refused before can be asked for again.
    pub fn take_auth_done(&mut self) -> Option<AuthWork> {
        self.auth.take_done()
    }

    /// Whether the user is signed in, if the agent said it since this was last asked.
    pub fn take_auth_said(&mut self) -> Option<SignedIn> {
        self.auth.take_said()
    }

    /// Asks the agent to sign the user in, by the way that it calls `method`. Returns whether it
    /// was asked: only for one that it does itself, and one at a time.
    pub fn sign_in(&mut self, method: &str) -> bool {
        let details = self.agent.details();
        let mut methods = details.iter().flat_map(|it| &it.auth_methods);
        let is_its = methods.any(|it| it.id == method && it.kind == AuthKind::Agent);
        is_its && self.ask_auth(AuthWork::SigningIn, json!({"methodId": method}))
    }

    /// Asks the agent to sign the user out, if it says that it can. The sessions there are may go
    /// on, end, or be refused: that is of the agent.
    pub fn sign_out(&mut self) -> bool {
        let details = self.agent.details();
        let can = details.is_some_and(|it| it.supports("auth.logout"));
        can && self.ask_auth(AuthWork::SigningOut, json!({}))
    }

    fn ask_auth(&mut self, work: AuthWork, params: Value) -> bool {
        if self.exit.is_some() || self.auth.work().is_some() {
            return false;
        }
        self.last_number += 1;
        let (number, send) = (self.last_number, self.send.clone());
        let method = match work {
            AuthWork::SigningIn => "authenticate",
            AuthWork::SigningOut => "logout",
        };
        let call = self.agent.request(method, params, move |answer| {
            send(News(Kind::AuthDone(number, answer)));
        });
        self.auth.start(Attempt { work, number, call });
        self.changes.insert(Change::Auth);
        true
    }

    /// Asks the agent whether the user is signed in, if it says that it knows. For who shows the
    /// answer: it is [`Auth::said`] when it comes, and the agent tells its changes by itself.
    pub fn ask_auth_status(&mut self) {
        let details = self.agent.details();
        if self.exit.is_none() && details.is_some_and(|it| it.supports("auth.status")) {
            self.last_number += 1;
            let (number, send) = (self.last_number, self.send.clone());
            self.auth.asked = Some(number);
            self.agent.request("auth/status", json!({}), move |answer| {
                // An error says nothing of it.
                if let Ok(status) = answer {
                    let (said, who) = (SignedIn::read(&status), Accounts::read(&status));
                    send(News(Kind::AuthStatus(said, who, Some(number))));
                }
            });
        }
    }

    /// How much of what the account of the user allows is used, as the agent said it last.
    pub fn quota(&self) -> Option<&Quota> {
        self.quota.said()
    }

    /// When a session whose last prompt was refused with [`QUOTA_EXCEEDED`](crate::QUOTA_EXCEEDED)
    /// can go on, if the agent said it.
    pub fn goes_on(&self, key: SessionKey) -> Option<Timestamp> {
        self.quota.goes_on(key)
    }

    /// Whether a prompt was refused with that since this was last asked.
    pub fn take_quota_refused(&mut self) -> bool {
        self.quota.take_refused()
    }

    /// Asks the agent for the quota, if it says that it knows it and is not asked already. It is
    /// asked when it starts and when the account is another, and tells changes by itself: this is
    /// for who looks at it now.
    pub fn ask_quota(&mut self) {
        let details = self.agent.details();
        let can = self.exit.is_none() && details.is_some_and(|it| it.supports(quota::CAPABILITY));
        if let Some(number) = can.then(|| self.quota.ask()).flatten() {
            let send = self.send.clone();
            self.agent
                .request("quota/status", json!({}), move |answer| {
                    let said = answer.ok().map(|it| Quota::read(&it));
                    send(News(Kind::QuotaStatus(number, said)));
                });
        }
    }

    /// Asks the agent which kinds of providers of models it takes, for who lets the user choose one.
    /// Nothing else is done with them: [`Self::take_provider_kinds`] has them when it answered.
    pub fn ask_provider_kinds(&mut self) {
        let details = self.agent.details();
        let Some(details) = details.filter(|_| self.exit.is_none()) else {
            return;
        };
        if !provider::has_any(details) {
            self.provider_kinds = Some(Vec::new());
            return;
        }
        let send = self.send.clone();
        self.agent
            .request(provider::LIST, json!({}), move |answer| {
                // An error says nothing of it.
                if let Ok(answer) = answer {
                    send(News(Kind::Providers(provider::kinds(&answer))));
                }
            });
    }

    /// The kinds it takes, none if it takes no provider. Once each time it said it.
    pub fn take_provider_kinds(&mut self) -> Option<Vec<ProviderKind>> {
        self.provider_kinds.take()
    }

    /// Has what the agent said of who the user is gone, as it ends or is told to.
    pub fn forget_who(&mut self) {
        if self.auth.forget_who() {
            self.changes.insert(Change::Auth);
        }
    }

    /// The user is signed out or in, or the agent is gone.
    fn forget_quota(&mut self) {
        if self.quota().is_some() {
            self.changes.insert(Change::Quota);
        }
        self.quota.forget();
        self.ask_quota();
    }

    /// Does not wait any more for the agent to sign the user in or out, and answers what it asks
    /// for that as cancelled. The agent is told, and may have done it all the same: that is
    /// heard.
    pub fn stop_auth(&mut self) {
        if let Some(call) = self.auth.give_up() {
            self.agent.cancel(call);
            self.put_away_outside(|of, _| of == call);
            self.changes.insert(Change::Auth);
        }
    }

    /// What the agent asks for a request that is of no session, as while it signs the user in, in
    /// order.
    pub fn asked_outside(&self) -> impl ExactSizeIterator<Item = &Elicitation> {
        self.outside.iter().map(|(_, it)| it)
    }

    /// Answers all of that as cancelled, and stops signing in: nobody is there to answer.
    pub fn leave_outside(&mut self) {
        self.stop_auth();
        self.put_away_outside(|_, _| true);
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
    ///
    /// The same for one that the user is asked about ([`Self::ask_user`]): each call that waits for it
    /// is answered. It can be answered before the user does, with why it cannot be done any more, and
    /// the question goes. If none waits after a yes, what came out is for a call that comes back at
    /// once.
    pub fn answer_tool(&mut self, id: ToolRequestId, answer: Result<Vec<Content>, String>) -> bool {
        self.tell(|it| it.settle(id, &answer)) || self.answer_call(id, answer)
    }

    /// Answers the calls of a question that is answered. Whether there was `one`.
    fn tell(
        &mut self,
        one: impl Fn(&mut ToolQuestions) -> Option<(Vec<ToolRequestId>, Answer)>,
    ) -> bool {
        let mut sessions = self.sessions.iter_mut();
        let its = sessions.find_map(|(key, it)| Some((*key, one(&mut it.tool_questions)?)));
        let Some((key, (calls, answer))) = its else {
            return false;
        };
        for call in calls {
            self.answer_call(call, answer.clone());
        }
        self.changed(key, None);
        true
    }

    /// Asks the user whether what `request` wants may be done, which came at `now`
    /// ([`Session::tool_questions`]). If the same is asked already, or was refused, the request joins
    /// that. Whoever owns this then does nothing until the user answers ([`Self::allow_tool`],
    /// [`Self::refuse_tool`]), but for saying when time passes ([`Self::tell_late`]).
    ///
    /// The question goes, and the request with it, when the session is stopped or over, when the tools
    /// are taken back, and when the agent gives up what it asked. Not when it ends its turn.
    pub fn ask_user(&mut self, request: ToolRequest, now: Instant) {
        let (call, key, chat) = (request.id, request.session, request.lent_to);
        let sessions = self.sessions.values();
        let counted = sessions.flat_map(|it| it.tool_questions.counted());
        let count = counted.filter(|it| it.request().lent_to == chat).count();
        let is_wanted = self.is_wanted(call);
        let session = self.sessions.get_mut(&key).filter(|_| is_wanted);
        let answer = match session {
            Some(session) => session.tool_questions.ask(request, now, count),
            // It was given up or stopped since it was taken.
            None => Some(Err(STOPPED.into())),
        };
        if let Some(answer) = answer {
            self.answer_call(call, answer);
        }
        self.changed(key, None);
    }

    /// The user lets the tool do what is asked in this question. Whoever owns this does it now, and
    /// says what came out with [`Self::answer_tool`]. `None` if the question is gone or answered: then
    /// nothing is to be done.
    #[must_use]
    pub fn allow_tool(&mut self, id: ToolRequestId) -> Option<ToolRequest> {
        let mut sessions = self.sessions.values_mut();
        let request = sessions.find_map(|it| it.tool_questions.allow(id))?;
        self.changed(request.session, None);
        Some(request)
    }

    /// Whether what the user let a tool do is still to be done: not once its session was stopped or is
    /// over, or what came out was said.
    pub fn is_tool_allowed(&self, id: ToolRequestId) -> bool {
        let mut sessions = self.sessions.values();
        sessions.any(|it| it.tool_questions.is_allowed(id))
    }

    /// The user does not let it. The agent is told now, or when it asks for the same again, and is not
    /// asked about again until the user writes.
    pub fn refuse_tool(&mut self, id: ToolRequestId) {
        self.tell(|it| it.refuse(id));
    }

    /// Tells the agent to call again where it waited long enough for the user
    /// ([`PATIENCE`]). The questions stay. When this has something to do next, if nothing else happens.
    pub fn tell_late(&mut self, now: Instant) -> Option<Instant> {
        let sessions = self.sessions.values_mut();
        let late: Vec<_> = sessions
            .flat_map(|it| it.tool_questions.take_late(now))
            .collect();
        for (call, why) in late {
            self.answer_call(call, Err(why.into()));
        }
        let sessions = self.sessions.values();
        let calls = sessions.flat_map(|it| it.tool_questions.calls());
        calls.map(|it| it.1 + PATIENCE).min()
    }

    fn is_wanted(&self, call: ToolRequestId) -> bool {
        self.sessions.values().any(|it| it.served.is_wanted(call))
    }

    /// The agent gave up something that it asked: a question for which nobody waits any more goes.
    fn look_who_waits(&mut self) {
        let sessions = self.sessions.iter();
        let calls = sessions.flat_map(|(key, it)| it.tool_questions.calls().map(|it| (*key, it.0)));
        let gone: Vec<_> = calls.filter(|it| !self.is_wanted(it.1)).collect();
        for (key, call) in gone {
            // What is owed to a program is still there.
            self.answer_call(call, Err(STOPPED.into()));
            if let Some(session) = self.sessions.get_mut(&key) {
                session.tool_questions.forget_call(call);
            }
            self.changed(key, None);
        }
    }

    /// Answers one call. Whether it was still wanted.
    fn answer_call(&mut self, id: ToolRequestId, answer: Result<Vec<Content>, String>) -> bool {
        let mut sessions = self.sessions.values_mut();
        let message = match sessions.find_map(|it| it.served.take(id)) {
            None => return false,
            Some(Owed::Line(line)) => return line.give(answer),
            Some(Owed::Message { message, .. }) => message,
        };
        let answer = mcp_over_acp::carry(Ok(mcp::used(mcp::Version::July2026, answer)));
        self.agent.respond(&message, Ok(answer));
        true
    }

    /// Takes in what arrived from the agent. Gives back what is not about a session, for
    /// whoever shows the agent: when it is ready, what it printed, how it ended. The sessions
    /// know that already.
    pub fn receive(&mut self, news: News) -> Option<AgentEvent> {
        // What was asked for a request that is answered now is not wanted any more.
        if !self.outside.is_empty() {
            let over = self.outside.iter().map(|(of, _)| *of);
            let over: Vec<_> = over.filter(|of| !self.agent.is_waiting(*of)).collect();
            self.put_away_outside(|of, _| over.contains(&of));
        }
        let was_out = self.auth.said() == SignedIn::No;
        match news.0 {
            Kind::Created(key, answer) => self.created(key, answer),
            Kind::Forked(key, source, answer) => self.forked(key, &source, answer),
            Kind::Loaded(key, id, answer) => self.loaded(key, id, answer),
            Kind::Left(id) => self.left(&id),
            Kind::Listed(number, page) => self.listed(number, page),
            Kind::PastChanged(number, id, answer) => self.past_changed(number, id, answer),
            Kind::Answered(key, number, id, answer, refusal) => {
                if let Some(refusal) = refusal {
                    self.quota.refuse(key, refusal);
                }
                self.answered(key, number, &id, answer);
            }
            Kind::OptionSet(key, number, answer) => self.option_set(key, number, answer),
            Kind::AuthDone(number, answer) => {
                let is_done = answer.is_ok();
                self.auth.finish(number, answer);
                self.changes.insert(Change::Auth);
                if is_done {
                    self.forget_quota();
                }
            }
            Kind::AuthStatus(said, who, number) => {
                // One that was told to end can say it still. Nobody is to hold it then.
                let who = who.filter(|_| !self.agent.is_closing());
                if self.auth.told(number, said, who) {
                    self.changes.insert(Change::Auth);
                }
                if number.is_none() {
                    self.forget_quota();
                }
            }
            Kind::Quota(said) => {
                if self.quota.hear(said) {
                    self.changes.insert(Change::Quota);
                }
            }
            Kind::QuotaStatus(number, said) => {
                if self.quota.answered(number, said) {
                    self.changes.insert(Change::Quota);
                }
            }
            Kind::Providers(kinds) => self.provider_kinds = Some(kinds),
            Kind::Carried(key, said) => self.carried(key, said),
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
            Kind::Agent(mut event) => {
                match &mut event {
                    // Now, while it is seen that the line was cut, which can be inside a secret.
                    AgentEvent::BrokenLine { line, .. } => *line = self.given.hide(line),
                    AgentEvent::Ready => {
                        self.ready = true;
                        self.ask_quota();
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
        // Also as something was refused for that.
        if !was_out && self.auth.said() == SignedIn::No {
            self.forget_quota();
        }
        None
    }

    /// The agent's name for a session that it made, or why it has none.
    fn name_in(&self, answer: &mut Value) -> Result<String, Failure> {
        match take_text(answer, "sessionId") {
            Some(id) if self.key_of(&id).is_none() && !self.let_go.has(&id) => Ok(id),
            Some(_) => Err("the agent gave the session the name of another one"),
            None => Err("the agent did not name the session it made"),
        }
        .map_err(|reason| Failure::Broken(reason.into()))
    }

    fn created(&mut self, key: SessionKey, answer: Result<Value, RequestError>) {
        let mut said = Value::Null;
        let id = match answer {
            Ok(answer) => {
                said = answer;
                self.name_in(&mut said)
            }
            Err(RequestError::Response(error)) => {
                if self.auth.refused(key.0, &error) {
                    self.changes.insert(Change::Auth);
                }
                Err(Failure::Refused(error))
            }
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
                self.ids.insert(id.clone(), key);
                // Of this one, and of the children that are told of there.
                let mut told_of = VecDeque::from([(key, id)]);
                while let Some((key, id)) = told_of.pop_front() {
                    for update in self.early.take(&id) {
                        told_of.extend(self.heard(key, update));
                    }
                }
                if let Some(session) = self.sessions.get_mut(&key) {
                    session.options.start(&mut said);
                }
            }
            Err(failure) => {
                session.over = Some(Over::Failed(failure));
                session.tool_questions.clear();
                let mut served = std::mem::take(&mut session.served);
                self.stop_serving(&mut served);
            }
        }
        self.forget_early();
        self.changes.insert(Change::Session(key));
    }

    fn answered(
        &mut self,
        key: SessionKey,
        number: u64,
        id: &str,
        answer: Result<Value, RequestError>,
    ) {
        if !self.sessions.contains_key(&key) && !self.can_close() {
            return self.left(id);
        }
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
        let is_news = match &answer {
            Ok(StopReason::Cancelled) => false,
            Ok(_) => self.auth.answered(),
            Err(error) => self.auth.refused(number, error),
        };
        if is_news {
            self.changes.insert(Change::Auth);
        }
        // It may have gone on for a while after it was told to stop.
        let was_cancelled = answer == Ok(StopReason::Cancelled);
        let mut entries = session.conversation.leave_compactions();
        if was_cancelled {
            entries.extend(session.conversation.cancel_tool_calls(false));
        }
        session.turn = None;
        session.last_answer = Some(answer);
        self.changed(key, entries);
    }

    fn option_set(&mut self, key: SessionKey, number: u64, answer: Result<Value, RequestError>) {
        let answer = match answer {
            Ok(answer) => Ok(answer),
            Err(RequestError::Response(error)) => {
                if self.auth.refused(number, &error) {
                    self.changes.insert(Change::Auth);
                }
                Err(error)
            }
            Err(RequestError::Closed) => return self.disconnected(),
        };
        if let Some(session) = self.sessions.get_mut(&key) {
            session.options.answered(number, answer);
            self.changes.insert(Change::Session(key));
        }
    }

    /// A `session/update`.
    fn update(&mut self, mut params: Value) {
        let id = take_text(&mut params, "sessionId");
        let Some((id, update)) = id.zip(take(&mut params, "update")) else {
            return;
        };
        if let Some(key) = self.known(&id) {
            self.heard(key, update);
        } else if self.is_making_one() && !self.leaving.contains_key(&id) {
            self.early.keep(id, update);
        }
    }

    /// An update of a session. Gives back a child that it tells of and that is new, with the
    /// agent's name for it.
    fn heard(&mut self, key: SessionKey, update: Value) -> Option<(SessionKey, String)> {
        if update["sessionUpdate"] == "subagent_update" {
            return self.child_said(key, update);
        }
        let room = self.share_room(key);
        let kind = update["sessionUpdate"].as_str();
        let is_between = matches!(kind, Some("session_message" | "session_message_chunk"));
        if is_between && !self.follows_children {
            return None;
        }
        // Nobody prompts a child, so its commands are not offered, nor kept. What it uses is not
        // shown, and is not of its parent, which says what it is called.
        let of_prompted = matches!(
            kind,
            Some("available_commands_update" | "usage_update" | "session_info_update")
        );
        if room.is_some() && of_prompted {
            return None;
        }
        if kind == Some("session_info_update") {
            self.informed(key, update);
            return None;
        }
        let is_option = matches!(kind, Some("config_option_update" | "current_mode_update"));
        // What was chosen in a child then is not what it has now.
        if is_option && room.is_some() && self.is_replaying(key) {
            return None;
        }
        // Nothing else says no to more of these, which are kept beside the conversation.
        if is_option && room.is_some_and(|room| mcp_over_acp::room_left(&update, room).is_none()) {
            return None;
        }
        let is_work = matches!(
            kind,
            Some("agent_message_chunk" | "agent_thought_chunk" | "tool_call" | "tool_call_update")
        );
        let goes_on = is_work && self.goes_on_by_itself(key);
        let session = self.sessions.get_mut(&key)?;
        if goes_on {
            session.goes_on = true;
            self.changes.insert(Change::Session(key));
        }
        self.changes.extend(session.apply(key, update));
        if is_option && session.child.is_some() {
            // Nobody chooses in it.
            session.options.forget_news();
        }
        // What was said of them since cannot be shown.
        let asked = session.permissions.iter();
        let lost: Vec<_> = asked.filter(|it| it.held == 0).map(|it| it.id).collect();
        for id in lost {
            self.answer(key, id, None);
        }
        self.share_room(key);
        None
    }

    /// A permission request. The error is for the agent: it asked about nothing.
    fn asked(&mut self, request: &RequestId, mut params: Value) -> Result<(), ResponseError> {
        let key = take_text(&mut params, "sessionId").and_then(|id| self.known(&id));
        let key = key.ok_or_else(|| wrong("unknown session"))?;
        let call = take(&mut params, "toolCall").and_then(ToolCallUpdate::read);
        let call = call.ok_or_else(|| wrong("no tool call"))?;
        self.share_room(key);
        // What was asked before was answered before.
        let is_past = self.is_replaying(key) || self.is_stopped(key);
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
            !is_past
                && !session.is_cancelling()
                && !session.conversation.is_full()
                && session.waiting() < MAX_ASKED
                && (1..=MAX_OPTIONS).contains(&options.len())
                && size <= MAX_OPTIONS_SIZE
        });
        // It keeps what it is about, as another may come for the same tool call.
        let call = to_ask.and_then(|entry| match session.conversation.entries()[entry].kind() {
            // What it printed grows, and is in the conversation: here it is only that it did.
            EntryKind::ToolCall(call) => {
                let mut call = call.clone();
                call.printed.retain(|it| !it.text.is_empty());
                call.printed
                    .iter_mut()
                    .for_each(|it| it.text = String::new());
                Some((entry, call))
            }
            _ => None,
        });
        self.last_number += 1;
        let permission = call.map(|(entry, call)| Permission {
            id: PermissionId(self.last_number),
            entry,
            held: 0,
            call,
            since: ToolCallUpdate::default(),
            revision: 0,
            options,
            request: request.clone(),
        });
        let permission = permission.map(|mut it| {
            it.held = it.size();
            it
        });
        match permission.filter(|it| session.conversation.hold(it.held)) {
            Some(permission) => session.permissions.push(permission),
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
        let of = params["requestId"].as_u64().map(Call);
        let is_of_request = id.is_none() && !params["requestId"].is_null();
        self.last_number += 1;
        let number = ElicitationId(self.last_number);
        let asked = match Elicitation::read(number, request, params) {
            Ok(asked) => asked,
            Err(message) => return Some(Err(wrong(message))),
        };
        let cancel = Some(Ok(ElicitationAnswer::Cancel.write()));
        // Of no session, as while signing in. Not of one that was answered or given up.
        if is_of_request {
            let of = of.filter(|it| self.agent.is_waiting(*it) && !self.auth.is_given_up(*it));
            let sizes = self.outside.iter().map(|(_, it)| it.size());
            let size = asked.size() + sizes.sum::<usize>();
            let has_room = self.outside.len() < MAX_ASKED && size <= MAX_OUTSIDE_SIZE;
            let Some(of) = of.filter(|_| has_room) else {
                return cancel;
            };
            self.outside.push((of, asked));
            self.changes.insert(Change::Auth);
            return None;
        }
        let key = id.and_then(|id| self.known(&id));
        if let Some(key) = key {
            self.share_room(key);
        }
        let is_past = key.is_some_and(|it| self.is_replaying(it) || self.is_stopped(it));
        let Some((key, session)) = key.and_then(|it| Some((it, self.sessions.get_mut(&it)?)))
        else {
            return Some(Err(wrong("unknown session")));
        };
        // As a permission request.
        let is_shown = !is_past
            && !session.is_cancelling()
            && !session.conversation.is_full()
            && session.waiting() < MAX_ASKED
            && session.conversation.hold(asked.size());
        self.changes.insert(Change::Session(key));
        if !is_shown {
            return cancel;
        }
        session.elicitations.push(asked);
        self.share_room(key);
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
        self.put_away_outside(|_, asked| is_it(asked));
    }

    /// The same of what is of no session, by the request that it is of too.
    fn put_away_outside(&mut self, is_it: impl Fn(Call, &Elicitation) -> bool) {
        let asked = self.outside.iter().filter(|(of, asked)| is_it(*of, asked));
        let asked: Vec<_> = asked.map(|(_, asked)| asked.id).collect();
        for id in asked {
            self.answer_elicitation(None, id, ElicitationAnswer::Cancel);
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
        let mut sessions = self.sessions.iter();
        let is_its = |it: &Session| it.over.is_none() && it.served.has(&envelope.server);
        let Some(key) = sessions.find(|(_, it)| is_its(it)).map(|(key, _)| *key) else {
            return Some(Err(mcp_over_acp::unknown_server()));
        };
        // An agent that names another session is not to be answered for this one. What a session
        // is lent, those under it may use. Without a name it can be any of them.
        let of = match &envelope.session {
            Some(of) => match self.known_under(key, of) {
                None => return Some(Err(mcp_over_acp::wrong(NOT_OF_IT))),
                of => of,
            },
            None => None,
        };
        let asker = self.asker(key, of);
        self.last_number += 1;
        let request = ToolRequestId(self.last_number);
        let session = self.sessions.get_mut(&key)?;
        session.served.ask((key, asker), request, id, envelope)
    }

    /// What came of a program that the session `key` was given. If it is to use a tool, nobody is
    /// answered if that is not lent any more: the program was cut off.
    fn carried(&mut self, key: SessionKey, said: Carried) {
        let used = match said {
            Carried::Use(used) => *used,
            Carried::Unwanted => return self.look_who_waits(),
            Carried::CameIn => return self.came_for_tools(key, false),
            Carried::Refused => return self.came_for_tools(key, true),
        };
        let is_lent = |it: &Session| it.over.is_none() && it.served.carries(&used.set);
        if !self.get(key).is_some_and(is_lent) {
            return;
        }
        let of = match &used.session {
            Value::Null => Ok(None),
            Value::String(of) => self.known_under(key, of).map(Some).ok_or(NOT_OF_IT),
            _ => Err(NOT_OF_IT),
        };
        let asker = of.and_then(|of| self.asker(key, of));
        self.last_number += 1;
        let request = ToolRequestId(self.last_number);
        if let Some(session) = self.sessions.get_mut(&key) {
            session.served.use_carried((key, asker), request, used);
        }
    }

    /// A program came for the tools of the session `key`, and may have been refused.
    fn came_for_tools(&mut self, key: SessionKey, is_refused: bool) {
        let session = self.sessions.get_mut(&key);
        let Some(session) = session.filter(|it| it.over.is_none() && it.served.is_carried()) else {
            return;
        };
        let (prompts, is_working) = (session.prompts, session.turn.is_some());
        let came = &mut session.served.came;
        if is_refused {
            self.refused_tools |= came.replace(Came::Refused) != Some(Came::Refused);
        } else if came.is_none() {
            *came = Some(match (prompts, is_working) {
                (0, _) => Came::First,
                (1, true) => Came::Meanwhile,
                _ => Came::AfterAnswer,
            });
            self.changes.insert(Change::Session(key));
        }
    }

    /// The session that the agent calls `id`, if it is `key` or under it.
    fn known_under(&mut self, key: SessionKey, id: &str) -> Option<SessionKey> {
        let of = self.known(id)?;
        self.with_parents(of).any(|it| it == key).then_some(of)
    }

    /// Who uses a tool that the session `key` was lent, and in which folder: `of`, if the agent
    /// says it, or `key` if it can be no other. Or why it may not, in words for the agent.
    fn asker(
        &self,
        key: SessionKey,
        of: Option<SessionKey>,
    ) -> Result<(SessionKey, PathBuf), &'static str> {
        if self.is_replaying(key) {
            return Err("the session is not open yet");
        }
        let has_others = self.get(key).is_some_and(Session::leaves_out_children)
            || self.children(key).next().is_some();
        let Some(of) = of.or((!has_others).then_some(key)) else {
            return Err(
                "sessionId is missing: the session has others under it, and any of them can ask",
            );
        };
        // The user is told that what it asks is refused.
        if self.is_stopped(of) || self.get(of).is_some_and(Session::is_cancelling) {
            return Err(STOPPED);
        }
        let folder = self.get(of).map(|it| it.folder().to_owned());
        Ok((of, folder.ok_or(NOT_OF_IT)?))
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
        if sessions.any(|it| it.served.withdraw(request)) {
            let cancelled = mcp_over_acp::cancelled();
            self.agent.respond(request, Err(cancelled));
            return self.look_who_waits();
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
        self.forget_quota();
        self.end_all(|| over(exit));
    }

    /// Ends the sessions that are not over, or of which it was not known why.
    fn end_all(&mut self, over: impl Fn() -> Over) {
        self.forget_who();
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
        self.share_room(key);
        self.changes.insert(Change::Session(key));
        let entries = entries.into_iter().map(|entry| Change::Entry(key, entry));
        self.changes.extend(entries);
    }

    /// The session the agent calls `id`.
    fn key_of(&self, id: &str) -> Option<SessionKey> {
        let key = *self.ids.get(id)?;
        self.get(key).filter(|it| it.over.is_none()).map(|_| key)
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
