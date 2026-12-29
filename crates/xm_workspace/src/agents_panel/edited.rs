//! The files that the chat edited, or the subagent that is read, in the Agents panel.
//!
//! The line over the conversation says how many there are, on its right, beside how far the plan is
//! (`agent_plan.rs`), and opens the list of them. Each is there once, with how many edits it had and
//! which subagent did them. How many lines are others is not said: a later edit goes over an
//! earlier one. One that is chosen leads to its last edit, in the conversation that this is in.

use std::ops::Range;
use std::path::{MAIN_SEPARATOR, PathBuf};

use gpui::{
    AnyElement, App, Context, Div, KeyDownEvent, Pixels, ScrollStrategy, SharedString, Stateful,
    Window, div, prelude::*, px, uniform_list,
};
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use super::AgentsPanel;
use super::children::{Whole, name_in_line};
use super::opened::{Opened, list_height, step, under_line};
use crate::agent_chat::{Chat, EditedFile, Name};
use crate::agent_tool_parts::shown_path;
use crate::icon_button::Tooltip;

const ROW_HEIGHT: Pixels = px(38.0);
/// How wide the name of a file is at least, beside what is said of it.
const NAME_WIDTH: Pixels = px(64.0);
/// How many of those that edited a file are named beside the pointer.
const MOST_NAMES: usize = 5;

/// The list, while it is open.
pub(super) struct List {
    /// By its path: others can come before it.
    chosen: PathBuf,
    pub(super) opened: Opened,
    /// The chat that it is of, and the subagent that is read.
    of: crate::agent_messages::Of,
}

fn take_out(panel: &mut AgentsPanel) -> Option<Opened> {
    panel.edited.take().map(|it| it.opened)
}

/// How many edits a file had. One that was cancelled may have been made or not.
pub(super) fn edits_in_words(edits: usize, unsure: usize) -> String {
    let said = match edits {
        1 => "1 edit".into(),
        many => format!("{many} edits"),
    };
    match unsure {
        0 => said,
        1 if edits == 1 => "May not have been made".into(),
        all if all == edits => format!("{said}, may not have been made"),
        some => format!("{said}, {some} may not have been made"),
    }
}

impl List {
    #[cfg(test)]
    pub(super) fn chosen(&self) -> &std::path::Path {
        &self.chosen
    }
}

