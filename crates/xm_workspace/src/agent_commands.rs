//! The list over the box of the prompt: the commands of the agent while the first word there is
//! written and starts with `/`, and the files of the project while a word with an `@` before it is
//! (`agent_files.rs`). Both are text as any other: they are written in the prompt, and sent with it
//! by the next Enter.
//!
//! - The list comes when that word is typed, pasted or undone to, and not when the cursor only goes
//!   there. It has the commands whose name has what is written in it, and the files that Go to File
//!   finds for it. Without one there is no list, and a prompt as `/usr/bin is...` is sent as it is.
//! - Enter and Tab write the command that is chosen, and Up and Down choose another. Without those
//!   it is the best for what is written: that very name first, then those that start so. If the name
//!   is there already, letter by letter, and takes nothing, Enter sends it.
//! - Escape closes the list until that `/` or name is deleted. All of them are the keys of
//!   the text when no list is there.
//! - Enter is never for something that the user has not seen. In the first half second after the
//!   agent gave other commands, ended or asked something, and the list came, went or changed by
//!   that, it does nothing; nor while it is held after one was written, or files are looked for.
//! - What is written is what is shown. A command whose name has spaces, or letters that are not
//!   seen, or that is very long, is not offered, and that is said.
//! - A command that takes something says what in a line at the same place, until something is written
//!   there. That is never in the text.
//! - What the agent asks is not covered: the list closes when that comes, and can be had again.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, ClickEvent, Context, Corner, Div, Focusable, MouseButton, ScrollHandle,
    SharedString, Task, Window, anchored, deferred, div, point, prelude::*, px,
};
use xm_agents::AgentCommand;
use xm_editor::{ClosePopup, Editor, InsertTab, MoveDown, MoveUp};
use xm_text::Selection;
use xm_theme::{OneLine, ThemeColors};

use crate::agent_chat::Chat;
use crate::agent_files::{named, written};
use crate::agent_request::one_line;
use crate::agents_panel::AgentsPanel;

/// How long Enter does nothing after the agent changed what it is for.
const NOT_YET: Duration = Duration::from_millis(500);
/// How many are drawn. The others are found by more of their name.
pub(crate) const MOST_ROWS: usize = 100;
const WIDTH: gpui::Pixels = px(320.0);
const HEIGHT: gpui::Pixels = px(260.0);
/// How much is shown of what the agent says, in letters. A name is shown whole, or not at all.
const NAME_LENGTH: usize = 80;
const DESCRIPTION_LENGTH: usize = 300;

/// What a list is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Command,
    File,
}

/// The word at the cursor that a list is for.
#[derive(Clone, PartialEq)]
pub(crate) struct Word {
    pub kind: Kind,
    /// Without its sign, and quotes.
    pub text: String,
    /// Where all of it is.
    range: Range<usize>,
    /// Whether a quote is missing at its end.
    is_open: bool,
}

/// A command or file as it is shown: what is written is its name, letter by letter.
#[derive(Clone, PartialEq)]
pub(crate) struct Row {
    name: SharedString,
    description: SharedString,
    hint: Option<SharedString>,
}

impl Row {
    fn of(command: &AgentCommand) -> Option<Self> {
        let name = &command.name;
        let is_seen = one_line(name, NAME_LENGTH) == (name.clone(), false);
        let is_one = is_seen && !name.is_empty() && !name.contains(char::is_whitespace);
        let said = |it: &str| SharedString::from(one_line(it, DESCRIPTION_LENGTH).0);
        let hint = command.hint.as_deref().map(said);
        is_one.then(|| Self {
            name: name.into(),
            description: said(&command.description),
            hint: hint.filter(|it| !it.trim().is_empty()),
        })
    }

    pub fn of_file(name: SharedString) -> Self {
        Self {
            name,
            description: SharedString::default(),
            hint: None,
        }
    }
}

