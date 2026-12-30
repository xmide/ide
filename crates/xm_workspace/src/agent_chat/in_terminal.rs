//! A chat of before goes on in the agent's own interface, in a terminal, as some things work only
//! there (decision-152). The plugin of the agent says with which arguments.
//!
//! - One program at a time has a chat: two would both write in it, and few agents see to that. So one
//!   that a chat has, in any window, is not opened there, and one that a terminal has is left alone
//!   here until its program has ended. Of a program that is not of xmide nothing is known, and the
//!   user is told so.
//! - What the agent calls the chat becomes an argument, so it must not be read as an option or a path
//!   ([`PastSession::is_plain`]).
//! - One that is paid by a key is not opened there, as the agent would use its own account.
//!
//! How a chat that is open here goes there and comes back is in `there_and_back.rs`.

use std::cell::Cell;
use std::path::Path;
use std::rc::{Rc, Weak};

use gpui::{AnyWindowHandle, App, AsyncApp, Context, Entity, Global, WeakEntity, Window};
use xm_agents::PastSession;
use xm_markdown::harmless;
use xm_project::PaidChats;

use super::past::{NAME_IN_QUESTION, title_of};
use super::{AgentChat, Chat};
use crate::agent_terminal::tell;
use crate::agent_tools::ProgramsDoor;
use crate::agents::shown_name;
use crate::shown_folder::ShownFolder;
use crate::ssh_question::Words;
use crate::{AgentKey, Agents, NotificationLevel, SessionStore, TerminalPanel, Workspace};

const IN_PANEL: &str = "Open it in the panel.";

/// One that a terminal has, or is about to have, until nobody holds this any more.
pub(crate) struct InTerminal {
    agent: AgentKey,
    pub past: PastSession,
    /// Where its terminal is.
    workspace: WeakEntity<Workspace>,
    /// Whether its program was told to end, and may not have yet.
    is_leaving: Cell<bool>,
    ended: Cell<Option<Ended>>,
}

/// How the program in the terminal ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// With this code, or by a signal or not even started.
    Itself(Option<i32>),
    /// With its tab, or it was never there.
    Closed,
    /// So too, but it went on after it was told to.
    ByForce,
    /// Its window closes, or xmide quits: nothing comes after it.
    WithXmide,
}

/// What the user is told of an agent that ended so, in the chat or if there is none.
pub(crate) fn ended_by_force(agent: &str) -> String {
    format!(
        "{agent} did not end in the terminal when it was told to, and was ended by force. What it had \
         not written until then is lost."
    )
}

/// Those of all windows.
#[derive(Default)]
pub(super) struct InTerminals(Vec<Weak<InTerminal>>);

impl Global for InTerminals {}

impl InTerminal {
    pub(super) fn new(
        agent: AgentKey,
        past: PastSession,
        workspace: WeakEntity<Workspace>,
        cx: &mut App,
    ) -> Rc<Self> {
        let its = Rc::new(Self {
            agent,
            past,
            workspace,
            is_leaving: Cell::new(false),
            ended: Cell::new(None),
        });
        let all = &mut cx.default_global::<InTerminals>().0;
        all.retain(|it| it.strong_count() > 0);
        all.push(Rc::downgrade(&its));
        its
    }

    /// Its program has ended. What was said first stays.
    pub fn over(&self, ended: Ended, cx: &mut App) {
        self.ended.set(self.ended.get().or(Some(ended)));
        Self::tell_lists(cx);
    }

    /// Its program is told to end, and has a moment to.
    pub fn leaves(&self, cx: &mut App) {
        self.is_leaving.set(true);
        Self::tell_lists(cx);
    }

    pub fn is_leaving(&self) -> bool {
        self.is_leaving.get()
    }

    pub fn ended(&self) -> Option<Ended> {
        self.ended.get()
    }

    /// Shows its terminal, in whichever window that is.
    pub fn show(self: &Rc<Self>, cx: &mut App) {
        let its = self.clone();
        cx.spawn(async move |cx| {
            in_main_window(&its.workspace, cx, |it, window, cx| {
                window.activate_window();
                it.show_terminal_of(&its, window, cx);
            });
        })
        .detach();
    }

    /// Closes its terminal, or has it not opened if that is on its way.
    pub fn close(self: &Rc<Self>, cx: &mut App) {
        let panel = self.workspace.read_with(cx, |it, _| it.terminal_panel());
        let panel = panel.ok().flatten();
        if !panel.is_some_and(|it| it.update(cx, |it, cx| it.close_chat(self, cx))) {
            self.over(Ended::Closed, cx);
        }
    }

