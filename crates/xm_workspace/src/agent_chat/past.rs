//! The chats of before that the agent of a chat keeps: listed, and one of them opened again.
//!
//! The list is the agent's, which has to run to be asked. So it is a chat like any other, whose
//! agent is asked for the list ([`Aim::Past`]) in place of a new session, and which becomes the one
//! that is opened. No other chat gives way to it: the list is only there where no chat is.
//!
//! The folder that the agent is told is the one the user trusted, and that is looked at again
//! before each part of the list and before one is opened. What was found is of this agent's
//! process, and goes with its chat.
//!
//! What is made, renamed or deleted elsewhere is not in it, and no agent says so. So it is asked for
//! again when the user comes back to it ([`AgentChat::look_again`]), and what is there stays until
//! then.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Context, Entity, EntityId, Global, SharedString, WeakEntity};
use serde_json::Value;
use xm_agents::{
    Change, Failure, Given, PastAbilities, PastSession, PastSessions, PastWork, Session,
    SessionKey, UserServer,
};
use xm_ssh::QuestionKind;
use xm_unseen::as_it_looks;

use super::children::NAME_LENGTH;
use super::edit::Edit;
use super::{AgentChat, Chat, InTerminal, LATE, Name, Problem, Running};
use crate::agent_messages::said_words;
use crate::agent_terminal::tell;
use crate::agents::shown_name;
use crate::shown_folder::ShownFolder;
use crate::ssh_question::{AskedBy, Words, ask_in};
use crate::{AgentKey, Agents, NotificationLevel, Workspace};

/// How long the list is not asked for again after it was: who goes through the chats comes by often.
const PAUSE: Duration = Duration::from_secs(1);
/// The word for what an agent was asked, if it ended before it answered.
const UNKNOWN: &str = "Not known";
/// As much as is read of a name, in letters: the question cuts it, and has it whole beside the
/// pointer.
pub(super) const NAME_IN_QUESTION: usize = 1000;

/// What the agent of a chat is asked for once it is ready.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Aim {
    New,
    /// The chats it keeps, to choose one.
    Past,
    /// The one that was chosen.
    Open(PastSession),
    /// To go on from a message of another chat.
    Edit(Rc<Edit>),
}

/// A chat of before, as it is listed.
pub(crate) struct PastRow {
    pub past: PastSession,
    pub name: Name,
}

/// The chats of all windows: each has an agent process of its own, which knows nothing of the
/// others.
#[derive(Default)]
struct AllChats(Vec<WeakEntity<AgentChat>>);

impl Global for AllChats {}

