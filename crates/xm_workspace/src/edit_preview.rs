//! The preview of a workspace edit: what would change, before it does.
//!
//! The changes are listed by file, each with a checkbox, in the place of the bottom dock
//! while the preview is open. Apply (Enter) makes the ticked ones, as one workspace edit;
//! Cancel (Escape) makes none. Up and Down move in the list and Space ticks and unticks, a
//! file with all its changes. The files to create and to rename come first, without a
//! checkbox: the changes to texts depend on them.
//!
//! After the changes of the servers can come others, found by a search (`text_matches.rs`):
//! nobody knows that they belong to the edit, so they are not ticked. They are in groups,
//! each with an option to leave it out.
//!
//! The editors can be used meanwhile, so on Apply the edit is planned again: if one of its
//! texts is no longer what was shown, nothing is made and the user is told.

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, ScrollStrategy, SharedString, StyledText, Subscription,
    Task, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use xm_lsp::WorkspaceEdit;
use xm_project::{FileNames, LineMatch, line_starts};

use crate::Workspace;
use crate::file_moves::PendingMove;
use crate::go_to_file::check_box;
use crate::kept::is_kept;
use crate::search_panel::{mark_style, preview};
use crate::seen::Seen;
use crate::workspace_edit::{CHANGED_SINCE, ChosenChanges, NO_SERVER, Plan};

/// How much of a long line is shown before its change, in bytes.
const MAX_BEFORE: usize = 80;

/// One replacement in a text.
struct PreviewChange {
    range: Range<usize>,
    /// The line it starts in, with what of that line it takes away.
    line: LineMatch,
    new: String,
    ticked: bool,
}

struct PreviewFile {
    group: Group,
    /// Where it really is before the edit; `None` for one the edit creates.
    origin: Option<PathBuf>,
    /// Where it is after the changes of the servers.
    path: PathBuf,
    /// As it is shown: from the project's folder.
    name: SharedString,
    /// The text the changes are to.
    text: String,
    changes: Vec<PreviewChange>,
}

/// Who says that something is to be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Servers,
    /// A search, in the comments and strings of code.
    Comments,
    /// A search, in files whose language the IDE cannot read.
    Text,
}

impl Group {
    /// Those a search finds, in the order they are listed.
    const FOUND: [Self; 2] = [Self::Comments, Self::Text];

    fn label(self) -> &'static str {
        match self {
            Self::Servers => "",
            Self::Comments => "Comments and strings",
            Self::Text => "Text occurrences",
        }
    }
}

/// What a search for more changes has come to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Search {
    Running,
    Done,
    /// It found too many, and the rest is not listed.
    Cut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// A file to create or rename.
    Operation(usize),
    /// The start of a group that a search found.
    Group(Group),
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
    /// The search for more changes, if there is one.
    search: Option<Search>,
    /// The groups that the user left out.
    left_out: Vec<Group>,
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
        range: range.clone(),
        line: LineMatch {
            line,
            text: text[from..end].to_string(),
            ranges: vec![taken],
        },
        new: new.replace("\r\n", "\n").replace('\n', "\u{21b5}"),
        ticked: true,
    }
}

/// How many of `changes` are ticked, and how many there are.
fn tick_count(changes: &[PreviewChange]) -> (usize, usize) {
    let ticked = changes.iter().filter(|change| change.ticked);
    (ticked.count(), changes.len())
}

/// What the checkbox of several changes shows.
fn mark_of(ticked: usize, all: usize) -> &'static str {
    match ticked {
        0 => "",
        _ if ticked == all => "\u{2713}",
        _ => "\u{2013}",
    }
}

