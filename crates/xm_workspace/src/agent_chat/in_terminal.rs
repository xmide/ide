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

use std::cell::Cell;
use std::path::Path;
use std::rc::{Rc, Weak};

use gpui::{AnyWindowHandle, App, Context, Global, Window};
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
use crate::{AgentKey, Agents, NotificationLevel, SessionStore, Workspace};

/// One that a terminal has, or is about to have, until nobody holds this any more.
pub(crate) struct InTerminal {
    agent: AgentKey,
    pub past: PastSession,
    is_over: Cell<bool>,
}

/// Those of all windows.
#[derive(Default)]
pub(super) struct InTerminals(Vec<Weak<InTerminal>>);

impl Global for InTerminals {}

impl InTerminal {
    fn new(agent: AgentKey, past: PastSession, cx: &mut App) -> Rc<Self> {
        let is_over = Cell::new(false);
        let its = Rc::new(Self {
            agent,
            past,
            is_over,
        });
        let all = &mut cx.default_global::<InTerminals>().0;
        all.retain(|it| it.strong_count() > 0);
        all.push(Rc::downgrade(&its));
        its
    }

    /// Its program has ended.
    pub fn over(&self, cx: &mut App) {
        self.is_over.set(true);
        Self::tell_lists(cx);
    }

    /// Has the lists drawn again: one may be free now.
    pub fn tell_lists(cx: &mut App) {
        cx.default_global::<InTerminals>();
    }

    pub fn has(agent: &AgentKey, past: &PastSession, cx: &App) -> bool {
        let all = cx.try_global::<InTerminals>().map_or(&[][..], |it| &it.0);
        let mut all = all.iter().filter_map(Weak::upgrade);
        all.any(|it| {
            !it.is_over.get() && it.past.is(past) && Agents::may_share_chats(&it.agent, agent, cx)
        })
    }
}

/// Why one is not opened there whatever the user says, if it is so. `agent` is its name.
fn why_not(past: &PastSession, agent: &str, cx: &App) -> Option<String> {
    if !past.is_plain() {
        return Some(format!(
            "What {agent} calls this chat cannot be given to a command. Open it in the panel."
        ));
    }
    let kept = PaidChats::new(&cx.try_global::<SessionStore>()?.0);
    let account = format!("In a terminal {agent} uses its own account. Open it in the panel.");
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

/// The question whether to open one there, with what is another than in the panel.
fn open_in_words(chat: &Chat, past: &PastSession, connectors: usize, cx: &mut App) -> Words {
    let agent = shown_name(&chat.name);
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
    let mut said = vec![format!("{agent} goes on with it in its own interface.")];
    if !not_there.is_empty() {
        let not_there = not_there.join(" or ");
        said.push(format!("There it is not given {not_there}."));
    }
    said.push(format!("{may_differ}, and so what it does without asking."));
    if has_key {
        said.push("It uses its own account, and not the key chosen for its chats.".into());
    }
    let title = title_of(past, NAME_IN_QUESTION);
    let name = (!title.is_empty()).then(|| ShownFolder::new(Path::new::<str>(title.as_ref())));
    Words {
        title: "Open this past chat in a terminal?".into(),
        is_for_good: true,
        text: format!(
            "{}{}\n\nxmide cannot see whether another program has this chat open. If one does, close \
             it there first: both would write in it.",
            if name.is_none() { "It has no name. " } else { "" },
            said.join(" ")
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
        let is_open = InTerminal::has(agent, &past, cx)
            || chats.any(|it| it.read(cx).uses(agent, &past, cx).is_some());
        let is_open = is_open.then(|| {
            "This chat is open in another place, or just was: leave it there first.".into()
        });
        if let Some(why) = is_open.or_else(|| why_not(&past, &name, cx)) {
            return tell(NotificationLevel::Info, why, cx);
        }
        let folder = past.folder().to_path_buf();
        let its = InTerminal::new(agent.clone(), past, cx);
        let opened = self.start_interface(agent, folder, again, Some(its), window, cx);
        cx.spawn(async move |_, cx| {
            opened.await;
            // It may not have been.
            let _ = cx.update(InTerminal::tell_lists);
        })
        .detach();
    }
}
