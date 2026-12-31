//! The subagents of a chat: the sessions that its agent made under that of the chat, as the panel
//! lists them, and the one whose conversation is seen in the place of the chat's, to be read.
//!
//! What they are called and what is said of them are words of the agent's. How each goes is what
//! the agent said last, or what follows from what is known here, and the row says which.

use std::collections::{BTreeSet, HashMap};

use gpui::{Context, SharedString};
use xm_agents::{
    ActivityKind, Asked, Change, Child, Entry, MessageKind, Session, SessionKey, SessionMessage,
    Sessions, StopReason, Way,
};
use xm_icons::Icon;
use xm_unseen::as_it_looks;

use super::{AgentChat, Aim, Away, Chat, ChatState, Content, EntryKind, Problem};
use crate::agent_messages::said_words;
use crate::agent_plan::Progress;

/// How much is shown of a name, and of what is said of a subagent, in letters.
pub(crate) const NAME_LENGTH: usize = 80;
pub(crate) const FAILED: &str = "Failed";
pub(crate) const DESCRIPTION_LENGTH: usize = 300;
/// And of the name of the one that is read.
const WHOLE_LENGTH: usize = 200;
/// Among how many of the first entries of a subagent it is looked for what it was given to do.
const FIRST: usize = 10;
/// And of the last ones for what it was told last: they are looked at for each card that is drawn.
const LAST: usize = 2000;

/// The subagents of a chat.
#[derive(Default)]
pub(crate) struct Subagents {
    /// Each after the one that started it.
    rows: Vec<Subagent>,
    /// The one whose conversation is seen.
    open: Option<SessionKey>,
    /// How far the plan of the chat itself is.
    own_plan: Option<Progress>,
}

/// A subagent as it is listed.
pub(crate) struct Subagent {
    pub key: SessionKey,
    /// The session that started it.
    pub parent: SessionKey,
    /// How many of them are over it.
    pub depth: usize,
    /// In the words of the agent, on one line. Empty if there is nothing to read in them.
    text: SharedString,
    /// Which it is of those whose names read the same, in the order they came.
    nth: Option<usize>,
    pub description: Option<SharedString>,
    pub kind: ActivityKind,
    /// Whether it is of before the chat was opened again: nothing of it is still at work, unless
    /// the agent says so.
    is_history: bool,
    /// How it goes in a word, and why that is said.
    pub state: (&'static str, Icon),
    pub why: &'static str,
    plan: Option<Progress>,
}

/// What a session is called.
#[derive(Clone, PartialEq)]
pub(crate) struct Name {
    pub text: SharedString,
    /// Whether that is the agent's word.
    pub is_its: bool,
    /// Which it is of those that read the same.
    pub nth: Option<usize>,
}

/// Words of xmide's, and the session of the chat that they are of: what is over a message between
/// two of them, or says which one a tool call is about.
pub(crate) struct Heading {
    /// A subagent is said to be one: the agent can call it as the chat is called here, or the user.
    pub words: &'static str,
    /// If it is there: it can be opened then.
    pub other: Option<(SessionKey, Name)>,
    /// Whether the agent does not say what was told.
    pub is_empty: bool,
}

/// What is said here of a tool call beside what the agent said of it.
#[derive(Default)]
pub(crate) struct ToolNow {
    pub is_asked: bool,
    /// What is unfinished will stay so.
    pub is_given_up: bool,
    /// What the user answered.
    pub answer: Option<SharedString>,
}

impl Name {
    /// What xmide says where there is none.
    pub fn ours(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            is_its: false,
            nth: None,
        }
    }

    /// One of the agent's, or what is said if there is nothing to read in it.
    pub(super) fn of(text: SharedString, nth: Option<usize>) -> Self {
        let is_its = !text.is_empty();
        Self {
            text: match is_its {
                true => text,
                false => "Without a name".into(),
            },
            is_its,
            nth,
        }
    }
}

