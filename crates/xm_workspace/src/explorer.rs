//! The Explorer panel: the project's files as a tree.
//!
//! The tree on screen is a flat list of rows. [`visible_rows`] walks the worktree and gives
//! one row per entry that should show, with its depth; a directory's entries only show while
//! it is expanded. A `uniform_list` then draws just the rows in view, so a directory with
//! thousands of files costs no more than a screenful.
//!
//! The Explorer does not own the project. It keeps a weak reference to its workspace, reads
//! the worktree from it when drawing, and asks it to read a directory from disk the first
//! time that directory is expanded.
//!
//! One entry is selected. With the keyboard in the tree, Up and Down move the selection,
//! Left and Right collapse and expand a directory, and Enter opens a file or toggles a
//! directory. New File and New Folder put a name field in the tree, in the selected
//! directory (or the selected file's, or the root): Enter creates the entry, Escape gives up,
//! and a name that cannot be used is said under the field.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    Action, AnyElement, AnyView, App, Context, Entity, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, MouseDownEvent, Pixels, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, WeakEntity, Window, div, prelude::*, px, uniform_list,
};
use xm_editor::{Editor, EditorEvent};
use xm_project::{EntryId, Listing, Worktree};

use crate::{NewFile, NewFolder, OpenFolder, Workspace};

const ROW_HEIGHT: Pixels = px(22.0);
/// How far each level of the tree is pushed to the right.
const INDENT: Pixels = px(12.0);

/// One line of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// A file or a directory, `depth` levels below the root's own entries.
    Entry { id: EntryId, depth: usize },
    /// Shown inside an expanded directory that could not be read.
    Unreadable { depth: usize, reason: String },
    /// Where the name of a new file or directory is typed.
    NameField { depth: usize },
    /// Under the name field: why that name cannot be used.
    NameError { depth: usize, message: SharedString },
}

/// A new file or directory whose name is being typed.
struct NewEntry {
    /// The directory it goes in.
    parent: EntryId,
    /// Where that directory is on disk, to check the name against what is there.
    parent_path: PathBuf,
    directory: bool,
    name_editor: Entity<Editor>,
    /// Why the name typed so far cannot be used.
    error: Option<SharedString>,
    /// Checks the name as it is typed; kept because dropping it stops it.
    _subscription: Subscription,
}

/// Why `name` cannot be the name of a new entry in `parent`, or `None` if it can. An empty
/// name is not an error: Enter then gives up.
fn name_error(name: &str, parent: &Path) -> Option<SharedString> {
    let message = if name.contains(['/', std::path::MAIN_SEPARATOR]) {
        format!("A name cannot contain '{}'.", std::path::MAIN_SEPARATOR)
    } else if name == "." || name == ".." {
        format!("'{name}' is not a valid name.")
    } else if name.trim() != name {
        "A name cannot start or end with a space.".into()
    } else if !name.is_empty() && parent.join(name).symlink_metadata().is_ok() {
        format!("A file or folder named '{name}' already exists here.")
    } else {
        return None;
    };
    Some(message.into())
}

/// The rows to show, top to bottom: the root's entries, and under each expanded directory
/// its own, one level deeper. Only reads what the worktree has already loaded.
pub(crate) fn visible_rows(worktree: &Worktree, expanded: &HashSet<EntryId>) -> Vec<Row> {
    fn add_directory(
        worktree: &Worktree,
        expanded: &HashSet<EntryId>,
        directory: EntryId,
        depth: usize,
        rows: &mut Vec<Row>,
    ) {
        if let Listing::Unreadable(reason) = worktree.entry(directory).listing() {
            rows.push(Row::Unreadable {
                depth,
                reason: reason.clone(),
            });
        }
        for &id in worktree.children(directory) {
            rows.push(Row::Entry { id, depth });
            if expanded.contains(&id) {
                add_directory(worktree, expanded, id, depth + 1, rows);
            }
        }
    }
    let mut rows = Vec::new();
    add_directory(worktree, expanded, worktree.root(), 0, &mut rows);
    rows
}

