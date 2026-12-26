//! One conversation with an agent, and how it is going.

use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::Value;
use xm_process::Exit;
use xm_process::rpc::{RequestId, ResponseError};

use crate::content::take_text;
use crate::conversation::Conversation;
use crate::served::Served;
use crate::sessions::{Change, SessionKey};

/// A session of an agent.
pub struct Session {
    pub(crate) folder: PathBuf,
    /// The agent's name for it, once it has made it.
    pub(crate) id: Option<String>,
    pub(crate) conversation: Conversation,
    /// The prompt that is not answered yet.
    pub(crate) turn: Option<Turn>,
    pub(crate) last_answer: Option<Result<StopReason, ResponseError>>,
    pub(crate) permissions: Vec<Permission>,
    /// What xmide lends to it.
    pub(crate) served: Served,
    pub(crate) over: Option<Over>,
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
    /// The agent has not made it yet.
    Starting,
    /// It takes a prompt. The agent may still report something, as what a subagent does.
    Idle,
    /// It works on a prompt.
    Working,
    /// It waits for the answer to a [`Permission`] request.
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
    /// The entry of the tool call it is about, in the conversation.
    pub entry: usize,
    /// The answers there are, in the agent's words.
    pub options: Vec<PermissionOption>,
    pub(crate) request: RequestId,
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
            conversation: Conversation::default(),
            turn: None,
            last_answer: None,
            permissions: Vec::new(),
            served: Served::default(),
            over: None,
        }
    }

    /// The folder it works in.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn conversation(&self) -> &Conversation {
        &self.conversation
    }

    pub fn state(&self) -> SessionState {
        match &self.over {
            Some(Over::Ended) => SessionState::Ended,
            Some(Over::Failed(_)) => SessionState::Failed,
            None if self.id.is_none() => SessionState::Starting,
            None if !self.permissions.is_empty() => SessionState::WaitingForUser,
            None if self.turn.is_some() => SessionState::Working,
            None => SessionState::Idle,
        }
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

    /// How the last prompt ended. It says nothing of the session, which takes another one after
    /// an error too. `None` while one is worked on, and if the agent ended before it answered.
    pub fn last_answer(&self) -> Option<&Result<StopReason, ResponseError>> {
        self.last_answer.as_ref()
    }

    /// What the agent asks and was not answered, in order.
    pub fn permissions(&self) -> &[Permission] {
        &self.permissions
    }

    /// Applies an update of the agent's. Returns what is to be drawn again, of the session that
    /// is `key`.
    pub(crate) fn apply(&mut self, key: SessionKey, update: Value) -> Vec<Change> {
        let was_full = self.conversation.is_full();
        let entry = self.conversation.apply(update);
        let mut changes: Vec<_> = entry.map(|it| Change::Entry(key, it)).into_iter().collect();
        if self.conversation.is_full() != was_full {
            changes.push(Change::Session(key));
        }
        changes
    }

    /// Whether the agent is gone, and how it ended is not known yet.
    pub(crate) fn is_disconnected(&self) -> bool {
        self.failure() == Some(&Failure::Disconnected)
    }

    /// Nothing more comes. Returns the entries that changed.
    pub(crate) fn end(&mut self, over: Over) -> Vec<usize> {
        self.over = Some(over);
        self.turn = None;
        self.permissions.clear();
        self.served.stop();
        self.conversation.cancel_tool_calls(true)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
}