/// The commands of the chat, and the list while there is one.
#[derive(Default)]
pub(crate) struct Commands {
    /// The chat and the revision that the rows are of, and how many questions there were.
    known: Option<(u64, u64)>,
    questions: usize,
    rows: Vec<Row>,
    /// How many are not offered: for how they are named, and as the agent gave too many, or a name
    /// twice.
    pub(crate) left_out: [usize; 2],
    /// The files that were found for the word, and how many are not offered for their names.
    files: Vec<Row>,
    files_left_out: usize,
    /// What they were looked for with, and whether the index had any then; and that, while it
    /// lasts.
    pub(crate) wanted: Option<(String, bool)>,
    pub(crate) is_looking: bool,
    pub(crate) looking: Option<Task<()>>,
    /// The word as it was last written, while the cursor stays in it.
    pub(crate) word: Option<Word>,
    /// Those that have it, by their places in its rows. There is a list while there are some.
    found: Vec<usize>,
    chosen: SharedString,
    /// Whether the user went to that one.
    is_moved: bool,
    /// Which list the user closed, for the word it was of, and what they took, which is offered
    /// again only when it is not that any more.
    closed: Option<Kind>,
    taken: Option<String>,
    /// When the agent changed the list last.
    changed: Option<Instant>,
    scroll: ScrollHandle,
}

impl Commands {
    fn close(&mut self) {
        let kind = self.word.take().map_or(Kind::Command, |it| it.kind);
        self.closed = Some(kind);
        self.found.clear();
    }

    fn is_of_files(&self) -> bool {
        self.word.as_ref().is_some_and(|it| it.kind == Kind::File)
    }

    /// What the list can have.
    fn all(&self) -> &[Row] {
        match self.is_of_files() {
            true => &self.files,
            false => &self.rows,
        }
    }

    pub(crate) fn forget_files(&mut self) {
        (self.files, self.files_left_out) = (Vec::new(), 0);
        (self.wanted, self.is_looking, self.looking) = (None, false, None);
    }

    /// These were found. The list is another since `changed`, if that is not for what was typed.
    pub(crate) fn set_files(&mut self, files: Vec<Row>, left_out: usize, changed: Option<Instant>) {
        let is_other = files != self.files;
        (self.files, self.files_left_out) = (files, left_out);
        self.is_looking = false;
        self.look();
        self.changed = changed.filter(|_| is_other).or(self.changed);
    }

    /// Finds those that have the word in their name: that very one, those that start with it, and the
    /// others.
    fn look(&mut self) {
        self.found.clear();
        let Some(written) = &self.word else {
            self.is_moved = false;
            return;
        };
        // Files were looked for already.
        let is_command = written.kind == Kind::Command;
        let (written, word) = (&written.text, written.text.to_lowercase());
        let places = self.rows.iter().enumerate().filter(|_| is_command);
        let places = places.filter_map(|(at, row)| {
            let name = row.name.to_lowercase();
            let is_other = (row.name != *written, name != word);
            Some((is_other, name.find(&word)? > 0, at))
        });
        let mut places: Vec<_> = places.collect();
        places.sort_unstable();
        self.found = match is_command {
            true => places.into_iter().map(|it| it.2).collect(),
            false => (0..self.files.len()).collect(),
        };
        // One that the user went to stays chosen while it is drawn.
        let is_drawn = self.place().is_some_and(|it| it < MOST_ROWS);
        self.is_moved &= is_drawn;
        if !self.is_moved {
            self.choose(0);
        }
    }

    fn place(&self) -> Option<usize> {
        let mut found = self.found.iter();
        found.position(|it| self.all()[*it].name == self.chosen)
    }

    fn choose(&mut self, at: usize) {
        if let Some(row) = self.found.get(at) {
            self.chosen = self.all()[*row].name.clone();
            self.scroll.scroll_to_item(at);
        }
    }

