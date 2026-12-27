//! What came out of a tool, under its line in the conversation: the files it changes and what it
//! printed, drawn from what `agent_changes.rs` makes of them.
//!
//! - That is made in the background, one at a time for each tool, and no more often than
//!   [`PAUSE`] lets: what was made before is shown meanwhile. Nothing is made while the panel is
//!   not in view, nor of a content that is the same as before.
//! - A part is some lines until it is opened. All its lines are in rows of [`ROW_LINES`] of the
//!   list of messages, which draws only those near what is in view.
//! - A click on a file or on a line of it opens the file there, and does nothing else: the path
//!   is what the agent says, so it is only opened if it is a file.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Div, HighlightStyle, SharedString, StyledText, Task, WeakEntity, Window,
    div, prelude::*, px,
};
use xm_agents::{Content, Picture, ToolCall, ToolContent, ToolKind};
use xm_editor::same_lines;
use xm_text::Selection;
use xm_theme::ThemeColors;

use crate::agent_changes::{FEW, Key, Line, MOST, Part, Place, Work, place_of};
use crate::agent_chat::{Chat, tool_call};
use crate::agent_messages::{Row, SMALL_SIZE};
use crate::agents_panel::AgentsPanel;
use crate::compared_text::{ADDED, ADDED_WORDS, LineKind, REMOVED, REMOVED_WORDS};
use crate::files::in_open_window;
use crate::shown_folder::{seen, shortened};
use crate::{Notification, NotificationLevel, Workspace, notify};

/// How long after something was made of a tool it is made again, at least.
const PAUSE: Duration = Duration::from_millis(100);
/// How many lines are in one row of the list.
const ROW_LINES: usize = 40;
/// How wide a path is at most, in letters.
const PATH_LENGTH: usize = 200;

/// What came out of a tool, as it is shown.
#[derive(Default)]
pub(crate) struct Tool {
    content: Arc<[ToolContent]>,
    /// How much was said of what its commands print. The text is copied when parts are made of it:
    /// it can grow a thousand times between two of these.
    printed: u64,
    is_command: bool,
    /// The parts that the user opened.
    open: HashSet<Key>,
    /// The user opened or closed one since the parts were made.
    is_toggled: bool,
    pub parts: Vec<Part>,
    /// What the parts are of.
    made_of: Arc<[ToolContent]>,
    /// The parts are not of what there is now.
    is_stale: bool,
    pub making: Option<Task<()>>,
}

impl Tool {
    /// Has what came out of `call` as it is now.
    pub fn follow(&mut self, call: &ToolCall) {
        let is_command = call.kind == ToolKind::Execute;
        let is_same = Arc::ptr_eq(&self.content, &call.content) || self.content == call.content;
        let printed = call.printed.iter().map(|it| it.revision).sum();
        self.is_stale |= !is_same || printed != self.printed || is_command != self.is_command;
        self.printed = printed;
        self.content = call.content.clone();
        self.is_command = is_command;
    }

    /// How many rows the parts are in.
    pub fn row_count(&self) -> usize {
        self.parts.iter().map(rows_of).sum()
    }

    /// The part that the row with this number is of, and which of its lines are in it.
    fn row(&self, mut row: usize) -> Option<(&Part, Range<usize>)> {
        let part = self.parts.iter().find(|part| {
            let rows = rows_of(part);
            let is_it = row < rows;
            row -= if is_it { 0 } else { rows };
            is_it
        })?;
        let first = row * ROW_LINES;
        Some((part, first..(first + ROW_LINES).min(part.lines.len())))
    }

    /// The picture that the row with this number is.
    fn picture(&self, row: usize) -> Option<Picture> {
        let (part, _) = self.row(row).filter(|(part, _)| part.note.is_none())?;
        match self.made_of.get(part.content)? {
            ToolContent::Content(Content::Picture(it)) => Some(it.clone()),
            _ => None,
        }
    }

    /// Opens a part, or closes it.
    fn toggle(&mut self, part: Key) {
        if !self.open.remove(&part) {
            self.open.insert(part);
        }
        (self.is_toggled, self.is_stale) = (true, true);
    }
}

/// How many rows a part is in: one if it has no lines.
fn rows_of(part: &Part) -> usize {
    part.lines.len().div_ceil(ROW_LINES).max(1)
}

/// The box around a tool call, or the piece of it that a row has.
pub(crate) fn tool_box(is_first: bool, is_last: bool, colors: &ThemeColors) -> Div {
    let radius = xm_theme::CONTROL_RADIUS;
    div()
        .px_2()
        .border_x_1()
        .border_color(colors.border)
        .when(is_first, |it| it.border_t_1().rounded_t(radius))
        .when(is_last, |it| it.border_b_1().rounded_b(radius))
        .text_size(SMALL_SIZE)
}

