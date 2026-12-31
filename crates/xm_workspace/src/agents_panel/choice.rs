//! Choosing with the keyboard where the panel has no chat: one thing is chosen among the agents
//! and what goes with each, and Enter does what a click on it does.
//!
//! What is under each other is reached with Up and Down, and the terminal of an agent, which is
//! at the end of its line, with Right, as is who pays, beside the chats of before. The chosen one is known by what it is and not by its
//! place: agents are found late, and come between the others.
//!
//! An agent is a program that is started: an Enter that is held starts none, nor does one that
//! may be meant for what was there a moment ago.

use std::time::Instant;

use gpui::{
    AnyWindowHandle, App, Context, Div, Focusable, KeyDownEvent, ScrollHandle, Styled,
    Subscription, Window, div, prelude::*, px,
};
use xm_theme::ThemeColors;

use super::AgentsPanel;
use super::offered::{NOT_YET, Offered};
use super::paid_by::{Payer, Payers};
use crate::agent_chat::Aim;
use crate::{AgentKey, Agents, NoLaunch, Workspace};

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Choice {
    /// A new chat with it.
    Agent(AgentKey),
    Terminal(AgentKey),
    /// With what is to be there, and the line that gets it.
    Install(AgentKey, String, String),
    /// This page of its maker, which says how it is got without a line.
    Page(AgentKey, String),
    Past(AgentKey),
    /// Shows who can pay for the next chat with it, or hides them.
    Payers(AgentKey),
    /// This provider pays for the next chat, or the account of the agent.
    PaidBy(AgentKey, Option<String>),
    Others,
    Look,
}