impl AgentsPanel {
    fn edited_files<'a>(&self, cx: &'a App) -> &'a [EditedFile] {
        self.chat.read(cx).chat().map_or(&[], Chat::edited)
    }

    /// Closes the list when its line is not there any more, or is of something else.
    pub(super) fn follow_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_there = !self.is_tight(window) && !self.edited_files(cx).is_empty();
        let of = self.messages.of();
        if self
            .edited
            .as_ref()
            .is_some_and(|it| !is_there || it.of != of)
            && let Some(list) = take_out(self)
            && list.focus.contains_focused(window, cx)
        {
            // The keys that come next are for what is not there any more.
            window.focus(&self.focus_handle);
        }
    }

    fn open_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = self.edited_files(cx).first().map(|it| it.path.clone()) else {
            return;
        };
        self.chat.update(cx, |it, cx| it.look_for_edited(cx));
        let opened = self.open_list(0, take_out, window, cx);
        let of = self.messages.of();
        self.edited = Some(List { chosen, opened, of });
    }

    fn edited_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.edited_files(cx);
        let Some(list) = &mut self.edited else {
            return;
        };
        let at = files.iter().position(|it| it.path == list.chosen);
        match event.keystroke.key.as_str() {
            // Not one that is held since it opened the list, or closed what was over it.
            "escape" if !event.is_held => self.close_list(take_out, window, cx),
            "enter" if !event.is_held => {
                if let Some(at) = at {
                    let last = files[at].last;
                    self.go_to_edit(last, window, cx);
                }
            }
            "escape" | "enter" => {}
            key => {
                let Some(to) = step(key, at, files.len()) else {
                    return;
                };
                if let Some(file) = files.get(to) {
                    list.chosen = file.path.clone();
                }
                list.opened.scroll.scroll_to_item(to, ScrollStrategy::Top);
                cx.notify();
            }
        }
        cx.stop_propagation();
    }

    /// To an edit, in the conversation it is in. Escape goes back from there.
    fn go_to_edit(
        &mut self,
        (session, entry): (xm_agents::SessionKey, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let back = self.edited.take().and_then(|it| it.opened.back);
        let seen = self.chat.read(cx).chat().and_then(Chat::seen_key);
        if seen != Some(session) {
            self.go_to_session(session, window, cx);
        }
        self.follow_messages(cx);
        self.go_to_entry_by_key(entry, back, window);
        cx.notify();
    }

    /// The part of the line over the conversation that says how many there are. `None` if there are
    /// none.
    pub(crate) fn render_edited(
        &self,
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let said = self.chat.read(cx).chat()?.edited_in_words()?;
        let hovered = colors.list_selection_background;
        // Without room it is the last words that are cut, and then the first, but never the number.
        let number_at = said.find(|it: char| it.is_ascii_digit());
        let number_at = number_at.filter(|_| said.starts_with("May")).unwrap_or(0);
        let (first, rest) = said.split_at(number_at);
        let end = [", ", " or more"].iter().find_map(|it| rest.find(it));
        let (number, last) = rest.split_at(end.unwrap_or(rest.len()));
        let mut last = div().min_w_0().one_line(last.to_owned());
        last.style().flex_shrink = Some(1000.0);
        let whole = SharedString::from(said.clone());
        let line = div().min_w_0().pl_1().pr_3().py_1().flex().items_center();
        let line = line
            .hover(move |it| it.bg(hovered))
            .children((!first.is_empty()).then(|| {
                let first = div().min_w_0().one_line(first.trim_end().to_owned());
                first.mr(px(3.0))
            }))
            .child(div().flex_none().child(number.to_owned()))
            .child(last)
            .child(
                div()
                    .debug_selector(|| "agent-edited-arrow".into())
                    .flex_none()
                    .pl_1()
                    .child(icon(Icon::ChevronDown, px(12.0), colors.text_muted)),
            );
        let line = self.thing("agent-edited".into(), line, cx, |this, _, window, cx| {
            this.open_edited(window, cx);
        });
        let line = line.tooltip(move |_, cx| cx.new(|_| Tooltip(whole.clone())).into());
        // The keyboard goes from where the user is to the list, and back there.
        let line = line.on_any_mouse_down(|_, window, _| window.prevent_default());
        Some(line)
    }

    /// The list, if it is open, under all of the line.
    pub(crate) fn render_edited_list(
        &self,
        colors: &ThemeColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let list = self.edited.as_ref()?;
        let count = self.edited_files(cx).len();
        let height = list_height(ROW_HEIGHT, count, window);
        let rows = cx.processor(|this, range, _, cx| this.render_edited_rows(range, cx));
        let rows = uniform_list("agent-edited-rows", count, rows);
        let chat = self.chat.read(cx).chat();
        let notes = chat.map(Chat::not_in_edited).unwrap_or_default();
        let notes = notes.into_iter().enumerate().map(|(at, note)| {
            let note = div()
                .debug_selector(|| format!("agent-edited-note-{at}"))
                .child(note);
            note.when(at > 0, |it| it.text_color(colors.notification_warning))
        });
        let notes = div()
            .px(px(10.0))
            .pt_1()
            .text_color(colors.text_muted)
            .children(notes);
        let popup = self
            .list_popup(
                "agent-edited-list",
                &list.opened.focus,
                take_out,
                window,
                cx,
            )
            .on_key_down(cx.listener(Self::edited_key))
            .child(rows.track_scroll(list.opened.scroll.clone()).h(height))
            .child(notes);
        Some(under_line(popup))
    }

    fn render_edited_rows(&self, range: Range<usize>, cx: &Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let chosen = self.edited.as_ref().map(|it| &it.chosen);
        let Some(chat) = self.chat.read(cx).chat() else {
            return Vec::new();
        };
        let (first, seen) = (range.start, chat.seen_key());
        let files = chat.edited().get(range).unwrap_or_default().iter();
        let rows = files.enumerate().map(|(at, file)| {
            let at = first + at;
            let whole = shown_path(&file.path, &chat.folder);
            let (folder, name) = whole.rsplit_once(MAIN_SEPARATOR).unwrap_or(("", &whole));
            let is_outside = !file.path.starts_with(&chat.folder);
            let state = match (is_outside, file.is_there) {
                (false, true) => None,
                (false, false) => Some("Not there now"),
                (true, true) => Some("Outside the folder"),
                (true, false) => Some("Outside the folder, not there now"),
            };
            // What only the one that is seen did needs no name. It is named last.
            let mut by: Vec<_> = file.by.iter().filter(|it| Some(**it) != seen).collect();
            if !by.is_empty() && by.len() < file.by.len() {
                by.extend(seen.as_ref());
            }
            let count = by.len();
            let who = by.into_iter().take(MOST_NAMES);
            let who: Vec<Name> = who.map(|it| chat.name_of(*it)).collect();
            let by = who.first().map(|it| {
                let more = (count > 1).then(|| format!("and {} more", count - 1));
                let name = name_in_line(it.clone(), &self.code_font, &colors);
                let by = div().debug_selector(|| format!("agent-edited-by-{at}"));
                let by = by.min_w_0().flex().gap_1().child("by").child(name);
                by.children(more.map(|it| div().flex_none().child(it)))
            });
            let edits = edits_in_words(file.edits, file.unsure);
            let beside = Whole::of_file(&whole, file, (&who, count), state, self.code_font.clone());
            let last = file.last;
            let top = div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(NAME_WIDTH)
                        .font_family(self.code_font.clone())
                        .one_line(name.to_owned()),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_color(colors.text_muted)
                        .one_line(edits),
                );
            let under = div()
                .flex()
                .gap_2()
                .text_size(px(11.0))
                .text_color(colors.text_muted)
                .children(state.map(|it| {
                    let it = div().flex_none().child(it);
                    let it = it.debug_selector(|| format!("agent-edited-place-{at}"));
                    it.text_color(colors.notification_warning)
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(self.code_font.clone())
                        .one_line(folder.to_owned()),
                )
                .children(by);
            xm_theme::popup_row(chosen == Some(&file.path), cx)
                // It is of this one, wherever the row is when the button goes up.
                .id(SharedString::from(format!(
                    "edited-{}",
                    file.path.display()
                )))
                .debug_selector(|| format!("agent-edited-{at}"))
                .w_full()
                .h(ROW_HEIGHT)
                .px(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(top)
                        .child(under),
                )
                .tooltip(move |_, cx| cx.new(|_| beside.clone()).into())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.go_to_edit(last, window, cx);
                }))
                .into_any_element()
        });
        rows.collect()
    }
}

impl Whole {
    /// All that is said of a file.
    fn of_file(
        path: &str,
        file: &EditedFile,
        (who, count): (&[Name], usize),
        state: Option<&str>,
        code_font: SharedString,
    ) -> Self {
        let name = |it: &Name| match it.nth {
            Some(nth) => format!("{} #{nth}", it.text),
            None => it.text.to_string(),
        };
        let by: Vec<_> = who.iter().map(name).collect();
        let more = match count - by.len() {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        let by = (!by.is_empty()).then(|| format!("by {}{more}", by.join(", ")).into());
        let state = state.map(|it| format!("{it}. ")).unwrap_or_default();
        Self {
            name: Name {
                text: path.to_owned().into(),
                is_its: true,
                nth: None,
            },
            over: None,
            said: [by, None],
            state: format!(
                "{state}{}. A click goes to the last one.",
                edits_in_words(file.edits, file.unsure)
            ),
            code_font,
        }
    }
}
