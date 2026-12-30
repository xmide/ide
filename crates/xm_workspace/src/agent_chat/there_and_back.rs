//! A chat goes on in the agent's own interface in a terminal, and comes back when that is over
//! (decision-152).
//!
//! - One program at a time has it. Its agent is told to end, and is ended by force if it does not;
//!   only then is the program in the terminal started. That one has ended before an agent is started
//!   here again.
//! - Meanwhile the chat is there to be read, as it was. What comes back is another [`Chat`], opened
//!   by the agent as one of before is, and it is seen in the place of that once it is there
//!   ([`AgentChat::chat`]). So nothing is lost here if it cannot be opened.
//! - It comes back by itself, so nothing is asked then: not where the folder is not trusted any more,
//!   and it stays with the account of the agent, also if a key was chosen for that since.
//! - What the user said is compared, and what is new and what is missing is said. The agent is asked for
//!   the mode and the other options as they were here (`edit.rs`), but not for what seems to ask less
//!   than it does now: that is said.

use std::rc::Rc;
use std::time::Duration;

use gpui::{Context, Task};
use xm_agents::{Entry, EntryKind, MessageKind, PastSession, SessionOption, Since, ToolStatus};

use super::in_terminal::{Ended, ended_by_force, in_main_window, not_there, why_not};
use super::{AgentChat, Aim, Chat, ChatState, InTerminal, Problem, Running, deeds};
use crate::agent_launch::NoLaunch;
use crate::agent_terminal::tell;
use crate::agents::shown_name;
use crate::shown_folder::folder_name;
use crate::ssh_question::Words;
use crate::{AgentTrust, Agents, NotificationLevel};

/// How many times it is opened before the user is told that it cannot be, and how long after the last
/// time: the other program may still have been writing.
const TRIES: usize = 3;
const PAUSE: Duration = Duration::from_secs(4);

/// How far a chat is that goes on in a terminal.
pub(crate) enum Away {
    /// Its agent ends first. Then it goes to the terminal with this id, or to a new one.
    Ending(Option<u64>),
    There,
    /// It is opened here again.
    Opening,
    Failed(Problem),
}

pub(super) struct Gone {
    its: Rc<InTerminal>,
    how: Away,
    tries: usize,
    _opening: Option<Task<()>>,
}

impl Running {
    /// The agent is told to end, and nobody answers it from now on: it may not go at once.
    pub(super) fn close(&mut self) {
        if let Some(key) = self.key {
            self.sessions.cancel_with_children(key);
        }
        self.sessions.leave_outside();
        self.sessions.forget_who();
        self.sessions.take_tools_back();
        self.sessions.agent().close();
    }
}

impl Chat {
    pub fn away(&self) -> Option<&Away> {
        self.gone.as_ref().map(|it| &it.how)
    }

    /// Whether the program in the terminal was told to end, and has a moment to.
    pub fn is_leaving_there(&self) -> bool {
        self.gone.as_ref().is_some_and(|it| it.its.is_leaving())
    }

    /// Whether the agent said or did something in it. It has nothing to go on with before.
    pub fn has_answer(&self) -> bool {
        let is_its = |it: &EntryKind| match it {
            EntryKind::Message(it) => it.kind != MessageKind::User,
            it => matches!(it, EntryKind::ToolCall(_)),
        };
        let entries = self.session().map(|it| it.conversation().entries());
        self.lacks_history() || entries.is_some_and(|it| it.iter().any(|it| is_its(it.kind())))
    }

    /// As its agent keeps it, once that has made it.
    pub fn as_past(&self) -> Option<PastSession> {
        if let Some(gone) = &self.gone {
            return Some(gone.its.past.clone());
        }
        let running = self.running.as_ref()?;
        running.sessions.as_past(running.key?)
    }

    /// Why it cannot go on in a terminal now. `is_waited_for` is whether something of xmide goes on
    /// for it or waits.
    fn stays_here(&self, is_waited_for: bool, there: Result<(), NoLaunch>) -> Option<String> {
        let agent = shown_name(&self.name);
        let is_busy = self.waiting() > 0 || self.is_sending || self.can_stop() || is_waited_for;
        Some(match self.state() {
            ChatState::Over if matches!(self.away(), Some(it) if !matches!(it, Away::Failed(_))) => {
                "This chat is in a terminal, or on its way there or back.".into()
            }
            ChatState::Over => {
                format!("{agent} has ended here. Its past chats can be opened in a terminal.")
            }
            ChatState::Asking | ChatState::Starting => format!("{agent} is not ready yet."),
            _ if !self.has_answer() => format!("{agent} has not answered in this chat yet."),
            ChatState::Ready if !is_busy => {
                if self.has_key() {
                    format!(
                        "This chat is paid by a key. In a terminal {agent} uses its own account."
                    )
                } else if let Err(why) = there {
                    format!("{agent} cannot go on with this chat in a terminal: {why}.")
                } else if !self.past_abilities().is_some_and(|it| it.load) {
                    format!("{agent} could not open this chat here again after that.")
                } else {
                    return None;
                }
            }
            _ => format!(
                "{agent} may be at work in this chat, or something in it waits. It can go on in a \
                 terminal once that is done."
            ),
        })
    }
}