/// Why one that an agent keeps cannot be opened, renamed or deleted now: in a word, for its row, and
/// whole.
type InUse = [&'static str; 2];

const OPEN: InUse = [
    "Open",
    "It is open in another window: go on there, or leave it there first.",
];
const OPEN_ALIKE: InUse = [
    "Open",
    "It is open in a chat with a copy of this agent, or with the one that this was copied from: \
     leave it there first.",
];
const OPEN_HERE: InUse = [
    "Open here",
    "It is open in this window: choosing it goes there. To rename or delete it, leave it there first.",
];
const ENDING: InUse = [
    "Closing",
    "An agent that used it is still ending. It can be used in a moment.",
];
const CHANGING: InUse = ["Busy", "It is being renamed or deleted from another chat."];
const IN_TERMINAL: InUse = [
    "In a terminal",
    "It is open in a terminal tab: choosing it goes there. It can be used here once that is closed or \
     its program has ended.",
];

/// The title in one line: it is often what the user wrote first. Empty if there is none.
pub(crate) fn title_of(past: &PastSession, most: usize) -> SharedString {
    let all: Vec<_> = past
        .title()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    said_words(&all.join(" "), most).into()
}

/// As the agent orders them. Those that read the same have a number.
fn rows_of(found: &[PastSession]) -> Vec<PastRow> {
    let texts: Vec<_> = found.iter().map(|it| title_of(it, NAME_LENGTH)).collect();
    let mut alike = HashMap::<String, (usize, usize)>::new();
    texts
        .iter()
        .for_each(|it| alike.entry(as_it_looks(it)).or_default().0 += 1);
    let rows = found.iter().zip(&texts).map(|(past, text)| {
        let (count, nth) = alike.get_mut(&as_it_looks(text)).expect("it was counted");
        *nth += 1;
        PastRow {
            past: past.clone(),
            name: Name::of(text.clone(), (*count > 1).then_some(*nth)),
        }
    });
    rows.collect()
}

impl Running {
    /// What this agent does with one that it keeps, or still may.
    fn uses(&self, past: &PastSession) -> Option<InUse> {
        let work = self.sessions.past().work(past);
        match work.is_some_and(PastWork::is_going) {
            _ if self.has_exited => None,
            _ if self.sessions.holds(past) => Some(OPEN),
            is_changing => is_changing.then_some(CHANGING),
        }
    }

    /// Asks the agent for what the chat is for, with the tools that it is lent now and these
    /// `servers` of the user, and `meta` beside them. Gives back its session, if there is one now.
    pub(super) fn ask_for(
        &mut self,
        aim: &Aim,
        folder: &Path,
        servers: Vec<UserServer>,
        meta: Value,
        cx: &mut App,
    ) -> Option<SessionKey> {
        let tools = Workspace::agent_tool_sets(&self.agent, cx);
        let given = Given {
            tools,
            servers,
            meta,
        };
        match aim {
            Aim::New => Some(self.sessions.create_with_tools(folder, given)),
            Aim::Edit(it) => match it.point() {
                Some(point) => self.sessions.fork(point, folder, given),
                None => Some(self.sessions.create_with_tools(folder, given)),
            },
            Aim::Open(past) => self.sessions.open_past(past, given),
            Aim::Past => {
                // The next part, or from the start if there is nothing yet. A second click may
                // come here once the first has what it asked for: the list stays then.
                let past = self.sessions.past();
                let has_none = past.folder().is_none() || past.failure().is_some();
                self.listed_at = Some(cx.background_executor().now());
                let is_again = std::mem::take(&mut self.looks_again);
                if is_again {
                    self.sessions.list_past_again();
                } else if !self.sessions.list_more_past() && has_none {
                    self.sessions.list_past(folder);
                }
                None
            }
        }
    }
}

impl Chat {
    /// Whether it is this one. Also before the agent is asked to open it: while the folder is looked
    /// at, or its key is waited for, which can take minutes and is before there is an agent.
    fn has_open(&self, past: &PastSession) -> bool {
        let is_next = matches!(&self.aim, Aim::Open(its) if its.is(past));
        match &self.running {
            Some(it) => {
                is_next && it.key.is_none() && !it.has_exited || it.uses(past) == Some(OPEN)
            }
            None => is_next && self.problem.is_none(),
        }
    }

    /// Whether the chats of before are listed, or are about to be, in the place of a conversation.
    pub fn is_listing(&self) -> bool {
        let has_session = self.running.as_ref().is_some_and(|it| it.key.is_some());
        self.aim == Aim::Past && !has_session && self.problem.is_none()
    }

    /// Whether this is a chat of before, or was to be one; or a copy of one.
    pub fn is_of_before(&self) -> bool {
        match &self.aim {
            Aim::New => false,
            Aim::Edit(it) => it.is_copy(),
            Aim::Past | Aim::Open(_) => true,
        }
    }

    pub fn past(&self) -> Option<&PastSessions> {
        Some(self.running.as_ref()?.sessions.past())
    }

    /// `None` until the agent is ready.
    pub fn past_abilities(&self) -> Option<PastAbilities> {
        self.running.as_ref()?.sessions.past_abilities()
    }

    pub fn past_rows(&self) -> &[PastRow] {
        &self.past_rows
    }

    /// Whether the agent is to answer something before the chat can go on.
    pub(super) fn is_waited_for(&self) -> bool {
        let (Some(can), Some(past)) = (self.past_abilities(), self.past()) else {
            return true;
        };
        let is_asked = past.is_asking() || past.is_looking_again();
        !self.is_listing() || is_asked || can.list && past.folder().is_none()
    }

    /// Whether the list is asked for again, or is about to be, while what was found is there.
    pub fn is_looking_again(&self) -> bool {
        let running = self.running.as_ref();
        running.is_some_and(|it| it.looks_again || it.sessions.past().is_looking_again())
    }

    /// Whether the list is there and can be asked for again: nothing else of it is waited for.
    pub fn can_look_again(&self) -> bool {
        let is_there = |it: &PastSessions| it.folder().is_some() && !it.is_asking();
        self.is_listing() && !self.is_looking_again() && self.past().is_some_and(is_there)
    }

    /// Why the last part of the list did not come.
    pub fn past_problem(&self) -> Option<Problem> {
        let failure = self.past()?.failure()?;
        Some(self.failed(failure, "list its past chats"))
    }

    /// What is done about one, or was not, in a word and whole; and whether that went wrong.
    pub fn past_work(&self, past: &PastSession) -> Option<(&'static str, Problem, bool)> {
        let name = shown_name(&self.name);
        let asked = |what| Problem::from(format!("{name} was asked to {what} it."));
        let (word, failure, what) = match self.past()?.work(past)? {
            PastWork::Deleting => return Some(("Deleting\u{2026}", asked("delete"), false)),
            PastWork::Renaming => return Some(("Renaming\u{2026}", asked("rename"), false)),
            PastWork::NotDeleted(failure) => ("Not deleted", failure, "delete this chat"),
            PastWork::NotRenamed(failure) => ("Not renamed", failure, "rename this chat"),
        };
        if is_unknown(failure) {
            let text = format!("{name} ended before it said whether it did: nobody knows.");
            return Some((UNKNOWN, text.into(), true));
        }
        Some((word, self.failed(failure, what), true))
    }

    /// That nobody knows whether one was deleted or renamed: the agent ended before it said it, or
    /// it `is_left` before that.
    pub(super) fn unanswered(&self, is_left: bool) -> Option<String> {
        let past = self.past()?;
        let works = self.past_rows.iter().filter_map(|it| past.work(&it.past));
        let what = works.filter_map(|it| match it {
            PastWork::Deleting => is_left.then_some("deleted"),
            PastWork::Renaming => is_left.then_some("renamed"),
            PastWork::NotDeleted(why) => is_unknown(why).then_some("deleted"),
            PastWork::NotRenamed(why) => is_unknown(why).then_some("renamed"),
        });
        // The first in the alphabet is what cannot be undone.
        let (what, name) = (what.min()?, shown_name(&self.name));
        Some(format!(
            "{name} did not say whether it {what} the chat that you asked it to: see its past chats."
        ))
    }

    /// Those that the agent was asked to delete or rename, and has not answered, once the list is
    /// not there to say what became of it: another was opened.
    pub(super) fn asked_before(&self) -> Vec<PastSession> {
        let past = self.past().filter(|_| !self.is_listing());
        let all = past.into_iter().flat_map(PastSessions::found);
        let is_going = |it: &&PastSession| past?.work(it).map(PastWork::is_going);
        all.filter(|it| is_going(it) == Some(true))
            .cloned()
            .collect()
    }

    /// Why one of those is as it was, if the agent says so.
    pub(super) fn refused(&self, past: &PastSession) -> Option<String> {
        let (word, why, is_wrong) = self.past_work(past)?;
        let said = why.said.map_or(String::new(), |it| {
            format!(" It said: \u{201c}{it}\u{201d}")
        });
        // Of an agent that ended the chat says it.
        (is_wrong && word != UNKNOWN).then(|| format!("Of your past chats: {}{said}", why.text))
    }

    /// Whether what was said before is not shown, as the agent does not say it.
    pub fn lacks_history(&self) -> bool {
        self.session()
            .is_some_and(|it| it.lacks_history() && !it.is_loading() && it.failure().is_none())
    }

    pub(super) fn take_past(&mut self, changes: &BTreeSet<Change>) {
        if let Some(past) = self.past().filter(|_| changes.contains(&Change::Past)) {
            self.past_rows = rows_of(past.found());
        }
    }

    pub(super) fn is_loading(&self) -> bool {
        self.session().is_some_and(Session::is_loading)
    }
}

/// Whether the agent ended before it answered: it may have done it.
fn is_unknown(failure: &Failure) -> bool {
    matches!(failure, Failure::Disconnected | Failure::AgentEnded(_))
}

/// The question whether to delete one: its name is the agent's, and drawn apart.
fn delete_in_words(chat: &Chat, at: usize, past: &PastSession, used: &str) -> Words {
    let name = chat.past_rows[at].name.clone();
    let agent = shown_name(&chat.name);
    let nth = name
        .nth
        .map(|it| format!("It is #{it} of those that read so in the list. "));
    let which =
        ["It has no name. ", ""][usize::from(name.is_its)].to_owned() + &nth.unwrap_or_default();
    let text = format!(
        "{which}{used}\n\n{agent} is asked to delete it, with all that was said in it. This cannot be \
         undone, and xmide keeps no copy."
    );
    let title = title_of(past, NAME_IN_QUESTION);
    Words {
        title: "Delete this past chat?".into(),
        is_for_good: true,
        folder: name
            .is_its
            .then(|| ShownFolder::new(Path::new::<str>(title.as_ref()))),
        text: text.into(),
    }
}

impl AgentChat {
    /// Has the other chats know that this one is there.
    pub(super) fn join_all(cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let all = &mut cx.default_global::<AllChats>().0;
        all.retain(|it| it.upgrade().is_some());
        all.push(this);
    }

    /// The chats of all windows.
    pub(super) fn all(cx: &App) -> Vec<Entity<Self>> {
        let all = cx.try_global::<AllChats>().map_or(&[][..], |it| &it.0);
        all.iter().filter_map(WeakEntity::upgrade).collect()
    }

    /// The other chats, of this window and the others.
    pub(super) fn others(&self, cx: &Context<Self>) -> Vec<Entity<Self>> {
        Self::others_than(cx.entity_id(), cx).collect()
    }

    fn others_than(own: EntityId, cx: &App) -> impl Iterator<Item = Entity<Self>> + use<> {
        let all = Self::all(cx).into_iter();
        all.filter(move |it| it.entity_id() != own)
    }

    /// What another chat does with one that the agent of this keeps, if something: two would write
    /// in it. Also one that was left, here too, until its agent has ended. Only the same agent is
    /// asked, and its copies: what another calls so is something else.
    pub fn in_use(&self, own: EntityId, past: &PastSession, cx: &App) -> Option<InUse> {
        let agent = &self.chat()?.agent;
        if self.is_ending(agent, past, cx) {
            return Some(ENDING);
        }
        if self.open_here(own, past, cx).is_some() {
            return Some(OPEN_HERE);
        }
        let used = Self::others_than(own, cx).find_map(|it| it.read(cx).uses(agent, past, cx));
        used.or_else(|| InTerminal::has(agent, past, cx).then_some(IN_TERMINAL))
    }

    fn is_ending(&self, agent: &AgentKey, past: &PastSession, cx: &App) -> bool {
        let mut leaving = self.leaving.iter();
        leaving.any(|it| Agents::may_share_chats(&it.agent, agent, cx) && it.uses(past).is_some())
    }

    /// What is done here with one that this agent keeps, if something.
    pub fn uses(&self, agent: &AgentKey, past: &PastSession, cx: &App) -> Option<InUse> {
        // Not one that is only seen until this is open.
        let chat = self.chat.as_ref();
        let chat = chat.filter(|it| Agents::may_share_chats(&it.agent, agent, cx));
        let used = chat.and_then(|it| match it.has_open(past) {
            true if it.agent == *agent => Some(OPEN),
            true => Some(OPEN_ALIKE),
            false => it.running.as_ref()?.uses(past),
        });
        used.or_else(|| self.is_ending(agent, past, cx).then_some(ENDING))
    }

    /// The other chat of this window that one of the list is open in, if it is: the same of the
    /// same agent, in the same folder.
    pub fn open_here(&self, own: EntityId, past: &PastSession, cx: &App) -> Option<Entity<Self>> {
        let agent = &self.chat()?.agent;
        Self::others_than(own, cx).find(|it| {
            let it = it.read(cx);
            let is_there =
                |it: &Chat| it.agent == *agent && it.folder == past.folder() && it.has_open(past);
            it.workspace == self.workspace && it.chat.as_ref().is_some_and(is_there)
        })
    }

    /// The other list of the same agent in this window, if there is one: a chat that is opened from it
    /// is paid by what is chosen for the agent.
    pub fn list_beside(&self, own: EntityId, agent: &AgentKey, cx: &App) -> Option<Entity<Self>> {
        let is_it =
            |it: &Chat| it.agent == *agent && it.is_listing() && it.paid_by.said().is_none();
        Self::others_than(own, cx).find(|it| {
            let it = it.read(cx);
            it.workspace == self.workspace && it.chat.as_ref().is_some_and(is_it)
        })
    }

    /// Whether a chat with the agent of this list that is open, in the same folder, is not in it,
    /// though the agent said something there. Not while there may be more of the list.
    pub fn lacks_open(&self, own: EntityId, cx: &App) -> bool {
        let Some((chat, past)) = self.chat().and_then(|it| Some((it, it.past()?))) else {
            return false;
        };
        let is_part = past.is_asking() || past.has_more() || past.leaves_out();
        let is_whole = past.folder().is_some() && !is_part;
        let is_lacking = |it: &Chat| {
            let is_alike = it.agent == chat.agent && it.folder == chat.folder && it.has_answer();
            let its = it.as_past().filter(|_| is_alike);
            its.is_some_and(|its| !past.found().iter().any(|it| it.is(&its)))
        };
        let mut others = Self::others_than(own, cx);
        is_whole
            && past.failure().is_none()
            && others.any(|it| it.read(cx).chat().is_some_and(is_lacking))
    }

    /// The number of the chat here, if it goes on with this one, or did in a terminal.
    pub(super) fn number_of(
        &self,
        workspace: &WeakEntity<Workspace>,
        agent: &AgentKey,
        past: &PastSession,
    ) -> Option<u64> {
        let chat = self.chat().filter(|_| self.workspace == *workspace)?;
        let is_it = chat.agent == *agent && chat.as_past().is_some_and(|it| it.is(past));
        is_it.then_some(chat.number)
    }

    /// The one at this place in the list, if the agent can do `what` and nothing else is done with
    /// it: that is said. By its place, so that none comes here that another agent listed.
    pub(super) fn free_past(
        &self,
        at: usize,
        what: &str,
        can: impl Fn(PastAbilities) -> bool,
        cx: &mut Context<Self>,
    ) -> Option<PastSession> {
        let chat = self.chat().filter(|it| it.is_listing())?;
        let past = chat.past_rows.get(at)?.past.clone();
        let work = chat.past()?.work(&past);
        let why = if !can(chat.past_abilities()?) {
            format!("{} cannot {what} its past chats.", shown_name(&chat.name))
        } else if work.is_some_and(PastWork::is_going) {
            // Its row says so.
            return None;
        } else {
            match self.in_use(cx.entity_id(), &past, cx) {
                Some([_, why]) => why.into(),
                None => return Some(past),
            }
        };
        tell(NotificationLevel::Info, why, cx);
        None
    }

    /// Opens the chat of before at this place in the list, in the place of that.
    pub fn open_past(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(past) = self.free_past(at, "open", |it| it.load || it.resume, cx) {
            self.open_if_paid_so(past, cx);
        }
    }

    /// Whether the one at this place can be renamed now. It is said if not.
    pub fn can_rename_past(&self, at: usize, cx: &mut Context<Self>) -> bool {
        self.free_past(at, "rename", |it| it.rename, cx).is_some()
    }

    /// Asks the agent to call the one at this place so. What it makes of that is in the list then.
    pub fn rename_past(&mut self, at: usize, name: &str, cx: &mut Context<Self>) {
        let past = self.free_past(at, "rename", |it| it.rename, cx);
        let running = self.chat.as_mut().and_then(|it| it.running.as_mut());
        if let Some((past, running)) = past.zip(running) {
            running.sessions.rename_past(&past, name);
            cx.notify();
        }
    }

    /// Asks the user, and then the agent, to delete the one that is at this place now, wherever it
    /// is by then. `used` says when it was used.
    pub fn ask_to_delete_past(&mut self, at: usize, used: &str, cx: &mut Context<Self>) {
        if self.is_past_asked {
            return;
        }
        let past = self.free_past(at, "delete", |it| it.delete, cx);
        let Some((past, chat)) = past.zip(self.chat()) else {
            return;
        };
        let (number, words) = (chat.number, delete_in_words(chat, at, &past, used));
        let buttons = ["Keep It", "Delete It"];
        self.ask_of_past(words, buttons, cx, move |this, cx| {
            this.delete_past(number, &past, cx);
        });
    }

    /// Asks something of a chat of before, once however many times it is pressed, and does `yes` if
    /// the user says so.
    pub(super) fn ask_of_past(
        &mut self,
        words: Words,
        buttons: [&'static str; 2],
        cx: &mut Context<Self>,
        yes: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        if self.is_past_asked {
            return;
        }
        let workspace = self.workspace.clone();
        self.is_past_asked = true;
        cx.spawn(async move |this, cx| {
            let answered = cx.update(|cx| {
                let kind = QuestionKind::YesOrNo;
                let workspace = workspace.upgrade()?;
                Some(ask_in(&workspace, words, kind, buttons, AskedBy::Xmide, cx))
            });
            let answer = match answered {
                Ok(Some(answered)) => answered.recv().await.ok().flatten(),
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.is_past_asked = false;
                if answer.as_deref() == Some("yes") {
                    yes(this, cx);
                }
            });
        })
        .detach();
    }

    /// The user said yes, maybe long after they were asked: to the one with the name they read.
    fn delete_past(&mut self, number: u64, past: &PastSession, cx: &mut Context<Self>) {
        let chat = self.chat().filter(|it| it.number == number);
        let is_going = |it: &Chat| it.past()?.work(past).map(PastWork::is_going);
        let chat = chat.filter(|it| it.is_listing() && is_going(it) != Some(true));
        let is_it = |it: &PastRow| it.past.is(past) && it.past.title() == past.title();
        let Some(at) = chat.and_then(|it| it.past_rows.iter().position(is_it)) else {
            let text = "The chat was not deleted: it was renamed since you were asked, or is not \
                        in the list any more.";
            return tell(NotificationLevel::Info, text.into(), cx);
        };
        let past = self.free_past(at, "delete", |it| it.delete, cx);
        let running = self.chat.as_mut().and_then(|it| it.running.as_mut());
        if let Some((past, running)) = past.zip(running) {
            running.sessions.delete_past(&past);
            cx.notify();
        }
    }

    /// Asks for more of the list, or for it again if it did not come or there is no more.
    pub fn list_more(&mut self, cx: &mut Context<Self>) {
        let Some((chat, past)) = self.chat().and_then(|it| Some((it, it.past()?))) else {
            return;
        };
        let is_all = past.folder().is_some() && !past.has_more() && past.failure().is_none();
        if is_all {
            self.look_again(cx);
        } else if !chat.is_looking_again() {
            self.go_on(Aim::Past, cx);
        }
    }

    /// Asks for the list again, from its start: once at a time, and not sooner than [`PAUSE`] after
    /// it was asked for last. It is then, if the list is still there.
    pub fn look_again(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let chat = self.chat.as_mut().filter(|it| it.can_look_again());
        let Some((number, running)) = chat.and_then(|it| Some((it.number, it.running.as_mut()?)))
        else {
            return;
        };
        running.looks_again = true;
        let next = running.listed_at.map_or(now, |it| it + PAUSE);
        let pause = cx
            .background_executor()
            .timer(next.saturating_duration_since(now));
        cx.spawn(async move |this, cx| {
            pause.await;
            let _ = this.update(cx, |this, cx| {
                if this.chat_mut(number).is_some() {
                    this.go_on(Aim::Past, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// As after a yes for the one at this place.
    #[cfg(test)]
    pub fn pretend_yes(&mut self, at: usize, cx: &mut Context<Self>) {
        let chat = self.chat().unwrap();
        let (number, past) = (chat.number, chat.past_rows[at].past.clone());
        self.delete_past(number, &past, cx);
    }

    #[cfg(test)]
    pub fn pretend_in(&mut self, folder: std::path::PathBuf) {
        self.chat.as_mut().unwrap().folder = folder;
    }

    #[cfg(test)]
    pub fn has_leaving(&self) -> bool {
        !self.leaving.is_empty()
    }

    #[cfg(test)]
    pub fn pretend_full(&mut self, cx: &mut Context<Self>) {
        self.chat.as_mut().unwrap().seems_full = true;
        cx.notify();
    }

    /// Not once there is a chat in the place of the list.
    pub(super) fn go_on(&mut self, aim: Aim, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat.as_mut().filter(|it| it.is_listing()) {
            chat.aim = aim;
            let number = chat.number;
            self.expect_answer(number, cx);
            self.make_session(number, cx);
            cx.notify();
        }
    }

    /// Has the user told if the chat still waits for its agent after [`LATE`].
    pub(super) fn expect_answer(&mut self, number: u64, cx: &mut Context<Self>) {
        let Some(chat) = self.chat_mut(number) else {
            return;
        };
        chat.is_late = false;
        chat.waits += 1;
        let waits = chat.waits;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LATE).await;
            let _ = this.update(cx, |this, cx| {
                // Not for what it is asked since.
                if let Some(chat) = this.chat_mut(number).filter(|it| it.waits == waits) {
                    chat.is_late = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