impl EditPreview {
    /// `seen` is what the files said about the paths of `plan`.
    fn new(
        title: SharedString,
        plan: &Plan,
        names: &FileNames,
        seen: &Seen,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = |path: &Path| names.shown_path(path);
        let operation = |(from, to): (Option<&Path>, &Path)| match from {
            Some(from) if is_kept(to) => format!("Delete {}", name(from)).into(),
            Some(from) => format!("Rename {} to {}", name(from), name(to)).into(),
            None => format!("Create {}", name(to)).into(),
        };
        let files = plan.texts(cx).into_iter().zip(plan.origins());
        let files = files.map(|((path, text, edits), origin)| {
            let starts = line_starts(&text);
            let changes = edits
                .iter()
                .map(|(range, new)| change(&text, &starts, range, new));
            let real = |path: &Path| seen.real(path).unwrap_or_else(|| path.into());
            PreviewFile {
                group: Group::Servers,
                origin: origin.map(real),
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
            search: None,
            left_out: Vec::new(),
            selected: 0,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// A search for more changes began, or came to an end.
    pub(crate) fn set_search(&mut self, search: Search, cx: &mut Context<Self>) {
        self.search = Some(search);
        cx.notify();
    }

    /// A search found `ranges` of the `text` of the file that really is at `path`, called
    /// `name` in the project, each to be replaced with `new`. Those the servers change already
    /// are left out. Returns how many are listed.
    pub(crate) fn add_found(
        &mut self,
        group: Group,
        (path, name): (PathBuf, String),
        text: String,
        ranges: &[Range<usize>],
        new: &str,
        cx: &mut Context<Self>,
    ) -> usize {
        let is_it = |file: &&PreviewFile| file.origin.as_ref() == Some(&path);
        let known = self.of_servers().find(is_it);
        let known = known.map_or(&[][..], |file| &file.changes);
        let is_known = |range: &Range<usize>| {
            let over =
                |it: &PreviewChange| it.range.start < range.end && range.start < it.range.end;
            known.iter().any(over)
        };
        let starts = line_starts(&text);
        let found = ranges.iter().filter(|range| !is_known(range));
        let changes: Vec<_> = found
            .map(|range| PreviewChange {
                ticked: false,
                ..change(&text, &starts, range, new)
            })
            .collect();
        let count = changes.len();
        if count > 0 {
            self.files.push(PreviewFile {
                group,
                origin: Some(path.clone()),
                path,
                name: name.into(),
                text,
                changes,
            });
            cx.notify();
        }
        count
    }

    /// The files the servers change.
    fn of_servers(&self) -> impl Iterator<Item = &PreviewFile> {
        let files = self.files.iter();
        files.filter(|file| file.group == Group::Servers)
    }

    /// The files that are listed, with their places in `files`.
    fn listed(&self, group: Group) -> impl Iterator<Item = (usize, &PreviewFile)> {
        let shown = !self.left_out.contains(&group);
        let files = self.files.iter().enumerate();
        // One only created has nothing more to say.
        files.filter(move |(_, file)| shown && file.group == group && !file.changes.is_empty())
    }

    /// Which changes of the servers are ticked, file by file.
    fn ticks(&self) -> Vec<Vec<bool>> {
        let of_file = |file: &PreviewFile| file.changes.iter().map(|it| it.ticked).collect();
        self.of_servers().map(of_file).collect()
    }

    /// The ticked changes that a search found.
    fn chosen(&self) -> Vec<ChosenChanges> {
        let files = Group::FOUND
            .into_iter()
            .flat_map(|group| self.listed(group));
        let chosen = files.map(|(_, file)| {
            let ticked = file.changes.iter().filter(|change| change.ticked);
            ChosenChanges {
                path: file.path.clone(),
                text: file.text.clone(),
                edits: ticked
                    .map(|change| (change.range.clone(), change.new.clone()))
                    .collect(),
            }
        });
        chosen.filter(|file| !file.edits.is_empty()).collect()
    }

    /// Lists a group again, or leaves it out, with what is ticked in it.
    fn toggle_group(&mut self, group: Group, cx: &mut Context<Self>) {
        match self.left_out.iter().position(|left| *left == group) {
            Some(index) => drop(self.left_out.remove(index)),
            None => self.left_out.push(group),
        }
        self.selected = self.selected.min(self.rows().len().saturating_sub(1));
        cx.notify();
    }

    /// Whether `plan` changes the texts this shows, as they are shown.
    fn is_of(&self, plan: &Plan, cx: &App) -> bool {
        let shown = self.of_servers().map(|file| (&*file.path, &*file.text));
        let texts = plan.texts(cx);
        shown.eq(texts.iter().map(|(path, text, _)| (*path, &**text)))
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = (0..self.operations.len()).map(Row::Operation).collect();
        for group in [Group::Servers, Group::Comments, Group::Text] {
            for (at, (index, file)) in self.listed(group).enumerate() {
                if at == 0 && group != Group::Servers {
                    rows.push(Row::Group(group));
                }
                rows.push(Row::File(index));
                rows.extend((0..file.changes.len()).map(|change| Row::Change(index, change)));
            }
        }
        rows
    }

    /// Ticks or unticks a change, or all those of a file or a group: ticked unless they all
    /// are.
    fn toggle(&mut self, row: Row, cx: &mut Context<Self>) {
        let files = match row {
            Row::Operation(_) => return,
            Row::Group(group) => self.listed(group).map(|(index, _)| index).collect(),
            Row::File(file) => vec![file],
            Row::Change(..) => Vec::new(),
        };
        let is_ticked = |file: &usize| self.files[*file].changes.iter().all(|it| it.ticked);
        let ticked = !files.iter().all(is_ticked);
        for file in files {
            let changes = &mut self.files[file].changes;
            changes.iter_mut().for_each(|it| it.ticked = ticked);
        }
        if let Row::Change(file, change) = row {
            let change = &mut self.files[file].changes[change];
            change.ticked = !change.ticked;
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
        let groups = [Group::Servers, Group::Comments, Group::Text].into_iter();
        let files = groups.flat_map(|group| self.listed(group));
        let changes = files.map(|(_, file)| tick_count(&file.changes));
        changes.fold((0, 0), |(ticked, all), it| (ticked + it.0, all + it.1))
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
            Row::Group(group) => format!("-- {}", group.label()),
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
                .h(xm_theme::sizes(cx).row_height)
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
                Row::Group(group) => {
                    let counts = self
                        .listed(group)
                        .map(|(_, file)| tick_count(&file.changes));
                    let (ticked, all) = counts.fold((0, 0), |(a, b), it| (a + it.0, b + it.1));
                    let label = format!("{} ({all})", group.label());
                    element
                        .text_color(colors.text_muted)
                        .child(check(mark_of(ticked, all)))
                        .child(label)
                }
                Row::File(file) => {
                    let file = &self.files[file];
                    let (ticked, all) = tick_count(&file.changes);
                    element
                        .when(file.group != Group::Servers, |row| row.pl(px(34.0)))
                        .child(check(mark_of(ticked, all)))
                        .child(file.name.clone())
                }
                Row::Change(file, change) => {
                    let indent = match self.files[file].group {
                        Group::Servers => px(34.0),
                        _ => px(56.0),
                    };
                    let change = &self.files[file].changes[change];
                    let (text, marks) =
                        preview(&change.line, Some(std::slice::from_ref(&change.new)));
                    // Where nothing is taken away, or nothing is put, there is no mark.
                    let marks = marks.into_iter().filter(|(range, _)| !range.is_empty());
                    let marks = marks.map(|(range, mark)| (range, mark_style(mark, cx)));
                    let number = (change.line.line + 1).to_string();
                    element
                        .pl(indent)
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
        let summary = match self.search {
            Some(Search::Running) => format!("{ticked} of {all} changes, searching for more"),
            Some(Search::Cut) => format!("{ticked} of {all} changes, too many to list them all"),
            _ => format!("{ticked} of {all} changes"),
        };
        let options = Group::FOUND.map(|group| {
            let mark = match self.left_out.contains(&group) {
                true => "",
                false => "\u{2713}",
            };
            div()
                .id(group.label())
                .debug_selector(move || format!("preview-option-{group:?}"))
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .child(check_box(mark, cx))
                .child(group.label())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(group, cx)))
        });
        let header = div()
            .flex_none()
            .h(px(32.0))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .text_sm()
            // Where there is no room for all, the buttons stay.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap_2()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(self.title.clone())
                    .child(div().text_color(colors.text_muted).child(summary)),
            )
            .child(
                button("preview-apply", "Apply")
                    .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
            )
            .child(
                button("preview-cancel", "Cancel")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PreviewEvent::Cancelled))),
            );
        // In a line of their own: there may be no room beside the buttons.
        let options = self.search.is_some().then(|| {
            let line = div()
                .flex_none()
                .min_h(xm_theme::sizes(cx).row_height)
                .px_3()
                .flex()
                .flex_wrap();
            let line = line
                .items_center()
                .gap_x_4()
                .text_sm()
                .text_color(colors.text_muted);
            line.child("Also look in:").children(options)
        });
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
            .children(options)
            .child(div().flex_1().min_h_0().child(list))
    }
}