impl AgentChat {
    /// Why the chat cannot go on in a terminal now, as far as that is known without the disk.
    pub fn stays_here(&self, cx: &mut Context<Self>) -> Option<String> {
        let chat = self.chat()?;
        let workspace = self.workspace.upgrade()?;
        let is_for = (cx.entity_id(), chat.number);
        let is_waited_for = self.is_message_asked
            || chat.is_due_in_words().is_some()
            || workspace.read(cx).has_run_for(is_for);
        let there = Agents::global(cx).read(cx).past_interface(&chat.agent, "");
        chat.stays_here(is_waited_for, there.map(drop))
    }

    /// Asks the user whether to go on with the chat in a terminal, with what is another there.
    pub fn ask_to_go_there(&mut self, cx: &mut Context<Self>) {
        let why = self.stays_here(cx);
        let Some((chat, past)) = self.chat().map(|it| (it, it.as_past())) else {
            return;
        };
        let why = why.or_else(|| why_not(past.as_ref()?, &shown_name(&chat.name), cx));
        if let Some(why) = why {
            return tell(NotificationLevel::Info, why, cx);
        }
        let number = chat.number;
        let connectors = chat.count_connectors(cx);
        cx.spawn(async move |this, cx| {
            let connectors = connectors.await;
            let _ = this.update(cx, |this, cx| {
                let Some(chat) = this.chat().filter(|it| it.number == number) else {
                    return;
                };
                let agent = shown_name(&chat.name);
                let not_there = not_there(chat, connectors, cx);
                let words = Words {
                    title: "Go on with this chat in a terminal?".into(),
                    folder: None,
                    is_for_good: true,
                    text: format!(
                        "{agent} ends here, and goes on with the chat in its own interface. \
                         {not_there} What you said yes to for this chat is forgotten.\n\nThe chat \
                         stays here to be read. It is opened here again when you close the tab of \
                         the terminal, or {agent} ends there."
                    )
                    .into(),
                };
                this.ask_of_past(words, ["Stay Here", "Go On There"], cx, move |this, cx| {
                    this.go_there(number, None, cx);
                });
            });
        })
        .detach();
    }

    /// The user wants the chat with this number to go on in a terminal: in the one with the id
    /// `again`, where it was before, or in a new one.
    pub(super) fn go_there(&mut self, number: u64, again: Option<u64>, cx: &mut Context<Self>) {
        let Some(chat) = self.chat().filter(|it| it.number == number) else {
            return;
        };
        let name = shown_name(&chat.name);
        let past = chat.as_past();
        let why = match chat.away() {
            Some(Away::Failed(_)) => None,
            _ => self.stays_here(cx),
        };
        let used = |past| {
            self.in_use(cx.entity_id(), past, cx)
                .map(|it| it[1].to_owned())
        };
        let why = why.or_else(|| used(past.as_ref()?));
        let why = why.or_else(|| why_not(past.as_ref()?, &name, cx));
        if let Some(why) = why {
            return tell(NotificationLevel::Info, why, cx);
        }
        let workspace = self.workspace.clone();
        let Some((chat, past)) = self.chat_mut(number).zip(past) else {
            return;
        };
        if let Some(running) = chat.running.as_mut().filter(|it| !it.has_exited) {
            running.close();
        }
        chat.making = None;
        chat.deeds = deeds::Deeds::default();
        chat.gone = Some(Gone {
            its: InTerminal::new(chat.agent.clone(), past, workspace, cx),
            how: Away::Ending(again),
            tries: 0,
            _opening: None,
        });
        self.follow_accounts(cx);
        self.open_there(cx);
        cx.notify();
    }

    /// Opens the terminal for the chat that goes there, once its agent has ended.
    pub(super) fn open_there(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        let has_ended = chat.running.as_ref().is_none_or(|it| it.has_exited);
        let Some(gone) = chat.gone.as_mut().filter(|_| has_ended) else {
            return;
        };
        let Away::Ending(again) = gone.how else {
            return;
        };
        gone.how = Away::There;
        let (its, agent, folder) = (gone.its.clone(), chat.agent.clone(), chat.folder.clone());
        let workspace = self.workspace.clone();
        cx.spawn(async move |_, cx| {
            let chat = Some(its.clone());
            let opening = in_main_window(&workspace, cx, |it, window, cx| {
                it.start_interface(&agent, folder, again, chat, window, cx)
            });
            let is_there = match opening {
                Some(opening) => opening.await,
                None => false,
            };
            if !is_there {
                let _ = cx.update(|cx| its.over(Ended::Closed, cx));
            }
        })
        .detach();
    }