    /// Whether a chat went there with it and comes back, or says why it cannot.
    pub fn is_waited_for(self: &Rc<Self>, cx: &App) -> bool {
        let mut chats = AgentChat::all(cx).into_iter();
        chats.any(|it| it.read(cx).went_with(self))
    }

    /// Has the lists drawn again: one may be free now.
    pub fn tell_lists(cx: &mut App) {
        cx.default_global::<InTerminals>();
    }

    pub fn has(agent: &AgentKey, past: &PastSession, cx: &App) -> bool {
        Self::of(agent, past, cx).is_some()
    }

    /// The one of this chat, if a terminal has it.
    pub fn of(agent: &AgentKey, past: &PastSession, cx: &App) -> Option<Rc<Self>> {
        let all = cx.try_global::<InTerminals>().map_or(&[][..], |it| &it.0);
        let mut all = all.iter().filter_map(Weak::upgrade);
        all.find(|it| {
            it.ended.get().is_none()
                && it.past.is(past)
                && Agents::may_share_chats(&it.agent, agent, cx)
        })
    }
}

/// Does `then` in the window that the tabs of a workspace open in.
pub(super) fn in_main_window<R>(
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncApp,
    then: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
) -> Option<R> {
    let main = workspace.read_with(cx, |it, _| it.main_window).ok()?;
    let done = main.update(cx, |_, window, cx| {
        workspace.update(cx, |it, cx| then(it, window, cx))
    });
    done.ok()?.ok()
}

/// Why one is not opened there whatever the user says, if it is so. `agent` is its name.
pub(super) fn why_not(past: &PastSession, agent: &str, cx: &App) -> Option<String> {
    if !past.is_plain() {
        return Some(format!(
            "What {agent} calls this chat cannot be given to a command."
        ));
    }
    let kept = PaidChats::new(&cx.try_global::<SessionStore>()?.0);
    let account = format!("In a terminal {agent} uses its own account.");
    match kept.read(past.id()) {
        Ok(None) => None,
        Ok(Some(_)) => Some(format!("This chat is paid by a key. {account}")),
        Err(why) => {
            let why = harmless(&why);
            Some(format!(
                "What this chat is paid by is not known: {why}. {account}"
            ))
        }
    }
}

/// What is another there than in the panel, for the user, with so many `connectors`.
pub(super) fn not_there(chat: &Chat, connectors: usize, cx: &mut App) -> String {
    let has_tools = !Workspace::agent_tool_sets(&chat.agent, cx).is_empty()
        && (cx.has_global::<ProgramsDoor>()
            || Agents::global(cx).read(cx).takes_tools(&chat.agent) != Some(false));
    let connectors = match connectors {
        0 => None,
        1 => Some("your connector".to_owned()),
        many => Some(format!("your {many} connectors")),
    };
    let not_there = has_tools.then(|| "the tools of xmide".to_owned());
    let not_there: Vec<_> = not_there.into_iter().chain(connectors).collect();
    let agents = Agents::global(cx).read(cx);
    let has_key = agents.provider(&chat.agent).is_some();
    let its = agents.agent(&chat.agent);
    let has_role = its.is_some_and(|it| {
        let roles = it.roles.as_ref();
        roles.is_some_and(|it| it.session_option.is_some())
    });
    let may_differ = match has_role {
        true => "Its role and its mode may be others",
        false => "Its mode may be another",
    };
    let mut said = Vec::new();
    if !not_there.is_empty() {
        let not_there = not_there.join(" or ");
        said.push(format!("There it is not given {not_there}."));
    }
    said.push(format!("{may_differ}, and so what it does without asking."));
    if has_key {
        said.push("It uses its own account, and not the key chosen for its chats.".into());
    }
    said.join(" ")
}

/// The question whether to open one there.
fn open_in_words(chat: &Chat, past: &PastSession, connectors: usize, cx: &mut App) -> Words {
    let agent = shown_name(&chat.name);
    let title = title_of(past, NAME_IN_QUESTION);
    let name = (!title.is_empty()).then(|| ShownFolder::new(Path::new::<str>(title.as_ref())));
    Words {
        title: "Open this past chat in a terminal?".into(),
        is_for_good: true,
        text: format!(
            "{}{agent} goes on with it in its own interface. {}\n\nxmide cannot see whether another program has this chat open. If one does, close \
             it there first: both would write in it.",
            if name.is_none() { "It has no name. " } else { "" },
            not_there(chat, connectors, cx)
        )
        .into(),
        folder: name,
    }
}

