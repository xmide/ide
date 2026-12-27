//! A child: a session that the agent made under another one, for a subagent of its.
//!
//! It is a [`Session`] as the others, with a conversation and requests of its own, that nobody
//! prompts: its parent gives it work, once or many times. What a child is called, where it works
//! and what it does now is said in its parent, and is a [`Child`]. Its texts are the agent's, or
//! those of its model: data, that may have characters that are not seen.
//!
//! The protocol has no end for a child: one without work is idle, and may be given more. It goes
//! with the session it is of, or when there are too many, to make room for another.

use std::path::PathBuf;

use serde_json::Value;
use xm_process::rpc::ResponseError;

use crate::content::{take, take_text};
use crate::session::{Session, SessionState, StopReason};
use crate::sessions::SessionKey;

/// How long a text of a child may be, in bytes, but for its description. The rest is cut off.
const LONGEST_TEXT: usize = 1000;
const LONGEST_DESCRIPTION: usize = 8 * 1024;

/// What the parent of a child says of it.
#[derive(Debug)]
pub struct Child {
    pub(crate) parent: SessionKey,
    title: Option<String>,
    description: Option<String>,
    /// Whether each of the two was cut.
    cut: [bool; 2],
    work: Option<Work>,
    can_stop: bool,
    /// The folder it works in, if it is not that of its parent.
    pub(crate) folder: Option<PathBuf>,
    /// What it was last counted with (`Sessions::share_room`).
    pub(crate) counted: usize,
    /// When the agent said something of it or in it last, as a number that is higher each time.
    pub(crate) heard_at: u64,
    /// Whether that was only while its session was opened again. It is then of before.
    pub(crate) is_history: bool,
    was_let_go: bool,
}

/// What a child does, as the agent said it last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    Running,
    /// It cannot go on without the user.
    NeedsUser,
    /// It has nothing to do. Why it stopped is [`Session::last_answer`], if the agent said it.
    Idle,
    /// The agent cannot tell any more. It may still work.
    Unknown,
    /// One that this client does not know, by its name in the protocol.
    Other(String),
}

/// How a session is going, one with a parent or one without, and who says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Activity {
    pub kind: ActivityKind,
    /// Whether the agent said it of the session, in these words. Without this it was worked out
    /// here: from a prompt that is not answered, from what it asks the user, from the end of the
    /// agent, or from nothing having been said.
    pub is_said: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActivityKind {
    /// It works, or is being made.
    Running,
    /// It waits for the user.
    Waiting,
    Idle,
    /// It is over, as the agent is.
    Ended,
    /// Nobody knows, which is of a child only.
    Unknown,
}

impl Child {
    pub(crate) fn new(parent: SessionKey) -> Self {
        Self {
            parent,
            title: None,
            description: None,
            cut: [false; 2],
            work: None,
            can_stop: false,
            folder: None,
            counted: 0,
            heard_at: 0,
            is_history: false,
            was_let_go: false,
        }
    }

    /// The session that started it, which can be a child too.
    pub fn parent(&self) -> SessionKey {
        self.parent
    }

    /// What its parent calls it. Others may have the same.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// What it is for, in the words of its parent.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Whether the end of its title or of its description was cut off.
    pub fn is_cut(&self) -> bool {
        self.cut.contains(&true)
    }

    /// Whether the start of its conversation is missing: it was let go, to make room for others,
    /// and the agent spoke of it again.
    pub fn was_let_go(&self) -> bool {
        self.was_let_go
    }

    /// As it is after that, under the same parent, which can have another key now.
    pub(crate) fn again(self, parent: SessionKey) -> Self {
        Self {
            parent,
            counted: 0,
            was_let_go: true,
            ..self
        }
    }

    /// Whether all that the agent said of it is of before: its session was opened again, and nobody
    /// knows whether it is still there. Nothing says that it works.
    pub fn is_history(&self) -> bool {
        self.is_history
    }

    /// How much its texts hold, in bytes.
    pub(crate) fn size(&self) -> usize {
        let texts = [&self.title, &self.description].into_iter().flatten();
        let folder = self.folder.as_ref().map_or(0, |it| it.as_os_str().len());
        let work = match &self.work {
            Some(Work::Other(name)) => name.len(),
            _ => 0,
        };
        texts.map(String::len).sum::<usize>() + folder + work
    }

    /// What the agent said that it does. `None` if it said nothing.
    pub fn work(&self) -> Option<&Work> {
        self.work.as_ref()
    }

