//! The tools of xmide that the chosen agent is lent, in the Agents tab under its roles: each set with
//! what it is for and a switch. What the sets are and when a switch counts is in `agent_tools.rs`.
//!
//! An agent says only while it runs how it takes them. One that does not on its own connection gets
//! them by a program that it starts, which any command that it runs can do as well: that is said. On
//! a system where this is not possible it has no switches, as they would do nothing.

use gpui::{
    Context, Div, FocusHandle, Focusable, KeyDownEvent, Stateful, Window, div, prelude::*, px,
};
use xm_project::AgentOptions;

use super::roles::{PLACINGS, next_row};
use super::{AgentsTab, column, section, small};
use crate::agent_tools::{LentSet, ProgramsDoor, lent_sets};
use crate::agents::shown_name;
use crate::go_to_file::check_box;
use crate::{DeclaredAgent, Workspace};

pub(super) struct ToolsPart {
    sets: Vec<LentSet>,
    /// The one that Enter switches.
    chosen: usize,
    focus: FocusHandle,
    /// The list gets the keyboard once it is there.
    to_focus: bool,
    /// In how many of the next frames the page still goes to the section.
    to_place: u8,
    /// Why the last switch was not switched.
    pub problem: Option<String>,
}

impl ToolsPart {
    pub fn new(cx: &mut Context<AgentsTab>) -> Self {
        Self {
            sets: lent_sets(),
            chosen: 0,
            focus: cx.focus_handle(),
            to_focus: false,
            to_place: 0,
            problem: None,
        }
    }
}

impl AgentsTab {
    /// Switches the set at `at`: from what is shown, whatever another copy of the IDE wrote since.
    fn switch_tools(&mut self, at: usize, cx: &mut Context<Self>) {
        let options = self
            .shown(cx)
            .and_then(|(agent, options)| Some((agent.key, options?.ok()?)));
        let (Some((key, options)), Some(set)) = (options, self.tools.sets.get(at)) else {
            return;
        };
        let on = !set.is_on(&options);
        let switched = self.agents.update(cx, |it, cx| {
            let change = |_: &_, options: &mut _| {
                set.switch(on, options);
                Ok(())
            };
            it.change_options(&key, change, cx)
        });
        self.tools.problem = switched.err();
        cx.notify();
    }

