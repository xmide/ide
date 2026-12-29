//! The files that the chat edited, or the subagent that is read, in the Agents panel.
//!
//! The line over the conversation says how many there are, on its right, beside how far the plan is
//! (`agent_plan.rs`), and opens the list of them. Each is there once, with how many edits it had and
//! which subagent did them. How many lines are others is not said: a later edit goes over an
//! earlier one. One that is chosen leads to its last edit, in the conversation that this is in.
//! A button, or Space, shows what changed in it as Source Control does, which is of whoever did it
//! (`edited/beside.rs`).

use std::collections::HashMap;
use std::ops::Range;
use std::path::{MAIN_SEPARATOR, PathBuf};

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, EntityId, KeyDownEvent, MouseButton, Pixels,
    ScrollStrategy, SharedString, Stateful, Window, div, prelude::*, px, uniform_list,
};
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use super::AgentsPanel;
use super::children::{Whole, name_in_line};
use super::opened::{Opened, list_height, step, under_line};
use crate::agent_chat::{Chat, EditedFile, Name};
use crate::agent_tool_parts::shown_path;
use crate::icon_button::{Tooltip, no_row_button, row_button};

mod beside;

use beside::Beside;

const ROW_HEIGHT: Pixels = px(38.0);
/// How wide the name of a file is at least, beside what is said of it.
const NAME_WIDTH: Pixels = px(64.0);
/// How many of those that edited a file are named beside the pointer.
const MOST_NAMES: usize = 5;

/// What the button to what changed says: that is more than what the agent did.
const CHANGES: &str = "Open Changes (Space): those of everybody, not only of this agent";

/// The list, while it is open.
pub(super) struct List {
    /// By its path: others can come before it.
    chosen: PathBuf,
    pub(super) opened: Opened,
    /// The chat that it is of, and the subagent that is read.
    of: crate::agent_messages::Of,
    /// What others say of its files.
    beside: HashMap<PathBuf, Beside>,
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
        let said = self.chat.read(cx).chat().and_then(Chat::edited_in_words);
        let is_there = !self.is_tight(window) && said.is_some();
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
        // None if only that there are some is known.
        let chosen = self.edited_files(cx).first().map(|it| it.path.clone());
        let chosen = chosen.unwrap_or_default();
        self.chat.update(cx, |it, cx| it.look_for_edited(cx));
        let opened = self.open_list(0, take_out, window, cx);
        let of = self.messages.of();
        self.edited = Some(List {
            chosen,
            opened,
            of,
            beside: HashMap::new(),
        });
        self.look_beside(cx);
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
            "space" if !event.is_held => {
                let chosen = list.chosen.clone();
                self.show_changes(&chosen, false, cx);
            }
            "escape" | "enter" | "space" => {}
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
        let end = match self.edited_files(cx).is_empty() {
            true => 0,
            false => end.unwrap_or(rest.len()),
        };
        let (number, last) = rest.split_at(end);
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
        // Then those without one keep its place, so that what is said is one under the other.
        let list = self.edited.as_ref();
        let mut beside = list.iter().flat_map(|it| it.beside.values());
        let has_buttons = beside.any(|it| it.change.is_some());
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
            let named = |id: &str, by: &'static str, name: &Name, count: usize| {
                let more = (count > 1).then(|| format!("and {} more", count - 1));
                let name = name_in_line(name.clone(), &self.code_font, &colors);
                let line = div().debug_selector(|| format!("agent-edited-{id}-{at}"));
                let by = div().flex_none().child(by);
                let line = line.min_w_0().flex().gap_1().child(by).child(name);
                line.children(more.map(|it| div().flex_none().child(it)))
            };
            let by = who.first().map(|it| named("by", "by", it, count));
            let beside = list.and_then(|it| it.beside(&file.path));
            let chats = beside.map_or(&[][..], |it| &it.chats);
            // The press of what is in a row is not the row's, so nor is the click.
            let also = chats.first().map(|(chat, name)| {
                let chat = *chat;
                named("also", "also in", name, chats.len())
                    .id("also")
                    .text_color(colors.notification_warning)
                    .hover(|it| it.underline())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.go_to_other_chat(chat, window, cx);
                    }))
            });
            let changes = beside.and_then(|it| it.change.as_ref()).map(|_| {
                let (id, path) = (format!("agent-edited-changes-{at}"), file.path.clone());
                row_button(id, CHANGES.into(), Icon::FileDiff, cx)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                        this.show_changes(&path, click.click_count() > 1, cx);
                    }))
            });
            let edits = edits_in_words(file.edits, file.unsure);
            let who = (&who[..], count);
            let beside = Whole::of_file(&whole, file, who, chats, state, self.code_font.clone());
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
                .children(by)
                .children(also);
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
                .gap_1()
                .child(
                    div()
                        .id("said")
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(top)
                        .child(under)
                        // Not of all the row: it would stay over the button while that is pointed at.
                        .tooltip(move |_, cx| cx.new(|_| beside.clone()).into()),
                )
                .when(has_buttons && changes.is_none(), |it| {
                    it.child(no_row_button())
                })
                .children(changes)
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
        chats: &[(EntityId, Name)],
        state: Option<&str>,
        code_font: SharedString,
    ) -> Self {
        let name = |it: &Name| match it.nth {
            Some(nth) => format!("{} #{nth}", it.text),
            None => it.text.to_string(),
        };
        let named = |by: &str, names: Vec<String>, count: usize| {
            let more = match count - names.len() {
                0 => String::new(),
                more => format!(" and {more} more"),
            };
            (count > 0).then(|| format!("{by} {}{more}", names.join(", ")))
        };
        let also = chats.iter().take(MOST_NAMES).map(|it| name(&it.1));
        let of = if chats.len() == 1 { "chat" } else { "chats" };
        let by = [
            named("by", who.iter().map(name).collect(), count),
            named(&format!("also in the {of}"), also.collect(), chats.len()),
        ];
        let by: Vec<_> = by.into_iter().flatten().collect();
        let by = (!by.is_empty()).then(|| by.join("\n").into());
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