    /// Takes in what is said of it. A field that is not there is as it was, and one that is null
    /// is taken away.
    fn hear(&mut self, update: &mut Value) {
        let [title_is_cut, description_is_cut] = &mut self.cut;
        let title = (&mut self.title, title_is_cut);
        let description = (&mut self.description, description_is_cut);
        for (field, (its, is_cut), longest) in [
            ("title", title, LONGEST_TEXT),
            ("description", description, LONGEST_DESCRIPTION),
        ] {
            match take(update, field) {
                Some(Value::Null) => (*its, *is_cut) = (None, false),
                Some(Value::String(text)) => {
                    *is_cut = text.len() > longest;
                    *its = Some(cut(text, longest)).filter(|it| !it.trim().is_empty());
                }
                _ => {}
            }
        }
        if let Some(can) = update.get("capabilities") {
            self.can_stop = can["cancel"].is_object();
        }
        match take(update, "cwd") {
            Some(Value::Null) => self.folder = None,
            Some(Value::String(path)) => {
                // One that is no place is not believed.
                let path = Some(path).filter(|it| it.len() <= LONGEST_DESCRIPTION);
                let path = path.map(PathBuf::from).filter(|it| it.is_absolute());
                self.folder = path.or(self.folder.take());
            }
            _ => {}
        }
    }
}

impl Work {
    fn read(said: &mut Value) -> Option<Self> {
        let state = take_text(said, "state")?;
        Some(match state.as_str() {
            "running" => Self::Running,
            "requires_action" => Self::NeedsUser,
            "idle" => Self::Idle,
            "unknown" => Self::Unknown,
            _ => Self::Other(cut(state, LONGEST_TEXT)),
        })
    }
}

impl Session {
    /// What its parent says of it, if it has one: if the agent made it for a subagent.
    pub fn child(&self) -> Option<&Child> {
        self.child.as_ref()
    }

    /// Whether it can be told to stop by itself (`Sessions::cancel`). Of a child the agent says so,
    /// and can take it back.
    pub fn can_stop(&self) -> bool {
        self.over.is_none()
            && self.loading.is_none()
            && self.child.as_ref().is_none_or(|it| it.can_stop)
    }

    /// How it is going. Of a session with children it is only its own: `Sessions::is_busy` looks
    /// at them too.
    pub fn activity(&self) -> Activity {
        use ActivityKind::{Ended, Idle, Running, Unknown, Waiting};
        let work = self.child.as_ref().map(Child::work);
        let needs_user = work == Some(Some(&Work::NeedsUser));
        let (kind, is_said) = match (self.state(), work) {
            (SessionState::Failed | SessionState::Ended, _) => (Ended, false),
            (SessionState::WaitingForUser, _) => (Waiting, needs_user),
            (SessionState::Working, _) if needs_user => (Waiting, true),
            (SessionState::Starting | SessionState::Working, _) => (Running, work.is_some()),
            (SessionState::Idle, None) => (Idle, false),
            (SessionState::Idle, Some(Some(Work::Idle))) => (Idle, true),
            (SessionState::Idle, Some(said)) => (Unknown, said == Some(&Work::Unknown)),
        };
        Activity { kind, is_said }
    }

    /// Takes in what its parent says of it. Whether that is that its work was cancelled.
    pub(crate) fn hear_of_itself(&mut self, update: &mut Value) -> bool {
        let Some(child) = &mut self.child else {
            return false;
        };
        child.hear(update);
        // It is said whole each time.
        let Some(mut said) = take(update, "state") else {
            return false;
        };
        let was_idle = child.work == Some(Work::Idle);
        child.work = Work::read(&mut said);
        self.last_answer = None;
        match child.work {
            Some(Work::Running | Work::NeedsUser) => {
                if was_idle {
                    self.is_stopped = false;
                    self.conversation.start_turn();
                }
                self.turn.get_or_insert_default();
            }
            Some(Work::Idle) => {
                self.turn = None;
                self.last_answer = ended(&mut said);
            }
            _ => self.turn = None,
        }
        self.last_answer == Some(Ok(StopReason::Cancelled))
    }
}

/// How the work of a child ended, if that is said.
fn ended(said: &mut Value) -> Option<Result<StopReason, ResponseError>> {
    let reason = said["stopReason"].as_str()?;
    if reason == "error" {
        let mut error = take(said, "error").unwrap_or_default();
        return Some(Err(ResponseError {
            code: error["code"].as_i64().unwrap_or_default(),
            message: cut(
                take_text(&mut error, "message").unwrap_or_default(),
                LONGEST_DESCRIPTION,
            ),
            data: None,
        }));
    }
    Some(Ok(match StopReason::read(said.take()) {
        StopReason::Other(reason) => StopReason::Other(cut(reason, LONGEST_TEXT)),
        reason => reason,
    }))
}

/// The start of a text, of so many bytes at most. The rest of it is let go.
pub(crate) fn cut(mut text: String, longest: usize) -> String {
    text.truncate(text.floor_char_boundary(longest));
    text.shrink_to_fit();
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_cut_off_is_not_held() {
        let text = cut("\u{e9}".repeat(100_000), 9);
        assert_eq!(text, "\u{e9}".repeat(4));
        assert!(text.capacity() < 100);
    }
}