    /// Whether the chosen one is written already and takes nothing: Enter is for sending it then.
    fn is_all_written(&self) -> bool {
        let mut rows = self.found.iter().map(|it| &self.all()[*it]);
        let row = rows.find(|it| it.name == self.chosen);
        let word = self.word.as_ref().filter(|it| !it.is_open);
        row.zip(word)
            .is_some_and(|(row, word)| row.hint.is_none() && *word.text == **row.name)
    }

    /// Whether a `/` is written and none of those that the agent has can be offered, or no file is
    /// found for what is.
    pub(crate) fn has_none_to_offer(&self) -> bool {
        let is_none = |it: &Word| match it.kind {
            Kind::Command => it.text.is_empty() && self.rows.is_empty() && self.left_out != [0, 0],
            Kind::File => !self.is_looking && self.files.is_empty(),
        };
        self.word.as_ref().is_some_and(is_none)
    }

    /// How many are not offered, and why.
    fn not_offered(&self) -> impl Iterator<Item = String> {
        let name = "Not offered, as the name cannot be written here";
        let other = "Not offered, as they are too many or named as another";
        let left_out = match self.is_of_files() {
            true => [self.files_left_out, 0],
            false => self.left_out,
        };
        let said = [name, other].into_iter().zip(left_out);
        said.filter(|it| it.1 > 0)
            .map(|(why, count)| format!("{why}: {count}"))
    }

    #[cfg(test)]
    pub(crate) fn not_offered_files(&self) -> usize {
        self.files_left_out
    }

    /// As before they were found.
    #[cfg(test)]
    pub(crate) fn forget_rows(&mut self) {
        self.files.clear();
        self.found.clear();
    }

    #[cfg(test)]
    pub(crate) fn read(&self) -> String {
        let chosen = |it: SharedString| match it == self.chosen {
            true => format!("[{it}]"),
            false => it.into(),
        };
        let names = self.found.iter().map(|it| self.all()[*it].name.clone());
        names.map(chosen).collect::<Vec<_>>().join(" ")
    }
}

/// The first word of the prompt without its `/`, and how long it is with it.
pub(crate) fn first_word(text: &str) -> Option<(&str, usize)> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    Some((text[..end].strip_prefix('/')?, end))
}

/// That word, or one with an `@`, if the only cursor is in it, or all of it is selected: so it is
/// once what was taken is undone.
fn word_at_cursor(prompt: &Editor) -> Option<Word> {
    let text = prompt.buffer().text();
    let cursor = prompt.selection();
    if prompt.selections().len() > 1 {
        return None;
    }
    let is_in = |range: &Range<usize>| {
        let is_one = cursor.is_empty() || cursor.range() == *range;
        is_one && range.start < cursor.head() && cursor.head() <= range.end
    };
    let command = first_word(&text).map(|(word, end)| Word {
        kind: Kind::Command,
        text: word.into(),
        range: 0..end,
        is_open: false,
    });
    if let Some(command) = command.filter(|it| is_in(&it.range)) {
        return Some(command);
    }
    let files = named(&text).filter_map(|it| {
        let mut word = Word {
            kind: Kind::File,
            text: it.name.into(),
            range: it.range,
            is_open: it.is_open,
        };
        if word.is_open {
            // What is after the cursor is not of it: the user starts it before something else.
            let start = word.range.start + 2;
            let end = cursor.range().end.clamp(start, word.range.end);
            word.text = text[start..end].into();
            word.range.end = end;
        }
        is_in(&word.range).then_some(word)
    });
    files.last()
}