    fn tools_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.tools.chosen;
        let forward = match event.keystroke.key.as_str() {
            "down" => true,
            "up" => false,
            // One that is held down would switch it on and off.
            "enter" | "space" if !event.is_held => return self.switch_tools(chosen, cx),
            _ => return,
        };
        if let Some(next) = next_row(self.tools.sets.len(), chosen, forward, |_| true) {
            self.tools.chosen = next;
            cx.notify();
        } else if forward {
            self.go_to_given(window, cx);
        }
    }

    /// The keyboard comes back from what is under them, if they have switches.
    pub(super) fn focus_tools(&mut self, cx: &mut Context<Self>) {
        let agents = self.agents.read(cx);
        let chosen = self.chosen.as_ref();
        let takes = chosen.and_then(|it| agents.takes_tools(it));
        let takes_none = chosen.is_some_and(|it| agents.takes_no_connectors(it));
        if !takes_none && (takes != Some(false) || cx.has_global::<ProgramsDoor>()) {
            self.tools.to_focus = true;
            cx.notify();
        }
    }

    fn render_set(
        &self,
        at: usize,
        options: &AgentOptions,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (part, lent) = (&self.tools, &self.tools.sets[at]);
        let name = &lent.set.name;
        let (mark, state) = match lent.is_on(options) {
            true => ("\u{2713}", "on"),
            false => ("", "off"),
        };
        let tools = lent.set.tools.iter();
        let tools: Vec<_> = tools
            .map(|it| format!("{} ({})", it.title, it.name))
            .collect();
        // Under the name, beside the box.
        let words = |text: String| small(cx).w_full().pl(px(22.0)).child(text);
        let is_chosen = at == part.chosen && part.focus.is_focused(window);
        let selector = format!("agents-tools-{name}-{state}");
        xm_theme::popup_row(is_chosen, cx)
            .id(("agents-tools", at))
            .debug_selector(move || selector)
            .flex_none()
            .flex_col()
            .items_start()
            .whitespace_normal()
            .py_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(check_box(mark, cx))
                    .child(format!("{}: {state}", lent.title)),
            )
            .child(words(lent.what.to_owned()))
            .child(words(format!("Tools of {name}: {}", tools.join(", "))))
            .on_click(cx.listener(move |this: &mut Self, _, window, cx| {
                this.tools.chosen = at;
                this.tools.focus.focus(window);
                this.switch_tools(at, cx);
            }))
    }

    pub(super) fn render_tools(
        &mut self,
        agent: &DeclaredAgent,
        options: &AgentOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let takes = self.agents.read(cx).takes_tools(&agent.key);
        let by_program = cx.has_global::<ProgramsDoor>();
        let takes_none = agent.takes_connectors == Some(false);
        let has_none = takes_none || takes == Some(false) && !by_program;
        let name = shown_name(&agent.name);
        let what = match takes {
            _ if has_none => "",
            _ => {
                "What the agent may use of xmide. Switching off counts at once, also in chats at \
                 work; switching on, for new chats, those opened again and those that had the \
                 tools before."
            }
        };
        if std::mem::take(&mut self.tools.to_focus) {
            let focus = self.tools.focus.clone();
            window.defer(cx, move |window, _| focus.focus(window));
            self.tools.to_place = PLACINGS;
        }
        let to_top = self.put_in_page(true, |it| &mut it.tools.to_place, cx);
        let all = section("Tools from xmide", what, cx)
            .debug_selector(|| "agents-tools".into())
            .relative()
            .children(to_top);
        if has_none {
            if self.tools.focus.is_focused(window) {
                let search = self.query.focus_handle(cx);
                window.defer(cx, move |window, _| search.focus(window));
            }
            let none = match takes_none {
                true => format!("{name} takes no tools in its chats, so it has none from xmide."),
                false => {
                    format!("{name} says that it does not take tools from xmide, so it has none.")
                }
            };
            return all.child(
                small(cx)
                    .debug_selector(|| "agents-tools-none".into())
                    .child(none),
            );
        }
        let rows = (0..self.tools.sets.len()).map(|at| self.render_set(at, options, window, cx));
        let rows: Vec<_> = rows.collect();
        let rows = column(0.0)
            .track_focus(&self.tools.focus)
            .on_key_down(cx.listener(Self::tools_key))
            .children(rows);
        let how = match takes {
            Some(true) => None,
            Some(false) => Some((
                "agents-tools-by-program",
                format!(
                    "{name} gets them from a small program that it starts with each chat. Any \
                     command that {name} runs can use them too."
                ),
            )),
            None if by_program => Some((
                "agents-tools-not-known",
                format!(
                    "Some agents get them from a small program that they start with each chat. Any \
                     command that such an agent runs can use them too. xmide knows whether {name} is \
                     one of them once it has run."
                ),
            )),
            None => Some((
                "agents-tools-not-known",
                format!(
                    "Not every agent can use them. xmide knows whether {name} can once it has run."
                ),
            )),
        };
        let how = how.map(|(selector, text)| {
            small(cx)
                .debug_selector(move || selector.into())
                .child(text)
        });
        let problem = self.tools.problem.as_ref().map(|why| {
            div()
                .debug_selector(|| "agents-tools-problem".into())
                .text_color(xm_theme::colors(cx).notification_error)
                .child(format!("Not switched: {why}."))
        });
        all.child(rows).children(how).children(problem)
    }
}

impl Workspace {
    /// Agents: Go to Tools from xmide. Goes to the Agents tab, and to those of the agent that is chosen
    /// there.
    pub fn go_to_agent_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_agents(window, cx);
        let tab = self.agents_tab.as_ref().and_then(|it| it.upgrade());
        if let Some(tab) = tab {
            tab.update(cx, |tab, cx| {
                tab.tools.to_focus = true;
                cx.notify();
            });
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
