//! The subagents of a chat: the sessions that its agent made under that of the chat, as the panel
//! lists them.
//!
//! What they are called and what is said of them are words of the agent's. How each goes is what
//! the agent said last, or what follows from what is known here, and the row says which.

use std::collections::{BTreeSet, HashMap};

use gpui::SharedString;
use xm_agents::{ActivityKind, Change, Session, SessionKey, Sessions, StopReason};
use xm_icons::Icon;

use super::Chat;
#[cfg(test)]
use super::{Content, EntryKind};
use crate::agent_messages::words;

/// How much is shown of a name, and of what is said of a subagent, in letters.
const NAME_LENGTH: usize = 80;
const DESCRIPTION_LENGTH: usize = 300;

/// A subagent as it is listed.
pub(crate) struct Subagent {
    pub key: SessionKey,
    /// How many of them are over it.
    pub depth: usize,
    /// In the words of the agent, on one line. Empty if there is nothing to read in them.
    text: SharedString,
    /// Which it is of those whose names read the same, in the order they came.
    nth: Option<usize>,
    pub description: Option<SharedString>,
    pub kind: ActivityKind,
    /// How it goes in a word, and why that is said.
    pub state: (&'static str, Icon),
    pub why: &'static str,
}

/// What a session is called.
#[derive(Clone)]
pub(crate) struct Name {
    pub text: SharedString,
    /// Whether that is the agent's word.
    pub is_its: bool,
    /// Which it is of those that read the same.
    pub nth: Option<usize>,
}

impl Subagent {
    fn of(key: SessionKey, session: &Session, depth: usize) -> Option<Self> {
        let child = session.child()?;
        let its = |text: Option<&str>, most| {
            let shown = words(text.unwrap_or_default(), most);
            Some(SharedString::from(shown)).filter(|it| !it.trim().is_empty())
        };
        let activity = session.activity();
        let state = match (activity.kind, session.last_answer()) {
            (ActivityKind::Waiting, _) => ("Needs you", Icon::TriangleAlert),
            (ActivityKind::Running, _) => ("Running", Icon::Play),
            (ActivityKind::Ended, _) => ("Ended", Icon::Square),
            (ActivityKind::Unknown, _) => ("Not known", Icon::Ellipsis),
            (ActivityKind::Idle, Some(Err(_))) => ("Failed", Icon::CircleX),
            (ActivityKind::Idle, Some(Ok(StopReason::EndTurn))) => ("Done", Icon::Check),
            (ActivityKind::Idle, Some(Ok(_))) => ("Stopped", Icon::Square),
            (ActivityKind::Idle, None) => ("Idle", Icon::Minus),
        };
        let why = match (activity.kind, activity.is_said) {
            (_, true) => "The agent says so.",
            (ActivityKind::Waiting, _) => "It asked for something.",
            (ActivityKind::Ended, _) => "The agent of the chat has ended.",
            _ => "The agent does not say what it does.",
        };
        Some(Self {
            key,
            depth,
            text: its(child.title(), NAME_LENGTH).unwrap_or_default(),
            nth: None,
            description: its(child.description(), DESCRIPTION_LENGTH),
            kind: activity.kind,
            state,
            why,
        })
    }

    pub fn name(&self) -> Name {
        let is_its = !self.text.is_empty();
        Name {
            text: match is_its {
                true => self.text.clone(),
                false => "Without a name".into(),
            },
            is_its,
            nth: self.nth,
        }
    }

    pub fn is_at_work(&self) -> bool {
        matches!(self.kind, ActivityKind::Running | ActivityKind::Waiting)
    }
}

/// Those under `root`, each followed by its own.
fn rows_under(sessions: &Sessions, root: SessionKey) -> Vec<Subagent> {
    let mut under = HashMap::<SessionKey, Vec<SessionKey>>::new();
    for key in sessions.descendants(root) {
        if let Some(child) = sessions.get(key).and_then(Session::child) {
            under.entry(child.parent()).or_default().push(key);
        }
    }
    let (mut rows, mut next) = (Vec::new(), vec![(root, 0)]);
    while let Some((key, depth)) = next.pop() {
        // Not the root, which is no child.
        let row = sessions.get(key);
        rows.extend(row.and_then(|it| Subagent::of(key, it, depth - usize::from(depth > 0))));
        let its = under.remove(&key).unwrap_or_default();
        next.extend(its.into_iter().rev().map(|it| (it, depth + 1)));
    }
    // By age, so that one that comes later leaves the numbers of the others as they are.
    let mut alike = HashMap::<SharedString, Vec<usize>>::new();
    for (at, row) in rows.iter().enumerate() {
        alike.entry(row.text.clone()).or_default().push(at);
    }
    for mut its in alike.into_values().filter(|it| it.len() > 1) {
        its.sort_unstable_by_key(|it| rows[*it].key);
        for (nth, at) in its.into_iter().enumerate() {
            rows[at].nth = Some(nth + 1);
        }
    }
    rows
}

impl Chat {
    /// All of its subagents, each after the one that started it.
    pub fn subagents(&self) -> &[Subagent] {
        &self.subagents
    }

    /// Whether one works or waits, also when the prompt was answered.
    pub fn has_subagents_at_work(&self) -> bool {
        self.subagents.iter().any(Subagent::is_at_work)
    }

    /// How many letters they have written.
    #[cfg(test)]
    pub fn length_of_subagents(&self) -> usize {
        let sessions = &self.running.as_ref().unwrap().sessions;
        let keys = self.subagents.iter().map(|it| it.key);
        let entries = keys.flat_map(|it| sessions.get(it).unwrap().conversation().entries());
        let texts = entries.flat_map(|it| match it.kind() {
            EntryKind::Message(message) => &message.content[..],
            _ => &[],
        });
        let length = |it: &Content| match it {
            Content::Text(text) => text.len(),
            _ => 0,
        };
        texts.map(length).sum()
    }

    /// Whether there are more than those that are listed.
    pub fn leaves_out_subagents(&self) -> bool {
        self.session().is_some_and(Session::leaves_out_children)
    }

    /// Takes in that these are others. Whether something that is seen is: nothing is drawn again for
    /// each letter that a subagent writes.
    pub(super) fn take_changes(&mut self, changes: &BTreeSet<Change>) -> bool {
        let own = self.running.as_ref().and_then(|it| it.key);
        for change in changes {
            if let Change::Entry(key, entry) = change
                && Some(*key) == own
            {
                self.check_answer(*entry);
            }
        }
        if let (Some(running), Some(own)) = (&self.running, own)
            && changes.iter().any(|it| matches!(it, Change::Session(_)))
        {
            self.subagents = rows_under(&running.sessions, own);
        }
        let is_seen = |it: &Change| !matches!(it, Change::Entry(key, _) if Some(*key) != own);
        changes.iter().any(is_seen)
    }
}
