//! How the form of a connector is drawn, and gone through with the keyboard: Tab and Shift-Tab go
//! from one field, choice or button to the next, as in the form of a role.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    ClickEvent, Context, Div, FocusHandle, Focusable, KeyDownEvent, SharedString, Stateful, Window,
    div, prelude::*, px, relative,
};
use xm_editor::{InsertTab, Outdent};
use xm_project::{Connector, Server};

use super::form::Part;
use super::{ConnectorTab, News};
use crate::agent_chat::secret_names;
use crate::agents_tab::{column, section, small};
use crate::go_to_file::check_box;
use crate::shown_folder::folder_name;

/// What the keyboard goes through.
#[derive(Default)]
pub(super) struct Draws {
    handles: HashMap<SharedString, FocusHandle>,
    /// Those there are now, in their order, each with the section that it is in.
    stops: Vec<(FocusHandle, Option<usize>)>,
    /// The one that had the keyboard last.
    last: Option<FocusHandle>,
    /// The one that has it, if the form has it.
    focused: Option<FocusHandle>,
}

pub(super) fn placeholder(part: Part) -> &'static str {
    match part {
        Part::Name => "github",
    }
}

/// `names` as in a sentence.
fn and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [all @ .., last] => format!("{} and {last}", all.join(", ")),
    }
}

impl ConnectorTab {
    /// What it comes to once it is saved.
    pub(super) fn said(&self, cx: &gpui::App) -> Vec<String> {
        let form = &self.form;
        let agents = self.agents(cx).into_iter();
        let agents = agents.filter(|(id, _)| form.agents.contains(id));
        let agents: Vec<_> = agents.map(|(_, name)| name).collect();
        let secrets = secret_names(&self.kept.1);
        if agents.is_empty() {
            return vec!["No agent has it: tick those that should.".into()];
        }
        let who = and(&agents);
        let place = match &form.folder {
            None => "in every folder".into(),
            Some(it) => format!("in {} only", folder_name(it)),
        };
        let does = match &self.kept.1.server {
            Server::Program { command, .. } => format!(
                "With each new chat {place}, {who} will start the program {}. It can do all that you \
                 can on this computer.",
                folder_name(command)
            ),
            Server::Http(_) | Server::Sse(_) => format!(
                "In each new chat {place}, {who} will be able to use the service at its address."
            ),
        };
        let secrets = (!secrets.is_empty()).then(|| {
            let which = if secrets.len() == 1 {
                "secret"
            } else {
                "secrets"
            };
            format!(
                "Each of these agents gets the {which} {}, and so do the programs that it runs. An \
                 agent can show a secret in what it writes.",
                secrets.join(", ")
            )
        });
        [does].into_iter().chain(secrets).collect()
    }

    /// The handle of what the keyboard comes to next, in this section.
    fn stop(
        &mut self,
        id: &SharedString,
        at: Option<usize>,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        let handle = self.draws.handles.entry(id.clone());
        let handle = handle.or_insert_with(|| cx.focus_handle()).clone();
        self.draws.stops.push((handle.clone(), at));
        handle
    }