impl AgentsPanel {
    /// The text of the prompt changed.
    pub(crate) fn command_written(&mut self, cx: &mut Context<Self>) {
        let prompt = self.prompt.read(cx);
        let written = word_at_cursor(prompt);
        let text = prompt.buffer().text();
        let commands = &mut self.commands;
        let is_file = |it: &Word| it.kind == Kind::File && !it.text.is_empty();
        let is_its = match commands.closed {
            Some(Kind::Command) => text.starts_with('/') && text != "/",
            Some(Kind::File) => written.as_ref().is_some_and(is_file),
            None => false,
        };
        commands.closed = commands.closed.filter(|_| is_its);
        if commands.taken != written.as_ref().map(|it| it.text.clone()) {
            commands.taken = None;
        }
        let is_offered = commands.closed.is_none() && commands.taken.is_none();
        let word = written.filter(|_| is_offered);
        // Who writes on means what they write, not the one they had gone to.
        commands.is_moved &= commands.word == word;
        commands.word = word;
        commands.look();
        self.find_files(cx);
    }

    /// Has the list as what the agent said last, and none when it is not for what the user does.
    pub(crate) fn follow_commands(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.look_at_commands(window, cx);
        self.find_files(cx);
    }

    fn look_at_commands(&mut self, window: &Window, cx: &App) {
        let prompt = self.prompt.read(cx);
        let is_in_it = self.prompt.focus_handle(cx).is_focused(window)
            && word_at_cursor(prompt).is_some_and(|it| Some(it) == self.commands.word);
        let chat = self.chat.read(cx).chat();
        let said = chat.and_then(|it| Some((it.number, Chat::commands(it)?)));
        let commands = &mut self.commands;
        if !is_in_it {
            commands.word = None;
            commands.look();
        }
        let known = said.map(|(number, it)| (number, it.revision()));
        if (known, self.questions) == (commands.known, commands.questions) {
            return;
        }
        let shown = |it: &Commands| -> Vec<Row> {
            it.found.iter().map(|at| it.all()[*at].clone()).collect()
        };
        let before = shown(commands);
        if self.questions != commands.questions {
            commands.word = None;
        }
        if known != commands.known {
            let list = said.map_or(&[][..], |(_, it)| it.list());
            commands.rows = list.iter().filter_map(Row::of).collect();
            let left_out = said.map_or(0, |(_, it)| it.left_out());
            commands.left_out = [list.len() - commands.rows.len(), left_out];
        }
        (commands.known, commands.questions) = (known, self.questions);
        commands.look();
        // Also what one does, or takes: it is another then.
        if shown(commands) != before {
            commands.changed = Some(cx.background_executor().now());
        }
    }

    /// Whether there is a list, and whether Enter is for what is there now.
    fn commands_now(&mut self, window: &Window, cx: &mut Context<Self>) -> (bool, bool) {
        self.follow_commands(window, cx);
        let now = cx.background_executor().now();
        let is_new = |it: Instant| now.duration_since(it) < NOT_YET;
        let is_ready = !self.commands.changed.is_some_and(is_new) && !self.commands.is_looking;
        (!self.commands.found.is_empty(), is_ready)
    }

    /// Enter in the prompt: whether it was for the list. It is not for sending then.
    pub(crate) fn enter_command(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.commands_now(window, cx) == (true, true) && self.commands.is_all_written() {
            return false;
        }
        let is_taken = self.take_chosen_command(window, cx);
        if is_taken {
            // Held on, it does not send the prompt.
            self.enter_down = Some(cx.background_executor().now());
        }
        is_taken
    }

    fn take_chosen_command(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (is_there, is_ready) = self.commands_now(window, cx);
        if is_there && is_ready {
            let name = self.commands.chosen.clone();
            self.take_command(&name, cx);
        }
        is_there || !is_ready
    }

