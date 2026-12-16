//! The preview of a workspace edit: what would change, before it does.
//!
//! The changes are listed by file, each with a checkbox, in the place of the bottom dock
//! while the preview is open. Apply (Enter) makes the ticked ones, as one workspace edit;
//! Cancel (Escape) makes none. Up and Down move in the list and Space ticks and unticks, a
//! file with all its changes. The files to create and to rename come first, without a
//! checkbox: the changes to texts depend on them.
//!
//! The editors can be used meanwhile, so on Apply the edit is planned again: if one of its
//! texts is no longer what was shown, nothing is made and the user is told.

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, ScrollStrategy, SharedString, StyledText, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use xm_lsp::WorkspaceEdit;
use xm_project::{LineMatch, line_starts};

use crate::Workspace;
use crate::file_moves::PendingMove;
use crate::go_to_file::check_box;
use crate::kept::is_kept;
use crate::search_panel::{mark_style, preview};
use crate::workspace_edit::Plan;

const ROW_HEIGHT: Pixels = px(22.0);

/// How much of a long line is shown before its change, in bytes.
const MAX_BEFORE: usize = 80;

/// One replacement in a text.
struct PreviewChange {
    /// The line it starts in, with what of that line it takes away.
    line: LineMatch,
    new: String,
    ticked: bool,
}

struct PreviewFile {
    path: PathBuf,
    /// As it is shown: from the project's folder.
    name: SharedString,
    /// The text the changes are to.
    text: String,
    changes: Vec<PreviewChange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// A file to create or rename.
    Operation(usize),
    File(usize),
    Change(usize, usize),
}

/// What the user decided.
pub(crate) enum PreviewEvent {
    Applied,
    Cancelled,
}