    /// A button that `does` something, in the section `at`.
    fn press(
        &mut self,
        id: &str,
        label: impl Into<SharedString>,
        (is_main, at): (bool, Option<usize>),
        cx: &mut Context<Self>,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let id = SharedString::from(id.to_owned());
        let (handle, selector) = (self.stop(&id, at, cx), id.to_string());
        let has_keyboard = self.draws.focused.as_ref() == Some(&handle);
        xm_theme::button(is_main, cx)
            .id(id)
            .debug_selector(move || selector)
            .border_2()
            .border_color(match has_keyboard {
                true => xm_theme::colors(cx).text,
                false => gpui::transparent_black(),
            })
            .track_focus(&handle)
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                if click.click_count() < 2 {
                    does(this, window, cx);
                    cx.notify();
                }
            }))
            .child(label.into())
    }

    /// Gives the keyboard to what had it last, or to the name.
    pub(super) fn focus_last(&mut self, window: &mut Window, _: &mut Context<Self>) {
        let last = self.draws.last.as_ref();
        let mut stops = self.draws.stops.iter();
        let last = stops.find(|(it, _)| Some(it) == last);
        if let Some((handle, _)) = last.or(self.draws.stops.first()) {
            handle.focus(window);
        }
    }

    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let stops = &self.draws.stops;
        let at = stops.iter().position(|(it, _)| it.is_focused(window));
        let next = match (at, forward) {
            (None, _) => 0,
            (Some(at), true) => (at + 1) % stops.len(),
            (Some(at), false) => (at + stops.len() - 1) % stops.len(),
        };
        if let Some((handle, place)) = stops.get(next) {
            handle.focus(window);
            place.iter().for_each(|it| self.scroll.scroll_to_item(*it));
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn render_field(&mut self, part: Part, at: usize, cx: &mut Context<Self>) -> Div {
        let mut fields = self.fields.iter();
        let (_, editor) = fields
            .find(|it| it.0 == part)
            .expect("each has one")
            .clone();
        self.draws.stops.push((editor.focus_handle(cx), Some(at)));
        let field = xm_theme::field(cx)
            .debug_selector(move || format!("connector-field-{part:?}"))
            .w_full();
        field.child(editor)
    }

    /// What there is to know of a part, in the colour of a warning.
    fn warning(id: &'static str, text: String, cx: &Context<Self>) -> Div {
        let color = xm_theme::colors(cx).notification_warning;
        div()
            .debug_selector(|| id.into())
            .text_color(color)
            .child(text)
    }

    fn render_folder(&mut self, at: usize, cx: &mut Context<Self>) -> Div {
        let what = "The folder that is open where the chat is. It is that one exactly: not the \
                    folders inside it, which can be of somebody else.";
        let its = [&self.here, &self.given.folder, &self.form.folder];
        let mut folders: Vec<Option<PathBuf>> = vec![None];
        for folder in its.map(Clone::clone) {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        let mut buttons = Vec::new();
        for (nth, folder) in folders.into_iter().enumerate() {
            let label = folder.as_deref().map_or("Every Folder".into(), folder_name);
            let how = (self.form.folder == folder, Some(at));
            let id = format!("connector-folder-{nth}");
            buttons.push(self.press(&id, label, how, cx, move |this, _, cx| {
                this.form.folder.clone_from(&folder);
                this.changed(cx);
            }));
        }
        let (id, how) = ("connector-folder-another", (false, Some(at)));
        buttons.push(self.press(id, "Another Folder...", how, cx, |this, _, cx| {
            this.choose_folder(cx);
        }));
        let buttons = div().flex().flex_wrap().gap(px(6.0)).children(buttons);
        section("Where", what, cx).child(buttons)
    }

    fn render_agents(&mut self, at: usize, cx: &mut Context<Self>) -> Div {
        let what =
            "Those of this computer. One that you install later gets nothing until you tick it.";
        let agents = self.agents(cx);
        let gone = self.form.agents.iter();
        let gone = gone
            .filter(|it| !agents.iter().any(|(id, _)| id == *it))
            .count();
        let gone = match gone {
            0 => None,
            1 => Some("Also given to 1 agent that xmide cannot find now.".to_owned()),
            _ => Some(format!(
                "Also given to {gone} agents that xmide cannot find now."
            )),
        };
        let gone = gone.map(|it| small(cx).child(it));
        let is_looking = self.agents.read(cx).is_looking();
        let none = agents.is_empty().then_some(match is_looking {
            true => "Looking for the agents of this computer...",
            false => "There are none on this computer.",
        });
        let mut rows = Vec::new();
        for (nth, (id, name)) in agents.into_iter().enumerate() {
            let is_ticked = self.form.agents.contains(&id);
            let selector = SharedString::from(format!("connector-agent-{nth}"));
            let handle = self.stop(&selector, Some(at), cx);
            let has_keyboard = self.draws.focused.as_ref() == Some(&handle);
            let row = xm_theme::popup_row(has_keyboard, cx)
                .id(selector.clone())
                .debug_selector(move || selector.to_string())
                .track_focus(&handle)
                .min_h(px(28.0))
                .gap_2()
                .whitespace_normal()
                .child(check_box(if is_ticked { "\u{2713}" } else { "" }, cx))
                .child(div().min_w_0().child(name))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.form.agents.remove(&id) {
                        this.form.agents.insert(id.clone());
                    }
                    this.changed(cx);
                }));
            rows.push(row);
        }
        section("Agents", what, cx)
            .child(column(0.0).children(rows))
            .children(none)
            .children(gone)
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let news = self.news.as_ref().map(|it| match it {
            News::Changed(_) => {
                "It was changed in another window or by hand. Load it again to go on: \
                                 what you typed here is lost then."
                    .to_owned()
            }
            News::Wrong(why) => format!("{why}. Copy what you want to keep."),
        });
        let news = news.map(|it| Self::warning("connector-news", it, cx));
        let problem = self.problem.clone().map(|it| {
            let problem = div().debug_selector(|| "connector-problem".into());
            problem.text_color(colors.notification_error).child(it)
        });
        let how = (true, None);
        let button = match &self.news {
            Some(News::Changed(now)) => {
                let now = Connector::clone(now);
                let load = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.load(now.clone(), cx);
                };
                Some(self.press("connector-load", "Load It Again", how, cx, load))
            }
            Some(News::Wrong(_)) => None,
            None => {
                let label = if self.is_busy { "Saving..." } else { "Save" };
                Some(self.press("connector-save", label, how, cx, |this, _, cx| {
                    this.write(cx)
                }))
            }
        };
        let said = self.said(cx).into_iter();
        column(8.0)
            .id("connector-header")
            .flex_none()
            // In a low window something of the form stays in view.
            .max_h(relative(0.6))
            .overflow_y_scroll()
            .px(px(24.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .children(news)
            .children(problem)
            .child(div().flex().children(button))
            .children(said.map(|it| div().child(it)))
    }

    fn render_form(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let what =
            "Agents show its tools under this name. Letters without accents, digits, - and _.";
        let name = section("Name", what, cx).child(self.render_field(Part::Name, 0, cx));
        let agents = self.render_agents(1, cx);
        let all = [name, agents, self.render_folder(2, cx)];
        div()
            .id("connector-form")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(18.0))
            .px(px(24.0))
            .pb(px(24.0))
            // They keep their height, so that the page scrolls.
            .children(all.into_iter().map(|it| it.flex_none()))
    }
}