    /// Whether its chat is the one that is there.
    pub(super) fn went_with(&self, its: &Rc<InTerminal>) -> bool {
        let gone = self.chat.as_ref().and_then(|it| it.gone.as_ref());
        gone.is_some_and(|it| Rc::ptr_eq(&it.its, its))
    }

    /// Shows the terminal that the chat goes on in.
    pub fn show_there(&self, cx: &mut Context<Self>) {
        if let Some(gone) = self.chat().and_then(|it| it.gone.as_ref()) {
            gone.its.show(cx);
        }
    }

    /// Asks the user whether to end what the chat goes on with in the terminal.
    pub fn ask_to_take_back(&mut self, cx: &mut Context<Self>) {
        let Some((chat, gone)) = self.chat().and_then(|it| Some((it, it.gone.as_ref()?))) else {
            return;
        };
        let (agent, its) = (shown_name(&chat.name), gone.its.clone());
        let words = Words {
            title: "Take this chat back from the terminal?".into(),
            folder: None,
            is_for_good: true,
            text: format!(
                "{agent} is ended there, and its tab is closed. What it does now may be lost, and \
                 what you wrote there and did not send. Files stay as they are now."
            )
            .into(),
        };
        self.ask_of_past(
            words,
            ["Leave It There", "Take It Back"],
            cx,
            move |_, cx| {
                its.close(cx);
            },
        );
    }

    /// The program in a terminal has ended, of this chat or another.
    pub(super) fn look_if_over(&mut self, cx: &mut Context<Self>) {
        let gone = self.chat.as_ref().and_then(|it| it.gone.as_ref());
        let gone = gone.filter(|it| matches!(it.how, Away::There));
        match gone.and_then(|it| it.its.ended()) {
            None | Some(Ended::WithXmide) => {}
            Some(Ended::Itself(_) | Ended::Closed | Ended::ByForce) => {
                self.open_after(Duration::ZERO, cx)
            }
        }
    }

    /// Opens the chat here again after a while, if its folder is still trusted.
    fn open_after(&mut self, pause: Duration, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        let (number, name, folder) = (chat.number, chat.name.clone(), chat.folder.clone());
        let Some(gone) = &mut chat.gone else {
            return;
        };
        gone.how = Away::Opening;
        let workspace = self.workspace.clone();
        gone._opening = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause).await;
            let looked = workspace.read_with(cx, |it, cx| it.agent_trust(&folder, cx));
            let Ok(looked) = looked else {
                return;
            };
            let trust = looked.await;
            let _ = this.update(cx, |this, cx| {
                if this.chat_mut(number).is_none() {
                    return;
                }
                if trust == AgentTrust::Yes(folder.clone()) {
                    return this.open_again(cx);
                }
                let folder = folder_name(&folder);
                let why =
                    format!("Agents may not work in {folder} any more, so {name} was stopped.");
                this.has_failed(why.into(), true, cx);
            });
        }));
        cx.notify();
    }

    /// Opens the chat here again. That it could not be is said by [`Self::look_if_back`].
    pub fn open_again(&mut self, cx: &mut Context<Self>) {
        // It is on its way: a second click.
        if self.before.is_some() {
            return;
        }
        let Some((chat, past)) = self.chat().and_then(|it| Some((it, it.as_past()?))) else {
            return;
        };
        let agent = chat.agent.clone();
        if let Some([_, why]) = self.in_use(cx.entity_id(), &past, cx) {
            return self.has_failed(why.to_owned().into(), false, cx);
        }
        // What was said went to the account of the agent, and nobody is asked now.
        let before = self.chat.take().map(Box::new);
        self.start_paid_by(agent, Aim::Open(past), None, cx);
        self.before = before;
        self.look_if_back(cx);
    }

    /// Takes the chat that comes back in the place of the one that went, once its agent has opened
    /// it; or that one again, if it did not.
    pub(super) fn look_if_back(&mut self, cx: &mut Context<Self>) {
        if self.before.is_none() {
            return;
        }
        let is_open = |it: &Chat| {
            it.session()
                .is_some_and(|it| it.was_made() && !it.is_loading())
        };
        let why = match &self.chat {
            None => {
                let gone = "Its agent is not there any more.".to_owned();
                Some(self.notice.take().unwrap_or(gone).into())
            }
            Some(it) if it.state() == ChatState::Over => Some(
                it.problem()
                    .unwrap_or_else(|| "Its agent has ended.".to_owned().into()),
            ),
            Some(it) if is_open(it) => None,
            Some(_) => return,
        };
        let Some(before) = self.before.take() else {
            return;
        };
        cx.notify();
        let Some(why) = why else {
            if let Some(chat) = &mut self.chat {
                let sessions = chat.session().zip(before.session());
                let since = sessions
                    .and_then(|(it, before)| it.conversation().since(before.conversation()));
                let entries = chat.session().map(|it| it.conversation().entries());
                chat.came_back = Some(CameBack {
                    is_unfinished: entries.is_some_and(is_unfinished),
                    ended: before.gone.as_ref().and_then(|it| it.its.ended()),
                    options: before.chosen().unwrap_or_default(),
                    since,
                });
                chat.choose_again();
            }
            return;
        };
        // Without a chat the user was asked, and said no.
        let is_last = self.chat.is_none();
        self.leave(cx);
        self.notice = None;
        self.chat = Some(*before);
        self.has_failed(why, is_last, cx);
    }

    fn has_failed(&mut self, why: Problem, is_last: bool, cx: &mut Context<Self>) {
        let Some(gone) = self.chat.as_mut().and_then(|it| it.gone.as_mut()) else {
            return;
        };
        gone.tries += 1;
        if gone.tries < TRIES && !is_last {
            return self.open_after(PAUSE, cx);
        }
        (gone.tries, gone.how) = (0, Away::Failed(why));
        cx.notify();
    }
}

