//! The chats of a window with coding agents, of which one is shown.
//!
//! Each is a chat ([`AgentChat`]), with an agent of its own, and a panel ([`AgentsPanel`]), which
//! has all that goes with that chat only: what is written, what waits, how far it was scrolled.
//! What is in the dock is this: it draws the panel of the one that is shown, and nothing else. The
//! others go on, and what one of them asks is not drawn, so nothing answers it.
//!
//! See decision-140. There is one from the start, also while no agent was chosen in it. The user
//! has no way to a second one yet (TASK-544.7).
//!
//! Of all of them are the end, with the window, its folder or the application, and how many need
//! the user. Of the one that is shown is the rest that the window has of agents: its commands, and
//! the tree.

use gpui::{App, Context, Entity, FocusHandle, Focusable, Render, WeakEntity, Window, prelude::*};

use crate::activity_bar::PanelDock;
use crate::agent_chat::AgentChat;
use crate::{AgentsPanel, Workspace};

struct One {
    chat: Entity<AgentChat>,
    panel: Entity<AgentsPanel>,
}

pub(crate) struct AgentChats {
    /// Never none.
    all: Vec<One>,
    shown: usize,
}

impl One {
    fn new(
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<AgentChats>,
    ) -> Self {
        let chat = cx.new(|cx| AgentChat::new(workspace.clone(), cx));
        let its = chat.clone();
        let panel = cx.new(|cx| AgentsPanel::new(workspace, its, window, cx));
        Self { chat, panel }
    }
}

impl AgentChats {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            all: vec![One::new(workspace, window, cx)],
            shown: 0,
        }
    }

    /// Another one, which is not shown.
    #[cfg(test)]
    pub fn add(
        &mut self,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<AgentsPanel> {
        self.all.push(One::new(workspace, window, cx));
        // The window draws again for a chat only once it has looked at it.
        cx.notify();
        self.all[self.all.len() - 1].panel.clone()
    }

    pub fn panel(&self) -> &Entity<AgentsPanel> {
        &self.all[self.shown].panel
    }

    pub fn chat(&self) -> &Entity<AgentChat> {
        &self.all[self.shown].chat
    }

    pub fn chats(&self) -> impl Iterator<Item = &Entity<AgentChat>> {
        self.all.iter().map(|it| &it.chat)
    }

    /// The one that needs the user and is next to be shown: the one that is shown, unless the user
    /// sees it, and then those after it.
    fn next_asking(&self, is_seen: bool, cx: &App) -> Option<usize> {
        let first = self.shown + usize::from(is_seen);
        let mut all = (first..first + self.all.len()).map(|it| it % self.all.len());
        all.find(|it| self.all[*it].chat.read(cx).needs_user() > 0)
    }

    /// Shows the one at this place. What it asks is new to the user, however long it has waited,
    /// and the keyboard goes to it if it was in the one before.
    fn show(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.panel().read(cx).focus_handle.clone();
        let had_keyboard = before.contains_focused(window, cx);
        self.shown = at;
        self.panel().clone().update(cx, |it, cx| it.ask_anew(cx));
        if had_keyboard {
            window.focus(&self.focus_handle(cx));
        }
        cx.notify();
    }
}

impl Focusable for AgentChats {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.panel().focus_handle(cx)
    }
}

impl Render for AgentChats {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.panel().clone()
    }
}

impl Workspace {
    /// The chat that is shown in the Agents panel, or would be if that was.
    pub(crate) fn agent_chat<'a>(&self, cx: &'a App) -> Option<&'a Entity<AgentChat>> {
        Some(self.agent_chats.as_ref()?.read(cx).chat())
    }

    pub(crate) fn all_agent_chats<'a>(
        &self,
        cx: &'a App,
    ) -> impl Iterator<Item = &'a Entity<AgentChat>> + use<'a> {
        let all = self.agent_chats.as_ref().map(|it| it.read(cx));
        all.into_iter().flat_map(AgentChats::chats)
    }

    /// The panel of that chat, once the Agents panel is the one of its dock, whose window this is.
    pub(crate) fn shown_agents_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<AgentsPanel>> {
        let view = self.dock_panel_view(PanelDock::Secondary, window, cx)?;
        let chats = view.downcast::<AgentChats>().ok()?;
        Some(chats.read(cx).panel().clone())
    }

    /// Whether the user sees that chat, and not a subagent of its.
    pub(crate) fn is_agent_chat_seen(&self, cx: &App) -> bool {
        !self.is_subagent_read(cx)
            && self.is_secondary_dock_shown()
            && self.active_secondary_panel() == Some(&AgentsPanel::ID.into())
    }

    /// Has the chat shown that needs the user, each in turn if several do: the one that is shown
    /// first, unless it `is_seen`.
    pub(crate) fn turn_to_asking_chat(
        &mut self,
        is_seen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chats) = self.agent_chats.clone() else {
            return;
        };
        let its = chats.read(cx);
        let next = its.next_asking(is_seen, cx);
        if let Some(next) = next.filter(|it| *it != its.shown) {
            self.show_agent_chat(next, window, cx);
        }
    }

    /// Has the chat at this place shown wherever one is: in the panel and in the tree.
    pub(crate) fn show_agent_chat(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chats) = &self.agent_chats else {
            return;
        };
        chats.update(cx, |it, cx| it.show(at, window, cx));
        let chat = chats.read(cx).chat().clone();
        if let Some(tree) = self.agent_tree.as_ref().and_then(WeakEntity::upgrade) {
            tree.update(cx, |it, cx| it.turn_to(chat, cx));
        }
    }
}