/// `path` as it is shown: from `folder`, if it is in it whatever is linked there.
fn shown_path(path: &Path, folder: &Path) -> String {
    let goes_up = path.components().any(|it| it == Component::ParentDir);
    let inside = path.strip_prefix(folder).ok().filter(|_| !goes_up);
    let path = inside.unwrap_or(path).display().to_string();
    match path.as_str() {
        "" => "A file without a name".into(),
        path => shortened(&seen(path), PATH_LENGTH),
    }
}

/// How many lines, in words.
fn lines(count: usize) -> String {
    match count {
        1 => "1 line".into(),
        _ => format!("{count} lines"),
    }
}

impl AgentsPanel {
    /// Makes the parts of the tools that are not of what came out of them last, in the
    /// background.
    pub(crate) fn work_out_tools(&mut self, cx: &mut Context<Self>) {
        let of = self.messages.of();
        let all = self.messages.tools();
        let stale = all.filter(|(_, it)| it.is_stale && it.making.is_none());
        let stale: Vec<_> = stale.map(|(entry, _)| entry).collect();
        for entry in stale {
            let seen = self.chat.read(cx).chat().and_then(Chat::seen);
            let call = seen.and_then(|it| tool_call(it, entry));
            let printed = call.map(|it| it.printed.clone()).unwrap_or_default();
            let Some(tool) = self.messages.tool_mut(entry) else {
                continue;
            };
            tool.is_stale = false;
            let is_toggled = std::mem::take(&mut tool.is_toggled);
            let work = Work {
                content: tool.content.clone(),
                printed,
                open: tool.open.clone(),
                is_command: tool.is_command,
            };
            let made_of = tool.content.clone();
            // It goes with the chat.
            tool.making = Some(cx.spawn(async move |this, cx| {
                let parts = cx.background_spawn(async move { work.parts() }).await;
                let _ = this.update(cx, |this, cx| {
                    let Some(messages) = this.messages_of(of) else {
                        return;
                    };
                    if is_toggled {
                        messages.stay();
                    }
                    if let Some(tool) = messages.tool_mut(entry) {
                        (tool.parts, tool.made_of) = (parts, made_of);
                    }
                    messages.measure_entry(entry);
                    #[cfg(test)]
                    {
                        messages.made += 1;
                    }
                    cx.notify();
                });
                cx.background_executor().timer(PAUSE).await;
                let _ = this.update(cx, |this, cx| {
                    let messages = this.messages_of(of);
                    if let Some(tool) = messages.and_then(|it| it.tool_mut(entry)) {
                        tool.making = None;
                        if tool.is_stale {
                            cx.notify();
                        }
                    }
                });
            }));
        }
    }