impl AgentChat {
    /// Asks the user, and then opens the one at this place of the list in a terminal.
    pub fn ask_to_open_in_terminal(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        let past = self.free_past(at, "open", |_| true, cx);
        let Some((past, chat)) = past.zip(self.chat()) else {
            return;
        };
        if let Some(why) = why_not(&past, &shown_name(&chat.name), cx) {
            let why = format!("{why} {IN_PANEL}");
            return tell(NotificationLevel::Info, why, cx);
        }
        let (number, window) = (chat.number, window.window_handle());
        let connectors = chat.count_connectors(cx);
        cx.spawn(async move |this, cx| {
            let connectors = connectors.await;
            let _ = this.update(cx, |this, cx| {
                let Some(chat) = this.chat().filter(|it| it.number == number) else {
                    return;
                };
                let words = open_in_words(chat, &past, connectors, cx);
                this.ask_of_past(words, ["Do Not Open", "Open It"], cx, move |this, cx| {
                    this.open_in_terminal(number, &past, window, cx);
                });
            });
        })
        .detach();
    }

    /// The user said yes, maybe long after they were asked.
    fn open_in_terminal(
        &mut self,
        number: u64,
        past: &PastSession,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let chat = self.chat().filter(|it| it.number == number);
        let at = chat.and_then(|it| it.past_rows.iter().position(|it| it.past.is(past)));
        let Some(at) = at else {
            let text = "The chat was not opened: it is not in the list any more.";
            return tell(NotificationLevel::Info, text.into(), cx);
        };
        let past = self.free_past(at, "open", |_| true, cx);
        let Some((past, chat)) = past.zip(self.chat()) else {
            return;
        };
        let (agent, workspace) = (chat.agent.clone(), self.workspace.clone());
        // It looks at the chats of all windows, and this one is being changed.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                workspace.update(cx, |it, cx| {
                    it.open_past_interface(&agent, past, None, window, cx);
                })
            });
        });
    }
}

impl Workspace {
    /// Opens a chat of before in the agent's own interface in a terminal, if nothing of xmide has it;
    /// `again` in the terminal with this id, where it was before.
    pub(crate) fn open_past_interface(
        &mut self,
        agent: &AgentKey,
        past: PastSession,
        again: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let its = Agents::global(cx).read(cx).agent(agent);
        let name = its.map_or_else(|| "The agent".into(), |it| shown_name(&it.name));
        let mut chats = AgentChat::all(cx).into_iter();
        let this = cx.weak_entity();
        // The one that came back from there goes again.
        let here = |it: &Entity<AgentChat>| it.read(cx).number_of(&this, agent, &past);
        let here = again.and_then(|_| chats.find_map(|it| Some((here(&it)?, it))));
        if let Some((number, chat)) = here {
            // It looks at this window.
            return cx.defer(move |cx| chat.update(cx, |it, cx| it.go_there(number, again, cx)));
        }
        let mut chats = AgentChat::all(cx).into_iter();
        let is_open = InTerminal::has(agent, &past, cx)
            || chats.any(|it| it.read(cx).uses(agent, &past, cx).is_some());
        let is_open = is_open.then(|| {
            "This chat is open in another place, or just was: leave it there first.".into()
        });
        let why = || Some(format!("{} {IN_PANEL}", why_not(&past, &name, cx)?));
        if let Some(why) = is_open.or_else(why) {
            return tell(NotificationLevel::Info, why, cx);
        }
        let folder = past.folder().to_path_buf();
        let its = InTerminal::new(agent.clone(), past, this, cx);
        let opened = self.start_interface(agent, folder, again, Some(its), window, cx);
        cx.spawn(async move |_, cx| {
            opened.await;
            // It may not have been.
            let _ = cx.update(InTerminal::tell_lists);
        })
        .detach();
    }
}

impl Workspace {
    fn show_terminal_of(
        &mut self,
        its: &Rc<InTerminal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = self.terminal_panel()
            && panel.update(cx, |it, cx| it.select_chat(its, cx))
        {
            self.show_bottom_panel(&TerminalPanel::ID.into(), window, cx);
        }
    }
}
