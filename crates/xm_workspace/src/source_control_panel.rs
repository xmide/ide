//! The Source Control view of the side dock: each repository of the window on its own, with
//! its head and its changes in the groups its provider puts them in.
//!
//! What it shows is the model's ([`SourceControl`]), which knows no tool. What is closed,
//! whether the files are a list or a tree, and which repositories are hidden is the
//! window's, kept with the session of its folder. See `source_control_rows.rs` for the rows.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, DismissEvent, Entity, FocusHandle, Focusable,
    FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, WeakEntity, Window,
    actions, div, prelude::*, px, uniform_list,
};
use xm_icons::{Icon, file_icon, folder_icon, icon};
use xm_project::{ChangesPlace, SourceControlLayout};
use xm_scm::{ChangedFile, FileState, Head, Repository, RepositoryId};
use xm_theme::{OneLine, ThemeColors};

use crate::change_tabs::{ChangeOfFile, ShowChange};
use crate::commits_tab::has_history;
use crate::group_page::GroupOf;
use crate::icon_button::row_button;
use crate::rail::render_badge;
use crate::repositories::StartAction;
use crate::source_control_actions::{OpenOfRow, RunRepositoryAction};
use crate::source_control_chosen::Chosen;
use crate::source_control_message::{MessageBoxes, RunMessageAction};
use crate::source_control_rows::{
    Row, RowKind, belongs_to, forget_closed, hidden_count, info, name_and_folder, place, rows,
    set_open, shown,
};
use crate::{ContextMenu, ContextMenuItem, PanelButton, SourceControl, Workspace};

actions!(source_control, [HideRepository, ShowHiddenRepositories]);

pub(crate) const ROW_HEIGHT: Pixels = px(24.0);
/// The side of the picture of a file or a folder.
const PICTURE: Pixels = px(16.0);

/// The row the user is on.
struct Selected {
    /// Where it was: what takes its place when it goes is selected instead.
    index: usize,
    place: ChangesPlace,
}

/// Rows, and what they were made of: [`SourceControl::changes`], how they are shown, and
/// [`MessageBoxes::version`].
type KeptRows = (u64, SourceControlLayout, u64, Rc<Vec<Row>>);

pub struct SourceControlPanel {
    pub(crate) workspace: WeakEntity<Workspace>,
    /// It is drawn whenever the window is, and there may be many thousands.
    rows: RefCell<Option<KeptRows>>,
    selected: Option<Selected>,
    /// None if only the selected one is.
    pub(crate) chosen: Chosen,
    /// The row under the pointer, as last drawn, with its buttons.
    pub(crate) hovered: Option<usize>,
    pub(crate) context_menu: Option<(Entity<ContextMenu>, Subscription)>,
    pub(crate) messages: MessageBoxes,
    pub(crate) scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _changed: Option<Subscription>,
}

impl Focusable for SourceControlPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The letter and the colour of what happened to a file.
pub(crate) fn state_mark(state: FileState, colors: &ThemeColors) -> (&'static str, Hsla) {
    match state {
        FileState::Modified => ("M", colors.notification_warning),
        FileState::TypeChanged => ("T", colors.notification_warning),
        FileState::Added => ("A", colors.test_passed),
        FileState::Untracked => ("U", colors.test_passed),
        FileState::Deleted => ("D", colors.test_failed),
        FileState::Renamed => ("R", colors.notification_info),
        FileState::Copied => ("C", colors.notification_info),
        FileState::Conflict => ("!", colors.notification_error),
    }
}

/// How far a head is from what it follows, if it is.
pub(crate) fn counts_words(head: &Head) -> Option<String> {
    let counts = [(head.ahead, '↑'), (head.behind, '↓')].into_iter();
    let counts = counts.filter(|(count, _)| *count > 0);
    let counts: Vec<_> = counts
        .map(|(count, sign)| format!("{count}{sign}"))
        .collect();
    (!counts.is_empty()).then(|| counts.join(" "))
}

/// Where a repository is, in a few words.
fn head_words(head: &Head) -> String {
    let mut words = head.name.clone();
    if let Some(counts) = counts_words(head) {
        words.push_str(&format!(" {counts}"));
    }
    if let Some(operation) = &head.operation {
        words.push_str(&format!(" ({operation})"));
    }
    words
}

