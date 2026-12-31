//! One conversation with an agent, and how it is going.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use xm_process::Exit;
use xm_process::rpc::{RequestId, ResponseError};

use crate::agent::Call;
use crate::child::Child;
use crate::commands::AgentCommands;
use crate::content::{HELD, take_text};
use crate::conversation::Conversation;
use crate::elicitation::{Elicitation, ElicitationId};
use crate::options::Options;
use crate::secrets::Secrets;
use crate::served::{Came, Served};
use crate::sessions::{Change, Fork, SessionKey};
use crate::tool_call::{ToolCall, ToolCallUpdate};
use crate::tool_question::{ToolQuestion, ToolQuestions};
use crate::usage::Usage;
use crate::user_servers::{self, AddressKind, Given, LeftOut, UserServer};

/// A session of an agent.
pub struct Session {
    pub(crate) folder: PathBuf,
    /// The agent's name for it, once it has made it.
    pub(crate) id: Option<String>,
    /// What its parent says of it, if the agent made it for a subagent.
    pub(crate) child: Option<Child>,
    /// Whether it has more children than are kept.
    pub(crate) leaves_out_children: bool,
    /// How many were let go to make room for others, and did not come back.
    pub(crate) children_let_go: usize,
    pub(crate) conversation: Conversation,
    /// The prompt that is not answered yet, or the work of a child, which is given it by others.
    pub(crate) turn: Option<Turn>,
    /// Whether it was told to stop with those under it, and nobody gave it work since.
    pub(crate) is_stopped: bool,
    /// Whether the agent did more in it since the prompt was answered.
    pub(crate) goes_on: bool,
    pub(crate) last_answer: Option<Result<StopReason, ResponseError>>,
    /// How many the agent was given, without those of before it was opened.
    pub(crate) prompts: usize,
    pub(crate) permissions: Vec<Permission>,
    pub(crate) elicitations: Vec<Elicitation>,
    /// What it asked of tools that the user is asked about first.
    pub(crate) tool_questions: ToolQuestions,
    pub(crate) options: Options,
    pub(crate) commands: AgentCommands,
    pub(crate) usage: Usage,
    /// Whether nothing was said of the context since the agent began to sum it up.
    is_usage_old: bool,
    /// What xmide lends to it.
    pub(crate) served: Served,
    /// The user's own servers, until the agent is asked for it.
    pub(crate) servers: Vec<UserServer>,
    /// What the agent is told beside them.
    pub(crate) meta: Value,
    /// What is to be hidden from then on in each error that the agent answers in it, and in what it
    /// says of a server that did not start.
    pub(crate) secrets: Arc<Secrets>,
    /// The names of those that the agent was told of, and those that it was not.
    pub(crate) told_servers: Vec<String>,
    pub(crate) left_out: Vec<LeftOut>,
    pub(crate) over: Option<Over>,
    pub(crate) title: Option<String>,
    /// While the agent opens it again, from before. It has no [`Self::id`] until then, and so takes
    /// nothing from the user.
    pub(crate) loading: Option<Loading>,
    pub(crate) lacks_history: bool,
    /// While it is made as the copy of another, up to a message of that. If that fails it stays.
    pub(crate) fork: Option<Fork>,
}

/// A session of before that the agent was asked for, or will be.
pub(crate) struct Loading {
    pub id: String,
    /// The request, once it is sent.
    pub call: Option<Call>,
}

#[derive(Default)]
pub(crate) struct Turn {
    pub cancelled: bool,
}

/// Why a session is over.
pub(crate) enum Over {
    Ended,
    Failed(Failure),
}

/// How a session is going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    /// The agent has not made it yet, or not opened it again ([`Session::is_loading`]).
    Starting,
    /// It takes a prompt. The agent may still report something, as what a subagent does.
    Idle,
    /// It works on a prompt.
    Working,
    /// It waits for the answer to something it [`Asked`].
    WaitingForUser,
    /// It is over, for the reason [`Session::failure`] gives.
    Failed,
    /// It is over, as it was told to.
    Ended,
}

