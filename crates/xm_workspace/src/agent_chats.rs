//! The chats of a window with coding agents, of which one is shown.
//!
//! Each is a chat ([`AgentChat`]), with an agent of its own, and a panel ([`AgentsPanel`]), which
//! has all that goes with that chat only: what is written, what waits, how far it was scrolled.
//! What is in the dock is this: it draws the panel of the one that is shown and, from two on, a
//! line over it with all of them. The others go on, and what one of them asks is not drawn, so
//! nothing answers it.
//!
//! See decision-140. There is one from the start, also while no agent was chosen in it. New Chat
//! goes to the place that has no chat, and makes one only if there is none. A place without a chat
//! goes when another is shown, unless something is written in it.
//!
//! Of all of them are the end, with the window, its folder or the application, and how many need
//! the user. Of the one that is shown is the rest that the window has of agents: its commands, and
//! the tree.
//!
//! What is said of a chat in the line, on the tab of the panel and in the status bar is kept here
//! ([`Said`]). A window is drawn again when something changes that it read while it was drawn: so
//! it reads this, and not the chats, which change with each word of their agents.

use std::time::{Duration, Instant};

use async_channel::Receiver;
use gpui::{
    App, AsyncApp, ClickEvent, Context, Div, Entity, EntityId, FocusHandle, Focusable, Pixels,
    Render, ScrollHandle, SharedString, Stateful, Subscription, WeakEntity, Window, canvas, div,
    prelude::*, px,
};
use xm_editor::EditorOptions;
use xm_icons::Icon;
use xm_ssh::QuestionKind;
use xm_theme::ThemeColors;

use crate::activity_bar::PanelDock;
use crate::agent_chat::{AgentChat, Away, Chat, ChatState, FAILED, Name};
use crate::agent_terminal::tell;
use crate::agents_panel::{NEEDS_YOU, Whole, name_in_line, state_in_word};
use crate::closing_agents::look_at_question;
use crate::files::in_open_window;
use crate::icon_button::row_button;
use crate::owner_icons::render_icon;
use crate::ssh_question::{AskedBy, Words, ask_in, withdraw_unheard};
use crate::tabs::{TabState, tab, tab_row, tab_strip};
use crate::{AgentsPanel, NotificationLevel, OwnerIcon, Workspace};

/// How high the line of the chats is, and how wide each in it: the same for all, so that what one
/// says does not move the others under the pointer.
const LINE_HEIGHT: Pixels = px(40.0);
const WIDTH: Pixels = px(124.0);
/// How many letters of a name are kept: more than fit there, for what is beside the pointer.
pub(crate) const NAME_LENGTH: usize = 120;
/// How long a chat is shown before it can be left: its cross is where that of another was.
const NOT_YET: Duration = Duration::from_millis(500);

/// The question whether to leave a chat, while it is asked.
struct Leaving {
    chat: EntityId,
    number: u64,
    /// Closed, it is asked no more.
    answered: Receiver<Option<String>>,
}

/// What is done with the chats in the window that the panel is in.
type InPanel = fn(&mut Workspace, &mut Window, &mut Context<Workspace>);

struct One {
    chat: Entity<AgentChat>,
    panel: Entity<AgentsPanel>,
    said: Said,
    /// See [`Chat::edits`].
    edits: u64,
    _changed: Subscription,
}