impl Subagent {
    fn of(key: SessionKey, session: &Session, depth: usize, is_stopped: bool) -> Option<Self> {
        let child = session.child()?;
        let text = said_words(child.title().unwrap_or_default(), NAME_LENGTH);
        let activity = session.activity();
        // It can say that it needs the user for as long as it goes on.
        let is_refused = (is_stopped || session.is_cancelling())
            && activity.kind == ActivityKind::Waiting
            && session.waiting() == 0;
        let kind = match is_refused {
            true => ActivityKind::Running,
            false => activity.kind,
        };
        let state = match (kind, session.last_answer()) {
            (ActivityKind::Waiting, _) => ("Needs you", Icon::TriangleAlert),
            (ActivityKind::Running, _) if session.is_cancelling() => ("Stopping", Icon::Square),
            (ActivityKind::Running, _) if is_refused => ("Refused", Icon::Square),
            (ActivityKind::Running, _) => ("Running", Icon::Play),
            (ActivityKind::Ended, _) => ("Ended", Icon::Square),
            (ActivityKind::Unknown, _) if child.is_history() => ("Earlier", Icon::History),
            (ActivityKind::Unknown, _) => ("Not known", Icon::Ellipsis),
            (ActivityKind::Idle, Some(Err(_))) => (FAILED, Icon::CircleX),
            (ActivityKind::Idle, Some(Ok(StopReason::EndTurn))) => ("Done", Icon::Check),
            (ActivityKind::Idle, Some(Ok(_))) => ("Stopped", Icon::Square),
            (ActivityKind::Idle, None) => ("Idle", Icon::Minus),
        };
        let why = match (kind, activity.is_said) {
            (ActivityKind::Running, _) if session.is_cancelling() => {
                "It was told to stop, and the agent has not said that it did."
            }
            _ if is_refused => "What it asks is refused until you write again.",
            (_, true) => "The agent says so.",
            (ActivityKind::Waiting, _) => "It asked for something.",
            (ActivityKind::Ended, _) => "The agent of the chat has ended.",
            _ if child.is_history() => "It is of before the chat was opened again.",
            _ => "The agent does not say what it does.",
        };
        Some(Self {
            key,
            parent: child.parent(),
            depth,
            text: match text.trim().is_empty() {
                true => SharedString::default(),
                false => text.into(),
            },
            nth: None,
            description: described(child.description().unwrap_or_default(), DESCRIPTION_LENGTH),
            kind,
            is_history: child.is_history(),
            state,
            why,
            plan: Progress::of(session),
        })
    }

    pub fn name(&self) -> Name {
        Name::of(self.text.clone(), self.nth)
    }

    pub fn is_at_work(&self) -> bool {
        matches!(self.kind, ActivityKind::Running | ActivityKind::Waiting)
    }

    /// Whether it may be at work, for all that is known.
    pub fn may_go_on(&self) -> bool {
        self.is_at_work() || self.kind == ActivityKind::Unknown && !self.is_history
    }
}

