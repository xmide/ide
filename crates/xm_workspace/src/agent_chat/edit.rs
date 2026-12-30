//! A chat that goes on from a message of the user in another one, which they edit
//! (`agents_panel/edit.rs`): a copy of what was said before it, made by the agent, or a new chat if
//! that was the first. Or a copy of all of the other one, with nothing in the box.
//!
//! - It is begun as a new chat is: the folder is trusted anew, and its agent is given the tools and
//!   connectors of now. Nothing is done to the other chat, which goes on.
//! - An agent can begin it in another mode than the other had, as it is another process. So it is
//!   asked for all that was chosen there before the chat takes a prompt, and what it is not is said.
//! - What was said goes with the copy to whoever is paid in the new chat: the same as in the first
//!   one, if they can be. Else the user is asked before it is made (`paid_before.rs`).

use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use gpui::Context;
use xm_agents::{
    Content, Conversation, Entry, EntryKind, ForkPoint, Message, MessageKind, OptionId, Picture,
    Session, SessionOption,
};
use xm_markdown::harmless;
use xm_project::Payer;

use super::children::NAME_LENGTH;
use super::paid_before::can_pay_again;
use super::{AgentChat, Aim, Chat, ChatState, Name};
use crate::AgentKey;
use crate::agent_options::may_be_set_back;
use crate::agents::shown_name;
use crate::ssh_question::Words;

/// How many times one option is asked for: another can change it again, as a model does the mode.
const TRIES: usize = 2;

/// What a chat goes on from.
pub(crate) struct Edit {
    /// `None` before the first message, where there is nothing to copy.
    point: Option<ForkPoint>,
    /// What the other chat is called, with another number.
    name: Name,
    /// What was chosen there.
    options: Vec<SessionOption>,
    /// What it is paid by.
    payer: Option<Payer>,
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
    /// Whether the user said that the copy may go to another account than the other chat.
    pub may_go_elsewhere: bool,
    tries: HashMap<OptionId, usize>,
    /// Those that are not as they were in the other chat, once all were asked for.
    others: Option<Vec<OptionId>>,
    /// Those that the agent began it with in another way.
    began: Option<Vec<OptionId>>,
    /// Those of them that are as in the other chat again, as the agent has them here.
    set_back: Vec<SessionOption>,
    /// Whether a prompt was sent in it.
    pub is_used: bool,
    /// Which entry that is.
    first_sent: Option<usize>,
}