pub struct Explorer {
    workspace: WeakEntity<Workspace>,
    /// The directories whose content is showing.
    expanded: HashSet<EntryId>,
    /// The project the expanded directories belong to. Entry ids mean nothing in another
    /// project, so when this changes the tree starts again, all collapsed.
    project_path: Option<PathBuf>,
    /// The rows of the last render, kept for the list to draw from.
    rows: Vec<Row>,
    scroll_handle: UniformListScrollHandle,
    /// The selected entry: what the keys and New File act on.
    selected: Option<EntryId>,
    /// The keyboard focus of the tree.
    focus_handle: FocusHandle,
    /// The entry being created, while its name is typed.
    new_entry: Option<NewEntry>,
    /// Redraws when the workspace changes (a folder was opened); kept because dropping a
    /// subscription stops it.
    _workspace_subscription: Option<Subscription>,
}

impl Explorer {
    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _window, cx| cx.new(|cx| Explorer::new(workspace, cx)).into()
    }

    fn new(workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        let subscription = workspace
            .upgrade()
            .map(|workspace| cx.observe(&workspace, |_, _, cx| cx.notify()));
        Self {
            workspace,
            expanded: HashSet::new(),
            project_path: None,
            rows: Vec::new(),
            scroll_handle: UniformListScrollHandle::new(),
            selected: None,
            focus_handle: cx.focus_handle(),
            new_entry: None,
            _workspace_subscription: subscription,
        }
    }

    /// Expands a collapsed directory or collapses an expanded one. Its content is read from
    /// disk the first time; what was expanded inside it is remembered while it is collapsed.
    pub(crate) fn toggle(&mut self, id: EntryId, cx: &mut Context<Self>) {
        if !self.expanded.remove(&id) {
            self.workspace
                .update(cx, |workspace, _| workspace.load_project_directory(id))
                .ok();
            self.expanded.insert(id);
        }
        cx.notify();
    }

    /// The identifier the Explorer is registered under.
    pub const ID: &str = "explorer";

    /// New File (`directory` false) or New Folder: shows the name field in the directory of
    /// the selection, and gives it the keyboard. Returns that directory, which the workspace
    /// is to read from disk if it was not.
    pub(crate) fn start_new_entry(
        &mut self,
        directory: bool,
        project: &Worktree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntryId {
        // The selection, if it is still on screen: a directory, or the one a file is in.
        let shown = |id: EntryId| {
            let is_it = |row: &Row| matches!(row, Row::Entry { id: e, .. } if *e == id);
            self.rows.iter().any(is_it)
        };
        let parent = match self.selected.filter(|&id| shown(id)) {
            Some(id) if project.entry(id).is_directory() => id,
            Some(id) => project.entry(id).parent().unwrap_or(project.root()),
            None => project.root(),
        };
        if parent != project.root() {
            self.expanded.insert(parent);
        }
        let name_editor = cx.new(|cx| Editor::single_line(window, cx));
        let subscription = cx.subscribe(&name_editor, |explorer, editor, event, cx| {
            if matches!(event, EditorEvent::Edited)
                && let Some(new_entry) = &mut explorer.new_entry
            {
                let name = editor.read(cx).buffer().text();
                new_entry.error = name_error(&name, &new_entry.parent_path);
                cx.notify();
            }
        });
        name_editor.focus_handle(cx).focus(window);
        self.new_entry = Some(NewEntry {
            parent,
            parent_path: project.entry(parent).path().to_path_buf(),
            directory,
            name_editor,
            error: None,
            _subscription: subscription,
        });
        cx.notify();
        parent
    }

    /// Enter in the name field: creates the entry, selects it and, for a file, opens it.
    /// Nothing happens while the name cannot be used; an empty name gives up.
    fn create_new_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(new_entry) = &mut self.new_entry else {
            return;
        };
        let name = new_entry.name_editor.read(cx).buffer().text();
        if name.is_empty() {
            self.cancel_new_entry(window, cx);
            return;
        }
        new_entry.error = name_error(&name, &new_entry.parent_path);
        if new_entry.error.is_some() {
            cx.notify();
            return;
        }
        let (parent, directory) = (new_entry.parent, new_entry.directory);
        let created = self.workspace.update(cx, |workspace, cx| {
            workspace.create_entry(parent, &name, directory, window, cx)
        });
        match created {
            Ok(Ok(id)) => {
                self.new_entry = None;
                self.selected = id;
                if directory {
                    self.focus_handle.focus(window);
                }
            }
            Ok(Err(error)) => {
                let new_entry = self.new_entry.as_mut().expect("checked above");
                new_entry.error = Some(error.to_string().into());
            }
            Err(_) => self.new_entry = None,
        }
        cx.notify();
    }

    /// Escape in the name field: nothing is created.
    fn cancel_new_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_entry = None;
        self.focus_handle.focus(window);
        cx.notify();
    }

    /// The keys of the tree, and Enter and Escape of the name field, which it does not use.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if self.new_entry.is_some() {
            match key {
                "enter" => self.create_new_entry(window, cx),
                "escape" => self.cancel_new_entry(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        let entries: Vec<EntryId> = self
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Entry { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        let at = self
            .selected
            .and_then(|id| entries.iter().position(|&e| e == id));
        let is_directory = |explorer: &Self, id: EntryId, cx: &App| {
            let workspace = explorer.workspace.upgrade();
            let project = workspace.as_ref().and_then(|w| w.read(cx).project());
            project.is_some_and(|project| project.entry(id).is_directory())
        };
        match (key, at) {
            ("down", _) | ("up", _) => {
                let next = match (key, at) {
                    ("down", Some(at)) => (at + 1).min(entries.len().saturating_sub(1)),
                    ("up", Some(at)) => at.saturating_sub(1),
                    _ => 0,
                };
                self.selected = entries.get(next).copied();
                if let Some(row) = self.selected.and_then(|id| {
                    let is_it = |row: &Row| matches!(row, Row::Entry { id: e, .. } if *e == id);
                    self.rows.iter().position(is_it)
                }) {
                    self.scroll_handle.scroll_to_item(row, ScrollStrategy::Top);
                }
            }
            ("right", Some(at)) if is_directory(self, entries[at], cx) => {
                if !self.expanded.contains(&entries[at]) {
                    self.toggle(entries[at], cx);
                }
            }
            ("left", Some(at)) if self.expanded.contains(&entries[at]) => {
                self.toggle(entries[at], cx)
            }
            ("enter", Some(at)) => {
                self.activate(entries[at], window, cx);
                if is_directory(self, entries[at], cx) {
                    self.focus_handle.focus(window);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The label of the selected row, as [`Self::labels`] gives it, for tests.
    #[cfg(test)]
    pub(crate) fn selected_label(&self, cx: &App) -> Option<String> {
        let id = self.selected?;
        let at = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Entry { id: e, .. } if *e == id))?;
        Some(self.labels(cx)[at].trim().to_string())
    }

    /// A click on an entry: a directory expands or collapses, a file opens in a tab.
    fn activate(&mut self, id: EntryId, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(id);
        // Clicking elsewhere gives up on a name being typed.
        self.new_entry = None;
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let file = workspace.read(cx).project().and_then(|project| {
            let entry = project.entry(id);
            (!entry.is_directory()).then(|| entry.path().to_path_buf())
        });
        match file {
            Some(path) => {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_file(path, window, cx);
                });
                // The tab just took the keyboard focus. Without this, the click would go on
                // to the workspace, which takes the focus for itself on a mouse press.
                window.prevent_default();
            }
            None => {
                self.toggle(id, cx);
                // The keys go on from the directory clicked.
                self.focus_handle.focus(window);
                window.prevent_default();
            }
        }
    }

    /// Draws the rows in `range`: called by the list with the part that is in view.
    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        // First what each row shows, read from the project; then the elements, which need
        // `cx` again for their click handlers.
        let shown: Vec<(usize, Option<EntryId>, &'static str, Shown)> = {
            let Some(project) = workspace.read(cx).project() else {
                return Vec::new();
            };
            self.rows[range]
                .iter()
                .map(|row| match row {
                    Row::Entry { id, depth } => {
                        let entry = project.entry(*id);
                        let marker = match entry.is_directory() {
                            true if self.expanded.contains(id) => "▾",
                            true => "▸",
                            false => "",
                        };
                        let name = Shown::Label(entry.name().to_string().into());
                        (*depth, Some(*id), marker, name)
                    }
                    Row::Unreadable { depth, reason } => {
                        (*depth, None, "", Shown::Label(reason.clone().into()))
                    }
                    Row::NameField { depth } => (*depth, None, "", Shown::NameField),
                    Row::NameError { depth, message } => {
                        (*depth, None, "", Shown::Error(message.clone()))
                    }
                })
                .collect()
        };
        let name_editor = self.new_entry.as_ref().map(|new| new.name_editor.clone());
        shown
            .into_iter()
            .map(|(depth, entry, marker, shown)| {
                let label = match shown {
                    Shown::Label(label) => label.into_any_element(),
                    Shown::NameField => div()
                        .flex_1()
                        .min_w_0()
                        .px_1()
                        .border_1()
                        .border_color(colors.accent)
                        .bg(colors.input_background)
                        .children(name_editor.clone())
                        .into_any_element(),
                    Shown::Error(message) => div()
                        .flex_1()
                        .min_w_0()
                        .px_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(gpui::red())
                        .child(message)
                        .into_any_element(),
                };
                let selected = entry.is_some() && entry == self.selected;
                div()
                    // The whole width of the panel, so a click anywhere on the line counts.
                    .w_full()
                    .h(ROW_HEIGHT)
                    .flex()
                    .items_center()
                    .pl(px(8.0) + INDENT * depth as f32)
                    .pr_2()
                    .whitespace_nowrap()
                    .when(selected, |row| row.bg(colors.list_selection_background))
                    .hover(|style| style.bg(colors.border))
                    .when_some(entry, |row, id| {
                        row.cursor_pointer().on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                this.activate(id, window, cx)
                            }),
                        )
                    })
                    // The marker has a fixed width so file names line up with directories.
                    .child(div().w(px(14.0)).flex_none().child(marker))
                    .child(label)
                    .into_any_element()
            })
            .collect()
    }

    /// Shown instead of the tree while no folder is open.
    fn render_prompt(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                div()
                    .text_color(colors.text_muted)
                    .child("No folder opened"),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(colors.border)
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.border))
                    // The same action as the menu and the key binding.
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.dispatch_action(Box::new(OpenFolder), cx)
                    })
                    .child("Open Folder"),
            )
            .into_any_element()
    }

    /// The text of each row, indented by two spaces per level, directories ending in `/`.
    #[cfg(test)]
    pub(crate) fn labels(&self, cx: &App) -> Vec<String> {
        let workspace = self.workspace.upgrade().unwrap();
        let Some(project) = workspace.read(cx).project() else {
            return Vec::new();
        };
        self.rows
            .iter()
            .map(|row| match row {
                Row::Entry { id, depth } => {
                    let entry = project.entry(*id);
                    let end = if entry.is_directory() { "/" } else { "" };
                    format!("{}{}{end}", "  ".repeat(*depth), entry.name())
                }
                Row::Unreadable { depth, .. } => format!("{}(unreadable)", "  ".repeat(*depth)),
                Row::NameField { depth } => {
                    let name = self.new_entry.as_ref().unwrap().name_editor.read(cx);
                    format!("{}[{}]", "  ".repeat(*depth), name.buffer().text())
                }
                Row::NameError { depth, message } => format!("{}! {message}", "  ".repeat(*depth)),
            })
            .collect()
    }

    /// How far the tree is scrolled down, in pixels.
    #[cfg(test)]
    pub(crate) fn scrolled(&self) -> f32 {
        -f32::from(self.scroll_handle.0.borrow().base_handle.offset().y)
    }
}