impl SourceControlPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "source_control";

    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _, cx| {
            cx.new(|cx| {
                // It is drawn again when the model changes too.
                let changed = workspace.upgrade();
                let changed = changed.map(|it| cx.observe(&it, |_, _, cx| cx.notify()));
                Self {
                    workspace,
                    rows: RefCell::default(),
                    selected: None,
                    chosen: Chosen::default(),
                    hovered: None,
                    context_menu: None,
                    messages: MessageBoxes::default(),
                    scroll_handle: UniformListScrollHandle::new(),
                    focus_handle: cx.focus_handle(),
                    _changed: changed,
                }
            })
            .into()
        }
    }

    /// What to give [`SidePanelRegistry::set_buttons`](crate::SidePanelRegistry::set_buttons).
    pub fn buttons() -> Vec<PanelButton> {
        let tree = |panel: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            panel.change_layout(cx, |layout| layout.is_tree = !layout.is_tree);
        };
        let close = |panel: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            let rows = panel.rows(cx);
            let open = rows.iter().filter(|row| row.is_open.is_some());
            panel.change_layout(cx, |layout| {
                open.for_each(|row| set_open(layout, row, false));
            });
        };
        let title = "View as Tree or List";
        vec![
            PanelButton::new("source-control-tree", title, Icon::Logs, tree),
            PanelButton::new(
                "source-control-close-all",
                "Collapse All",
                Icon::ChevronsDownUp,
                close,
            ),
        ]
    }

    fn change_layout(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut SourceControlLayout)) {
        let _ = self.workspace.update(cx, |workspace, cx| {
            let mut layout = std::mem::take(&mut workspace.source_control_layout);
            change(&mut layout);
            let all: Vec<_> = workspace.repositories(cx).collect();
            forget_closed(&all, &mut layout);
            workspace.source_control_layout = layout;
            workspace.save_session(cx);
            cx.notify();
        });
    }

    /// What `read` says of the repositories of the window and how they are shown.
    pub(crate) fn with_repositories<T>(
        &self,
        cx: &App,
        read: impl FnOnce(&[&Repository], &SourceControlLayout) -> T,
    ) -> Option<T> {
        let workspace = self.workspace.upgrade()?;
        let workspace = workspace.read(cx);
        let all: Vec<_> = workspace.repositories(cx).collect();
        Some(read(&all, &workspace.source_control_layout))
    }

    pub(crate) fn rows(&self, cx: &App) -> Rc<Vec<Row>> {
        let changes = cx.try_global::<SourceControl>();
        let changes = changes.map_or(0, SourceControl::changes);
        let rows = self.with_repositories(cx, |all, layout| {
            let mut kept = self.rows.borrow_mut();
            let boxes = self.messages.version;
            let is_same =
                |(of, how, with, _): &&KeptRows| *of == changes && how == layout && *with == boxes;
            if let Some((.., rows)) = kept.as_ref().filter(is_same) {
                return rows.clone();
            }
            let rows = Rc::new(rows(all, layout, &self.messages.rows()));
            *kept = Some((changes, layout.clone(), boxes, rows.clone()));
            rows
        });
        rows.unwrap_or_default()
    }

    /// Whether the keyboard is in what is shown of a repository: its message box, or its row
    /// that is selected.
    pub(crate) fn has_keyboard_in(&self, it: &Repository, window: &Window, cx: &App) -> bool {
        if let Some(of_box) = self.messages.repository_focused(window, cx) {
            return of_box == it.id;
        }
        let selected = self.selected.as_ref().map(|it| &it.place);
        let selected = selected.filter(|_| self.focus_handle.is_focused(window));
        selected.is_some_and(|at| at.owner == *it.owner && at.repository == it.root)
    }

    fn selected_index(&self, rows: &[Row]) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        // Another row may have the same place: it is the one that was selected first.
        let is_it = |row: &Row| row.place == selected.place;
        if rows.get(selected.index).is_some_and(is_it) {
            return Some(selected.index);
        }
        let last = rows.len().checked_sub(1)?;
        let same = rows.iter().position(|row| row.place == selected.place);
        // What is near where it was, and is not a message.
        let is_row = |at: &usize| !matches!(rows[*at].kind, RowKind::Message(_));
        same.or_else(|| (0..=selected.index.min(last)).rev().find(is_row))
    }

    fn select(&mut self, index: usize, rows: &[Row], cx: &mut Context<Self>) {
        if let Some(row) = rows.get(index) {
            let place = row.place.clone();
            self.selected = Some(Selected { index, place });
            self.chosen.clear();
            cx.notify();
        }
    }

    /// Cmd and a click: the row at `index` joins those chosen, or leaves them. With Shift, all
    /// from the selected one to it are chosen.
    fn choose(&mut self, index: usize, is_range: bool, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        self.chosen.follow(&rows);
        let Some(row) = rows.get(index) else {
            return;
        };
        let from = self.selected_index(&rows).unwrap_or(index);
        if is_range {
            self.chosen.choose_range(from, index);
        } else {
            self.chosen.toggle(index, from);
            // The next range begins here.
            let place = row.place.clone();
            self.selected = Some(Selected { index, place });
        }
        cx.notify();
    }

    /// The row at a place of the window: the one whose buttons are drawn while the pointer is
    /// there. None under the menu.
    fn row_at(&self, position: Point<Pixels>) -> Option<usize> {
        let list = &self.scroll_handle.0.borrow().base_handle;
        let is_over = self.context_menu.is_none() && list.bounds().contains(&position);
        let down = position.y - list.bounds().top() - list.offset().y;
        is_over.then_some((down / ROW_HEIGHT) as usize)
    }

    pub(crate) fn set_open(&mut self, row: &Row, open: bool, cx: &mut Context<Self>) {
        // Nothing opens or closes the rest.
        if row.is_open.is_none_or(|is_open| is_open == open) {
            return;
        }
        self.change_layout(cx, |layout| set_open(layout, row, open));
    }

    /// What a click or Enter does to a row: what changed in the file is shown, or the file
    /// if its group does not say what to compare, or that was asked for; whatever else
    /// closes or opens. The keyboard goes there only if `how` says so.
    pub(crate) fn activate(
        &mut self,
        index: usize,
        how: ShowChange,
        open_file: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        let Some(row) = rows.get(index) else {
            return;
        };
        self.select(index, &rows, cx);
        let file = match row.kind {
            RowKind::File(group, file) => self.with_repositories(cx, |all, _| {
                let repository = all.get(row.repository)?;
                let file = repository.groups.get(group)?.files.get(file)?;
                let path = repository.root.join(&file.path);
                let change = ChangeOfFile::new(repository, &repository.groups[group], file);
                // One kept inside another is a change of that: its own are where it is shown. What
                // it is for the other may have been said too, as which commit.
                let inside = all.iter().find(|it| it.root == path);
                let is_said = repository.groups[group].compares_versions();
                if let Some(inside) = inside.filter(|_| !is_said) {
                    let place = place(inside);
                    return Some(Err(rows.iter().position(|row| row.place == place)?));
                }
                // There is no file to open of one that was deleted, nor of a folder.
                let is_file = file.state != FileState::Deleted && inside.is_none();
                let path = is_file.then_some(path);
                Some(Ok((change, path)))
            }),
            // The second click of a double one has nothing more to do.
            RowKind::Item(..) => {
                if !how.keep {
                    self.open_item(index, &rows, cx);
                }
                None
            }
            _ => {
                self.set_open(row, row.is_open == Some(false), cx);
                None
            }
        };
        let file = match file.flatten() {
            Some(Err(repository)) => {
                self.select(repository, &rows, cx);
                self.scroll_handle
                    .scroll_to_item(repository, ScrollStrategy::Center);
                None
            }
            Some(Ok(file)) => Some(file),
            None => None,
        };
        // Where it goes back to, if it does not go to what is opened.
        self.focus_handle.focus(window);
        let Some((change, path)) = file else {
            return;
        };
        let _ = self.workspace.update(cx, |workspace, cx| {
            if !open_file && workspace.show_change(change, how, window, cx) {
                return;
            }
            if let Some(path) = path {
                workspace.open_file(&path, window, cx);
                if !how.focus {
                    self.focus_handle.focus(window);
                }
            }
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Not those of a message that is being written.
        if event.keystroke.modifiers.modified() || !self.focus_handle.is_focused(window) {
            return;
        }
        let rows = self.rows(cx);
        let at = self.selected_index(&rows);
        let next = match (event.keystroke.key.as_str(), at) {
            _ if rows.is_empty() => return,
            ("up", Some(at)) => at.saturating_sub(1),
            ("down", Some(at)) => (at + 1).min(rows.len() - 1),
            ("up" | "down", None) => 0,
            // Closes it, or goes to the row it is under.
            ("left", Some(at)) if rows[at].is_open != Some(true) => {
                let depth = rows[at].depth;
                let above = rows[..at].iter().rposition(|row| row.depth < depth);
                above.unwrap_or(at)
            }
            ("left" | "right", Some(at)) => {
                self.set_open(&rows[at], event.keystroke.key == "right", cx);
                at
            }
            ("enter", Some(at)) => {
                let how = ShowChange {
                    focus: true,
                    keep: false,
                };
                self.activate(at, how, false, window, cx);
                return cx.stop_propagation();
            }
            _ => return,
        };
        // Over a message, to the next row that is one.
        let is_message = |at: &usize| matches!(rows[*at].kind, RowKind::Message(_));
        let next = match at.is_some_and(|at| at > next) {
            true => (0..=next).rev().find(|at| !is_message(at)),
            false => (next..rows.len()).find(|at| !is_message(at)),
        };
        let Some(next) = next.or(at) else {
            return;
        };
        self.select(next, &rows, cx);
        self.scroll_handle.scroll_to_item(next, ScrollStrategy::Top);
        cx.stop_propagation();
    }

    fn hide_repository(&mut self, _: &HideRepository, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected.as_ref().map(|it| &it.place);
        let selected = selected.map(|it| ChangesPlace::of_repository(&it.owner, &it.repository));
        if let Some(repository) = selected {
            self.change_layout(cx, |layout| layout.hidden.extend([repository]));
        }
    }

    fn show_hidden(&mut self, cx: &mut Context<Self>) {
        // Those that are not in the window now stay hidden: they may be back.
        let here = self.with_repositories(cx, |all, _| {
            let places = all.iter().map(|it| place(it));
            places.collect::<Vec<_>>()
        });
        let here = here.unwrap_or_default();
        self.change_layout(cx, |layout| layout.hidden.retain(|it| !here.contains(it)));
    }

    /// The menu of the right-click on the row at `index`.
    fn open_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        let Some(row) = rows.get(index) else {
            return;
        };
        self.chosen.follow(&rows);
        match self.chosen.has(index) {
            // What is chosen from the menu is for all of them.
            true => {
                let place = row.place.clone();
                self.selected = Some(Selected { index, place });
            }
            false => self.select(index, &rows, cx),
        }
        self.focus_handle.focus(window);
        let mut items = self.action_items(index, &rows, cx);
        items.extend(self.open_items(index, &rows, cx));
        if row.kind == RowKind::Repository {
            items.push(ContextMenuItem::new("Hide Repository", HideRepository));
            let hidden =
                self.with_repositories(cx, |all, layout| hidden_count(all, &layout.hidden));
            if hidden.unwrap_or_default() > 0 {
                let show = ShowHiddenRepositories;
                items.push(ContextMenuItem::new("Show Hidden Repositories", show));
            }
        }
        self.show_menu(items, position, window, cx);
    }

    pub(crate) fn show_menu(
        &mut self,
        items: Vec<ContextMenuItem>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        // To the message that is being written, or else for what was chosen to act on the row.
        let back = self.messages.focused(window, cx);
        let back = back.unwrap_or_else(|| self.focus_handle.clone());
        let menu = cx.new(|cx| ContextMenu::new(items, position, window, cx));
        let closed = cx.subscribe_in(
            &menu,
            window,
            move |this, menu, _: &DismissEvent, window, cx| {
                // Not a menu opened since, by a right-click that closed this one.
                let is_open = this.context_menu.as_ref();
                if is_open.is_some_and(|(open, _)| open == menu) {
                    this.context_menu = None;
                    back.focus(window);
                    cx.notify();
                }
            },
        );
        self.context_menu = Some((menu, closed));
        cx.notify();
    }

    fn render_rows(
        &self,
        rows: &[Row],
        range: std::ops::Range<usize>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let selected = self.selected_index(rows);
        let shown = self.with_repositories(cx, |all, layout| {
            let render = |index: usize| {
                let row = rows.get(index)?;
                if let RowKind::Message(_) = row.kind {
                    // The box is drawn over them.
                    return Some(div().h(ROW_HEIGHT).into_any_element());
                }
                let is_selected = match self.chosen.is_empty() {
                    true => selected == Some(index),
                    false => self.chosen.has(index),
                };
                let line = self.render_line(index, row, is_selected, cx);
                let mut words = render_words(row, all, layout.is_tree, cx)?;
                if self.hovered == Some(index) {
                    // Before the letter of a file, or how many there are.
                    let end = words.pop();
                    words.extend(self.history_button(index, row, all, cx));
                    words.extend(self.open_group_button(index, row, all, cx));
                    words.extend(self.open_file_button(index, row, all, cx));
                    words.extend(self.action_buttons(index, rows, all, cx));
                    words.extend(end);
                }
                Some(line.children(words).into_any_element())
            };
            range.filter_map(render).collect()
        });
        shown.unwrap_or_default()
    }

    /// Shows the history of the repository of a row, if its provider gives it.
    fn history_button(
        &self,
        index: usize,
        row: &Row,
        all: &[&Repository],
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let repository = *all.get(row.repository)?;
        if row.kind != RowKind::Repository || !has_history(repository) {
            return None;
        }
        let selector = format!("source-control-history-{index}");
        let button = row_button(selector, "Show History".into(), Icon::History, cx);
        let button = button.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let of = (repository.owner.clone(), repository.root.clone());
        let button = button.on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            let of = of.clone();
            let _ = this.workspace.update(cx, |workspace, cx| {
                workspace.show_commits(of, None, window, cx);
            });
        }));
        Some(button.into_any_element())
    }

    /// Opens all the changes of the group of a row on one page.
    fn open_group_button(
        &self,
        index: usize,
        row: &Row,
        all: &[&Repository],
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let RowKind::Group(group) = row.kind else {
            return None;
        };
        let repository = *all.get(row.repository)?;
        let group = repository.groups.get(group)?;
        if group.compare.is_none() || group.files.is_empty() {
            return None;
        }
        let selector = format!("source-control-page-{index}");
        let button = row_button(selector, "Open All Changes".into(), Icon::FileDiff, cx);
        let button = button.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let of = GroupOf::new(repository, group);
        let button = button.on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            let of = of.clone();
            let _ = this.workspace.update(cx, |workspace, cx| {
                workspace.show_group(of, window, cx);
            });
        }));
        Some(button.into_any_element())
    }

    /// Opens the file of a row, as it is now, in place of what changed in it.
    fn open_file_button(
        &self,
        index: usize,
        row: &Row,
        all: &[&Repository],
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let RowKind::File(group, file) = row.kind else {
            return None;
        };
        let group = &all.get(row.repository)?.groups[group];
        // Where nothing is compared a click on the row does that.
        if group.files[file].state == FileState::Deleted || group.compare.is_none() {
            return None;
        }
        let selector = format!("source-control-file-{index}");
        let button = row_button(selector, "Open File".into(), Icon::Files, cx);
        // The press is not the row's either: a move of the pointer would end it there.
        let button = button.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let button = button.on_click(cx.listener(move |this, _, window, cx| {
            let how = ShowChange {
                focus: true,
                keep: true,
            };
            this.activate(index, how, true, window, cx);
            cx.stop_propagation();
        }));
        Some(button.into_any_element())
    }

    /// A row without its words.
    fn render_line(
        &self,
        index: usize,
        row: &Row,
        is_selected: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = xm_theme::colors(cx);
        let mark = row.is_open.map(|is_open| {
            let mark = match is_open {
                true => Icon::ChevronDown,
                false => Icon::ChevronRight,
            };
            icon(mark, px(14.0), colors.text_muted)
        });
        div()
            .id(("source-control-row", index))
            .debug_selector(|| format!("source-control-row-{index}"))
            .w_full()
            .h(ROW_HEIGHT)
            .pl(px(8.0 + 12.0 * row.depth as f32))
            .pr_2()
            .flex()
            .items_center()
            .gap_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .cursor_pointer()
            .when(is_selected, |line| {
                line.bg(colors.list_selection_background)
            })
            .hover(|line| line.bg(colors.list_selection_background))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let keys = event.modifiers();
                match keys.secondary() || keys.shift {
                    true => this.choose(index, keys.shift, cx),
                    false => {
                        let how = ShowChange {
                            focus: false,
                            keep: event.click_count() > 1,
                        };
                        this.activate(index, how, false, window, cx);
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(index, event.position, window, cx);
                    // The menu has the keyboard: the press does not give it to the dock.
                    cx.stop_propagation();
                }),
            )
            .children(mark)
    }

    /// What can be done where there is no repository.
    fn start_actions(&self, cx: &App) -> Vec<StartAction> {
        let (Some(workspace), Some(all)) =
            (self.workspace.upgrade(), cx.try_global::<SourceControl>())
        else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        if workspace.repositories(cx).next().is_some() {
            return Vec::new();
        }
        let has_folder = workspace.project().is_some();
        all.start_actions(has_folder).cloned().collect()
    }

    /// What is said where there are no rows.
    pub(crate) fn nothing(&self, cx: &App) -> &'static str {
        let workspace = self.workspace.upgrade();
        let workspace = workspace.as_ref().map(|it| it.read(cx));
        let has_folder = workspace.is_some_and(|it| it.project().is_some());
        let has_repository = workspace.is_some_and(|it| it.repositories(cx).next().is_some());
        let has_provider = cx
            .try_global::<SourceControl>()
            .is_some_and(SourceControl::has_providers);
        match (has_folder, has_provider, has_repository) {
            (false, ..) => "Open a folder to see what changed in its repositories.",
            (_, false, _) => "No plugin for source control is running.",
            (.., false) => "There is no repository in this folder.",
            (.., true) => "Nothing is known yet of the repository in this folder.",
        }
    }

    /// The rows as text, for tests: the selected one after a `>`.
    #[cfg(test)]
    pub(crate) fn row_texts(&self, cx: &App) -> Vec<String> {
        let rows = self.rows(cx);
        let selected = self.selected_index(&rows);
        let told = self.with_repositories(cx, |all, layout| {
            let text = |(index, row): (usize, &Row)| {
                let of = all[row.repository];
                let mark = if selected == Some(index) { "> " } else { "" };
                let text = match &row.kind {
                    RowKind::Repository => {
                        let running = cx.try_global::<SourceControl>();
                        let running = running.and_then(|it| it.running_in(of.id));
                        let words = repository_words(of, all).into_iter();
                        let words = words.chain(running);
                        words.collect::<Vec<_>>().join(" ")
                    }
                    RowKind::Message(at) => format!("message {at}"),
                    RowKind::Group(at) => {
                        let group = &of.groups[*at];
                        format!("{} {}", group.label, group.files.len())
                    }
                    RowKind::List(at) => {
                        let list = &of.lists[*at];
                        format!("{} {}", list.label, list.items.len())
                    }
                    RowKind::Item(list, at) => {
                        let item = &of.lists[*list].items[*at];
                        let note = item.note.as_deref().unwrap_or_default();
                        format!("{} {note}", item.title).trim_end().to_owned()
                    }
                    RowKind::Folder(_, name) => format!("{name}/"),
                    RowKind::File(group, at) => {
                        let file = &of.groups[*group].files[*at];
                        let (letter, _) = state_mark(file.state, &xm_theme::colors(cx));
                        let (name, folder) = file_words(file, layout.is_tree);
                        format!("{letter} {name} {folder}").trim_end().to_owned()
                    }
                };
                format!("{}{mark}{text}", "  ".repeat(row.depth))
            };
            rows.iter().enumerate().map(text).collect()
        });
        told.unwrap_or_default()
    }

    /// The labels of the menu, if it is open, for tests.
    #[cfg(test)]
    pub(crate) fn menu_labels(&self, cx: &App) -> Option<Vec<String>> {
        let (menu, _) = self.context_menu.as_ref()?;
        Some(menu.read(cx).labels())
    }
}