impl Choice {
    fn agent(&self) -> Option<&AgentKey> {
        match self {
            Self::Agent(it) | Self::Terminal(it) | Self::Install(it, ..) | Self::Past(it) => {
                Some(it)
            }
            Self::Page(it, _) | Self::Payers(it) | Self::PaidBy(it, _) => Some(it),
            Self::Others | Self::Look => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Choices {
    /// What can be chosen, as it was drawn last: line by line. And in which folder.
    lines: Vec<Vec<Choice>>,
    folder: Option<String>,
    /// `None` until the user chose, and what may not be there now.
    pub(super) last: Option<Choice>,
    /// Since when the keyboard is here, and all that can be chosen as it is.
    since: Option<Instant>,
    /// Hears that the keyboard comes, in the window that the panel is in.
    focused: Option<(AnyWindowHandle, Subscription)>,
    pub(super) scroll: ScrollHandle,
    is_to_show: bool,
}

impl Choices {
    /// To be called as they are drawn.
    pub fn update(
        &mut self,
        offered: &Offered,
        payers: &Payers,
        agents: &Agents,
        folder: Option<String>,
        now: Instant,
    ) {
        let before = std::mem::take(&mut self.lines);
        for (key, missing) in &offered.rows {
            let is_there = missing.is_none();
            let start = is_there.then(|| Choice::Agent(key.clone()));
            let terminal = agents.own_interface(key).is_ok();
            let terminal = terminal.then(|| Choice::Terminal(key.clone()));
            let install = match missing {
                Some(NoLaunch::NotFound { program, install }) => match install {
                    Some(line) => Some(Choice::Install(key.clone(), program.clone(), line.clone())),
                    None => {
                        let how = agents.agent(key).and_then(|it| it.how_to_get(program));
                        let page = how.and_then(|it| it.page.clone());
                        page.map(|it| Choice::Page(key.clone(), it))
                    }
                },
                _ => None,
            };
            self.lines.push(start.into_iter().chain(terminal).collect());
            self.lines.push(install.into_iter().collect());
            if is_there {
                let its = payers.of(key, agents);
                let line = (!its.is_empty()).then(|| Choice::Payers(key.clone()));
                let past = [Choice::Past(key.clone())].into_iter();
                self.lines.push(past.chain(line).collect());
                let shown = its.into_iter().filter(|_| payers.is_shown(key));
                let choice = |it: Payer| vec![Choice::PaidBy(key.clone(), it.0)];
                self.lines.extend(shown.map(choice));
            }
        }
        let is_nothing = offered.is_nothing(agents);
        if is_nothing || offered.others_in_words().is_some() {
            self.lines.push(vec![Choice::Others]);
        }
        // Also while they are looked for: the next one is not chosen for a second Enter.
        if !is_nothing {
            self.lines.push(vec![Choice::Look]);
        }
        self.lines.retain(|it| !it.is_empty());
        if self.lines != before || self.folder != folder {
            self.folder = folder;
            self.since = self.since.map(|_| now);
        }
    }

    /// The line of the chosen one, and its place in that: the same thing as before, or else
    /// another of the same agent, or the first.
    fn place(&self) -> Option<(usize, usize)> {
        let place = |is: &dyn Fn(&Choice) -> bool| {
            let mut lines = self.lines.iter().enumerate();
            lines.find_map(|(at, line)| Some((at, line.iter().position(is)?)))
        };
        let agent = self.last.as_ref().and_then(Choice::agent);
        let same = place(&|it| Some(it) == self.last.as_ref());
        let same = same.or_else(|| place(&|it| agent.is_some() && it.agent() == agent));
        same.or_else(|| place(&|_| true))
    }

    pub fn chosen(&self) -> Option<&Choice> {
        self.place().map(|(line, at)| &self.lines[line][at])
    }

    /// Brings the chosen one in view if it was chosen with a key. `before` things are drawn over
    /// the agents.
    pub fn show(&mut self, offered: &Offered, before: usize) {
        if !std::mem::take(&mut self.is_to_show) {
            return;
        }
        let Some(chosen) = self.chosen() else {
            return;
        };
        let agent = chosen.agent();
        let mut rows = offered.rows.iter();
        match rows.position(|(key, _)| Some(key) == agent) {
            Some(at) => self.scroll.scroll_to_item(before + at),
            None => self.scroll.scroll_to_bottom(),
        }
    }
}

/// As a row of a list is, if it is chosen. It is as large if not.
pub(super) fn marked<T: Styled + FluentBuilder>(it: T, is_chosen: bool, colors: &ThemeColors) -> T {
    let it = it.rounded(xm_theme::CONTROL_RADIUS);
    it.when(is_chosen, |it| it.bg(colors.list_selection_background))
}

/// What the words of a link are in: the mark is a little wider than they are, which stay in line
/// with the others.
pub(super) fn link(is_chosen: bool, colors: &ThemeColors) -> Div {
    marked(div(), is_chosen, colors).px_1().mx(px(-4.0))
}

impl AgentsPanel {
    pub(super) fn is_chosen(&self, it: &Choice) -> bool {
        self.choices.chosen() == Some(it)
    }

    /// Has the keyboard here when the chat it was in is gone, and knows since when it is.
    pub(super) fn follow_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_here = self.chat.read(cx).chat().is_none();
        let gone = [self.prompt.focus_handle(cx), self.question_focus.clone()];
        if is_here && gone.iter().any(|it| it.contains_focused(window, cx)) {
            window.focus(&self.focus_handle);
        }
        let its = window.window_handle();
        if self.choices.focused.as_ref().is_none_or(|it| it.0 != its) {
            // Also as the panel comes in view with it, or its window to the front.
            let focused = cx.on_focus(&self.focus_handle, window, |this, _, cx| {
                this.choices.since = Some(cx.background_executor().now());
            });
            (self.choices.focused, self.choices.since) = (Some((its, focused)), None);
        }
        let is_here = is_here && self.focus_handle.is_focused(window);
        let now = cx.background_executor().now();
        self.choices.since = is_here.then(|| self.choices.since.unwrap_or(now));
    }

    /// Whether Enter is for the chosen one: not if it is held, nor if the keyboard just came or
    /// what there is to choose just changed.
    fn is_for_chosen(&self, event: &KeyDownEvent, cx: &App) -> bool {
        let now = cx.background_executor().now();
        let since = self.choices.since;
        let is_new = since.is_none_or(|it| now.duration_since(it) < NOT_YET);
        !event.is_held && !is_new
    }

    /// The keys where there is no chat.
    pub(super) fn choice_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_ours = self.chat.read(cx).chat().is_none() && !event.keystroke.modifiers.modified();
        // Those that were drawn before are not there without a folder.
        let is_ours = is_ours && self.not_offered(cx).is_none();
        let Some((line, at)) = self.choices.place().filter(|_| is_ours) else {
            return;
        };
        let lines = &self.choices.lines;
        let to = match event.keystroke.key.as_str() {
            "down" => lines.get(line + 1).map(|it| &it[0]),
            "up" => line.checked_sub(1).map(|it| &lines[it][0]),
            "home" => lines.first().map(|it| &it[0]),
            "end" => lines.last().map(|it| &it[0]),
            "right" => lines[line].get(at + 1),
            "left" => at.checked_sub(1).map(|it| &lines[line][it]),
            "enter" => {
                let chosen = lines[line][at].clone();
                if self.is_for_chosen(event, cx) {
                    self.enter_down = Some(cx.background_executor().now());
                    self.do_chosen(chosen, window, cx);
                }
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.choices.last = Some(to.unwrap_or(&lines[line][at]).clone());
        self.choices.is_to_show = true;
        cx.stop_propagation();
        cx.notify();
    }

    /// What a click on it does.
    pub(super) fn do_chosen(
        &mut self,
        chosen: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspace.clone();
        match chosen {
            Choice::Agent(key) => self.start(key, Aim::New, window, cx),
            Choice::Past(key) => self.start(key, Aim::Past, window, cx),
            Choice::Payers(key) => self.show_payers(key, cx),
            Choice::PaidBy(key, id) => self.choose_payer(key, id, cx),
            Choice::Terminal(key) => window.defer(cx, move |window, cx| {
                let _ = workspace.update(cx, |it, cx| {
                    it.open_agent_interface(&key, None, window, cx);
                });
            }),
            Choice::Install(key, program, line) => window.defer(cx, move |window, cx| {
                let _ = workspace.update(cx, |it, cx| {
                    it.install_agent(&key, &program, line, window, cx);
                });
            }),
            Choice::Page(_, page) => cx.open_url(&page),
            Choice::Others => self.in_main_window(cx, Workspace::open_agents),
            Choice::Look => Agents::global(cx).update(cx, |it, cx| {
                // As with the pointer: a second Enter is not for looking twice.
                if !it.is_looking() {
                    it.look_again(cx);
                }
            }),
        }
        cx.notify();
    }
}