/// What is said of a chat where it is not drawn itself.
#[derive(Clone, PartialEq)]
struct Said {
    /// `None` while none was chosen.
    agent: Option<(SharedString, Option<OwnerIcon>)>,
    name: Name,
    state: (&'static str, Icon),
    /// How many answers it needs, and how many of them its agent waits for.
    needs: [usize; 2],
    can_stop: bool,
}

pub(crate) struct AgentChats {
    workspace: WeakEntity<Workspace>,
    /// Never none.
    all: Vec<One>,
    shown: usize,
    /// When another was shown last.
    since: Option<Instant>,
    /// Those whose place is gone, until the agent has ended: something has to end it if the
    /// application quits before.
    ending: Vec<One>,
    leaving: Option<Leaving>,
    line: ScrollHandle,
    /// How wide the line was when the one that is shown was brought into view.
    width: Option<Pixels>,
    /// How many times this was drawn.
    #[cfg(test)]
    pub draws: usize,
}

impl Said {
    fn of(chat: &AgentChat, is_written: bool) -> Self {
        let Some(it) = chat.chat() else {
            return Self {
                agent: None,
                name: Name::ours("New Chat"),
                state: match is_written {
                    true => ("Draft", Icon::Ellipsis),
                    false => ("No agent yet", Icon::Minus),
                },
                needs: [0; 2],
                can_stop: false,
            };
        };
        let needs = [chat.needs_user(), it.waiting()];
        let own = it.own_state();
        let is_at_work = it.state() == ChatState::Ready && it.has_subagents_at_work();
        Self {
            agent: Some((it.name.clone(), it.icon().cloned())),
            name: it.own_name(NAME_LENGTH),
            state: match needs {
                [0, _] if is_at_work && own.0 != FAILED => ("Running", Icon::Play),
                [0, _] => own,
                _ => (NEEDS_YOU, Icon::TriangleAlert),
            },
            needs,
            can_stop: it.can_stop(),
        }
    }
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
        Self {
            said: Said::of(chat.read(cx), false),
            edits: 0,
            _changed: cx.observe(&chat, |this, chat, cx| this.heard(&chat, cx)),
            chat,
            panel,
        }
    }

    /// What the user is asked before the chat with this number is left, if they are.
    fn leave_in_words(&self, number: u64, cx: &App) -> Option<Words> {
        let its = self.chat.read(cx).chat();
        let (needs, has_message) = self.waits(cx);
        let its = its.filter(|it| it.number == number)?;
        its.leave_in_words(needs, has_message)
    }

    /// How many answers it needs, and whether a message waits to be sent.
    fn waits(&self, cx: &App) -> (usize, bool) {
        let has_message = self.panel.read(cx).waiting.message.is_some();
        (self.chat.read(cx).needs_user(), has_message)
    }

    /// Whether nothing is lost without it.
    fn is_unused(&self, cx: &App) -> bool {
        self.chat.read(cx).chat().is_none() && !self.panel.read(cx).is_written(cx)
    }
}