/// What the row of a repository says: its name, where it is and what it belongs to.
fn repository_words(repository: &Repository, all: &[&Repository]) -> Vec<String> {
    let Some(info) = info(repository) else {
        return Vec::new();
    };
    let name = Some(info.name.clone());
    let head = info.head.as_ref().map(head_words);
    let words = [name, head, belongs_to(repository, all)];
    words.into_iter().flatten().collect()
}

/// The name of a file, and what is said after it: its folder, unless it is under it, and
/// where it was before.
fn file_words(file: &ChangedFile, is_tree: bool) -> (SharedString, SharedString) {
    let (name, folder) = name_and_folder(file);
    let folder = if is_tree { "" } else { folder };
    let from = file.original_path.as_ref().map(|from| format!("← {from}"));
    let words = [folder, from.as_deref().unwrap_or_default()];
    let words: Vec<_> = words.into_iter().filter(|it| !it.is_empty()).collect();
    (name.to_owned().into(), words.join(" ").into())
}

/// The words of a row, with its picture. `None` if what it is about is gone.
fn render_words(
    row: &Row,
    all: &[&Repository],
    is_tree: bool,
    cx: &App,
) -> Option<Vec<AnyElement>> {
    let colors = xm_theme::colors(cx);
    let repository = *all.get(row.repository)?;
    // What is beside a name gives way before the name does.
    let muted = |words: SharedString| {
        let mut words = div().one_line(words);
        words.style().flex_shrink = Some(1000.0);
        words.min_w_0().text_color(colors.text_muted)
    };
    let end = || div().flex_1().into_any_element();
    let theme = crate::icon_themes::icon_theme(cx);
    let theme = theme.as_deref();
    let is_light = xm_theme::theme(cx).appearance == xm_theme::Appearance::Light;
    let words = match &row.kind {
        RowKind::Repository => {
            let mut words = repository_words(repository, all).into_iter();
            let name = div().min_w_0().font_weight(FontWeight::SEMIBOLD);
            let changes = repository.groups.iter().map(|it| it.files.len()).sum();
            let badge = (changes > 0).then(|| render_badge(changes, &colors).into_any_element());
            let name = name.one_line(words.next()?).into_any_element();
            let words = words.map(|it| muted(it.into()).into_any_element());
            // What is said of the head gives way to it.
            let running = cx.try_global::<SourceControl>();
            let running = running.and_then(|it| it.running_in(repository.id));
            let running = running.map(|title| {
                let title = div().min_w_0().one_line(title);
                title.text_color(colors.accent).into_any_element()
            });
            let words = std::iter::once(name).chain(words).chain(running);
            // Always one at the end: what goes before it is put there.
            let badge = badge.unwrap_or_else(|| div().into_any_element());
            words.chain([end(), badge]).collect()
        }
        RowKind::Message(_) => return None,
        RowKind::Group(_) | RowKind::List(_) => {
            let (label, count) = match row.kind {
                RowKind::List(at) => {
                    let list = repository.lists.get(at)?;
                    (&list.label, list.items.len())
                }
                RowKind::Group(at) => {
                    let group = repository.groups.get(at)?;
                    (&group.label, group.files.len())
                }
                _ => return None,
            };
            let label = div().min_w_0().one_line(label.clone());
            let count = render_badge(count, &colors);
            vec![label.into_any_element(), end(), count.into_any_element()]
        }
        RowKind::Item(list, at) => {
            let item = repository.lists.get(*list)?.items.get(*at)?;
            let picture = item.icon.as_deref().and_then(Icon::named);
            let picture = picture.map(|it| {
                let picture = icon(it, px(14.0), colors.text_muted);
                picture.flex_none().into_any_element()
            });
            let title = div().min_w_0().one_line(item.title.clone());
            let note = item.note.clone().unwrap_or_default();
            let words = [
                title.into_any_element(),
                muted(note.into()).text_xs().into_any_element(),
                end(),
                div().into_any_element(),
            ];
            picture.into_iter().chain(words).collect()
        }
        RowKind::Folder(_, name) => {
            let picture = folder_icon(row.is_open == Some(true), theme);
            let name = div().min_w_0().one_line(name.clone());
            vec![
                picture.image(PICTURE, is_light).into_any_element(),
                name.into_any_element(),
                end(),
                div().into_any_element(),
            ]
        }
        RowKind::File(group, at) => {
            let file = repository.groups.get(*group)?.files.get(*at)?;
            let (letter, color) = state_mark(file.state, &colors);
            let (name, after) = file_words(file, is_tree);
            let of_plugin = crate::language_icon(&name, cx);
            let plugins_first = crate::themes::plugin_icons_first(cx);
            let picture = file_icon(&name, theme, of_plugin.as_ref(), plugins_first);
            let is_gone = file.state == FileState::Deleted;
            let name = div().min_w_0().text_color(color).one_line(name);
            let name = name.when(is_gone, |name| name.line_through());
            let letter = div().flex_none().text_color(color).child(letter);
            vec![
                picture.image(PICTURE, is_light).into_any_element(),
                name.into_any_element(),
                muted(after).text_xs().into_any_element(),
                end(),
                letter.into_any_element(),
            ]
        }
    };
    Some(words)
}