/// The start of what is said of a subagent, or was told to it, which can have many lines. `None` if
/// there is nothing to read in it.
fn described(text: &str, most: usize) -> Option<SharedString> {
    let start: String = text.chars().take(4 * most).collect();
    let start: Vec<_> = start.split_whitespace().collect();
    let shown = said_words(&start.join(" "), most);
    (!shown.is_empty()).then(|| shown.into())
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
        let is_stopped = sessions.is_stopped(key);
        let over = depth - usize::from(depth > 0);
        rows.extend(row.and_then(|it| Subagent::of(key, it, over, is_stopped)));
        let its = under.remove(&key).unwrap_or_default();
        next.extend(its.into_iter().rev().map(|it| (it, depth + 1)));
    }
    // By age, so that one that comes later leaves the numbers of the others as they are.
    let mut alike = HashMap::<String, Vec<usize>>::new();
    for (at, row) in rows.iter().enumerate() {
        alike.entry(as_it_looks(&row.text)).or_default().push(at);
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
        &self.subagents.rows
    }

    /// The one whose conversation is seen in the place of the chat's, while it is there.
    pub fn open_subagent(&self) -> Option<&Subagent> {
        let key = self.subagents.open?;
        self.subagents.rows.iter().find(|it| it.key == key)
    }

    /// The session whose conversation is seen.
    pub fn seen(&self) -> Option<&Session> {
        match self.open_subagent() {
            Some(it) => self.running.as_ref()?.sessions.get(it.key),
            None => self.session(),
        }
    }

    /// Its key.
    pub fn seen_key(&self) -> Option<SessionKey> {
        let own = self.running.as_ref()?.key;
        self.open_subagent().map(|it| it.key).or(own)
    }

    /// How the agent of the chat goes, as it is said of a subagent.
    pub fn own_state(&self) -> (&'static str, Icon) {
        let is_asked = self.asking().is_some_and(|it| it.waiting() > 0);
        let is_asked = is_asked || self.asked_outside().next().is_some();
        let answer = self.session().and_then(Session::last_answer);
        let has_failed = answer.is_some_and(Result::is_err);
        match self.state() {
            _ if matches!(self.away(), Some(Away::There | Away::Ending(_))) => {
                ("In a terminal", Icon::Terminal)
            }
            _ if matches!(self.away(), Some(Away::Opening)) => ("Starting", Icon::Ellipsis),
            ChatState::Over => ("Ended", Icon::Square),
            state if is_asked || state == ChatState::Asking => ("Needs you", Icon::TriangleAlert),
            ChatState::Working => ("Running", Icon::Play),
            ChatState::Stopping => ("Stopping", Icon::Square),
            // Until another prompt is sent.
            ChatState::Ready if has_failed => (FAILED, Icon::CircleX),
            // It went on after its answer, and does not say when it is done.
            ChatState::Ready if self.may_go_on() => ("Not known", Icon::Ellipsis),
            ChatState::Ready => ("Idle", Icon::Minus),
            // Its past chats are listed, or it is asked for them.
            ChatState::Starting if self.is_listing() && self.past_abilities().is_some() => {
                ("Idle", Icon::Minus)
            }
            ChatState::Asking | ChatState::Starting => ("Starting", Icon::Ellipsis),
        }
    }

    /// What tells the chat from another with the same agent, `most` letters of it: the title that
    /// the agent gives it or, until it does, what the user wrote first. Neither is in the words of
    /// xmide. Without both it is the name of the agent.
    pub fn own_name(&self, most: usize) -> Name {
        if self.is_listing() {
            return Name::ours("Past chats");
        }
        let title = self.session().and_then(|it| described(it.title()?, most));
        let title = title.or_else(|| match &self.aim {
            Aim::Open(past) => described(past.title()?, most),
            Aim::New | Aim::Past | Aim::Edit(_) => None,
        });
        let written = |it: &Entry| match it.kind() {
            EntryKind::Message(it) if it.kind == MessageKind::User => {
                it.content.iter().find_map(|it| match it {
                    Content::Text(text) => described(text, most),
                    _ => None,
                })
            }
            _ => None,
        };
        let entries = self.session().map(|it| it.conversation().entries());
        let first = || entries?.iter().take(FIRST).find_map(written);
        // What was said first in a copy was said in the other one.
        let is_copy = matches!(&self.aim, Aim::Edit(it) if it.is_copy());
        let title = title.or_else(|| first().filter(|_| !is_copy));
        let title = title.map(|it| Name::of(it, None));
        self.name_of_edit(title.as_ref())
            .or(title)
            .unwrap_or_else(|| Name::ours(self.name.clone()))
    }

    /// What a subagent was given to do, `most` letters of it: what is said of it or, without that,
    /// what it was told first by the one that started it. And what it was told last, if that is
    /// another thing.
    pub fn given(&self, it: &Subagent, most: usize) -> [Option<SharedString>; 2] {
        let sessions = self.running.as_ref().map(|it| &it.sessions);
        let Some((sessions, session)) = sessions.and_then(|all| Some((all, all.get(it.key)?)))
        else {
            return [None, None];
        };
        let told = |entry: &Entry| match entry.kind() {
            EntryKind::SessionMessage(said)
                if sessions.way_of(it.key, said) == Way::From(Some(it.parent)) =>
            {
                said.content.iter().find_map(|it| match it {
                    Content::Text(text) => described(text, most),
                    _ => None,
                })
            }
            _ => None,
        };
        let entries = session.conversation().entries();
        let description = session.child().and_then(Child::description);
        let first = description.and_then(|it| described(it, most));
        let first = first.or_else(|| entries.iter().take(FIRST).find_map(told));
        let last = entries.iter().rev().take(LAST).find_map(told);
        match first {
            Some(first) => [Some(first.clone()), last.filter(|it| *it != first)],
            None => [last, None],
        }
    }

    /// The name of a subagent, more of it than fits in a row.
    pub fn longer_name(&self, it: &Subagent) -> Name {
        let mut name = it.name();
        let session = self
            .running
            .as_ref()
            .and_then(|all| all.sessions.get(it.key));
        let title = session.and_then(|it| it.child()?.title());
        if let Some(title) = title.filter(|_| name.is_its) {
            name.text = said_words(title, WHOLE_LENGTH).into();
        }
        name
    }

    /// The name of the one that is read.
    pub fn whole_name(&self) -> Option<Name> {
        self.open_subagent().map(|it| self.longer_name(it))
    }

    /// Whether the agent goes on in what is seen.
    pub fn is_seen_going(&self) -> bool {
        match self.open_subagent() {
            Some(it) => it.kind == ActivityKind::Running,
            None => self.state() == ChatState::Working,
        }
    }

    /// Whether what is unfinished in what is seen will stay so, until it is told something else.
    pub fn is_seen_left(&self) -> bool {
        self.is_left(self.open_subagent())
    }

    /// The same of a subagent, or of the chat itself.
    fn is_left(&self, it: Option<&Subagent>) -> bool {
        match it {
            Some(it) => !it.may_go_on(),
            None => match self.state() {
                // Nobody goes on then, whatever was known before.
                ChatState::Over => true,
                ChatState::Ready => !self.may_go_on() && !self.may_subagents_go_on(),
                _ => false,
            },
        }
    }

    /// How far the plan of a subagent is, or that of the chat itself, as it was when that changed
    /// last. `None` if there is none of the last turn, or if what comes is not kept any more: it
    /// would stay as it is while the agent goes on.
    pub fn plan_of(&self, it: Option<&Subagent>) -> Option<String> {
        let plan = it.map_or(self.subagents.own_plan, |it| it.plan)?;
        (!self.is_full_in(it)).then(|| plan.in_words(self.is_left(it)))
    }

    /// Whether there is no room for more in a subagent, or in the chat itself.
    pub fn is_full_in(&self, it: Option<&Subagent>) -> bool {
        let sessions = self.running.as_ref().map(|it| &it.sessions);
        match it {
            Some(it) => sessions
                .and_then(|all| all.get(it.key))
                .is_some_and(|it| it.conversation().is_full()),
            None => self.is_full(),
        }
    }

    /// The same of the plan that an entry is: one of a turn before stays as it was left.
    pub fn is_plan_left(&self, entry: usize) -> bool {
        let last = self.seen().and_then(|it| it.conversation().plan_of_turn());
        last.is_none_or(|it| it.0 != entry) || self.is_seen_left()
    }

    /// The same of a compaction that goes on in what is seen. That a subagent is over is not told
    /// to its conversation, which knows it of the chat (`leave_compactions`).
    pub fn is_compaction_left(&self) -> bool {
        self.open_subagent().is_some() && self.is_seen_left()
    }

    pub fn seen_tool(&self, entry: usize) -> ToolNow {
        let answer = self
            .seen_key()
            .and_then(|key| self.answers.get(&(key, entry)));
        let answer = answer.map(|it| it.name.clone());
        let Some(open) = self.open_subagent() else {
            return ToolNow {
                is_asked: self.asked().iter().any(|it| it.entry == entry),
                is_given_up: self.is_given_up(entry),
                answer,
            };
        };
        let asked = self.seen().map_or(&[][..], Session::permissions);
        let last = self.seen().and_then(Session::last_answer);
        let is_cut_off = matches!(last, Some(Err(_) | Ok(StopReason::Cancelled)));
        ToolNow {
            is_asked: asked.iter().any(|it| it.entry == entry),
            // Nobody said that it was cancelled.
            is_given_up: open.kind == ActivityKind::Ended || is_cut_off && !open.is_at_work(),
            answer,
        }
    }

    /// What is over a message between sessions, of the conversation that is seen. Which session it
    /// is can be known later than the message.
    pub fn heading(&self, message: &SessionMessage) -> Option<Heading> {
        let running = self.running.as_ref()?;
        let key = self.open_subagent().map(|it| it.key).or(running.key)?;
        let (words, key) = match running.sessions.way_of(key, message) {
            Way::To(it) => (
                ["To the agent in", "To the subagent", "To another session"],
                it,
            ),
            Way::From(it) => (
                [
                    "From the agent in",
                    "From the subagent",
                    "From another session",
                ],
                it,
            ),
            Way::Unknown => (["Between two sessions"; 3], None),
        };
        let mut heading = self.heading_of(words, key);
        let is_blank = |it: &Content| matches!(it, Content::Text(text) if text.trim().is_empty());
        heading.is_empty = message.content.iter().all(is_blank);
        Some(heading)
    }

    /// The session that the agent calls `id`.
    pub fn linked(&self, id: &str) -> Heading {
        let words = [
            "About",
            "About the subagent",
            "About a session that is not here",
        ];
        let running = self.running.as_ref();
        let key = running.and_then(|it| it.sessions.linked(it.key?, id));
        self.heading_of(words, key)
    }

    /// With the words for the chat itself, for a subagent, and for one that is not there, or not
    /// any more.
    fn heading_of(&self, words: [&'static str; 3], key: Option<SessionKey>) -> Heading {
        let own = self.running.as_ref().and_then(|it| it.key);
        let is_there = |key| self.subagents.rows.iter().any(|it| it.key == key);
        let (words, key) = match key {
            Some(key) if Some(key) == own => (words[0], Some(key)),
            Some(key) if is_there(key) => (words[1], Some(key)),
            _ => (words[2], None),
        };
        Heading {
            words,
            other: key.map(|it| (it, self.name_of(it))),
            is_empty: false,
        }
    }

    /// What a session of the chat is called.
    pub fn name_of(&self, key: SessionKey) -> Name {
        let mut rows = self.subagents.rows.iter();
        let row = rows.find(|it| it.key == key);
        let of_chat = || Name {
            text: "the chat".into(),
            is_its: false,
            nth: None,
        };
        row.map_or_else(of_chat, Subagent::name)
    }

    /// What there is to know of the one that is read.
    pub fn subagent_problem(&self) -> Option<Problem> {
        let session = self.open_subagent().and_then(|_| self.seen())?;
        if self.state() == ChatState::Over {
            let text = format!("{} is over. The chat says why.", self.name);
            return Some(text.into());
        }
        if session.conversation().is_full() {
            let full =
                "This subagent is full: what comes is not kept, and what it asks is refused.";
            return Some(full.to_owned().into());
        }
        if let Some(Err(error)) = session.last_answer() {
            return Some(Problem::said("It failed.".into(), &error.to_string()));
        }
        let is_whole = !session.child()?.was_let_go();
        (!is_whole).then(|| {
            let start = "The start is missing: it was let go to make room for other subagents.";
            start.to_owned().into()
        })
    }

    /// Whether one works or waits, also when the prompt was answered.
    pub fn has_subagents_at_work(&self) -> bool {
        self.subagents.rows.iter().any(Subagent::is_at_work)
    }

    /// How many letters they have written.
    #[cfg(test)]
    pub fn length_of_subagents(&self) -> usize {
        let sessions = &self.running.as_ref().unwrap().sessions;
        let keys = self.subagents.rows.iter().map(|it| it.key);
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

    /// The subagents that ask the user something. Who trusts no more, or stops them, is asked
    /// nothing.
    pub(super) fn asking_subagents(&self) -> impl Iterator<Item = &Session> {
        self.subagents_asking().map(|(_, it)| it)
    }

    fn subagents_asking(&self) -> impl Iterator<Item = (SessionKey, &Session)> {
        let running = self.running.iter();
        let rows = self.subagents.rows.iter();
        let asking = rows.filter(|it| it.kind == ActivityKind::Waiting);
        running.flat_map(move |running| {
            let session = |it: &Subagent| Some((it.key, running.sessions.get(it.key)?));
            asking.clone().filter_map(session)
        })
    }

    /// The subagent that asks, of which this is so.
    pub(super) fn subagent_that(
        &self,
        is_it: impl Fn(&Session) -> bool,
    ) -> Option<(SessionKey, &Session)> {
        self.subagents_asking().find(|(_, it)| is_it(it))
    }

    /// The subagent that asks this. `None` if the agent of the chat does.
    pub fn asker(&self, asked: Asked<'_>) -> Option<(SessionKey, &Session)> {
        self.subagent_that(|it| match asked {
            Asked::Permission(asked) => it.permissions().iter().any(|it| it.id == asked.id),
            Asked::Elicitation(asked) => it.elicitations().iter().any(|it| it.id == asked.id),
            Asked::Tool(asked) => {
                let id = asked.request().id;
                it.tool_questions().any(|it| it.request().id == id)
            }
        })
    }

    /// What says whose a question is, for one of a subagent.
    pub fn asked_by(&self, key: SessionKey) -> Heading {
        let words = [
            "Asked in the chat, by",
            "Asked by the subagent",
            "Asked by a session that is not here",
        ];
        self.heading_of(words, Some(key))
    }

    /// Whether a subagent may be at work, also one of which nothing is known.
    pub fn may_subagents_go_on(&self) -> bool {
        self.leaves_out_subagents() || self.subagents.rows.iter().any(Subagent::may_go_on)
    }

    /// Whether the agent of the chat may be at work though its prompt was answered.
    pub fn may_go_on(&self) -> bool {
        self.session().is_some_and(Session::may_go_on)
    }

    /// Whether the one that is read can be told to stop by itself, and is not about to.
    pub fn can_stop_read(&self) -> bool {
        let open = self.open_subagent();
        open.is_some_and(|it| self.can_stop_subagent(it))
    }

    pub fn can_stop_subagent(&self, it: &Subagent) -> bool {
        let running = self.running.as_ref().filter(|_| it.may_go_on());
        let session = running.and_then(|running| running.sessions.get(it.key));
        session.is_some_and(|it| it.can_stop() && !it.is_cancelling())
    }

    /// Whether it may be at work and has no Stop, as its agent does not say that it can be stopped.
    pub fn is_never_stopped_alone(&self, it: &Subagent) -> bool {
        let running = self.running.as_ref().filter(|_| it.may_go_on());
        let session = running.and_then(|running| running.sessions.get(it.key));
        session.is_some_and(|it| !it.can_stop())
    }

    /// Whether Stop is there for the agent of the chat, with all under it: also when the prompt was
    /// answered, for as long as something may go on.
    pub fn can_stop(&self) -> bool {
        match self.state() {
            ChatState::Working => true,
            ChatState::Ready => self.may_subagents_go_on() || self.may_go_on(),
            _ => false,
        }
    }

    /// What Stop does with a subagent or, without one, with the chat, and with those under it, as far
    /// as that is known. `None` if the subagent is gone.
    pub fn stop_in_words(&self, key: Option<SessionKey>) -> Option<String> {
        let rows = &self.subagents.rows;
        let (who, under) = match key {
            None => ("chat", &rows[..]),
            Some(key) => {
                let at = rows.iter().position(|it| it.key == key)?;
                let under = &rows[at + 1..];
                let end = under.iter().position(|it| it.depth <= rows[at].depth);
                ("subagent", &under[..end.unwrap_or(under.len())])
            }
        };
        self.running.as_ref()?;
        let (all, told) = self.going_among(under);
        let rest = match (all, all - told) {
            (0, _) => String::new(),
            (1, 0) => " 1 under it may be at work, and is told to stop too.".into(),
            (_, 0) => format!(" {all} under it may be at work, and are told to stop too."),
            (1, _) => {
                " 1 under it may be at work: it cannot be told to stop, and may go on.".into()
            }
            (_, _) if told == 0 => format!(
                " {all} under it may be at work: they cannot be told to stop, and may go on."
            ),
            (_, others) => format!(
                " {all} under it may be at work: {told} can be told to stop too, and {others} may \
                 go on."
            ),
        };
        let more = match key.is_none() && self.leaves_out_subagents() {
            true => " So may others, which are not shown.",
            false => "",
        };
        Some(format!("Stop this {who}.{rest}{more}"))
    }

    /// How many of these may be at work, and how many of those can be told to stop.
    fn going_among(&self, rows: &[Subagent]) -> (usize, usize) {
        let sessions = self.running.as_ref().map(|it| &it.sessions);
        let session = |it: &Subagent| sessions?.get(it.key);
        let going = rows.iter().filter(|it| it.may_go_on());
        let told = going.clone();
        let told = told.filter(|it| session(it).is_some_and(Session::can_stop));
        (going.count(), told.count())
    }

    /// What Stop All does with these chats, as far as that is known. `None` if there is none.
    pub(crate) fn stop_all_in_words(chats: &[&Self]) -> Option<String> {
        let count = |count: usize, one: &str| match count {
            1 => format!("1 {one}"),
            _ => format!("{count} {one}s"),
        };
        let going = chats.iter().map(|it| it.going_among(&it.subagents.rows));
        let (all, told) = going.reduce(|one, other| (one.0 + other.0, one.1 + other.1))?;
        let mut text = format!("Stop {}", count(chats.len(), "chat"));
        if told > 0 {
            text += &format!(" and {}", count(told, "subagent"));
        }
        text.push('.');
        if all > told {
            let who = if told > 0 { "other" } else { "subagent" };
            let others = count(all - told, who);
            text += &format!(" {others} cannot be told to stop, and may go on.");
        }
        if chats.iter().any(|it| it.leaves_out_subagents()) {
            text += " Some subagents are not shown, and may go on.";
        }
        Some(text)
    }

    /// What is said once the agent was told to stop, and did: not more than is known of its
    /// subagents.
    pub(super) fn stopped(&self) -> String {
        let going = self.subagents.rows.iter().filter(|it| it.may_go_on());
        let (who, asks) = match going.count() {
            _ if self.leaves_out_subagents() => ("Some subagents".into(), "they ask"),
            0 => return "Stopped.".into(),
            1 => ("1 subagent".into(), "it asks"),
            many => (format!("{many} subagents"), "they ask"),
        };
        // The agent can also stop by itself.
        let rest = match self.session().is_some_and(Session::was_stopped) {
            true => format!(" What {asks} is refused until you write again."),
            false => String::new(),
        };
        format!("Stopped. {who} may still be at work.{rest}")
    }

    /// Whether there are more than those that are listed.
    pub fn leaves_out_subagents(&self) -> bool {
        self.session().is_some_and(Session::leaves_out_children)
    }

    /// How many more had nothing to do, and were let go to make room for others.
    pub fn subagents_let_go(&self) -> usize {
        self.session().map_or(0, Session::children_let_go)
    }

    /// Whether this entry is what a subagent was told, which is seen on its card.
    fn is_told(&self, key: SessionKey, entry: usize) -> bool {
        matches!(self.kind(key, entry), Some(EntryKind::SessionMessage(_)))
    }

    fn kind(&self, key: SessionKey, entry: usize) -> Option<&EntryKind> {
        let session = self.running.as_ref()?.sessions.get(key)?;
        Some(session.conversation().entries().get(entry)?.kind())
    }

    /// Looks again how far the plan of a session is. Whether that is said in other words now.
    fn look_at_plan(&mut self, key: SessionKey) -> bool {
        let Some(running) = &self.running else {
            return false;
        };
        let plan = running.sessions.get(key).and_then(Progress::of);
        let Subagents { rows, own_plan, .. } = &mut self.subagents;
        let kept = match rows.iter_mut().find(|it| it.key == key) {
            Some(it) => &mut it.plan,
            None if running.key == Some(key) => own_plan,
            None => return false,
        };
        std::mem::replace(kept, plan) != plan
    }

    /// Takes in that these are others. Whether something that is seen is: nothing is drawn again for
    /// each letter that is written in a conversation that is not.
    pub(super) fn take_changes(&mut self, changes: &BTreeSet<Change>) -> bool {
        let own = self.running.as_ref().and_then(|it| it.key);
        for change in changes {
            if let Change::Entry(key, entry) = change {
                self.check_answer(*key, *entry);
            }
        }
        if let (Some(running), Some(own)) = (&self.running, own)
            && changes.iter().any(|it| matches!(it, Change::Session(_)))
        {
            self.subagents.rows = rows_under(&running.sessions, own);
            // A turn that begins has no plan yet.
            self.look_at_plan(own);
        }
        let mut is_plan_other = false;
        for change in changes {
            if let Change::Entry(key, entry) = change
                && matches!(self.kind(*key, *entry), Some(EntryKind::Plan(_)))
            {
                is_plan_other |= self.look_at_plan(*key);
            }
        }
        let are_edited_other = self.follow_edited(changes);
        self.follow_given(changes);
        self.take_past(changes);
        let seen = self.seen_key();
        let is_seen = |it: &Change| match it {
            Change::Entry(key, at) if Some(*key) != seen => self.is_told(*key, *at),
            _ => true,
        };
        is_plan_other || are_edited_other || changes.iter().any(is_seen)
    }
}

impl AgentChat {
    /// Tells the agent to stop a session of the chat, with those under it.
    pub(super) fn stop_session(&mut self, key: SessionKey, cx: &mut Context<Self>) {
        if let Some(chat) = &mut self.chat
            && let Some(running) = &mut chat.running
        {
            running.sessions.cancel_with_children(key);
            chat.deeds.forget_yeses();
            // With the chat itself ends all, also what was for a subagent that is not known to be
            // under it.
            let ended = running.sessions.descendants(key);
            let is_whole = running.key == Some(key);
            chat.deeds
                .end_for(|it| is_whole || *it == key || ended.contains(it));
            self.refresh(cx);
        }
    }

    /// Takes in at once what an answer or Stop changed, before the agent says anything.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = &mut self.chat
            && let Some(running) = &mut chat.running
        {
            let changes = running.sessions.take_changes();
            chat.take_changes(&changes);
            self.look_at_edited(cx);
            cx.notify();
        }
    }

    /// Tells the agent to stop the subagent that is read, with those under it.
    pub fn stop_read(&mut self, cx: &mut Context<Self>) {
        let chat = self.chat.as_ref();
        let read = chat.and_then(|it| Some((it.number, it.open_subagent()?.key)));
        if let Some((number, key)) = read {
            self.stop_of(number, Some(key), cx);
        }
    }

    /// Tells the agent to stop a subagent of the chat with this number or, without one, the chat
    /// itself, with those under it, if that can be now.
    pub fn stop_of(&mut self, number: u64, key: Option<SessionKey>, cx: &mut Context<Self>) {
        let Some(chat) = self.chat_mut(number) else {
            return;
        };
        let mut rows = chat.subagents.rows.iter();
        match key {
            None if chat.can_stop() => self.stop(cx),
            Some(key) if rows.any(|it| it.key == key && chat.can_stop_subagent(it)) => {
                self.stop_session(key, cx);
            }
            _ => {}
        }
    }

    /// Has the conversation of a subagent seen in the place of the chat's, or without one that of
    /// the chat again.
    pub fn open_subagent(&mut self, key: Option<SessionKey>, cx: &mut Context<Self>) {
        if let Some(chat) = &mut self.chat {
            chat.subagents.open = key;
            // What is read does not make room for others.
            if let Some(running) = &mut chat.running {
                running.sessions.keep(key);
            }
            chat.count_edited();
            cx.notify();
        }
    }

    /// As when an entry of the chat's own session, or of the first subagent, is another.
    #[cfg(test)]
    pub fn hear_entry(&mut self, is_own: bool, entry: usize, cx: &mut Context<Self>) {
        let chat = self.chat.as_mut().unwrap();
        let own = chat.running.as_ref().and_then(|it| it.key).unwrap();
        let key = if is_own {
            own
        } else {
            chat.subagents.rows[0].key
        };
        if chat.take_changes(&BTreeSet::from([Change::Entry(key, entry)])) {
            cx.notify();
        }
    }

    /// As when they are not kept any more.
    #[cfg(test)]
    pub fn let_go_of_subagents(&mut self, cx: &mut Context<Self>) {
        self.chat.as_mut().unwrap().subagents.rows.clear();
        cx.notify();
    }
}