    /// Writes a command in the place of the word, as one step to undo.
    fn take_command(&mut self, name: &SharedString, cx: &mut Context<Self>) {
        let mut rows = self.commands.all().iter();
        let word = word_at_cursor(self.prompt.read(cx));
        let (Some(row), Some(word)) = (rows.find(|it| it.name == *name), word) else {
            return;
        };
        let (name_written, goes_on) = match word.kind {
            Kind::Command => (format!("/{name}"), row.hint.is_some()),
            Kind::File => (written(name), true),
        };
        // What it takes, or comes after it, is written after a space.
        let is_last = word.range.end == self.prompt.read(cx).buffer().len();
        let space = if goes_on && is_last { " " } else { "" };
        let written = format!("{name_written}{space}");
        self.commands.taken = Some(name.to_string());
        self.commands.word = None;
        self.commands.look();
        self.prompt.update(cx, |prompt, cx| {
            let range = word.range;
            prompt.set_selections(Selection::new(range.start, range.end).into(), cx);
            prompt.replace_selection(&written, cx);
        });
        cx.notify();
    }

    /// What the command that is written takes, while nothing is after it.
    pub(crate) fn hint(&self, window: &Window, cx: &App) -> Option<(SharedString, SharedString)> {
        let is_closed = self.commands.closed == Some(Kind::Command);
        let is_wanted = self.question.is_none() && !is_closed;
        let prompt = self.prompt.read(cx);
        if !is_wanted || !self.prompt.focus_handle(cx).is_focused(window) {
            return None;
        }
        let text = prompt.buffer().text();
        let (word, end) = first_word(&text)?;
        let is_open = end < text.len() && text[end..].trim().is_empty();
        let mut rows = self.commands.rows.iter().filter(|_| is_open);
        let row = rows.find(|it| it.name == *word)?;
        Some((row.name.clone(), row.hint.clone()?))
    }