/// What is known of a chat that came back from a terminal.
pub(super) struct CameBack {
    ended: Option<Ended>,
    /// What was chosen before.
    options: Vec<SessionOption>,
    since: Option<Since>,
    /// Whether its end is not that of an answer.
    is_unfinished: bool,
}

/// Whether what was said or done last is a message of the user, or work that did not get to its end.
fn is_unfinished(entries: &[Entry]) -> bool {
    let is_last = |it: &&Entry| matches!(it.kind(), EntryKind::Message(_) | EntryKind::ToolCall(_));
    match entries.iter().rev().find(is_last).map(Entry::kind) {
        Some(EntryKind::Message(it)) => it.kind == MessageKind::User,
        Some(EntryKind::ToolCall(it)) => {
            !matches!(it.status, ToolStatus::Completed | ToolStatus::Failed)
        }
        _ => false,
    }
}

impl Chat {
    pub(super) fn chosen_before_terminal(&self) -> Option<&[SessionOption]> {
        self.came_back.as_ref().map(|it| &it.options[..])
    }

    pub fn is_back(&self) -> bool {
        self.came_back.is_some()
    }

    /// The entry where what came from the terminal begins.
    pub fn new_from_terminal(&self) -> Option<usize> {
        self.came_back.as_ref()?.since?.new
    }

    /// What is to be known of it since it came back, until something is sent here: how the program
    /// ended, if not as it should, and what is missing.
    pub fn came_back_in_words(&self) -> Vec<String> {
        let back = self.came_back.as_ref().filter(|_| !self.begun.is_used);
        let Some(back) = back else {
            return Vec::new();
        };
        let agent = shown_name(&self.name);
        let how = match back.ended {
            Some(Ended::Itself(None)) => {
                Some("did not start in the terminal, or was ended by force".to_owned())
            }
            Some(Ended::Itself(Some(code))) if code != 0 => {
                Some(format!("ended in the terminal with the status {code}"))
            }
            _ => None,
        };
        let how = how.map(|it| format!("{agent} {it}. Its tab has what it said."));
        let has_failed = how.is_some();
        let how = how.or_else(|| {
            let by_force = back.ended == Some(Ended::ByForce);
            by_force.then(|| ended_by_force(&agent))
        });
        let since = back.since.unwrap_or_default();
        let missing = match since.missing {
            0 => None,
            1 => Some("1 of your messages is not in it any more.".into()),
            many => Some(format!("{many} of your messages are not in it any more.")),
        };
        let is_same = back.since.is_some() && missing.is_none() && !since.has_more;
        let unfinished = (since.has_more && back.is_unfinished).then(|| {
            "What was begun last in the terminal is not finished, or its end was not kept.".into()
        });
        // Of one that did not even run it is no news.
        let same = (is_same && !has_failed).then(|| {
            "Nothing was added to this chat. If you began another in the terminal, it is in Past \
             Chats."
                .to_owned()
        });
        let said = how.into_iter().chain(missing);
        said.chain(unfinished).chain(same).collect()
    }
}