    /// A row of what came out of a tool.
    pub(crate) fn render_tool_part(
        &mut self,
        row: Row,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (entry, colors) = (row.0, xm_theme::colors(cx));
        let picture = self.messages.tool(entry)?.picture(row.1 - 1);
        let picture = picture.map(|it| self.render_picture(row, &it, cx));
        let tool = self.messages.tool(entry)?;
        let (part, range) = tool.row(row.1 - 1)?;
        let (is_first, is_last) = (range.start == 0, range.end == part.lines.len());
        let (content, key) = (part.content, part.key);
        let file = part.file.as_ref().filter(|_| is_first).map(|file| {
            let path = shown_path(&file.path, &self.folder(cx));
            let count = |sign, count: usize, color| {
                let shown = (count > 0).then(|| format!("{sign}{count}"));
                shown.map(|it| div().flex_none().text_color(color).child(it))
            };
            // The first line that is another.
            let first = part.lines.iter().find(|it| it.kind != LineKind::Same);
            let place = first.map_or([0; 2], |it| it.place);
            let name = div().flex_1().min_w_0().font_family(self.code_font.clone());
            div()
                .id(SharedString::from(format!("agent-file-{entry}-{content}")))
                .debug_selector(|| format!("agent-file-{entry}-{content}"))
                .flex()
                .gap_2()
                .py_1()
                .cursor_pointer()
                .hover(|it| it.underline())
                .child(name.child(path))
                .children(count('+', file.added, colors.added_lines))
                .children(count('\u{2212}', file.removed, colors.removed_lines))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_change(entry, content, place, window, cx);
                }))
        });
        let muted = |text: String| div().text_color(colors.text_muted).child(text);
        let note = part.note.clone().filter(|_| is_first);
        let session = match tool.made_of.get(content) {
            // Not beside how many are not shown, which has the place of the first of them.
            Some(ToolContent::Session(id)) if part.note.is_none() => {
                self.render_linked([entry, content], id, cx)
            }
            _ => None,
        };
        // Where the lines that are not shown are, or on both sides of those that were.
        let can_fold = part.all > FEW;
        let fold = |is_top: bool| {
            let side = if is_top { "top" } else { "end" };
            let said = match part.is_open {
                true => "Show less".into(),
                false if part.not_kept.is_some() => format!("Show the last {}", lines(part.all)),
                false => format!("Show all {}", lines(part.all)),
            };
            let id = format!("agent-fold-{side}-{entry}-{content}");
            muted(said)
                .id(SharedString::from(id.clone()))
                .debug_selector(|| id)
                .py(px(2.0))
                .cursor_pointer()
                .hover(|it| it.underline())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(tool) = this.messages.tool_mut(entry) {
                        tool.toggle(key);
                        cx.notify();
                    }
                }))
        };
        let is_at_top = is_first && can_fold && (part.is_open || part.is_end);
        let is_at_end = is_last && can_fold && (part.is_open || !part.is_end);
        let more = part.all.saturating_sub(MOST);
        let more = (is_last && part.is_open && more > 0)
            .then(|| muted(format!("{} more, which are not shown", lines(more))));
        let is_file = part.file.is_some();
        let drawn = part.lines[range.clone()].iter().zip(range);
        let drawn = drawn.map(|(line, index)| {
            let drawn = render_line(line, is_file, &colors);
            let place = line.place;
            let id = format!("agent-line-{entry}-{content}-{index}");
            drawn
                .id(SharedString::from(id.clone()))
                .debug_selector(|| id)
                .when(is_file, |it| {
                    it.cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_change(entry, content, place, window, cx);
                        }))
                })
        });
        let drawn: Vec<_> = drawn.collect();
        let code = div()
            .font_family(self.code_font.clone())
            .text_size(px(11.0))
            .when(!is_file, |it| it.text_color(colors.text_muted))
            .children(drawn);
        let not_kept = part.not_kept.clone().filter(|_| is_first);
        let ended = part.ended.clone().filter(|_| is_last);
        let ended = ended.map(|(said, is_bad)| {
            muted(said)
                .debug_selector(|| format!("agent-ended-{entry}-{content}"))
                .when(is_bad, |it| it.text_color(colors.notification_error))
        });
        let is_end_of_box = row.1 == tool.row_count();
        let drawn = tool_box(false, is_end_of_box, &colors)
            .debug_selector(|| format!("agent-message-{entry}-{}", row.1))
            // A line between two parts.
            .when(is_first, |it| it.border_t_1().pt_1())
            .when(is_last, |it| it.pb_1())
            .children(file)
            .children(note.map(muted))
            .children(session)
            .children(picture)
            .children(not_kept.map(muted))
            .children(is_at_top.then(|| fold(true)))
            .child(code)
            .children((is_last && part.left_out > 0).then(|| muted(same_lines(part.left_out))))
            .children(more)
            .children(is_at_end.then(|| fold(false)))
            .children(ended);
        Some(drawn.into_any_element())
    }

    /// Opens the file that a content of a tool changes, where the line `at` of its text before
    /// and after is.
    fn open_change(
        &mut self,
        entry: usize,
        content: usize,
        at: [usize; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tool) = self.messages.tool(entry) else {
            return;
        };
        let made_of = tool.made_of.clone();
        let Some(ToolContent::Diff { path, .. }) = made_of.get(content) else {
            return;
        };
        let folder = self.folder(cx);
        let path = folder.join(path);
        let is_it = |it: &Path| folder.join(it) == path;
        let changes = |of: &[ToolContent]| {
            let of = of.iter();
            of.filter(|it| matches!(it, ToolContent::Diff { path, .. } if is_it(path)))
                .count()
        };
        let chat = self.chat.read(cx).chat();
        let call = chat.and_then(|it| tool_call(it.seen()?, entry));
        let locations = call.iter().flat_map(|it| &it.locations);
        let locations: Vec<_> = locations.filter(|it| is_it(&it.path)).collect();
        // Which is of which change is known only if there is one for each.
        let is_known = locations.len() == changes(&made_of);
        let named = locations
            .get(changes(&made_of[..content]))
            .filter(|_| is_known);
        let named = named.and_then(|it| Some((it.line? as usize).saturating_sub(1)));
        let find = move |text: &str| match &made_of[content] {
            ToolContent::Diff { old, new, .. } => place_of(text, old.as_deref(), new, at, named),
            _ => (Place::Unknown(None), false),
        };
        let _ = self.workspace.update(cx, |it, cx| {
            it.open_change_of_agent(path, find, window, cx);
        });
    }

    /// The folder that the agent, or the subagent that is read, works in.
    pub(crate) fn folder(&self, cx: &gpui::App) -> PathBuf {
        let chat = self.chat.read(cx).chat();
        match chat.and_then(|it| it.seen().filter(|_| it.open_subagent().is_some())) {
            Some(subagent) => subagent.folder().to_owned(),
            None => chat.map(|it| it.folder.clone()).unwrap_or_default(),
        }
    }
}