impl Render for Explorer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let project = self.workspace.upgrade().and_then(|workspace| {
            let project = workspace.read(cx).project()?;
            let root = project.entry(project.root());
            let path = root.path().to_path_buf();
            if self.project_path.as_ref() != Some(&path) {
                // Another folder: the ids of the old one are not ours to use.
                self.expanded.clear();
                self.selected = None;
                self.new_entry = None;
                self.project_path = Some(path);
            }
            Some((
                root.name().to_uppercase(),
                visible_rows(project, &self.expanded),
            ))
        });
        let Some((title, rows)) = project else {
            self.rows.clear();
            self.expanded.clear();
            self.selected = None;
            self.new_entry = None;
            self.project_path = None;
            return self.render_prompt(cx);
        };
        self.rows = rows;
        if let Some(new_entry) = &self.new_entry {
            // First in the directory it goes in, as the user types its name.
            let parent = self
                .rows
                .iter()
                .position(|row| matches!(row, Row::Entry { id, .. } if *id == new_entry.parent));
            let (at, depth) = match parent.map(|at| (at, &self.rows[at])) {
                Some((at, Row::Entry { depth, .. })) => (at + 1, depth + 1),
                _ => (0, 0),
            };
            self.rows.insert(at, Row::NameField { depth });
            if let Some(message) = &new_entry.error {
                let message = message.clone();
                self.rows.insert(at + 1, Row::NameError { depth, message });
            }
        }

        let button = |id: &'static str, label: &'static str, action: fn() -> Box<dyn Action>| {
            div()
                .id(id)
                .px_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|style| style.bg(colors.border))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    // Not the workspace's own focus-on-click: the name field takes it.
                    cx.stop_propagation();
                    window.dispatch_action(action(), cx)
                })
                .child(label)
        };
        let header = div()
            .h(ROW_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .pl_3()
            .pr_1()
            .text_xs()
            .text_color(colors.text_muted)
            .whitespace_nowrap()
            .child(div().flex_1().overflow_hidden().child(title))
            .child(button("explorer-new-file", "+F", || Box::new(NewFile)))
            .child(button("explorer-new-folder", "+D", || Box::new(NewFolder)));
        let tree = uniform_list(
            "explorer-tree",
            self.rows.len(),
            cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
        )
        .track_scroll(self.scroll_handle.clone())
        .flex_1();

        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(header)
            .child(tree)
            .into_any_element()
    }
}

