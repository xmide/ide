//! A chat that goes on from a message of the user in another one, which they edit
//! (`agents_panel/edit.rs`): a copy of what was said before it, made by the agent, or a new chat if
//! that was the first.
//!
//! - It is begun as a new chat is: the folder is trusted anew, and its agent is given the tools and
//!   connectors of now. Nothing is done to the other chat, which goes on.

use std::fmt;
use std::rc::Rc;

use gpui::Context;
use xm_agents::{Content, Conversation, EntryKind, ForkPoint, Message, MessageKind, Picture};
use xm_markdown::harmless;

use super::children::NAME_LENGTH;
use super::{AgentChat, Aim, Chat, ChatState, Name};
use crate::AgentKey;
use crate::agents::shown_name;
use crate::ssh_question::Words;

/// What a chat goes on from.
pub(crate) struct Edit {
    /// `None` before the first message, where there is nothing to copy.
    point: Option<ForkPoint>,
    /// What the other chat is called, with another number.
    name: Name,
}

/// One is the same only as itself.
impl PartialEq for Edit {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl fmt::Debug for Edit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Edit")
    }
}

/// How far such a chat is.
#[derive(Default)]
pub(super) struct Begun {
    /// Whether a prompt was sent in it.
    is_used: bool,
}

/// What the user wrote and is to be edited.
pub(crate) struct ToEdit {
    pub agent: AgentKey,
    pub edit: Edit,
    pub written: (String, Vec<Picture>),
}

fn of_user(conversation: &Conversation, entry: usize) -> Option<&Message> {
    match conversation.entries().get(entry)?.kind() {
        EntryKind::Message(it) if it.kind == MessageKind::User => Some(it),
        _ => None,
    }
}

impl ToEdit {
    /// What the other chat is called.
    pub fn name(&self) -> &Name {
        &self.edit.name
    }
}

impl Edit {
    pub fn point(&self) -> Option<&ForkPoint> {
        self.point.as_ref()
    }

    pub fn is_copy(&self) -> bool {
        self.point.is_some()
    }
}

impl Chat {
    fn edit(&self) -> Option<&Rc<Edit>> {
        match &self.aim {
            Aim::Edit(it) => Some(it),
            _ => None,
        }
    }

    /// What it goes on from, until something was sent in it.
    pub fn begins_from(&self) -> Option<&Edit> {
        self.edit().filter(|_| !self.begun.is_used).map(|it| &**it)
    }

    /// Whether it is begun as it was if its agent is started again: also after the first prompt was
    /// refused and is in the box again.
    pub(super) fn is_begun_again(&self) -> bool {
        self.edit().is_some() && (!self.begun.is_used || self.is_fresh())
    }

    /// Whether a chat can go on from this entry, a message of the user in place of which another is
    /// sent; and from where, but for the first. Only where the agent can copy up to a message. It
    /// looks at the whole conversation.
    pub fn place_to_edit(&self, entry: usize) -> Option<Option<ForkPoint>> {
        let running = self.running.as_ref()?;
        let is_seen = self.open_subagent().is_none() && !self.is_agent_gone();
        let key = running.key.filter(|_| is_seen)?;
        let conversation = self.session()?.conversation();
        // Something of it would not be in the box.
        let is_whole = |it: &&Message| {
            let is_named = |link: &str| {
                let has_it = |it: &Content| matches!(it, Content::Text(it) if it.contains(link));
                it.content.iter().any(has_it)
            };
            it.content.iter().all(|it| match it {
                Content::Text(_) | Content::Picture(_) => true,
                Content::Link { name, .. } => is_named(name),
                Content::Unsupported(_) => false,
            })
        };
        of_user(conversation, entry).filter(is_whole)?;
        let point = |entry| running.sessions.point_before(key, entry);
        if (0..entry).any(|it| of_user(conversation, it).is_some()) {
            return point(entry).map(Some);
        }
        let mut after = entry + 1..conversation.entries().len();
        let is_such = after.any(|it| of_user(conversation, it).is_some() && point(it).is_some());
        is_such.then_some(None)
    }

    /// All that the chat that goes on from there is begun with.
    pub fn to_edit(&self, entry: usize) -> Option<ToEdit> {
        let point = self.place_to_edit(entry)?;
        let session = self.session()?;
        let message = of_user(session.conversation(), entry)?;
        let (mut text, mut pictures) = (String::new(), Vec::new());
        for it in &message.content {
            match it {
                Content::Text(it) => text.push_str(it),
                Content::Picture(it) => pictures.push(it.clone()),
                // The files are named in the text.
                Content::Link { .. } | Content::Unsupported(_) => {}
            }
        }
        // The agent can say of anything that the user wrote it: they are to see all of it.
        if !message.sent {
            text = harmless(&text).into_owned();
        }
        Some(ToEdit {
            agent: self.agent.clone(),
            edit: Edit {
                point,
                name: self.own_name(NAME_LENGTH),
            },
            written: (text, pictures),
        })
    }

    /// What the user is asked before that.
    pub fn edit_in_words(&self, entry: usize) -> Option<Words> {
        let begins = match self.place_to_edit(entry)? {
            Some(_) => "A new chat goes on from here, with what was said before this message.",
            None => "Nothing was said before this message, so a new chat begins with it.",
        };
        let agent = shown_name(&self.name);
        let goes_on = match self.state() {
            _ if self.waiting() > 0 => " It still waits for your answer.".into(),
            ChatState::Working | ChatState::Stopping => {
                format!(" {agent} is at work in it, and goes on.")
            }
            _ if self.may_go_on() || self.has_subagents_at_work() => {
                format!(" {agent} may be at work in it, and goes on.")
            }
            _ => String::new(),
        };
        let text = format!(
            "{begins} You find its text in the box there, and nothing is sent until you send it.\n\n\
             Files are not put back: what {agent} changed since stays as it is now.\n\n\
             This chat stays as it is.{goes_on}"
        );
        Some(Words {
            title: "Edit this message in a new chat?".into(),
            folder: None,
            is_for_good: false,
            text: text.into(),
        })
    }

    /// What it is called: as the other one, with another number, until it has a name of its own.
    pub(super) fn name_of_edit(&self, own: Option<&Name>) -> Option<Name> {
        let name = &self.edit()?.name;
        Some(Name {
            nth: name.nth,
            ..own.unwrap_or(name).clone()
        })
    }

    pub(super) fn is_used(&mut self) {
        self.begun.is_used = true;
    }
}

impl AgentChat {
    /// Goes on from a message of another chat, of which this is the one with that number.
    pub fn start_edit(&mut self, mut it: ToEdit, nth: usize, cx: &mut Context<Self>) {
        it.edit.name.nth = Some(nth);
        self.start(it.agent, Aim::Edit(Rc::new(it.edit)), cx);
        self.unsent = Some(it.written);
    }
}