/// A preview that is open, and the edit it is of.
pub(crate) struct OpenPreview {
    /// Each with the serial of the language server that asked for it.
    edits: Vec<(u64, WorkspaceEdit)>,
    /// The move of a file these are for, if they are.
    pending: Option<PendingMove>,
    pub(crate) view: Entity<EditPreview>,
    _subscription: Subscription,
    /// What looks for more changes: it ends with the preview.
    pub(crate) search: Option<Task<()>>,
}

/// Whether a preview was shown: if not, why, and the move it was for.
pub(crate) type Shown = Result<(), (String, Option<PendingMove>)>;

impl Workspace {
    /// Shows what `edits`, each asked for by the language server with that serial, would
    /// change, for the user to choose, in place of any preview that is open. If they are for
    /// the move of a file, that is taken from `pending` and hears when it is made. If they
    /// cannot be made, there is nothing to choose. `then` hears which, once the files said
    /// what the edits are planned from: with why and with `pending` back if it is not shown.
    pub(crate) fn preview_edits<R: 'static>(
        &mut self,
        edits: Vec<(u64, WorkspaceEdit)>,
        title: impl Into<SharedString>,
        pending: Option<PendingMove>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Shown, &mut Window, &mut Context<Self>) -> R + 'static,
    ) -> Task<Option<R>> {
        let title = title.into();
        let asked = edits.clone();
        let show = move |this: &mut Self,
                         plan: Result<Plan, String>,
                         seen: &Seen,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            let plan = match plan {
                Ok(plan) => plan,
                Err(why) => return then(this, Err((why, pending)), window, cx),
            };
            let names = this.file_names();
            let view = cx.new(|cx| EditPreview::new(title, &plan, &names, seen, cx));
            // Of the main window, which shows it, and not of the one that asked for it.
            let subscription = cx.subscribe(&view, |this, view, event, cx| {
                let is_cancelled = matches!(event, PreviewEvent::Cancelled);
                let (main, this) = (this.main_window, cx.entity());
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| {
                            this.leave_preview(&view, is_cancelled, window, cx)
                        });
                    });
                });
            });
            let (main, focus) = (this.main_window, view.focus_handle(cx));
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, _| focus.focus(window));
            });
            this.edit_preview = Some(OpenPreview {
                edits,
                pending,
                view,
                _subscription: subscription,
                search: None,
            });
            cx.notify();
            then(this, Ok(()), window, cx)
        };
        self.with_plan(asked, Vec::new(), window, cx, show)
    }

    fn leave_preview(
        &mut self,
        view: &Entity<EditPreview>,
        is_cancelled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.edit_preview.take_if(|open| open.view == *view) else {
            return;
        };
        self.focus_active_tab(window, cx);
        cx.notify();
        if is_cancelled {
            return;
        }
        // The files of what the user chose besides are read with the rest.
        let chosen = open.view.read(cx).chosen();
        let chosen = chosen.into_iter().map(|chosen| chosen.path).collect();
        let edits = open.edits.clone();
        let make = move |this: &mut Self,
                         plan: Result<Plan, String>,
                         seen: &Seen,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            let plan = plan.and_then(|mut plan| {
                let view = open.view.read(cx);
                if !view.is_of(&plan, cx) {
                    return Err(CHANGED_SINCE.into());
                }
                plan.keep(&view.ticks());
                this.add_chosen(&mut plan, view.chosen(), seen, cx)?;
                Ok(plan)
            });
            // If it cannot be made, this tells the user.
            let server = open.edits.first().map_or(NO_SERVER, |(server, _)| *server);
            let pending = open.pending;
            let done = this.carry_out(server, plan, window, cx, move |this, done, _, cx| {
                if let (Ok(()), Some(pending)) = (done, pending) {
                    this.tell_moved(pending, cx);
                }
            });
            done.detach();
        };
        self.with_plan(edits, chosen, window, cx, make).detach();
    }

    /// The preview, if one is open, `height` tall.
    pub(crate) fn render_preview(&self, height: Pixels) -> Option<Div> {
        let open = self.edit_preview.as_ref()?;
        let frame = div().h(height).flex_none().overflow_hidden();
        Some(frame.child(open.view.clone()))
    }

    /// Whether the preview that is open has all that a search found, for tests.
    #[cfg(test)]
    pub(crate) fn preview_search_ended(&self, cx: &App) -> bool {
        let open = self.edit_preview.as_ref();
        open.is_some_and(|open| open.view.read(cx).search == Some(Search::Done))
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