/// What a row shows, read from the project before the row is built.
enum Shown {
    Label(SharedString),
    NameField,
    Error(SharedString),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_expanded_directories_show_their_entries() {
        let folder =
            std::env::temp_dir().join(format!("xmide-explorer-rows-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("src/deep")).unwrap();
        std::fs::write(folder.join("src/deep/file.rs"), "").unwrap();
        std::fs::write(folder.join("src/main.rs"), "").unwrap();
        std::fs::write(folder.join("readme.md"), "").unwrap();

        let mut worktree = Worktree::open(&folder).unwrap();
        let root = worktree.root();
        worktree.load(root);
        let (src, readme) = (worktree.children(root)[0], worktree.children(root)[1]);
        let entry = |id, depth| Row::Entry { id, depth };
        let mut expanded = HashSet::new();
        assert_eq!(
            visible_rows(&worktree, &expanded),
            [entry(src, 0), entry(readme, 0)]
        );

        worktree.load(src);
        let (deep, main) = (worktree.children(src)[0], worktree.children(src)[1]);
        expanded.insert(src);
        assert_eq!(
            visible_rows(&worktree, &expanded),
            [
                entry(src, 0),
                entry(deep, 1),
                entry(main, 1),
                entry(readme, 0)
            ]
        );

        // Expanded inside a collapsed directory: hidden, and back when the parent reopens.
        worktree.load(deep);
        let file = worktree.children(deep)[0];
        expanded.insert(deep);
        expanded.remove(&src);
        assert_eq!(
            visible_rows(&worktree, &expanded),
            [entry(src, 0), entry(readme, 0)]
        );
        expanded.insert(src);
        assert_eq!(
            visible_rows(&worktree, &expanded),
            [
                entry(src, 0),
                entry(deep, 1),
                entry(file, 2),
                entry(main, 1),
                entry(readme, 0)
            ]
        );

        std::fs::remove_dir_all(&folder).unwrap();
    }
}
