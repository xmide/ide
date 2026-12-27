//! The chats of before that the agent of a chat keeps: listed, and one of them opened again.
//!
//! The list is the agent's, which has to run to be asked. So it is a chat like any other, whose
//! agent is asked for the list ([`Aim::Past`]) in place of a new session, and which becomes the one
//! that is opened. No other chat gives way to it: the list is only there where no chat is.
//!
//! The folder that the agent is told is the one the user trusted, and that is looked at again
//! before each part of the list and before one is opened. What was found is of this agent's
//! process, and goes with its chat.

use std::collections::{BTreeSet, HashMap};

use gpui::{App, Context, EntityId, Global, SharedString, WeakEntity};
use xm_agents::{Change, PastAbilities, PastSession, PastSessions, Session, SessionKey};

use super::children::NAME_LENGTH;
use super::{AgentChat, Chat, LATE, Name, Problem, Running};
use crate::agent_messages::words;
use crate::agent_terminal::tell;
use crate::{AgentKey, NotificationLevel, Workspace};

/// What the agent of a chat is asked for once it is ready.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Aim {
    New,
    /// The chats it keeps, to choose one.
    Past,
    /// The one that was chosen.
    Open(PastSession),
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

/// Whether one that `agent` keeps is open in a chat that is not `own`. Only the same agent is
/// asked: what another calls so is something else.
pub(crate) fn is_open_elsewhere(
    own: EntityId,
    agent: &AgentKey,
    past: &PastSession,
    cx: &App,
) -> bool {
    let all = cx.try_global::<AllChats>().map_or(&[][..], |it| &it.0);
    let others = all.iter().filter(|it| it.entity_id() != own);
    others.filter_map(WeakEntity::upgrade).any(|it| {
        let chat = it.read(cx).chat().filter(|it| it.agent == *agent);
        // Also while the folder is looked at, before the agent is asked to open it.
        let is_next = chat.is_some_and(|it| matches!(&it.aim, Aim::Open(its) if its.is(past)));
        let running = chat.and_then(|it| it.running.as_ref());
        running.is_some_and(|it| {
            let is_next = is_next && it.key.is_none();
            !it.has_exited && (is_next || it.sessions.opened(past).is_some())
        })
    })
}

/// The title in one line: it is often what the user wrote first. Empty if there is none.
pub(crate) fn title_of(past: &PastSession, most: usize) -> SharedString {
    let all: Vec<_> = past
        .title()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    words(&all.join(" "), most).into()
}

/// As the agent orders them. Those that read the same have a number.
fn rows_of(found: &[PastSession]) -> Vec<PastRow> {
    let texts: Vec<_> = found.iter().map(|it| title_of(it, NAME_LENGTH)).collect();
    let mut alike = HashMap::<&SharedString, (usize, usize)>::new();
    texts
        .iter()
        .for_each(|it| alike.entry(it).or_default().0 += 1);
    let rows = found.iter().zip(&texts).map(|(past, text)| {
        let (count, nth) = alike.get_mut(text).expect("it was counted");
        *nth += 1;
        PastRow {
            past: past.clone(),
            name: Name::of(text.clone(), (*count > 1).then_some(*nth)),
        }
    });
    rows.collect()
}

impl Running {
    /// Asks the agent for what the chat is for. Gives back its session, if there is one now.
    pub(super) fn ask_for(&mut self, aim: &Aim, folder: &std::path::Path) -> Option<SessionKey> {
        let tools = Workspace::agent_tool_sets();
        match aim {
            Aim::New => Some(self.sessions.create_with_tools(folder, tools)),
            Aim::Open(past) => self.sessions.open_past(past, tools),
            Aim::Past => {
                // The next part, or from the start if there is nothing yet. A second click may
                // come here once the first has what it asked for: the list stays then.
                let past = self.sessions.past();
                let has_none = past.folder().is_none() || past.failure().is_some();
                if !self.sessions.list_more_past() && has_none {
                    self.sessions.list_past(folder);
                }
                None
            }
        }
    }
}

impl Chat {
    /// Whether the chats of before are listed, or are about to be, in the place of a conversation.
    pub fn is_listing(&self) -> bool {
        let has_session = self.running.as_ref().is_some_and(|it| it.key.is_some());
        self.aim == Aim::Past && !has_session && self.problem.is_none()
    }

    /// Whether this is a chat of before, or was to be one.
    pub fn is_of_before(&self) -> bool {
        self.aim != Aim::New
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
        !self.is_listing() || past.is_asking() || can.list && past.folder().is_none()
    }

    /// Why the last part of the list did not come.
    pub fn past_problem(&self) -> Option<Problem> {
        let failure = self.past()?.failure()?;
        Some(self.failed(failure, "list its past chats"))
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

impl AgentChat {
    /// Has the other chats know that this one is there.
    pub(super) fn join_all(cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let all = &mut cx.default_global::<AllChats>().0;
        all.retain(|it| it.upgrade().is_some());
        all.push(this);
    }

    /// Opens the chat of before at this place in the list, in the place of that. One that is open in
    /// another window is not: two would write in it. By its place, so that none comes here that
    /// another agent listed.
    pub fn open_past(&mut self, at: usize, cx: &mut Context<Self>) {
        let own = cx.entity_id();
        let Some(chat) = &self.chat else {
            return;
        };
        let Some(past) = chat.past_rows.get(at).map(|it| it.past.clone()) else {
            return;
        };
        if !chat.past_abilities().is_some_and(|it| it.load || it.resume) {
            return;
        }
        if is_open_elsewhere(own, &chat.agent, &past, cx) {
            let text = "This chat is open in another window: go on there, or leave it there first.";
            return tell(NotificationLevel::Info, text.into(), cx);
        }
        self.go_on(Aim::Open(past), cx);
    }

    /// Asks for more of the list, or for it again if it did not come.
    pub fn list_more(&mut self, cx: &mut Context<Self>) {
        self.go_on(Aim::Past, cx);
    }

    #[cfg(test)]
    pub fn pretend_full(&mut self, cx: &mut Context<Self>) {
        self.chat.as_mut().unwrap().seems_full = true;
        cx.notify();
    }

    /// Not once there is a chat in the place of the list.
    fn go_on(&mut self, aim: Aim, cx: &mut Context<Self>) {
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