/// A line of a change, with its sign, or of an output.
fn render_line(line: &Line, is_file: bool, colors: &ThemeColors) -> Div {
    let (sign, color, behind, words) = match line.kind {
        LineKind::Same => ("", colors.text, None, ADDED_WORDS),
        LineKind::Added => ("+", colors.added_lines, Some(ADDED), ADDED_WORDS),
        LineKind::Removed => (
            "\u{2212}",
            colors.removed_lines,
            Some(REMOVED),
            REMOVED_WORDS,
        ),
    };
    let words = HighlightStyle {
        background_color: Some(words.resolve(colors)),
        ..HighlightStyle::default()
    };
    // An empty one is as high as the others.
    let text = match line.text.as_ref() {
        "" => " ".into(),
        _ => line.text.clone(),
    };
    let marks = line.words.iter().map(|range| (range.clone(), words));
    let text = StyledText::new(text).with_highlights(marks);
    let muted = |text: String| div().text_color(colors.text_muted).child(text);
    let left_out = (line.left_out > 0).then(|| muted(same_lines(line.left_out)));
    let rest = (line.rest > 0).then(|| muted(format!("{} bytes more in this line", line.rest)));
    let sign = is_file.then(|| div().flex_none().w(px(12.0)).text_color(color).child(sign));
    let text = div().flex_1().min_w_0().child(text).children(rest);
    let line = div().flex().children(sign).child(text);
    let line = line.when_some(behind, |it, behind| it.bg(behind.resolve(colors)));
    div().children(left_out).child(line)
}

impl Workspace {
    /// Opens a file that an agent says it changes, where `find` finds the change in its text
    /// ([`place_of`]). If it is not there or the file is not, or it is a guess, the user is told.
    fn open_change_of_agent(
        &mut self,
        path: PathBuf,
        find: impl FnOnce(&str) -> (Place, bool) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Agents work on this machine.
        if self.machine().is_some() {
            return self.open_local_file(&path, window, cx);
        }
        let name = shortened(&seen(&path.display().to_string()), PATH_LENGTH);
        // It may be open and not there any more.
        let is_open = self.open_files.iter().any(|it| it.path == path);
        let looked_at = path.clone();
        // A pipe or a device would be read without an end.
        #[allow(clippy::disallowed_methods, reason = "it is of this machine")]
        let looked = cx.background_spawn(async move { std::fs::metadata(looked_at) });
        cx.spawn_in(window, async move |this: WeakEntity<Self>, cx| {
            let why = match looked.await {
                _ if is_open => None,
                Ok(it) if it.is_file() => None,
                Ok(_) => Some(format!("{name} is not a file.")),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let why = "is not there: it was not written, or it was moved or deleted since.";
                    Some(format!("{name} {why}"))
                }
                Err(error) => Some(format!("{name} cannot be opened: {error}.")),
            };
            in_open_window(&this, cx, |this, window, cx| {
                if let Some(why) = why {
                    return tell(why, cx);
                }
                this.open_file(&path, window, cx);
                this.in_active_editor(cx, move |_, editor, cx| {
                    let (place, has_more) = find(&editor.read(cx).buffer().text());
                    let (offset, why) = match place {
                        Place::Made(at) => (Some(at), None),
                        Place::NotMade(at) => {
                            let why = format!(
                                "{name} has the text from before this change: it may not have \
                                 been made."
                            );
                            (Some(at), Some(why))
                        }
                        Place::TakenOut(at) => {
                            let why = "This change takes text out, and that text is not in";
                            (at, Some(format!("{why} {name} now.")))
                        }
                        Place::Unknown(at) => {
                            let why = "as it is now. It may have been changed since.";
                            (at, Some(format!("The change is not in {name} {why}")))
                        }
                    };
                    if let Some(at) = offset {
                        editor.update(cx, |it, cx| it.jump_to(Selection::cursor(at), cx));
                    }
                    let more = "There are several places like this one, and the agent does not say \
                                which it means.";
                    let more = has_more.then(|| more.to_owned());
                    let said: Vec<_> = why.into_iter().chain(more).collect();
                    if !said.is_empty() {
                        tell(said.join(" "), cx);
                    }
                });
            });
        })
        .detach();
    }
}

fn tell(text: String, cx: &mut gpui::App) {
    notify(
        Notification::new(NotificationLevel::Info, "Agents", text),
        cx,
    );
}