/// Why there is no session, or no longer.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// The agent refused to make it. The code may say that the user is to sign in first.
    Refused(ResponseError),
    /// It could not be asked for, or what the agent answered is not understood.
    Broken(String),
    /// The agent does not listen any more. How it ended is said later, if it did: this then
    /// becomes [`Self::AgentEnded`], or the session [`SessionState::Ended`].
    Disconnected,
    /// The agent ended by itself.
    AgentEnded(Exit),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(error) => write!(f, "the agent refused: {error}"),
            Self::Broken(reason) => f.write_str(reason),
            Self::Disconnected => f.write_str("the agent does not answer any more"),
            Self::AgentEnded(exit) => write!(f, "the agent {exit}"),
        }
    }
}

/// Why an agent stopped working on a prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    /// It refuses to go on. The prompt, and what came after it, are not told to the model with
    /// the next one.
    Refusal,
    Cancelled,
    /// One that this client does not know, by its name in the protocol.
    Other(String),
}

impl StopReason {
    pub(crate) fn read(mut answer: Value) -> Self {
        let reason = take_text(&mut answer, "stopReason").unwrap_or_default();
        match reason.as_str() {
            "end_turn" => Self::EndTurn,
            "max_tokens" => Self::MaxTokens,
            "max_turn_requests" => Self::MaxTurnRequests,
            "refusal" => Self::Refusal,
            "cancelled" => Self::Cancelled,
            _ => Self::Other(reason),
        }
    }
}

/// The agent asks whether it may use a tool, and waits for the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Permission {
    pub id: PermissionId,
    /// The entry of the tool call it is about, in the conversation. Another request may be of
    /// the same one, and say something else of it: what this one asks is [`Self::call`].
    pub entry: usize,
    /// The tool call as it was when this was asked. Nothing changes it: the answer is to this.
    pub call: ToolCall,
    /// What the agent reported of the tool call since, the last of each thing, where it is not
    /// what [`Self::call`] says. How far the tool is is not here, nor what another request says.
    pub since: ToolCallUpdate,
    /// Another one each time [`Self::since`] changes.
    pub revision: u64,
    /// The answers there are, in the agent's words.
    pub options: Vec<PermissionOption>,
    pub(crate) request: RequestId,
    /// What this takes of the size of the conversation, or 0 if there is no room for what was
    /// said since: the user cannot be asked any more.
    pub(crate) held: usize,
}