impl AgentChats {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            all: vec![One::new(workspace.clone(), window, cx)],
            workspace,
            shown: 0,
            since: None,
            ending: Vec::new(),
            leaving: None,
            line: ScrollHandle::new(),
            width: None,
            #[cfg(test)]
            draws: 0,
        }
    }

    /// Another one, which is not shown.
    #[cfg(test)]
    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<AgentsPanel> {
        self.all.push(One::new(self.workspace.clone(), window, cx));
        cx.notify();
        self.all[self.all.len() - 1].panel.clone()
    }

    /// What the line says of each: its name, if that is not in the words of xmide, and how it goes.
    #[cfg(test)]
    pub fn in_line(&self) -> Vec<(SharedString, bool, &'static str)> {
        let all = self.all.iter().map(|it| &it.said);
        all.map(|it| (it.name.text.clone(), it.name.is_its, it.state.0))
            .collect()
    }

    #[cfg(test)]
    pub fn panels(&self) -> impl Iterator<Item = &Entity<AgentsPanel>> {
        self.all.iter().map(|it| &it.panel)
    }

    pub fn panel(&self) -> &Entity<AgentsPanel> {
        &self.all[self.shown].panel
    }

    pub fn chat(&self) -> &Entity<AgentChat> {
        &self.all[self.shown].chat
    }

    /// The chats that ask before they are left, each with how many answers it needs and whether a
    /// message waits to be sent.
    pub fn going<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = (&'a Chat, usize, bool)> {
        self.all.iter().filter_map(|it| {
            let (chat, (needs, has_message)) = (it.chat.read(cx).chat()?, it.waits(cx));
            let asks = chat.asks_before_it_ends(needs, has_message);
            asks.then_some((chat, needs, has_message))
        })
    }

    /// How many go on in a terminal.
    pub fn in_terminals(&self, cx: &App) -> usize {
        let chats = self.all.iter().filter_map(|it| it.chat.read(cx).chat());
        let there = |it: &&Chat| matches!(it.away(), Some(Away::There | Away::Ending(_)));
        chats.filter(there).count()
    }

    /// All that may have an agent, also those that were left and have no place any more.
    pub fn chats(&self) -> impl Iterator<Item = &Entity<AgentChat>> {
        self.all.iter().chain(&self.ending).map(|it| &it.chat)
    }

    /// Those that have a place, as the line has them.
    pub fn in_order(&self) -> impl Iterator<Item = &Entity<AgentChat>> {
        self.all.iter().map(|it| &it.chat)
    }

    pub fn is_only_one(&self) -> bool {
        self.all.len() == 1
    }

    fn place_of(&self, chat: EntityId) -> Option<usize> {
        self.all.iter().position(|it| it.chat.entity_id() == chat)
    }

    /// A chat changed. This says so only if what is said of it here is another.
    fn heard(&mut self, chat: &Entity<AgentChat>, cx: &mut Context<Self>) {
        self.ending.retain(|it| !it.chat.read(cx).is_alone());
        let asked = self.leaving.as_ref();
        if let Some(asked) = asked.filter(|it| it.chat == chat.entity_id())
            && let Some(at) = self.place_of(asked.chat)
            && self.all[at].leave_in_words(asked.number, cx).is_none()
        {
            self.ask_no_more(cx);
        }
        cx.defer(look_at_question);
        let Some(at) = self.place_of(chat.entity_id()) else {
            return;
        };
        let one = &mut self.all[at];
        // Its folder was left, or is not to be worked in.
        if at != self.shown && one.is_unused(cx) {
            self.remove(at, cx);
            self.tell_edits(cx);
            return cx.notify();
        }
        let said = Said::of(chat.read(cx), one.panel.read(cx).is_written(cx));
        let edits = chat.read(cx).chat().map_or(0, Chat::edits);
        let are_other = std::mem::replace(&mut one.edits, edits) != edits || one.said != said;
        if one.said != said {
            one.said = said;
            cx.notify();
        }
        if are_other {
            self.tell_edits(cx);
        }
    }

    /// Others may be in the list of the chat that is shown, or another edited what is in it.
    fn tell_edits(&self, cx: &mut Context<Self>) {
        let panel = self.panel().clone();
        // It looks at all of them, and this is being updated.
        cx.defer(move |cx| panel.update(cx, |it, cx| it.look_beside(cx)));
    }

    /// Takes back the question whether to leave a chat: what it says is not so any more.
    pub(crate) fn ask_no_more(&mut self, cx: &mut Context<Self>) {
        if let Some(asked) = self.leaving.take() {
            asked.answered.close();
            cx.defer(withdraw_unheard);
        }
    }

    fn remove(&mut self, at: usize, cx: &App) {
        let one = self.all.remove(at);
        self.shown -= usize::from(self.shown > at);
        if !one.chat.read(cx).is_alone() {
            self.ending.push(one);
        }
    }

    /// The place without a chat: the one there is, or another at the end.
    fn new_place(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let is_free = |it: &One| it.said.agent.is_none();
        let free = Some(self.shown).filter(|it| is_free(&self.all[*it]));
        let free = free.or_else(|| self.all.iter().position(is_free));
        free.unwrap_or_else(|| {
            self.all.push(One::new(self.workspace.clone(), window, cx));
            self.all.len() - 1
        })
    }

    /// Another place in which nothing is written.
    pub fn unused_place(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<AgentsPanel> {
        let at = self.all.iter().position(|it| it.is_unused(cx));
        let at = at.unwrap_or_else(|| {
            self.all.push(One::new(self.workspace.clone(), window, cx));
            self.all.len() - 1
        });
        self.all[at].panel.clone()
    }

    /// The number of another chat that is called as one that is here.
    pub fn next_number(&self, name: &Name, cx: &App) -> usize {
        let all = self.all.iter().filter_map(|it| it.chat.read(cx).chat());
        let all = all.map(|it| it.own_name(NAME_LENGTH));
        let alike = all.filter(|it| it.text == name.text);
        alike.filter_map(|it| it.nth).max().unwrap_or(1) + 1
    }

    /// The one that needs the user and is next to be shown: the one that is shown, unless the user
    /// sees it, and then those after it.
    fn next_asking(&self, is_seen: bool) -> Option<usize> {
        let first = self.shown + usize::from(is_seen);
        let mut all = (first..first + self.all.len()).map(|it| it % self.all.len());
        all.find(|it| self.all[*it].said.needs[0] > 0)
    }

    /// Shows the one at this place. What it asks is new to the user, however long it has waited,
    /// and the keyboard goes to it if it was in the one before.
    fn show(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.panel().clone();
        before.update(cx, |it, cx| it.drop_large_picture(cx));
        let before = before.read(cx).focus_handle.clone();
        let had_keyboard = before.contains_focused(window, cx);
        let enter = self.panel().read(cx).enter_last;
        let last = std::mem::replace(&mut self.shown, at);
        self.panel().clone().update(cx, |it, cx| {
            it.ask_anew(cx);
            if last != at {
                // One that is still down does not send what is written here.
                it.enter_down = enter;
            }
        });
        if had_keyboard {
            window.focus(&self.focus_handle(cx));
        }
        if last != at {
            // Others may have been made or ended since.
            self.chat().clone().update(cx, |it, cx| it.look_again(cx));
            self.since = Some(cx.background_executor().now());
            if self.all[last].is_unused(cx) {
                self.remove(last, cx);
            }
        }
        self.width = None;
        cx.notify();
    }

    /// How many answers all of them need.
    pub fn needs_user(&self) -> usize {
        self.all.iter().map(|it| it.said.needs[0]).sum()
    }

    /// Whether there is one that can be told to stop.
    pub fn can_stop(&self) -> bool {
        self.all.iter().any(|it| it.said.can_stop)
    }

    /// Who waits for an answer of the user, if somebody does.
    pub fn who_asks(&self) -> Option<String> {
        let mut asking = self.all.iter().filter(|it| it.said.needs[0] > 0);
        let first = &asking.next()?.said;
        let (name, _) = first.agent.as_ref()?;
        Some(match (first.needs[1], asking.count()) {
            (0, 0) => format!("Your message to {name} waits for your answer"),
            (_, 0) => format!("{name} waits for your answer"),
            (_, others) => format!("{} chats wait for your answer", others + 1),
        })
    }

    /// All of them, from two on: which agent, what tells it from another with the same one, and
    /// how it goes. Those that do not fit are scrolled to.
    fn render_line(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let window_id = window.window_handle().window_id();
        let code_font = EditorOptions::of_window(window_id, None, cx).font_family;
        let all = (0..self.all.len()).map(|at| self.render_one(at, &code_font, &colors, cx));
        let row = tab_row("agent-chats", px(6.0), &self.line).children(all);
        // How wide it is, is known only here.
        let this = cx.weak_entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.width != Some(bounds.size.width) {
                        this.width = Some(bounds.size.width);
                        this.line.scroll_to_item(this.shown);
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        );
        tab_strip(LINE_HEIGHT, &colors)
            .debug_selector(|| "agent-line".into())
            .relative()
            .px_2()
            .gap_1()
            .child(measure.absolute().size_full())
            .child(row)
            .child(new_chat_button(self.workspace.clone(), cx))
    }

    fn render_one(
        &self,
        at: usize,
        code_font: &SharedString,
        colors: &ThemeColors,
        cx: &App,
    ) -> Stateful<Div> {
        let One { chat, said, .. } = &self.all[at];
        let chat = chat.entity_id();
        let state = match at == self.shown {
            true => TabState::Active,
            false => TabState::Inactive,
        };
        let icon = said
            .agent
            .as_ref()
            .map(|(name, icon)| render_icon(icon.as_ref(), name, px(16.0), colors.text, cx));
        let words = div()
            .flex_1()
            .min_w_0()
            .child(name_in_line(said.name.clone(), code_font, colors))
            .child(state_in_word(
                format!("agent-chat-state-{at}"),
                said.state,
                colors,
            ));
        let agent = said.agent.as_ref().map(|it| format!("{}: ", it.0));
        let whole = Whole {
            name: said.name.clone(),
            over: None,
            said: [None, None],
            state: agent.unwrap_or_default() + said.state.0,
            code_font: code_font.clone(),
        };
        let workspace = self.workspace.clone();
        tab(format!("agent-chat-{at}"), state, colors)
            .id(("agent-chat", chat))
            .w(WIDTH)
            .text_size(px(11.0))
            .children(icon)
            .child(words)
            .tooltip(move |_, cx| cx.new(|_| whole.clone()).into())
            .on_click(move |click: &ClickEvent, window, cx| {
                // The second of two was for what was there before the line moved.
                if click.click_count() == 1 {
                    let _ = workspace.update(cx, |it, cx| {
                        it.go_to_agent_chat(chat, window, cx);
                    });
                }
            })
    }
}