impl Workspace {
    /// How many changes the repositories in the view have: a file in two groups is two.
    pub(crate) fn change_count(&self, cx: &App) -> usize {
        let all: Vec<_> = self.repositories(cx).collect();
        let shown = shown(&all, &self.source_control_layout.hidden).into_iter();
        let groups = shown.flat_map(|(at, _)| &all[at].groups);
        groups.map(|group| group.files.len()).sum()
    }
}

impl Render for SourceControlPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_messages(window, cx);
        let colors = xm_theme::colors(cx);
        let rows = self.rows(cx);
        self.chosen.follow(&rows);
        let boxes = self.render_messages(&rows, window, cx);
        let hidden = self.with_repositories(cx, |all, layout| hidden_count(all, &layout.hidden));
        let hidden = hidden.unwrap_or_default();
        let nothing = (rows.is_empty() && hidden == 0).then(|| {
            let nothing = div().debug_selector(|| "source-control-nothing".into());
            let nothing = nothing.p_2().text_color(colors.text_muted);
            let start = self.start_actions(cx).into_iter().enumerate();
            let start = start.map(|(at, action)| {
                div()
                    .id(("source-control-start", at))
                    .debug_selector(move || format!("source-control-start-{at}"))
                    .mt_2()
                    .py_1()
                    .px_2()
                    .flex()
                    .justify_center()
                    .rounded(px(4.0))
                    .bg(colors.button_background)
                    .text_color(colors.button_foreground)
                    .cursor_pointer()
                    .hover(|it| it.opacity(0.9))
                    .on_click(move |_, _, cx| (action.run)(cx))
                    .child(action.title)
            });
            nothing.child(self.nothing(cx)).children(start)
        });
        // Where they went, and how they come back.
        let hidden = (hidden > 0).then(|| {
            let words = match hidden {
                1 => "1 repository is hidden. Show it".into(),
                count => format!("{count} repositories are hidden. Show them"),
            };
            div()
                .id("source-control-hidden")
                .debug_selector(|| "source-control-hidden".into())
                .flex_none()
                .p_2()
                .text_color(colors.text_muted)
                .cursor_pointer()
                .hover(|it| it.text_color(colors.text))
                .on_click(cx.listener(|this, _, _, cx| this.show_hidden(cx)))
                .child(words)
        });
        let list = uniform_list("source-control", rows.len(), {
            cx.processor(move |this, range, window: &mut Window, cx| {
                // Also when the rows went by under a pointer that is still.
                this.hovered = this.row_at(window.mouse_position());
                this.render_rows(&rows, range, cx)
            })
        });
        let list = div()
            .id("source-control-list")
            .flex_1()
            .min_h_0()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if this.row_at(event.position) != this.hovered {
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
            .relative()
            .overflow_hidden()
            .child(list.track_scroll(self.scroll_handle.clone()).size_full())
            .children(boxes);
        div()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(Self::hide_repository))
            .on_action(cx.listener(|this, action: &RunRepositoryAction, _, cx| {
                this.run_action(action, cx);
            }))
            .on_action(cx.listener(|this, action: &OpenOfRow, window, cx| {
                this.open_of_row(action, window, cx);
            }))
            .on_action(cx.listener(|this, action: &RunMessageAction, window, cx| {
                this.run_message_action(RepositoryId(action.repository), &action.id, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowHiddenRepositories, _, cx| this.show_hidden(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    // Not to the dock around it.
                    this.focus_handle.focus(window);
                    cx.stop_propagation();
                }),
            )
            .flex()
            .flex_col()
            .text_size(px(13.0))
            .children(nothing)
            .child(list)
            .children(hidden)
            .children(
                self.context_menu
                    .as_ref()
                    .map(|(menu, _)| ContextMenu::overlay(menu, cx)),
            )
    }
}