/// Something the agent waits for the answer of, or did until it was told to ask again.
#[derive(Clone, Copy, Debug)]
pub enum Asked<'a> {
    Permission(&'a Permission),
    Elicitation(&'a Elicitation),
    /// What xmide asks before a tool of its own does something for the agent.
    Tool(&'a ToolQuestion),
}

impl Asked<'_> {
    /// Higher than that of what the agent asked before, in any session or outside them.
    pub fn number(&self) -> u64 {
        match self {
            Self::Permission(it) => it.id.0,
            Self::Elicitation(it) => it.id.0,
            Self::Tool(it) => it.request().id.0,
        }
    }
}

/// Unique among the sessions of an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PermissionId(pub(crate) u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionOption {
    /// What it is answered with.
    pub id: String,
    pub name: String,
    pub kind: PermissionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionKind {
    AllowOnce,
    /// The agent will not ask again. For what, the name of the option says.
    AllowAlways,
    RejectOnce,
    RejectAlways,
    /// One that this client does not know. It is not to be taken for a yes or a no.
    Other,
}

impl Permission {
    /// What it takes of the size of the conversation while it waits.
    pub(crate) fn size(&self) -> usize {
        let options = self
            .options
            .iter()
            .map(|it| HELD + it.id.len() + it.name.len());
        let asked = self.request.to_string().len() + options.sum::<usize>();
        asked + self.call.whole_size() + self.since.size()
    }
}

impl PermissionOption {
    pub(crate) fn read(mut said: Value) -> Option<Self> {
        let id = take_text(&mut said, "optionId")?;
        Some(Self {
            name: take_text(&mut said, "name").unwrap_or_else(|| id.clone()),
            id,
            kind: match said["kind"].as_str() {
                Some("allow_once") => PermissionKind::AllowOnce,
                Some("allow_always") => PermissionKind::AllowAlways,
                Some("reject_once") => PermissionKind::RejectOnce,
                Some("reject_always") => PermissionKind::RejectAlways,
                _ => PermissionKind::Other,
            },
        })
    }
}

impl Session {
    pub(crate) fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_path_buf(),
            id: None,
            child: None,
            leaves_out_children: false,
            children_let_go: 0,
            conversation: Conversation::default(),
            turn: None,
            is_stopped: false,
            goes_on: false,
            last_answer: None,
            prompts: 0,
            permissions: Vec::new(),
            elicitations: Vec::new(),
            tool_questions: ToolQuestions::default(),
            options: Options::default(),
            commands: AgentCommands::default(),
            usage: Usage::default(),
            is_usage_old: false,
            served: Served::default(),
            servers: Vec::new(),
            meta: Value::Null,
            secrets: Arc::default(),
            told_servers: Vec::new(),
            left_out: Vec::new(),
            over: None,
            title: None,
            loading: None,
            lacks_history: false,
            fork: None,
        }
    }

    /// Whether the agent said of more children under it than can be kept at a time, when none of
    /// those there could be let go. Nothing is known of them: not whether they work, and what they
    /// ask is refused.
    pub fn leaves_out_children(&self) -> bool {
        self.leaves_out_children
    }

    /// Keeps what it is to be given, as the session `key`, until the agent is asked for it.
    pub(crate) fn give(&mut self, key: SessionKey, given: Given) {
        self.served = Served::new(key, given.tools);
        self.servers = given.servers;
        self.meta = given.meta;
    }

    /// What it is asked for with as its servers, of an agent that `takes` some kinds: the sets of
    /// xmide first, and then those of the user. What it was `given` before for others is hidden in
    /// this one too.
    pub(crate) fn choose_servers(
        &mut self,
        takes: impl Fn(AddressKind) -> bool,
        given: &Secrets,
    ) -> Vec<Value> {
        let servers = std::mem::take(&mut self.servers);
        let (servers, left_out) = user_servers::choose(servers, self.served.names(), takes);
        self.told_servers = servers.iter().map(|it| it.name.clone()).collect();
        self.left_out = left_out;
        let values = servers.iter().flat_map(UserServer::values);
        self.secrets = Arc::new(given.with(values.chain(self.served.secrets())));
        let all = self.served.declarations();
        all.chain(servers.iter().map(UserServer::declare)).collect()
    }

    /// The names of the user's own servers that the agent was told of when it was asked for this
    /// session. Whether it reached them is not known.
    pub fn told_servers(&self) -> &[String] {
        &self.told_servers
    }

    /// Those that it was not told of, and why. Known once the agent was asked for the session.
    pub fn left_out(&self) -> &[LeftOut] {
        &self.left_out
    }

    /// How many of those under it had nothing to do and were let go, to make room for others. What
    /// they wrote is gone. One that the agent speaks of again, or that asks something, is there
    /// again and is not counted ([`Child::was_let_go`]).
    pub fn children_let_go(&self) -> usize {
        self.children_let_go
    }

    /// The agent's name for it, also while it is opened again.
    pub(crate) fn name(&self) -> Option<&String> {
        let loading = self.loading.as_ref().map(|it| &it.id);
        self.id.as_ref().or(loading)
    }

    /// What the agent calls it, for a person. It gives one a while after it was made, or never. Of a
    /// child its parent says that ([`Child::title`]).
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Whether it is one of before and the agent is still saying what was said in it. That is no
    /// work, and no news to the user. A message of the user in it is not [`Message::sent`]: that
    /// they wrote it is the word of the agent.
    ///
    /// [`Message::sent`]: crate::Message::sent
    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// Whether it is one of before that was opened without its conversation: the agent knows what
    /// was said in it, and cannot say it.
    pub fn lacks_history(&self) -> bool {
        self.lacks_history
    }

    /// The folder it works in. That of a child can be another than that of its parent.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// What was said and done in it. Of a fork it is empty until all of the copy is there and is what
    /// was asked for ([`Sessions::fork`]).
    ///
    /// [`Sessions::fork`]: crate::Sessions::fork
    pub fn conversation(&self) -> &Conversation {
        match &self.fork {
            Some(fork) => &fork.shown,
            None => &self.conversation,
        }
    }

    /// What can be chosen in it. There is nothing before the agent has made it.
    pub fn options(&self) -> &Options {
        &self.options
    }

    /// What the agent does for a prompt that starts with `/`. There is none in a child, which nobody
    /// prompts.
    pub fn commands(&self) -> &AgentCommands {
        &self.commands
    }

    /// How full its context is and what it cost, as far as the agent says. Nothing is known of that
    /// of a child.
    pub fn usage(&self) -> &Usage {
        &self.usage
    }

    /// How it is going, without its children. One that is a child takes no prompt, and is
    /// [`SessionState::Idle`] also if nobody knows what it does: [`Self::activity`] says that.
    pub fn state(&self) -> SessionState {
        match &self.over {
            Some(Over::Ended) => SessionState::Ended,
            Some(Over::Failed(_)) => SessionState::Failed,
            None if self.id.is_none() => SessionState::Starting,
            None if self.waiting() > 0 => SessionState::WaitingForUser,
            None if self.turn.is_some() => SessionState::Working,
            None => SessionState::Idle,
        }
    }

    /// Whether the agent made it, or opened it again, also if it is over by now.
    pub fn was_made(&self) -> bool {
        self.id.is_some()
    }

    /// Why it failed, if it did.
    pub fn failure(&self) -> Option<&Failure> {
        match &self.over {
            Some(Over::Failed(failure)) => Some(failure),
            _ => None,
        }
    }

    /// Whether it was told to stop what it works on, and has not yet.
    pub fn is_cancelling(&self) -> bool {
        self.turn.as_ref().is_some_and(|turn| turn.cancelled)
    }

    /// Whether it was told to stop with all that is under it (`Sessions::cancel_with_children`),
    /// and was given nothing to do since. Some of those may go on: what they ask is refused.
    pub fn was_stopped(&self) -> bool {
        self.is_stopped
    }

    /// Whether the agent may be at work in it without a prompt: it went on with what a child
    /// brought. The protocol has nothing with which it says that it is done, so this is so until
    /// the next prompt or until it is told to stop.
    pub fn may_go_on(&self) -> bool {
        self.goes_on
    }

    /// How the last prompt ended, or the last work of a child, if that is said. It says nothing of
    /// the session, which takes another one after an error too. `None` while one is worked on, and
    /// if the agent ended before it answered.
    pub fn last_answer(&self) -> Option<&Result<StopReason, ResponseError>> {
        self.last_answer.as_ref()
    }

    /// Whether the agent starts the program for the tools of xmide by itself: it did here before it
    /// was asked anything. `Some(false)` if it came only after an answer: it does so when it needs
    /// them. `None` if this session does not show it.
    pub fn starts_tools(&self) -> Option<bool> {
        match self.served.came? {
            Came::First => Some(true),
            Came::AfterAnswer => Some(false),
            Came::Meanwhile | Came::Refused => None,
        }
    }

    /// Whether the agent has only given its first answer, and by then had not started a program for
    /// the tools of xmide that it was given. It can be one that does so when it needs them.
    pub fn has_answered_without_tools(&self) -> bool {
        let has_answered = match &self.last_answer {
            Some(Ok(reason)) => *reason != StopReason::Cancelled,
            Some(Err(_)) | None => false,
        };
        has_answered && self.prompts == 1 && self.served.is_carried() && self.served.came.is_none()
    }

    /// What the agent asks and was not answered, in order.
    pub fn permissions(&self) -> &[Permission] {
        &self.permissions
    }

    /// What else it asks and was not answered, in order.
    pub fn elicitations(&self) -> &[Elicitation] {
        &self.elicitations
    }

    /// What xmide asks for it and was not answered, in order.
    pub fn tool_questions(&self) -> impl Iterator<Item = &ToolQuestion> {
        self.tool_questions.asked()
    }

    /// How many answers it waits for.
    pub fn waiting(&self) -> usize {
        self.permissions.len() + self.elicitations.len() + self.tool_questions().count()
    }

    /// What was asked first of all that was not answered.
    pub fn asked_first(&self) -> Option<Asked<'_>> {
        let first = [
            self.permissions.first().map(Asked::Permission),
            self.elicitations.first().map(Asked::Elicitation),
            self.tool_questions().next().map(Asked::Tool),
        ];
        first.into_iter().flatten().min_by_key(Asked::number)
    }

    /// Applies an update of the agent's. Returns what is to be drawn again, of the session that
    /// is `key`.
    pub(crate) fn apply(&mut self, key: SessionKey, mut update: Value) -> Vec<Change> {
        self.secrets.hide_in_update(&mut update);
        if self.options.hear(&mut update) || self.commands.hear(&mut update) {
            return vec![Change::Session(key)];
        }
        // It comes often, and mostly beside something else.
        if let Some(is_other) = self.usage.hear(&update) {
            self.is_usage_old = false;
            return is_other
                .then_some(Change::Session(key))
                .into_iter()
                .collect();
        }
        let was = (
            self.conversation.is_full(),
            self.conversation.places_revision(),
        );
        let of_asked = self.said_of_asked(&update);
        let status = match update["sessionUpdate"] == "compaction_update" {
            true => update["status"].as_str().map(str::to_owned),
            false => None,
        };
        let entry = self.conversation.apply(update);
        self.is_usage_old |= status.as_deref() == Some("in_progress");
        // What was said before the context was summed up is not so any more.
        let is_less = self.is_usage_old && status.as_deref() == Some("completed");
        let is_less = is_less && self.usage.context.take().is_some();
        let is_other = of_asked.is_some_and(|update| self.add_to_asked(&update));
        let mut changes: Vec<_> = entry.map(|it| Change::Entry(key, it)).into_iter().collect();
        let is = (
            self.conversation.is_full(),
            self.conversation.places_revision(),
        );
        // What can be edited is seen without the pointer over it.
        if is_other || is_less || is != was {
            changes.push(Change::Session(key));
        }
        changes
    }

    /// What an update says of a tool call that the agent asks about now. It is looked at before the
    /// conversation takes it, and copied only then.
    fn said_of_asked(&self, update: &Value) -> Option<ToolCallUpdate> {
        let kind = update["sessionUpdate"].as_str()?;
        let id = update["toolCallId"].as_str()?;
        let is_asked = self.permissions.iter().any(|it| it.call.id == id);
        let is_it = is_asked && ["tool_call", "tool_call_update"].contains(&kind);
        is_it.then(|| ToolCallUpdate::read(update.clone()))?
    }

    /// The requests about a tool call have what the agent reported of it, beside what they ask.
    /// Whether that is another thing for any.
    fn add_to_asked(&mut self, update: &ToolCallUpdate) -> bool {
        let its = self.permissions.iter_mut();
        let mut is_other = false;
        for permission in its.filter(|it| it.call.id == update.id) {
            if !permission.since.add(update.clone(), &permission.call) {
                continue;
            }
            is_other = true;
            permission.revision += 1;
            self.conversation.release(permission.held);
            let size = permission.size();
            let has_room = self.conversation.hold(size);
            permission.held = if has_room { size } else { 0 };
        }
        is_other
    }

    /// Takes a request out, to be answered.
    pub(crate) fn take_permission(&mut self, id: PermissionId) -> Option<Permission> {
        let at = self.permissions.iter().position(|it| it.id == id)?;
        let permission = self.permissions.remove(at);
        self.conversation.release(permission.held);
        Some(permission)
    }

    /// Takes something else it asked out, to be answered.
    pub(crate) fn take_elicitation(&mut self, id: ElicitationId) -> Option<Elicitation> {
        let at = self.elicitations.iter().position(|it| it.id == id)?;
        let elicitation = self.elicitations.remove(at);
        self.conversation.release(elicitation.size());
        Some(elicitation)
    }

    /// Whether the agent is gone, and how it ended is not known yet.
    pub(crate) fn is_disconnected(&self) -> bool {
        self.failure() == Some(&Failure::Disconnected)
    }

    /// Nothing more comes. Returns the entries that changed.
    pub(crate) fn end(&mut self, over: Over) -> Vec<usize> {
        self.over = Some(over);
        (self.turn, self.loading) = (None, None);
        self.permissions.clear();
        self.elicitations.clear();
        self.tool_questions.clear();
        self.served.stop();
        let mut entries = self.conversation.leave_compactions();
        // How the work of a child ended nobody knows, and the protocol wants no guess.
        if self.child.is_none() {
            entries.extend(self.conversation.cancel_tool_calls(true));
        }
        entries
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::conversation::EntryKind;

    #[test]
    fn the_session_changes_when_its_conversation_gets_full() {
        let mut session = Session::new(Path::new("/project"));
        session.conversation = Conversation::with_room_for(1000);
        let key = SessionKey::default();
        let mut say = |length| {
            let text = "x".repeat(length);
            let piece = json!({"sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": text}});
            session.apply(key, piece)
        };
        assert_eq!(say(100), [Change::Entry(key, 0)]);
        assert_eq!(say(1000), [Change::Session(key)]);
        assert_eq!(say(1), []);
        assert!(session.conversation().is_full());
    }

    #[test]
    fn how_full_the_context_was_is_not_said_once_it_was_summed_up() {
        let mut session = Session::new(Path::new("/project"));
        let key = SessionKey::default();
        let used = |used: u64| {
            json!({"sessionUpdate": "usage_update", "used": used, "size": 100,
                "cost": {"amount": 1.0, "currency": "USD"}})
        };
        let compaction = |status: &str| {
            let id = "a";
            json!({"sessionUpdate": "compaction_update", "compactionId": id, "status": status})
        };
        let mut hear = |all: &[Value]| {
            let all = all.iter().map(|it| session.apply(key, it.clone()));
            let last = all.last().unwrap().contains(&Change::Session(key));
            assert!(session.usage.cost.is_some());
            (last, session.usage.context.map(|it| it.0))
        };
        let (starts, ends) = (compaction("in_progress"), compaction("completed"));
        assert_eq!(hear(&[used(95), starts.clone()]), (false, Some(95)));
        // It was not summed up.
        assert_eq!(hear(&[compaction("failed")]), (false, Some(95)));
        assert_eq!(hear(&[starts.clone(), ends.clone()]), (true, None));
        // What it says since is so, also before it says that it is done, or that again.
        assert_eq!(hear(&[used(20), ends.clone()]), (false, Some(20)));
        assert_eq!(hear(&[starts, used(10), ends]), (false, Some(10)));
    }

    #[test]
    fn what_a_request_is_about_counts_until_it_is_answered() {
        let mut session = Session::new(Path::new("/project"));
        session.conversation = Conversation::with_room_for(10_000);
        let update = |length| {
            json!({"sessionUpdate": "tool_call", "toolCallId": "a",
                "rawInput": {"command": "x".repeat(length)}})
        };
        let key = SessionKey::default();
        session.apply(key, update(3000));
        let EntryKind::ToolCall(call) = session.conversation.entries()[0].kind() else {
            panic!("not a tool call");
        };
        let call = call.clone();
        let id = PermissionId(1);
        let mut permission = Permission {
            id,
            entry: 0,
            call: call.clone(),
            since: ToolCallUpdate::default(),
            revision: 0,
            options: Vec::new(),
            request: RequestId::from_value(json!(1)).unwrap(),
            held: 0,
        };
        permission.held = permission.size();
        let held = permission.held;
        assert!(session.conversation.hold(held));
        session.permissions.push(permission);
        // Many times: what was said before makes room for what is said now, and what is asked
        // stays.
        for more in 0..10 {
            assert_eq!(session.apply(key, update(100 + more)).len(), 2);
        }
        let asked = &session.permissions[0];
        let size = held + asked.since.size();
        assert_eq!((asked.revision, asked.held), (10, size));
        assert_eq!(asked.call, call);
        assert_eq!(asked.since.input.as_ref().unwrap()[0].text.len(), 109);
        // The same again is nothing else, nor is how far it is.
        let mut same = update(109);
        same["status"] = "in_progress".into();
        assert_eq!(session.apply(key, same), [Change::Entry(key, 0)]);
        // What it said at first again leaves nothing to add.
        session.apply(key, update(3000));
        let asked = &session.permissions[0];
        assert_eq!((asked.revision, asked.held), (11, held));
        assert_eq!(asked.since, ToolCallUpdate::default());
        // There is no room for this one too.
        session.apply(key, update(6000));
        assert!(session.conversation.is_full());
        assert_eq!(session.permissions[0].held, 0);

        session.conversation = Conversation::with_room_for(10_000);
        assert!(session.conversation.hold(9000));
        session.permissions[0].held = 9000;
        assert!(session.take_permission(id).is_some());
        assert!(session.take_permission(id).is_none());
        assert!(session.conversation.hold(9000));
    }

    #[test]
    fn the_same_use_again_is_not_drawn_again() {
        let mut session = Session::new(Path::new("/project"));
        let key = SessionKey::default();
        let used = |used: u64| serde_json::json!({"sessionUpdate": "usage_update", "used": used, "size": 100});
        assert_eq!(session.apply(key, used(1)), [Change::Session(key)]);
        assert_eq!(session.apply(key, used(1)), []);
        assert_eq!(session.apply(key, used(2)), [Change::Session(key)]);
    }
}