    /// The keys that are for the list while it is there. They come here before they are for the
    /// text, which has them otherwise.
    pub(crate) fn command_keys(field: Div, cx: &Context<Self>) -> Div {
        field
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                this.move_command(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.move_command(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &InsertTab, window, cx| {
                if this.take_chosen_command(window, cx) {
                    cx.stop_propagation();
                }
            }))
            // The first that Escape is for, before the editor closes what it has open itself.
            .capture_action(cx.listener(|this, _: &ClosePopup, window, cx| {
                let is_there = this.commands_now(window, cx).0 || this.commands.has_none_to_offer();
                if is_there || this.hint(window, cx).is_some() {
                    this.commands.close();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
    }

    fn move_command(&mut self, is_down: bool, window: &Window, cx: &mut Context<Self>) {
        if !self.commands_now(window, cx).0 {
            return;
        }
        let commands = &mut self.commands;
        let last = commands.found.len().min(MOST_ROWS) - 1;
        let at = commands.place().unwrap_or(0);
        commands.choose(match is_down {
            true => (at + 1).min(last),
            false => at.saturating_sub(1),
        });
        commands.is_moved = true;
        cx.stop_propagation();
        cx.notify();
    }

    /// The list, or what the command takes, over the box and everything else.
    pub(crate) fn render_commands(
        &self,
        colors: &ThemeColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let commands = &self.commands;
        let is_named = |it: &Word| it.kind == Kind::File && self.is_file_named(&it.text);
        if commands.found.is_empty() && commands.word.as_ref().is_some_and(is_named) {
            return None;
        }
        let inside = match commands.found.is_empty() {
            true if commands.has_none_to_offer() => div()
                .debug_selector(|| "agent-commands-none".into())
                .px(px(10.0))
                .text_color(colors.text_muted)
                .children(self.no_file_there().map(|it| div().child(it)))
                .children(commands.not_offered().map(|it| div().child(it)))
                .into_any_element(),
            true => {
                let (name, hint) = self.hint(window, cx)?;
                let its = |text| div().font_family(self.code_font.clone()).child(text);
                let line = div().debug_selector(|| "agent-command-hint".into());
                let line = line.px(px(10.0)).flex().flex_wrap().gap_x_1();
                line.text_color(colors.text_muted)
                    .child(its(format!("/{name}").into()))
                    .child("takes")
                    .child(its(hint).max_w_full())
                    .into_any_element()
            }
            false => self.render_list(colors, window, cx),
        };
        let popup = xm_theme::popup(cx)
            .occlude()
            // The keyboard stays where the user writes.
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .w(WIDTH.min(window.viewport_size().width - px(16.0)))
            .p(xm_theme::POPUP_PADDING)
            .text_size(px(12.0))
            .child(inside);
        let place = anchored()
            .anchor(Corner::BottomLeft)
            .offset(point(px(0.0), px(-4.0)))
            .snap_to_window_with_margin(px(8.0));
        let start = div().absolute().top_0().left_0();
        Some(start.child(deferred(place.child(popup)).with_priority(1)))
    }

    /// Why there is no file in the list, if one is looked for.
    fn no_file_there(&self) -> Option<&'static str> {
        let (_, is_listed) = self.commands.wanted.as_ref()?;
        Some(match is_listed {
            true => {
                "No file is found for this. Only those of the folder the agent works in are \
                 offered, and no ignored ones."
            }
            false => "Listing the files of the project\u{2026}",
        })
    }

    fn render_list(&self, colors: &ThemeColors, window: &Window, cx: &Context<Self>) -> AnyElement {
        let commands = &self.commands;
        let its = || div().font_family(self.code_font.clone());
        let sign = if commands.is_of_files() { '@' } else { '/' };
        let rows = commands.found.iter().take(MOST_ROWS).enumerate();
        let rows = rows.map(|(at, row)| {
            let row = &commands.all()[*row];
            let is_chosen = row.name == commands.chosen;
            let said = its().text_size(px(11.0)).text_color(colors.text_muted);
            // Whole for the one that Enter writes.
            let said = match is_chosen {
                true => said.child(row.description.clone()),
                false => said.one_line(row.description.clone()),
            };
            let said = (!row.description.is_empty()).then_some(said);
            let whose = self
                .skills
                .whose(&row.name)
                .filter(|_| !commands.is_of_files());
            let whose = whose.map(|it| {
                let whose = div().debug_selector(|| format!("agent-command-whose-{at}"));
                whose.max_w_full().text_size(px(11.0)).child(it.says)
            });
            let (name, hovered) = (row.name.clone(), colors.list_selection_background);
            xm_theme::popup_row(is_chosen, cx)
                .id(("agent-command", at))
                .debug_selector(|| format!("agent-command-{at}"))
                .flex_none()
                .whitespace_normal()
                .py(px(3.0))
                .hover(move |it| it.bg(hovered))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_baseline()
                                .gap_x_2()
                                .child(its().max_w_full().child(format!("{sign}{}", row.name)))
                                .children(whose),
                        )
                        .children(said),
                )
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if this.commands_now(window, cx) == (true, true) {
                        this.take_command(&name, cx);
                    }
                }))
        });
        let more = commands.found.len().saturating_sub(MOST_ROWS);
        let more = (more > 0).then(|| match commands.is_of_files() {
            // Nobody counted them.
            true => "There are more: write some of the name to find them".into(),
            false => format!("{more} more: write some of the name to find them"),
        });
        let writes = !commands.is_all_written();
        let writes = writes.then(|| match commands.is_of_files() {
            true => "Enter writes it, and sends nothing yet. Escape leaves what you wrote".into(),
            false => "Enter writes it, and sends nothing yet".into(),
        });
        let unread = self.skills.unread().filter(|_| !commands.is_of_files());
        let notes = more
            .into_iter()
            .chain(commands.not_offered())
            .chain(unread)
            .chain(writes);
        let notes = notes.map(|it| div().child(it));
        let height = HEIGHT.min(window.viewport_size().height * 0.3);
        div()
            .debug_selector(|| "agent-commands".into())
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("agent-commands-rows")
                    .max_h(height)
                    .overflow_y_scroll()
                    .track_scroll(&commands.scroll)
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .child(
                div()
                    .px(px(10.0))
                    .text_size(px(11.0))
                    .text_color(colors.text_muted)
                    .children(notes),
            )
            .into_any_element()
    }
}