impl Render for ConnectorTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_first = self.draws.stops.is_empty();
        let stops = std::mem::take(&mut self.draws.stops);
        let focused = stops.into_iter().find(|(it, _)| it.is_focused(window));
        self.draws.focused = focused.map(|it| it.0);
        let form = self.render_form(cx);
        let header = self.render_header(cx);
        let mut stops = self.draws.stops.iter().filter(|it| it.1.is_some());
        if let Some((last, _)) = stops.find(|it| Some(&it.0) == self.draws.focused.as_ref()) {
            self.draws.last = Some(last.clone());
        }
        // The tab had the keyboard before there was anything to give it to.
        if is_first && self.focus.contains_focused(window, cx) {
            cx.defer_in(window, Self::focus_last);
        }
        let colors = xm_theme::colors(cx);
        let next = |this: &mut Self, _: &InsertTab, window: &mut Window, cx: &mut Context<Self>| {
            this.step(true, window, cx);
        };
        let previous =
            |this: &mut Self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>| {
                this.step(false, window, cx);
            };
        let keys =
            |this: &mut Self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<_>| {
                let modifiers = event.keystroke.modifiers;
                // In a field it is an action of its editor.
                if event.keystroke.key == "tab" && !modifiers.control && !modifiers.alt {
                    this.step(!modifiers.shift, window, cx);
                }
            };
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0))
            // Before the field that has the keyboard, which would write it.
            .capture_action(cx.listener(next))
            .capture_action(cx.listener(previous))
            .on_key_down(cx.listener(keys))
            .child(header)
            .child(form)
    }
}