pub(crate) struct EditPreview {
    title: SharedString,
    operations: Vec<SharedString>,
    files: Vec<PreviewFile>,
    selected: usize,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl EventEmitter<PreviewEvent> for EditPreview {}

impl Focusable for EditPreview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// `new` in the place of `range` of `text`, as a row shows it: on one line.
fn change(text: &str, starts: &[usize], range: &Range<usize>, new: &str) -> PreviewChange {
    let line = starts.partition_point(|start| *start <= range.start).max(1) - 1;
    let start = starts.get(line).copied().unwrap_or(0);
    let rest = &text[start..];
    let end = start + rest.find(['\n', '\r']).unwrap_or(rest.len());
    // Of a very long line, what is around the change.
    let mut from = start.max(range.start.saturating_sub(MAX_BEFORE));
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let taken = range.start.min(end) - from..range.end.min(end) - from;
    PreviewChange {
        line: LineMatch {
            line,
            text: text[from..end].to_string(),
            ranges: vec![taken],
        },
        new: new.replace("\r\n", "\n").replace('\n', "\u{21b5}"),
        ticked: true,
    }
}

impl EditPreview {
    fn new(title: SharedString, plan: &Plan, root: Option<&Path>, cx: &mut Context<Self>) -> Self {
        let name = |path: &Path| {
            let inside = root.and_then(|root| path.strip_prefix(root).ok());
            inside.unwrap_or(path).display().to_string()
        };
        let operation = |(from, to): (Option<&Path>, &Path)| match from {
            Some(from) if is_kept(to) => format!("Delete {}", name(from)).into(),
            Some(from) => format!("Rename {} to {}", name(from), name(to)).into(),
            None => format!("Create {}", name(to)).into(),
        };
        let files = plan.texts(cx).into_iter().map(|(path, text, edits)| {
            let starts = line_starts(&text);
            let changes = edits
                .iter()
                .map(|(range, new)| change(&text, &starts, range, new));
            PreviewFile {
                path: path.to_path_buf(),
                name: name(path).into(),
                changes: changes.collect(),
                text,
            }
        });
        Self {
            title,
            operations: plan.operations().map(operation).collect(),
            files: files.collect(),
            selected: 0,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Which changes are ticked, file by file.
    fn ticks(&self) -> Vec<Vec<bool>> {
        let of_file = |file: &PreviewFile| file.changes.iter().map(|it| it.ticked).collect();
        self.files.iter().map(of_file).collect()
    }

    /// Whether `plan` changes the texts this shows, as they are shown.
    fn is_of(&self, plan: &Plan, cx: &App) -> bool {
        let shown = self.files.iter().map(|file| (&*file.path, &*file.text));
        let texts = plan.texts(cx);
        shown.eq(texts.iter().map(|(path, text, _)| (*path, &**text)))
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = (0..self.operations.len()).map(Row::Operation).collect();
        for (index, file) in self.files.iter().enumerate() {
            // One only created has nothing more to say.
            if !file.changes.is_empty() {
                rows.push(Row::File(index));
                rows.extend((0..file.changes.len()).map(|change| Row::Change(index, change)));
            }
        }
        rows
    }

    /// Ticks or unticks a change, or all those of a file: ticked unless they all are.
    fn toggle(&mut self, row: Row, cx: &mut Context<Self>) {
        match row {
            Row::Operation(_) => return,
            Row::File(file) => {
                let changes = &mut self.files[file].changes;
                let ticked = !changes.iter().all(|change| change.ticked);
                changes.iter_mut().for_each(|it| it.ticked = ticked);
            }
            Row::Change(file, change) => {
                let change = &mut self.files[file].changes[change];
                change.ticked = !change.ticked;
            }
        }
        cx.notify();
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.scroll.scroll_to_item(index, ScrollStrategy::Center);
        cx.notify();
    }

    /// The changes ticked, and all there are.
    fn count(&self) -> (usize, usize) {
        let changes = self.files.iter().flat_map(|file| &file.changes);
        let ticked = changes.clone().filter(|change| change.ticked).count();
        (ticked, changes.count())
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        // With nothing ticked there is nothing to make.
        if self.count().0 > 0 || !self.operations.is_empty() {
            cx.emit(PreviewEvent::Applied);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows();
        match event.keystroke.key.as_str() {
            "up" => self.select(self.selected.saturating_sub(1), cx),
            "down" => self.select((self.selected + 1).min(rows.len().saturating_sub(1)), cx),
            "space" => rows
                .get(self.selected)
                .into_iter()
                .for_each(|&row| self.toggle(row, cx)),
            "enter" => self.apply(cx),
            "escape" => cx.emit(PreviewEvent::Cancelled),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The rows as they are read, for tests.
    #[cfg(test)]
    pub(crate) fn rows_text(&self) -> Vec<String> {
        let tick = |ticked| if ticked { "[x]" } else { "[ ]" };
        let text = |row: Row| match row {
            Row::Operation(index) => self.operations[index].to_string(),
            Row::File(index) => self.files[index].name.to_string(),
            Row::Change(file, change) => {
                let change = &self.files[file].changes[change];
                let (text, _) = preview(&change.line, Some(std::slice::from_ref(&change.new)));
                format!("{} {}: {text}", tick(change.ticked), change.line.line + 1)
            }
        };
        self.rows().into_iter().map(text).collect()
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let mut elements = Vec::new();
        for (index, &row) in self.rows().iter().enumerate().take(range.end) {
            if index < range.start {
                continue;
            }
            let element = div()
                .w_full()
                .h(ROW_HEIGHT)
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_sm()
                .when(index == self.selected, |this| {
                    this.bg(colors.list_selection_background)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| this.select(index, cx)),
                );
            let check = |mark| {
                check_box(mark, cx)
                    .flex_none()
                    .cursor_pointer()
                    .debug_selector(|| format!("preview-tick-{index}"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| this.toggle(row, cx)),
                    )
            };
            let element = match row {
                Row::Operation(operation) => element.child(self.operations[operation].clone()),
                Row::File(file) => {
                    let file = &self.files[file];
                    let ticked = file.changes.iter().filter(|change| change.ticked).count();
                    let mark = match ticked {
                        0 => "",
                        _ if ticked == file.changes.len() => "\u{2713}",
                        _ => "\u{2013}",
                    };
                    element.child(check(mark)).child(file.name.clone())
                }
                Row::Change(file, change) => {
                    let change = &self.files[file].changes[change];
                    let (text, marks) =
                        preview(&change.line, Some(std::slice::from_ref(&change.new)));
                    // Where nothing is taken away, or nothing is put, there is no mark.
                    let marks = marks.into_iter().filter(|(range, _)| !range.is_empty());
                    let marks = marks.map(|(range, mark)| (range, mark_style(mark, cx)));
                    let number = (change.line.line + 1).to_string();
                    element
                        .pl(px(34.0))
                        .child(check(if change.ticked { "\u{2713}" } else { "" }))
                        .child(div().text_color(colors.text_muted).child(number))
                        .child(StyledText::new(text).with_highlights(marks))
                }
            };
            elements.push(element.into_any_element());
        }
        elements
    }
}

impl Render for EditPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex_none()
                .px_2()
                .rounded_sm()
                .border_1()
                .border_color(colors.border)
                .cursor_pointer()
                .hover(|style| style.bg(colors.border))
                .child(label)
        };
        let (ticked, all) = self.count();
        let summary = format!("{ticked} of {all} changes");
        let header = div()
            .flex_none()
            .h(px(32.0))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .text_sm()
            .child(self.title.clone())
            .child(div().text_color(colors.text_muted).child(summary))
            .child(div().flex_1())
            .child(
                button("preview-apply", "Apply")
                    .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
            )
            .child(
                button("preview-cancel", "Cancel")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewEvent::Cancelled))),
            );
        let rows = cx.processor(|this, range, _window, cx| this.render_rows(range, cx));
        let list = uniform_list("preview-rows", self.rows().len(), rows)
            .track_scroll(self.scroll.clone())
            .size_full();
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.bottom_dock_background)
            .child(header)
            .child(div().flex_1().min_h_0().child(list))
    }
}