impl Focusable for AgentChats {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.panel().focus_handle(cx)
    }
}

impl Render for AgentChats {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.draws += 1;
        }
        let line = (!self.is_only_one()).then(|| self.render_line(window, cx));
        let panel = div().flex_1().min_h_0().child(self.panel().clone());
        let root = div().key_context("Agents");
        let root = root.size_full().flex().flex_col();
        root.children(line).child(panel)
    }
}

/// At the end of the line or, with one chat, in the head of the panel.
pub(crate) fn new_chat_button(workspace: WeakEntity<Workspace>, cx: &App) -> Stateful<Div> {
    let button = row_button("agent-new-chat".into(), "New Chat".into(), Icon::Plus, cx);
    button.on_click(move |_, window, cx| {
        let _ = workspace.update(cx, |it, cx| it.new_agent_chat(window, cx));
    })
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
        let next = its.next_asking(is_seen);
        if let Some(next) = next.filter(|it| *it != its.shown) {
            self.show_agent_chat(next, window, cx);
        }
    }

    /// Has the chat at this place shown in the panel. The tree hears of it.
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
    }

    /// The user goes to this chat: it is shown, and has the keyboard.
    pub(crate) fn go_to_agent_chat(
        &mut self,
        chat: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chats) = self.agent_chats.clone() else {
            return;
        };
        if let Some(at) = chats.read(cx).place_of(chat) {
            self.show_agent_chat(at, window, cx);
            window.focus(&chats.focus_handle(cx));
        }
    }

    /// Whether there is another one to go to.
    pub(crate) fn has_several_agent_chats(&self, cx: &App) -> bool {
        let chats = self.agent_chats.as_ref();
        chats.is_some_and(|it| !it.read(cx).is_only_one())
    }

    /// Goes to the chat after the one that is shown in the line, or to the one before it, and
    /// round at the end. With one chat there is nothing to do.
    pub(crate) fn step_agent_chat(
        &mut self,
        is_next: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let step: InPanel = match is_next {
            true => |it, window, cx| it.show_beside(1, window, cx),
            false => |it, window, cx| it.show_beside(-1, window, cx),
        };
        if self.has_several_agent_chats(cx) {
            self.with_agents_shown(step, window, cx);
        }
    }

    /// The choice of an agent for another chat, in the panel, from wherever the user is.
    pub(crate) fn start_agent_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_agents_shown(Self::new_agent_chat, window, cx);
    }

    /// Shows the Agents panel with the keyboard in it, and does `then` in its window.
    fn with_agents_shown(&mut self, then: InPanel, window: &mut Window, cx: &mut Context<Self>) {
        let show = move |it: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            it.show_agents(window, cx);
            then(it, window, cx);
        };
        if !self.in_dock_window(PanelDock::Secondary, window, cx, show) {
            show(self, window, cx);
        }
    }

    fn show_beside(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chats) = &self.agent_chats else {
            return;
        };
        let its = chats.read(cx);
        let at = its.shown as isize + by;
        let next = &its.all[at.rem_euclid(its.all.len() as isize) as usize];
        self.go_to_agent_chat(next.chat.entity_id(), window, cx);
    }

    /// The choice of an agent, for a chat beside those there are.
    pub(crate) fn new_agent_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chats) = self.agent_chats.clone() else {
            return;
        };
        let at = chats.update(cx, |it, cx| it.new_place(window, cx));
        let chat = chats.read(cx).all[at].chat.entity_id();
        self.go_to_agent_chat(chat, window, cx);
    }

    /// Leaves the chat that is shown, and no other: at once, or once the user says so if it is at
    /// work or needs them.
    pub(crate) fn leave_agent_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chats) = self.agent_chats.clone() else {
            return;
        };
        let its = chats.read(cx);
        let now = cx.background_executor().now();
        if its.since.is_some_and(|it| now.duration_since(it) < NOT_YET) {
            return;
        }
        let chat = its.chat().clone();
        let number = chat.read(cx).chat().map(|it| it.number);
        let one = &its.all[its.shown];
        match number.and_then(|it| Some((it, one.leave_in_words(it, cx)?))) {
            Some((number, words)) => Self::ask_to_leave(chats, chat, number, words, window, cx),
            None => self.leave_now(chats, chat, window, cx),
        }
    }

    /// Asks over the window, as before a past chat is deleted: no key says yes.
    fn ask_to_leave(
        chats: Entity<AgentChats>,
        chat: Entity<AgentChat>,
        number: u64,
        words: Words,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let id = chat.entity_id();
            // Without a window: the question is over the main one, which may be this.
            let app: &mut AsyncApp = cx;
            // The cross of a panel in a window of its own can be pressed again meanwhile.
            chats.update(app, AgentChats::ask_no_more).ok()?;
            let answered = app.update(|cx| {
                let workspace = this.upgrade()?;
                let (kind, buttons) = (QuestionKind::YesOrNo, ["Cancel", "Leave Chat"]);
                Some(ask_in(&workspace, words, kind, buttons, AskedBy::Xmide, cx))
            });
            let answered = answered.ok()??;
            let asked = Leaving {
                chat: id,
                number,
                answered: answered.clone(),
            };
            chats.update(app, |it, _| it.leaving = Some(asked)).ok()?;
            let answer = answered.recv().await.ok()?;
            in_open_window(&this, cx, |this, window, cx| {
                chats.update(cx, |it, _| it.leaving = None);
                let is_there = chat.read(cx).chat().is_some_and(|it| it.number == number);
                if is_there && answer.as_deref() == Some("yes") {
                    return this.leave_now(chats, chat, window, cx);
                }
                // The click on the cross took the keyboard out of the box, or the question.
                let its = chats.read(cx).panel().clone();
                if its.read(cx).focus_handle.is_focused(window) {
                    window.focus(&its.focus_handle(cx));
                }
            })
        })
        .detach();
    }

    /// With several its place goes too, unless something is written there, and the next one is
    /// shown if it was.
    fn leave_now(
        &mut self,
        chats: Entity<AgentChats>,
        chat: Entity<AgentChat>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let its = chats.read(cx);
        if its.chat() == &chat {
            window.focus(&its.panel().read(cx).focus_handle);
        }
        chat.update(cx, |it, cx| it.leave(cx));
        let this = cx.weak_entity();
        // Once the panel has put a message that waited back in the box.
        window.defer(cx, move |window, cx| {
            let _ = this.update(cx, |this, cx| {
                let its = chats.read(cx);
                let is_shown = its.chat() == &chat;
                if !is_shown || its.is_only_one() || !its.all[its.shown].is_unused(cx) {
                    return;
                }
                let next = match its.shown + 1 < its.all.len() {
                    true => its.shown + 1,
                    false => its.shown - 1,
                };
                if let Some(notice) = chat.read(cx).notice.clone() {
                    tell(NotificationLevel::Warning, notice, cx);
                }
                this.show_agent_chat(next, window, cx);
            });
        });
    }
}