/// What a chat that goes on from another is begun with, and what the user wrote and is to be edited.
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

    /// Whether it is a copy of all of the other chat.
    pub fn is_whole(&self) -> bool {
        self.point.as_ref().is_some_and(ForkPoint::is_whole)
    }

    /// What the agent is to do, and how things are if it does not.
    pub fn copy_in_words(&self) -> (&'static str, &'static str) {
        match self.is_whole() {
            true => ("copy the chat", "The other chat is as it was."),
            false => (
                "copy the chat up to your message",
                "Your text is in the box, and the other chat is as it was.",
            ),
        }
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

    /// What was chosen in the chat that it goes on from, or in the same before it was in a terminal.
    fn chosen_before(&self) -> Option<&[SessionOption]> {
        let edit = self.edit().map(|it| &it.options[..]);
        edit.or_else(|| self.chosen_before_terminal())
    }

    /// Whether nothing was sent since it was begun as another was, or came back.
    pub fn is_unused_since(&self) -> bool {
        self.chosen_before().is_some() && !self.begun.is_used
    }

    /// Whether a chat can go on from this entry, a message of the user in place of which another is
    /// sent; and from where, but for the first. Only where the agent showed that it can copy up to a
    /// message: else the first would be the only one, and nobody would know why. It looks at the
    /// whole conversation.
    pub fn place_to_edit(&self, entry: usize) -> Option<Option<ForkPoint>> {
        let running = self.running.as_ref()?;
        let is_seen = self.open_subagent().is_none() && !self.is_agent_gone();
        // What was chosen in the first one is not in this one yet.
        let is_seen = is_seen && !self.is_choosing_again();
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
        if (0..entry).any(|it| of_user(conversation, it).is_some()) {
            return running.sessions.point_before(key, entry).map(Some);
        }
        let can_copy = running.sessions.has_point_after(key, entry);
        can_copy.then_some(None)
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
        self.begun_with(point, (text, pictures))
    }

    /// Whether all of it may be copied to a new chat, as far as that is known without looking at all
    /// that was said: only while nothing goes on in it.
    pub fn can_copy(&self) -> bool {
        let is_at_rest = self.state() == ChatState::Ready && self.waiting() == 0;
        let is_at_rest = is_at_rest && !self.may_go_on() && !self.has_subagents_at_work();
        let running = self.running.as_ref().filter(|_| is_at_rest);
        running.is_some_and(|it| it.sessions.can_fork())
            && !self.is_agent_gone()
            && !self.is_fresh()
            && !self.lacks_history()
    }

    /// All that the chat that is a copy of this one is begun with.
    pub fn to_copy(&self) -> Option<ToEdit> {
        let running = self.running.as_ref().filter(|_| self.can_copy())?;
        let point = running.sessions.point_at_end(running.key?)?;
        self.begun_with(Some(point), Default::default())
    }

    /// All its options, as they are or are about to be.
    pub(super) fn chosen(&self) -> Option<Vec<SessionOption>> {
        let options = self.session()?.options();
        let chosen = |it: &SessionOption| {
            let mut it = it.clone();
            if let Some(asked) = options.asked(&it.id) {
                it.current.clone_from(&asked.id);
            }
            it
        };
        Some(options.iter().map(chosen).collect())
    }

    fn begun_with(
        &self,
        point: Option<ForkPoint>,
        written: (String, Vec<Picture>),
    ) -> Option<ToEdit> {
        Some(ToEdit {
            agent: self.agent.clone(),
            edit: Edit {
                point,
                name: self.own_name(NAME_LENGTH),
                options: self.chosen()?,
                payer: self.payer(),
            },
            written,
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

    /// What the other chat is paid by, if this is to be a copy of it that goes to somebody else.
    pub(super) fn goes_elsewhere_than(&self) -> Option<Option<Payer>> {
        let edit = self.edit().filter(|it| it.is_copy())?;
        let is_other = !self.begun.may_go_elsewhere && edit.payer != self.payer();
        is_other.then(|| edit.payer.clone())
    }

    /// Whether the agent is still to be asked for what was chosen in the other chat.
    pub(super) fn is_choosing_again(&self) -> bool {
        self.chosen_before().is_some() && self.begun.others.is_none()
    }

    /// Asks for the next that is not as it was in the other chat, in the order of the agent, one
    /// after the other: what can be chosen of one can hang on another.
    pub(super) fn choose_again(&mut self) {
        let chosen = self.chosen_before().filter(|_| self.is_choosing_again());
        let chosen = chosen.map(<[_]>::to_vec);
        let running = self.running.as_mut();
        let Some((chosen, running)) = chosen.zip(running) else {
            return;
        };
        let Some(key) = running.key else {
            return;
        };
        let is_other = |session: &Session, it: &SessionOption| {
            let now = session.options().get(&it.id);
            now.is_none_or(|now| now.current != it.current)
        };
        let is_back = self.came_back.is_some();
        let session = running.sessions.get(key).filter(|it| it.was_made());
        if let Some(session) = session.filter(|_| self.begun.began.is_none()) {
            let others = chosen.iter().filter(|it| is_other(session, it));
            self.begun.began = Some(others.map(|it| it.id.clone()).collect());
        }
        for option in &chosen {
            let session = running.sessions.get(key);
            let Some(session) = session.filter(|it| it.was_made() && it.failure().is_none()) else {
                return;
            };
            if session.options().asked(&option.id).is_some() {
                return;
            }
            // The user may have chosen in the terminal that it asks more: only they take that back.
            let now = session.options().get(&option.id);
            if is_back && now.is_some_and(|now| !may_be_set_back(option, now)) {
                continue;
            }
            let tries = self.begun.tries.entry(option.id.clone()).or_default();
            if is_other(session, option) && *tries < TRIES {
                *tries += 1;
                if running
                    .sessions
                    .set_option(key, &option.id, &option.current)
                {
                    return;
                }
            }
        }
        let Some(session) = running.sessions.get(key).filter(|it| it.was_made()) else {
            return;
        };
        let others = chosen.iter().filter(|it| is_other(session, it));
        let others: Vec<_> = others.map(|it| it.id.clone()).collect();
        let began = self.begun.began.iter().flatten();
        let again = began.filter(|it| !others.contains(it));
        let again = again.filter_map(|it| session.options().get(it).cloned());
        self.begun.set_back = again.collect();
        self.begun.others = Some(others);
        // What is not as it was is said here.
        running.sessions.forget_option_news(key);
    }

    /// What is not as it was in the other chat, though the agent was asked for it: how it was there,
    /// and is here if there is such a thing.
    pub fn not_as_before(&self) -> Vec<(&SessionOption, Option<&SessionOption>)> {
        let chosen = self.chosen_before().filter(|_| !self.begun.is_used);
        let parts = chosen.zip(self.begun.others.as_ref());
        let Some(((chosen, others), options)) = parts.zip(self.options()) else {
            return Vec::new();
        };
        let was = chosen.iter().filter(|it| others.contains(&it.id));
        was.map(|was| (was, options.get(&was.id)))
            // The user chose it since.
            .filter(|(was, now)| now.is_none_or(|now| now.current != was.current))
            .collect()
    }

    /// What the agent began in another way than the other chat had it, and is as there again: the
    /// agent may have warned of it, and nothing else says that it is not so any more. With the entry
    /// that it is said over, the first that was sent here. Before there is one it is said after all
    /// that there is, however late the agent says something, and only of what is so still. Then it is
    /// of how that message was sent, and stays.
    pub fn set_back(&self) -> Option<(Vec<&SessionOption>, Option<usize>)> {
        let options = self.options()?;
        let is_so = |it: &&SessionOption| {
            let is_asked = options.asked(&it.id).is_some();
            let now = options.get(&it.id).filter(|_| !is_asked);
            self.begun.is_used || now.is_some_and(|now| now.current == it.current)
        };
        let all: Vec<_> = self.begun.set_back.iter().filter(is_so).collect();
        (!all.is_empty()).then_some((all, self.begun.first_sent))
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
        if self.begun.is_used {
            return;
        }
        let set_back = self
            .set_back()
            .map(|it| it.0.into_iter().cloned().collect());
        let entries = self.session().map(|it| it.conversation().entries());
        let is_sent = |it: &Entry| matches!(it.kind(), EntryKind::Message(it) if it.sent && it.kind == MessageKind::User);
        let first = entries.and_then(|it| it.iter().rposition(is_sent));
        // Before the first of all the agent said nothing that could be taken for how it is.
        self.begun.set_back = set_back.filter(|_| first != Some(0)).unwrap_or_default();
        (self.begun.is_used, self.begun.first_sent) = (true, first);
    }
}

impl AgentChat {
    /// Goes on from a message of another chat, of which this is the one with that number.
    pub fn start_edit(&mut self, mut it: ToEdit, nth: usize, cx: &mut Context<Self>) {
        it.edit.name.nth = Some(nth);
        let (payer, aim) = (it.edit.payer.clone(), Aim::Edit(Rc::new(it.edit)));
        match can_pay_again(&it.agent, payer.as_ref(), cx) {
            true => self.start_paid_by(it.agent, aim, payer.as_ref().map(|it| &*it.provider), cx),
            false => self.start(it.agent, aim, cx),
        }
        self.unsent = Some(it.written);
    }

    /// As if the agent had said something.
    #[cfg(test)]
    pub fn pretend_news(&mut self) {
        self.chat.as_mut().unwrap().react();
    }

    /// Has the agent say this of a session while nothing goes on.
    #[cfg(test)]
    pub fn have_said(&self, session: &str, update: &serde_json::Value) {
        let params = serde_json::json!({"sessionId": session, "update": update});
        let said = serde_json::json!({"method": "session/update", "params": params});
        let running = self.chat().unwrap().running.as_ref().unwrap();
        running.sessions.agent().request("_tell", said, |_| {});
    }
}