/// A preview that is open, and the edit it is of.
pub(crate) struct OpenPreview {
    /// Each with the serial of the language server that asked for it.
    edits: Vec<(u64, WorkspaceEdit)>,
    /// The move of a file these are for, if they are.
    pending: Option<PendingMove>,
    view: Entity<EditPreview>,
    _subscription: Subscription,
}

impl Workspace {
    /// Shows what `edits`, each asked for by the language server with that serial, would
    /// change, for the user to choose, in place of any preview that is open. If they are for
    /// the move of a file, that is taken from `pending` and hears when it is made. If they
    /// cannot be made, says why, and there is nothing to choose.
    pub(crate) fn preview_edits(
        &mut self,
        edits: Vec<(u64, WorkspaceEdit)>,
        title: impl Into<SharedString>,
        pending: &mut Option<PendingMove>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let plan = self.plan_workspace_edits(&edits, cx)?;
        let root = self.project.as_ref();
        let root = root.map(|project| project.entry(project.root()).path());
        let view = cx.new(|cx| EditPreview::new(title.into(), &plan, root, cx));
        let subscription = cx.subscribe_in(&view, window, Self::leave_preview);
        view.focus_handle(cx).focus(window);
        self.edit_preview = Some(OpenPreview {
            edits,
            pending: pending.take(),
            view,
            _subscription: subscription,
        });
        cx.notify();
        Ok(())
    }

    fn leave_preview(
        &mut self,
        view: &Entity<EditPreview>,
        event: &PreviewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.edit_preview.take_if(|open| open.view == *view) else {
            return;
        };
        self.focus_active_tab(window, cx);
        cx.notify();
        if matches!(event, PreviewEvent::Cancelled) {
            return;
        }
        let plan = self.plan_workspace_edits(&open.edits, cx);
        let plan = plan.and_then(|mut plan| {
            let view = open.view.read(cx);
            if !view.is_of(&plan, cx) {
                return Err("a file changed since they were shown".into());
            }
            plan.keep(&view.ticks());
            Ok(plan)
        });
        // If it cannot be made, this tells the user.
        let server = open.edits.first().map_or(0, |(server, _)| *server);
        let done = self.carry_out(server, plan, window, cx);
        if let (Ok(()), Some(pending)) = (done, open.pending) {
            self.tell_moved(pending);
        }
    }

    /// The preview, if one is open, `height` tall.
    pub(crate) fn render_preview(&self, height: Pixels, cx: &App) -> Option<Div> {
        let open = self.edit_preview.as_ref()?;
        let colors = xm_theme::colors(cx);
        let frame = div().h(height).flex_none().overflow_hidden();
        let frame = frame.border_t_1().border_color(colors.border);
        Some(frame.child(open.view.clone()))
    }

    /// The preview that is open, for tests.
    #[cfg(test)]
    pub(crate) fn preview_rows(&self, cx: &App) -> Option<Vec<String>> {
        Some(self.edit_preview.as_ref()?.view.read(cx).rows_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_shown_on_the_line_it_starts_in() {
        let text = format!("one\r\n  two three\r\n{} end\n", "é".repeat(100));
        let starts = line_starts(&text);
        let shown = |range: Range<usize>, new: &str| {
            let change = change(&text, &starts, &range, new);
            let (text, _) = preview(&change.line, Some(&[change.new]));
            (change.line.line, text.to_string())
        };
        assert_eq!(shown(0..3, "1"), (0, "one1".into()));
        assert_eq!(shown(7..10, "2"), (1, "two2 three".into()));
        // Over a line end, what it takes of the first line; new lines are written as such.
        assert_eq!(shown(11..20, "a\nb"), (1, "two threea\u{21b5}b".into()));
        // Only what is around the change of a very long line.
        let end = text.len() - 4;
        let (line, long) = shown(end..end + 3, "x");
        assert_eq!(line, 2);
        assert!(long.ends_with("é endx") && long.len() < 100, "{long}");
        // At the end of the text.
        assert_eq!(shown(text.len()..text.len(), "more"), (3, "more".into()));
    }
}
