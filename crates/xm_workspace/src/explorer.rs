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
//! and a name that cannot be used is said under the field. Rename (F2) puts the same field in
//! place of the selected entry, with its name.
//!
//! An entry dragged onto a directory, or onto a file in it, moves into that directory; dropped
//! anywhere else in the panel, it moves to the root.
//!
//! A right-click on an entry selects it and opens a menu of what can be done to it; on empty
//! space, of what can be done in the root.
//!
//! A file that the file nesting of the settings puts under another (`file_nesting.rs`) is a
//! row under it, one level deeper, while that one is expanded: a file with others under it
//! has the mark of a directory, and opens and closes like one.
//!
//! What `files.exclude` leaves out is not shown, with what is in it, unless the window shows
//! excluded files (Toggle Excluded Files): they are dimmed then.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use xm_theme::OneLine;

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, DismissEvent, Div, Entity, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, PromptLevel,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, WeakEntity, Window, div,
    prelude::*, px, uniform_list,
};
use xm_editor::{Editor, EditorEvent};
use xm_icons::{Icon, Picture, file_icon, folder_icon};
use xm_project::{EntryId, Excludes, Listing, Worktree};
use xm_scm::FileState;
use xm_text::Selection;

use crate::file_moves::Moved;
use crate::file_nesting::{self, FileNesting};
use crate::icon_button::Tooltip;
use crate::problem_marks::{ProblemMark, mark_color};
use crate::source_control_panel::state_mark;
use crate::{
    AddFolder, ContextMenu, ContextMenuItem, DeleteEntry, NewFile, NewFolder, OpenFolder,
    PanelButton, RemoveFolder, RenameEntry, ShowFileHistory, ShowLocalHistory, ToggleExcludedFiles,
    Workspace,
};

/// How far each level of the tree is pushed to the right.
const INDENT: Pixels = px(12.0);

/// The side of the picture of a file or a directory.
const ICON_SIZE: Pixels = px(15.0);

/// One line of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    /// A file or a directory, `depth` levels below the root's own entries.
    Entry { id: EntryId, depth: usize },
    /// Shown inside an expanded directory that could not be read.
    Unreadable { depth: usize, reason: String },
    /// Shown inside an expanded directory whose content was asked for and has not come.
    Loading { depth: usize },
    /// Where the name of a new file or directory is typed.
    NameField { depth: usize },
    /// Under the name field: why that name cannot be used.
    NameError { depth: usize, message: SharedString },
}

/// The folders and the patterns that an [`Excludes`] was made for.
type ExcludesOf = (Vec<PathBuf>, Vec<String>);

/// What is carried while an entry of the tree is dragged, and drawn under the pointer.
#[derive(Clone)]
pub(crate) struct DraggedEntry {
    pub(crate) id: EntryId,
    name: SharedString,
}

impl Render for DraggedEntry {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        div()
            .px_2()
            .py_0p5()
            .rounded_sm()
            .bg(colors.list_selection_background)
            .text_color(colors.text)
            .child(self.name.clone())
    }
}

/// A name being typed: of a new file or directory, or of one being renamed.
struct NameEdit {
    /// The directory the entry goes in, or is in.
    parent: EntryId,
    /// The entry was asked for with the name typed, and the answer has not come.
    waiting: bool,
    /// New File (false) or New Folder (true); unused for a rename.
    directory: bool,
    /// The entry being renamed, with its name as it is; `None` for a new entry.
    renaming: Option<(EntryId, String)>,
    name_editor: Entity<Editor>,
    /// Why the name typed so far cannot be used.
    error: Option<SharedString>,
    /// Checks the name as it is typed; kept because dropping it stops it.
    _subscription: Subscription,
}

impl NameEdit {
    /// Why `name` cannot be used here, or `None` if it can. The names that are taken are
    /// those the project's tree has in the directory: the files are not asked at each key.
    fn error_of(
        &self,
        name: &str,
        workspace: &WeakEntity<Workspace>,
        cx: &App,
    ) -> Option<SharedString> {
        let original = self
            .renaming
            .as_ref()
            .map(|(_, original)| original.as_str());
        let taken = workspace.read_with(cx, |workspace, _| {
            let project = workspace.project()?;
            let named = |id: &EntryId| project.entry(*id).name() == name;
            Some(project.children(self.parent).iter().any(named))
        });
        name_error(name, taken.ok().flatten() == Some(true), original)
    }
}

/// Why `name` cannot be the name of an entry in a directory, or `None` if it can; `taken`
/// is whether the directory has an entry of that name. An empty name is not an error: Enter
/// then gives up. `original` is the name of the entry being renamed: it, or a change of its
/// case only, is no clash.
fn name_error(name: &str, taken: bool, original: Option<&str>) -> Option<SharedString> {
    let is_original = original.is_some_and(|original| original.eq_ignore_ascii_case(name));
    let message = if name.contains(['/', std::path::MAIN_SEPARATOR]) {
        format!("A name cannot contain '{}'.", std::path::MAIN_SEPARATOR)
    } else if name == "." || name == ".." {
        format!("'{name}' is not a valid name.")
    } else if name.trim() != name {
        "A name cannot start or end with a space.".into()
    } else if !name.is_empty() && !is_original && taken {
        format!("A file or folder named '{name}' already exists here.")
    } else {
        return None;
    };
    Some(message.into())
}

/// The rows to show, top to bottom: the root's entries, or a row for each folder of the
/// project if it has several, with its entries while it is expanded; and under each expanded directory
/// its own, one level deeper, but for what `hidden` leaves out. A file that `nesting` puts
/// under another of those shown is under it instead, while that one is expanded. Only reads
/// what the worktree has already loaded. Also gives, for each file that is under another,
/// shown or not, which one.
///
/// With `only`, what the filter leaves: nothing but the entries at those paths, every
/// directory among them showing its own.
pub(crate) fn visible_rows(
    worktree: &Worktree,
    expanded: &HashSet<EntryId>,
    hidden: &Excludes,
    nesting: &FileNesting,
    only: Option<&HashSet<PathBuf>>,
) -> (Vec<Row>, HashMap<EntryId, EntryId>) {
    struct Tree<'a> {
        worktree: &'a Worktree,
        expanded: &'a HashSet<EntryId>,
        hidden: &'a Excludes,
        nesting: &'a FileNesting,
        only: Option<&'a HashSet<PathBuf>>,
        rows: Vec<Row>,
        under: HashMap<EntryId, EntryId>,
    }
    fn add_directory(tree: &mut Tree, directory: EntryId, depth: usize) {
        let worktree = tree.worktree;
        match worktree.entry(directory).listing() {
            Listing::Unreadable(reason) => tree.rows.push(Row::Unreadable {
                depth,
                reason: reason.clone(),
            }),
            Listing::Loading => tree.rows.push(Row::Loading { depth }),
            Listing::NotLoaded | Listing::Loaded(_) => {}
        }
        let is_shown = |id: &EntryId| {
            let entry = worktree.entry(*id);
            !tree.hidden.excludes(entry.path(), entry.is_directory())
                && tree.only.is_none_or(|only| only.contains(entry.path()))
        };
        let shown: Vec<EntryId> = worktree
            .children(directory)
            .iter()
            .copied()
            .filter(is_shown)
            .collect();
        let mut nested: HashMap<EntryId, Vec<EntryId>> = HashMap::new();
        if !tree.nesting.is_empty() {
            let is_file = |id: &&EntryId| !worktree.entry(**id).is_directory();
            let files: Vec<EntryId> = shown.iter().filter(is_file).copied().collect();
            let names: Vec<&str> = files.iter().map(|id| worktree.entry(*id).name()).collect();
            let parents = tree.nesting.parents(&names);
            for (file, parent) in files.iter().zip(parents) {
                if let Some(parent) = parent {
                    nested.entry(files[parent]).or_default().push(*file);
                    tree.under.insert(*file, files[parent]);
                }
            }
        }
        for id in shown {
            if tree.under.contains_key(&id) {
                continue;
            }
            tree.rows.push(Row::Entry { id, depth });
            if !tree.expanded.contains(&id) && tree.only.is_none() {
                continue;
            }
            match nested.remove(&id) {
                Some(files) => {
                    let depth = depth + 1;
                    let rows = files.into_iter().map(|id| Row::Entry { id, depth });
                    tree.rows.extend(rows);
                }
                None => add_directory(tree, id, depth + 1),
            }
        }
    }
    fn add_folders(tree: &mut Tree) {
        for id in tree.worktree.folders() {
            let path = tree.worktree.entry(*id).path();
            if tree.only.is_some_and(|only| !only.contains(path)) {
                continue;
            }
            tree.rows.push(Row::Entry { id: *id, depth: 0 });
            if tree.expanded.contains(id) || tree.only.is_some() {
                add_directory(tree, *id, 1);
            }
        }
    }
    let mut tree = Tree {
        worktree,
        expanded,
        hidden,
        nesting,
        only,
        rows: Vec::new(),
        under: HashMap::new(),
    };
    match worktree.folders() {
        [_, _, ..] => add_folders(&mut tree),
        _ => add_directory(&mut tree, worktree.root(), 0),
    }
    (tree.rows, tree.under)
}

/// The name of an entry in the tree. That of a folder of the project comes with the one it
/// is in when another has the same name.
fn folder_label(project: &Worktree, id: EntryId) -> String {
    let entry = project.entry(id);
    let folders = project
        .folders()
        .iter()
        .filter(|_| entry.parent().is_none());
    let others = folders.filter(|other| **other != id);
    let same = others.filter(|other| project.entry(**other).name() == entry.name());
    let same: Vec<Option<&Path>> = same
        .map(|other| project.entry(*other).path().parent())
        .collect();
    let above = entry.path().parent().filter(|_| !same.is_empty());
    let Some(above) = above else {
        return entry.name().to_owned();
    };
    // By its name if that is enough, or by its whole path.
    let name = above.file_name();
    let is_enough = !same.iter().any(|it| it.and_then(Path::file_name) == name);
    let above = name.map(Path::new).filter(|_| is_enough).unwrap_or(above);
    format!("{} ({})", entry.name(), above.display())
}

/// How much of the panel the filter takes, over the tree: its field, which is as tall as
/// every field (28), and the space under it.
pub(crate) const FILTER_HEIGHT: Pixels = px(34.0);

pub struct Explorer {
    workspace: WeakEntity<Workspace>,
    /// The directories whose content is showing.
    expanded: HashSet<EntryId>,
    /// The project the expanded directories belong to. Entry ids mean nothing in another
    /// project, so when this changes the tree starts again, all collapsed.
    project_path: Option<PathBuf>,
    /// The folders it had: one that comes is expanded.
    folders: Vec<EntryId>,
    /// The rows of the last render, kept for the list to draw from.
    rows: Vec<Row>,
    scroll_handle: UniformListScrollHandle,
    /// The selected entry: what the keys and New File act on.
    selected: Option<EntryId>,
    /// The file nesting of the settings, as the workspace last said; and, as the rows were
    /// last read, the file each nested file is under.
    nesting: FileNesting,
    under: HashMap<EntryId, EntryId>,
    /// The selection was put on an entry that is to be seen: if it is under a file that is
    /// not expanded, that file is, the next time the rows are read.
    show_selected: bool,
    /// The tree is to scroll to the selection the next time it is drawn.
    scroll_to_selected: bool,
    /// The keyboard focus of the tree.
    focus_handle: FocusHandle,
    /// The entry being created or renamed, while its name is typed.
    name_edit: Option<NameEdit>,
    /// The field over the tree, made when it is first drawn, and what is typed in it. While
    /// that is something, `only` has what the tree shows: the files whose name has it, and
    /// the folders that lead to them.
    filter_editor: Option<(Entity<Editor>, Subscription)>,
    filter: String,
    only: Option<HashSet<PathBuf>>,
    /// The right-click menu while it is open, with the subscription that closes it.
    context_menu: Option<(Entity<ContextMenu>, Subscription)>,
    /// What `files.exclude` leaves out, as the workspace last said; whether it is shown; and
    /// what that makes of the patterns, for the folders of the project.
    exclude_patterns: Vec<String>,
    show_excluded: bool,
    excludes: (Option<ExcludesOf>, Excludes),
    /// Redraws when `files.exclude` changes.
    _settings_subscription: Option<Subscription>,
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
        // A plugin that comes or goes may bring or take the pictures of its files.
        cx.observe_global::<crate::LanguageIcons>(|_, cx| cx.notify())
            .detach();
        let settings = xm_settings::Settings::global(cx).map(|settings| {
            cx.subscribe(&settings, |_, _, event, cx| {
                let keys = [
                    crate::themes::ICONS_FIRST_KEY,
                    crate::excludes::FILES_EXCLUDE_KEY,
                    file_nesting::ENABLED_KEY,
                    file_nesting::PATTERNS_KEY,
                ];
                if crate::excludes::changes(event, &keys) {
                    cx.notify();
                }
            })
        });
        Self {
            workspace,
            expanded: HashSet::new(),
            project_path: None,
            folders: Vec::new(),
            rows: Vec::new(),
            scroll_handle: UniformListScrollHandle::new(),
            selected: None,
            nesting: FileNesting::default(),
            under: HashMap::new(),
            show_selected: false,
            scroll_to_selected: false,
            focus_handle: cx.focus_handle(),
            name_edit: None,
            filter_editor: None,
            filter: String::new(),
            only: None,
            context_menu: None,
            exclude_patterns: Vec::new(),
            show_excluded: false,
            excludes: (None, Excludes::default()),
            _settings_subscription: settings,
            _workspace_subscription: subscription,
        }
    }

    /// What to give [`SidePanelRegistry::set_buttons`](crate::SidePanelRegistry::set_buttons).
    pub fn buttons() -> Vec<PanelButton> {
        let new_file = |_: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            window.dispatch_action(Box::new(NewFile), cx)
        };
        vec![
            PanelButton::new("explorer-new-file", "New File", Icon::FilePlus, new_file),
            PanelButton::new(
                "explorer-collapse-all",
                "Collapse All",
                Icon::ChevronsDownUp,
                Self::collapse_all,
            ),
        ]
    }

    /// Collapses every directory. A name being typed is given up: its place may be gone.
    fn collapse_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.expanded.clear();
        if self.name_edit.take().is_some() {
            self.focus_tree(window);
        }
        cx.notify();
    }

    /// Expands a collapsed directory or collapses an expanded one. Its content is read from
    /// disk the first time; what was expanded inside it is remembered while it is collapsed.
    /// The same for a file with others under it, which has nothing to read.
    pub(crate) fn toggle(&mut self, id: EntryId, cx: &mut Context<Self>) {
        if !self.expanded.remove(&id) {
            if !self.has_nested(id) {
                self.workspace
                    .update(cx, |workspace, cx| workspace.load_project_directory(id, cx))
                    .ok();
            }
            self.expanded.insert(id);
        }
        cx.notify();
    }

    /// Whether the file `id` has others under it.
    fn has_nested(&self, id: EntryId) -> bool {
        self.under.values().any(|parent| *parent == id)
    }

    /// Whether a name is being typed in the tree.
    pub(crate) fn is_naming(&self) -> bool {
        self.name_edit.is_some()
    }

    /// The identifier the Explorer is registered under.
    pub const ID: &str = "explorer";

    /// The key context of the tree: bindings made with
    /// `Keymap::bind_in(Explorer::KEY_CONTEXT, ...)` apply while it has the keyboard.
    pub const KEY_CONTEXT: &str = "Explorer";

    /// The selected entry, if it is on screen.
    ///
    /// For a command that can come while the Explorer is hidden, [`Self::read_rows`] first.
    pub(crate) fn selected_entry(&self) -> Option<EntryId> {
        let shown = |id: EntryId| {
            let is_it = |row: &Row| matches!(row, Row::Entry { id: e, .. } if *e == id);
            self.rows.iter().any(is_it)
        };
        self.selected.filter(|&id| shown(id))
    }

    /// Brings the rows, and the selection with them, in step with `project`. Drawing does it;
    /// a command that comes while the Explorer is hidden has to, as the folder may have
    /// changed since.
    pub(crate) fn read_rows(&mut self, project: &Worktree) {
        let path = project.entry(project.root()).path();
        if self.project_path.as_deref() != Some(path) {
            // Another folder: the ids of the old one are not ours to use.
            self.expanded.clear();
            self.selected = None;
            self.name_edit = None;
            self.clear_filter();
            self.project_path = Some(path.to_path_buf());
            self.folders.clear();
        }
        let folders = project.folders();
        if self.folders != folders {
            // The first has a row of its own once there are others.
            let is_new = |id: &&EntryId| self.folders.len() < 2 || !self.folders.contains(id);
            self.expanded.extend(folders.iter().filter(is_new));
            // A name being typed in one that was taken away has no place any more.
            let is_here = |edit: &NameEdit| folders.contains(&project.folder_with(edit.parent));
            self.name_edit = self.name_edit.take().filter(is_here);
            self.folders = folders.to_vec();
        }
        let paths = folders.iter().map(|id| project.entry(*id).path());
        let made_for = Some((
            paths.clone().map(Path::to_path_buf).collect(),
            self.exclude_patterns.clone(),
        ));
        if self.excludes.0 != made_for {
            let excludes = Excludes::in_folders(paths, &self.exclude_patterns);
            self.excludes = (made_for, excludes);
        }
        let none = Excludes::default();
        let hidden = if self.show_excluded {
            &none
        } else {
            &self.excludes.1
        };
        // While the filter has a text no file is under another: each is at its own place.
        let none_under = FileNesting::default();
        let (nesting, only) = match &self.only {
            Some(only) => (&none_under, Some(only)),
            None => (&self.nesting, None),
        };
        (self.rows, self.under) = visible_rows(project, &self.expanded, hidden, nesting, only);
        // Where the selection was just put, under a file that is not expanded.
        let closed = self.selected.and_then(|id| self.under.get(&id).copied());
        let closed = closed.filter(|parent| self.show_selected && self.expanded.insert(*parent));
        if closed.is_some() {
            (self.rows, self.under) = visible_rows(project, &self.expanded, hidden, nesting, only);
        }
        self.show_selected = false;
    }

    /// What is typed in the filter is `text` now: the tree shows the files with it in their
    /// name, or all of it again.
    fn filter_changed(&mut self, text: String, cx: &mut Context<Self>) {
        self.filter = text.trim().to_owned();
        self.only = match self.filter.is_empty() {
            true => {
                self.workspace
                    .update(cx, |workspace, _| workspace.wanted_folders.clear())
                    .ok();
                None
            }
            false => {
                let filter = self.filter.clone();
                let found = self.workspace.update(cx, |workspace, cx| {
                    workspace.filter_project_files(&filter, cx)
                });
                Some(found.ok().flatten().unwrap_or_default())
            }
        };
        // The first one shown is the one enter opens.
        self.selected = None;
        cx.notify();
    }

    /// Empties the filter: the tree is as it was, with the folders that were open. Its
    /// field is made again, empty, the next time it is drawn.
    fn clear_filter(&mut self) {
        self.filter_editor = None;
        self.filter.clear();
        self.only = None;
    }

    /// What is typed in the filter.
    #[cfg(test)]
    pub(crate) fn filter(&self) -> &str {
        &self.filter
    }

    /// The field of the filter, over the tree.
    fn render_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let editor = match &self.filter_editor {
            Some((editor, _)) => editor.clone(),
            None => {
                // The filter looks in the list of all the files, which is made on this
                // machine.
                let machine = self.workspace.read_with(cx, |it, _| !it.has_file_list());
                let placeholder = match machine {
                    Ok(true) => "Filter: not available yet on another machine",
                    _ => "Filter files by name",
                };
                let editor = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    editor.set_placeholder(placeholder);
                    editor
                });
                let edited = cx.subscribe(&editor, |explorer, editor, event, cx| {
                    if matches!(event, EditorEvent::Edited) {
                        let text = editor.read(cx).buffer().text();
                        explorer.filter_changed(text, cx);
                    }
                });
                self.filter_editor = Some((editor.clone(), edited));
                editor
            }
        };
        let field = xm_theme::field(cx)
            .debug_selector(|| "explorer-filter".into())
            .child(div().flex_1().min_w_0().child(editor));
        div().h(FILTER_HEIGHT).flex_none().px(px(8.0)).child(field)
    }

    /// Whether the entry at `path` is shown only because excluded files are.
    fn is_excluded(&self, path: &Path, is_dir: bool) -> bool {
        self.show_excluded && self.excludes.1.excludes(path, is_dir)
    }

    /// Whether the tree has the keyboard: the tree itself, not a name field in it.
    pub(crate) fn is_tree_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// Gives the tree the keyboard.
    pub(crate) fn focus_tree(&self, window: &mut Window) {
        self.focus_handle.focus(window);
    }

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
        self.read_rows(project);
        // The selection, if it is still on screen: a directory, or the one a file is in.
        let parent = match self.selected_entry() {
            Some(id) if project.entry(id).is_directory() => id,
            Some(id) => project.entry(id).parent().unwrap_or(project.root()),
            None => project.root(),
        };
        self.expanded.insert(parent);
        let name_editor = cx.new(|cx| Editor::single_line(window, cx));
        let subscription = cx.subscribe(&name_editor, |explorer, editor, event, cx| {
            if matches!(event, EditorEvent::Edited)
                && let Some(new_entry) = &mut explorer.name_edit
            {
                let name = editor.read(cx).buffer().text();
                new_entry.error = new_entry.error_of(&name, &explorer.workspace, cx);
                cx.notify();
            }
        });
        name_editor.focus_handle(cx).focus(window);
        self.name_edit = Some(NameEdit {
            parent,
            waiting: false,
            directory,
            renaming: None,
            name_editor,
            error: None,
            _subscription: subscription,
        });
        cx.notify();
        parent
    }

    /// Selects `entry` and brings it into view: the directories above it are expanded, and
    /// the file it is under, if file nesting puts it under one. The tree takes the keyboard.
    pub(crate) fn reveal(
        &mut self,
        entry: EntryId,
        project: &Worktree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.read_rows(project);
        self.name_edit = None;
        let above = std::iter::successors(project.entry(entry).parent(), |id| {
            project.entry(*id).parent()
        });
        self.expanded.extend(above);
        self.selected = Some(entry);
        self.show_selected = true;
        self.scroll_to_selected = true;
        self.focus_handle.focus(window);
        cx.notify();
    }

    /// Rename: shows the name field in place of the selected entry, with its name, the part
    /// before the extension selected. Nothing happens without a selection on screen.
    pub(crate) fn start_rename(
        &mut self,
        project: &Worktree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.read_rows(project);
        let Some(id) = self.selected_entry() else {
            return;
        };
        let entry = project.entry(id);
        let Some(parent) = entry.parent() else {
            return;
        };
        let name = entry.name().to_string();
        // `notes.txt`: `notes`. `.gitignore` and directories: all of it.
        let stem = match name.rfind('.') {
            Some(dot) if dot > 0 && !entry.is_directory() => dot,
            _ => name.len(),
        };
        let name_editor = cx.new(|cx| Editor::single_line(window, cx));
        let document = name_editor.read(cx).document().clone();
        document.update(cx, |document, cx| document.reload(&name, cx));
        // After the editor has taken the name, which moves its selection.
        let editor = name_editor.clone();
        cx.defer(move |cx| {
            editor.update(cx, |editor, cx| {
                editor.set_selections(Selection::new(0, stem).into(), cx)
            })
        });
        let subscription = cx.subscribe(&name_editor, |explorer, editor, event, cx| {
            if matches!(event, EditorEvent::Edited)
                && let Some(name_edit) = &mut explorer.name_edit
            {
                let name = editor.read(cx).buffer().text();
                name_edit.error = name_edit.error_of(&name, &explorer.workspace, cx);
                cx.notify();
            }
        });
        name_editor.focus_handle(cx).focus(window);
        self.name_edit = Some(NameEdit {
            parent,
            waiting: false,
            directory: entry.is_directory(),
            renaming: Some((id, name)),
            name_editor,
            error: None,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Enter in the name field: creates the entry, selects it and, for a file, opens it; or
    /// renames the entry. Nothing happens while the name cannot be used; an empty name, or
    /// the name the entry already has, gives up.
    fn commit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name_edit) = &mut self.name_edit else {
            return;
        };
        let name = name_edit.name_editor.read(cx).buffer().text();
        let unchanged = name_edit.renaming.as_ref().map(|(_, original)| original) == Some(&name);
        if name.is_empty() || unchanged {
            self.cancel_name_edit(window, cx);
            return;
        }
        if name_edit.waiting {
            return;
        }
        name_edit.error = name_edit.error_of(&name, &self.workspace, cx);
        if name_edit.error.is_some() {
            cx.notify();
            return;
        }
        let (parent, directory) = (name_edit.parent, name_edit.directory);
        let Some(old) = name_edit.renaming.as_ref().map(|(id, _)| *id) else {
            name_edit.waiting = true;
            let created = self.workspace.update(cx, |workspace, cx| {
                workspace.create_entry(parent, &name, directory, window, cx)
            });
            cx.spawn_in(window, async move |this, cx| {
                let created = match created {
                    Ok(created) => created.await,
                    Err(_) => None,
                };
                if cx.update(|_, _| ()).is_ok() {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.entry_created(created, directory, Some(window), cx)
                    });
                    return;
                }
                // Its window was closed: it is in another by now, which keeps its keyboard.
                let cx: &mut gpui::AsyncApp = cx;
                let _ = this.update(cx, |this, cx| {
                    this.entry_created(created, directory, None, cx)
                });
            })
            .detach();
            return;
        };
        let renamed = self.workspace.update(cx, |workspace, cx| {
            workspace.rename_entry(old, &name, window, cx)
        });
        match renamed {
            Ok(Ok(moved)) => {
                self.name_edit = None;
                self.follow(old, moved, cx);
                self.focus_handle.focus(window);
            }
            Ok(Err(error)) => {
                let name_edit = self.name_edit.as_mut().expect("checked above");
                name_edit.error = Some(error.to_string().into());
            }
            Err(_) => self.name_edit = None,
        }
        cx.notify();
    }

    /// The files answered for the entry whose name was typed: it is selected, or the name
    /// field says why it could not be made. `None` if there is nobody to answer any more.
    fn entry_created(
        &mut self,
        created: Option<std::io::Result<Option<EntryId>>>,
        directory: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match (created, &mut self.name_edit) {
            (Some(Err(error)), Some(name_edit)) => {
                name_edit.waiting = false;
                name_edit.error = Some(error.to_string().into());
            }
            (Some(Ok(id)), _) => {
                self.name_edit = None;
                self.selected = id;
                self.show_selected = true;
                // A new file has the keyboard in its tab.
                if let Some(window) = window.filter(|_| directory) {
                    self.focus_handle.focus(window);
                }
            }
            _ => self.name_edit = None,
        }
        cx.notify();
    }

    /// The entry `old` is renamed or moved, or will be: once it is, it is selected at its new
    /// place, whose directory opens. A directory that was open stays open. What was open
    /// inside it is not: its entries have new ids.
    pub(crate) fn follow(&mut self, old: EntryId, moved: Moved, cx: &mut Context<Self>) {
        let new = match moved {
            Moved::Done(Some(new)) => new,
            Moved::Done(None) => return,
            Moved::Waiting(moved) => {
                cx.spawn(async move |this, cx| {
                    if let Ok(new) = moved.recv().await {
                        let done = Moved::Done(Some(new));
                        let _ = this.update(cx, |this, cx| this.follow(old, done, cx));
                    }
                })
                .detach();
                return;
            }
        };
        self.selected = Some(new);
        self.show_selected = true;
        let into = self.workspace.read_with(cx, |workspace, _| {
            let project = workspace.project()?;
            project.entry(new).parent()
        });
        self.expanded.extend(into.ok().flatten());
        if self.expanded.remove(&old) {
            self.toggle(new, cx);
        }
        cx.notify();
    }

    /// An entry dropped on the tree: moves it into the directory `into`, or its root. The
    /// directory opens to show it there, selected. Why it cannot move is said in an alert.
    fn drop_entry(
        &mut self,
        id: EntryId,
        into: Option<EntryId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.name_edit = None;
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        // On no entry: the folder of the project it is in.
        let own = |project: &Worktree| project.folder_with(id);
        let Some(into) = into.or_else(|| workspace.read(cx).project().map(own)) else {
            return;
        };
        let moved = workspace.update(cx, |workspace, cx| {
            workspace.move_entry(id, into, window, cx)
        });
        match moved {
            Ok(moved) => self.follow(id, moved, cx),
            Err(error) => {
                // Nothing depends on the answer: the alert only has to be seen.
                drop(window.prompt(
                    PromptLevel::Critical,
                    "The item could not be moved.",
                    Some(&error.to_string()),
                    &["OK"],
                    cx,
                ));
            }
        }
        self.focus_handle.focus(window);
        cx.notify();
    }

    /// A right-click: on `entry`, which is selected, or on empty space (`None`), which means
    /// the root. Opens a menu at `position` whose actions apply to that selection.
    fn open_context_menu(
        &mut self,
        entry: Option<EntryId>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.name_edit = None;
        self.selected = entry;
        let mut items = vec![
            ContextMenuItem::new("New File...", NewFile),
            ContextMenuItem::new("New Folder...", NewFolder),
        ];
        let is_folder = self.workspace.read_with(cx, |workspace, _| {
            let project = workspace.project()?;
            Some(project.entry(entry?).parent().is_none())
        });
        // A folder of the project is not renamed nor deleted from here.
        let is_folder = is_folder.ok().flatten();
        if is_folder == Some(false) {
            items.push(ContextMenuItem::new("Rename...", RenameEntry));
            items.push(ContextMenuItem::new("Delete", DeleteEntry));
        }
        if is_folder != Some(false) {
            items.push(ContextMenuItem::new("Add Folder to Project...", AddFolder));
        }
        if is_folder == Some(true) && entry != self.folders.first().copied() {
            items.push(ContextMenuItem::new(
                "Remove Folder from Project",
                RemoveFolder,
            ));
        }
        if self.selected_file(cx).is_some() {
            items.push(ContextMenuItem::new("Local History", ShowLocalHistory));
        }
        if self.selected_with_history(cx).is_some() {
            items.push(ContextMenuItem::new("History of File", ShowFileHistory));
        }
        let toggle = match self.show_excluded {
            true => "Hide Excluded Files",
            false => "Show Excluded Files",
        };
        items.push(ContextMenuItem::new(toggle, ToggleExcludedFiles));
        let menu = cx.new(|cx| ContextMenu::new(items, position, window, cx));
        let subscription =
            cx.subscribe_in(&menu, window, |this, menu, _: &DismissEvent, window, cx| {
                // Not a menu opened since, by a right-click that closed this one.
                if this
                    .context_menu
                    .as_ref()
                    .is_some_and(|(open, _)| open == menu)
                {
                    this.context_menu = None;
                    // The keyboard back to the tree, for the chosen action to act on.
                    this.focus_handle.focus(window);
                    cx.notify();
                }
            });
        self.context_menu = Some((menu, subscription));
        cx.notify();
    }

    /// The right-click menu, if it is open, for tests.
    #[cfg(test)]
    pub(crate) fn context_menu_labels(&self, cx: &App) -> Option<Vec<String>> {
        let (menu, _) = self.context_menu.as_ref()?;
        Some(menu.read(cx).labels())
    }

    /// Escape in the name field: nothing is created or renamed.
    fn cancel_name_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.name_edit = None;
        self.focus_handle.focus(window);
        cx.notify();
    }

    /// The keys of the tree, and Enter and Escape of the name field, which it does not use.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if self.name_edit.is_some() {
            match key {
                "enter" => self.commit_name(window, cx),
                "escape" => self.cancel_name_edit(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        // With something in the filter, also from its field: the tree is as it was.
        if key == "escape" && !self.filter.is_empty() {
            self.clear_filter();
            self.focus_handle.focus(window);
            cx.stop_propagation();
            cx.notify();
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
            ("right", Some(at))
                if is_directory(self, entries[at], cx) || self.has_nested(entries[at]) =>
            {
                if !self.expanded.contains(&entries[at]) {
                    self.toggle(entries[at], cx);
                }
            }
            ("left", Some(at)) if self.expanded.contains(&entries[at]) => {
                self.toggle(entries[at], cx)
            }
            ("f2", Some(_)) => window.dispatch_action(Box::new(RenameEntry), cx),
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

    /// The path of the selected entry, if it is a file.
    fn selected_file(&self, cx: &App) -> Option<PathBuf> {
        let workspace = self.workspace.upgrade()?;
        let project = workspace.read(cx).project()?;
        let entry = project.entry(self.selected_entry()?);
        (!entry.is_directory()).then(|| entry.path().to_path_buf())
    }

    /// Local History, with the keyboard here: of the selected file.
    fn show_history(&mut self, _: &ShowLocalHistory, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((path, workspace)) = self.selected_file(cx).zip(self.workspace.upgrade()) {
            workspace.update(cx, |workspace, cx| {
                workspace.show_history(&path, window, cx)
            });
        }
    }

    /// The selected file, if its repository has a history of it.
    fn selected_with_history(&self, cx: &App) -> Option<((Arc<str>, PathBuf), String)> {
        let path = self.selected_file(cx)?;
        let workspace = self.workspace.upgrade()?;
        workspace.read(cx).file_with_history(&path, cx)
    }

    /// Show History of File, with the keyboard here: of the selected one.
    fn show_commits(&mut self, _: &ShowFileHistory, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.selected_with_history(cx).zip(self.workspace.upgrade());
        if let Some(((of, file), workspace)) = found {
            workspace.update(cx, |workspace, cx| {
                workspace.show_commits(of, Some((file, None)), window, cx)
            });
        }
    }

    /// A click on an entry: a directory expands or collapses, a file opens in a tab.
    fn activate(&mut self, id: EntryId, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(id);
        // Clicking elsewhere gives up on a name being typed.
        self.name_edit = None;
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        let file = workspace.read(cx).project().and_then(|project| {
            let entry = project.entry(id);
            (!entry.is_directory()).then(|| entry.path().to_path_buf())
        });
        match file {
            Some(path) => {
                // One with files under it also shows them, or hides them, like a directory.
                if self.has_nested(id) {
                    self.toggle(id, cx);
                }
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
        let range_start = range.start;
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        // First what each row shows, read from the project; then the elements, which need
        // `cx` again for their click handlers.
        type Target = Option<EntryId>;
        let icons = crate::icon_themes::icon_theme(cx);
        let icons = icons.as_deref();
        let plugins_first = crate::themes::plugin_icons_first(cx);
        type Line = (
            usize,
            Option<EntryId>,
            Target,
            &'static str,
            Option<Picture>,
            Shown,
        );
        // Shown only because excluded files are.
        let dimmed_rows: Vec<bool>;
        // Ignored in its repository, and nothing happened to it there.
        let ignored: Vec<bool>;
        // The mark of what is wrong in a file, or in a directory, which has no count.
        let marks: Vec<Option<(ProblemMark, bool)>>;
        // What happened to the file in its repository, or to one in the directory.
        let states: Vec<Option<(FileState, bool)>>;
        let shown: Vec<Line> = {
            let Some(project) = workspace.read(cx).project() else {
                return Vec::new();
            };
            dimmed_rows = self.rows[range.clone()]
                .iter()
                .map(|row| match row {
                    Row::Entry { id, .. } => {
                        let entry = project.entry(*id);
                        self.is_excluded(entry.path(), entry.is_directory())
                    }
                    _ => false,
                })
                .collect();
            let marked = workspace.read(cx).problem_marks(cx);
            let mark = |row: &Row| {
                let Row::Entry { id, .. } = row else {
                    return None;
                };
                let entry = project.entry(*id);
                Some((*marked.get(entry.path())?, entry.is_directory()))
            };
            marks = self.rows[range.clone()].iter().map(mark).collect();
            let changed = workspace.read(cx).file_states(cx);
            let state = |row: &Row| {
                let Row::Entry { id, .. } = row else {
                    return None;
                };
                let entry = project.entry(*id);
                let is_directory = entry.is_directory();
                let state = match is_directory {
                    true => changed.folder(entry.path()),
                    false => changed.file(entry.path()),
                };
                Some((state?, is_directory))
            };
            states = self.rows[range.clone()].iter().map(state).collect();
            let path = |row: &Row| match row {
                Row::Entry { id, .. } => Some(project.entry(*id).path()),
                _ => None,
            };
            let paths = self.rows[range.clone()].iter().map(path);
            ignored = workspace.read(cx).ignored(paths, cx);
            self.rows[range]
                .iter()
                .map(|row| match row {
                    Row::Entry { id, depth } => {
                        let entry = project.entry(*id);
                        let opens = entry.is_directory() || self.has_nested(*id);
                        // What the filter leaves is all open.
                        let open = self.expanded.contains(id) || self.only.is_some();
                        let marker = match opens {
                            true if open => "▾",
                            true => "▸",
                            false => "",
                        };
                        // After the mark: of a file by its name, of a directory one for all.
                        let picture = Some(match entry.is_directory() {
                            true => folder_icon(open, icons),
                            false => {
                                let of_plugin = crate::language_icon(entry.name(), cx);
                                file_icon(entry.name(), icons, of_plugin.as_ref(), plugins_first)
                            }
                        });
                        let name = Shown::Label(folder_label(project, *id).into());
                        // Dropped on a file: into the directory the file is in.
                        let target = match entry.is_directory() {
                            true => Some(*id),
                            false => entry.parent(),
                        };
                        (*depth, Some(*id), target, marker, picture, name)
                    }
                    Row::Unreadable { depth, reason } => {
                        let reason = Shown::Label(reason.clone().into());
                        (*depth, None, None, "", None, reason)
                    }
                    Row::Loading { depth } => {
                        let loading = Shown::Label("Loading…".into());
                        (*depth, None, None, "", None, loading)
                    }
                    Row::NameField { depth } => (*depth, None, None, "", None, Shown::NameField),
                    Row::NameError { depth, message } => {
                        (*depth, None, None, "", None, Shown::Error(message.clone()))
                    }
                })
                .collect()
        };
        let name_editor = self.name_edit.as_ref().map(|new| new.name_editor.clone());
        let first = range_start;
        shown
            .into_iter()
            .enumerate()
            .map(|(index, (depth, entry, target, marker, picture, shown))| {
                let row = first + index;
                let (dimmed, ignored) = (dimmed_rows[index], ignored[index]);
                let is_light = xm_theme::theme(cx).appearance == xm_theme::Appearance::Light;
                let picture = picture.map(|icon| {
                    let image = icon.image(ICON_SIZE, is_light);
                    div()
                        .debug_selector(move || format!("explorer-icon-{row}-{}", icon.name()))
                        .child(image)
                });
                let dragged = match &shown {
                    Shown::Label(name) => entry.map(|id| DraggedEntry {
                        id,
                        name: name.clone(),
                    }),
                    _ => None,
                };
                let label = match shown {
                    Shown::Label(label) => div().min_w_0().one_line(label).into_any_element(),
                    // The shared field, as tall as its row, with the border of what is
                    // being typed in.
                    Shown::NameField => xm_theme::field(cx)
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .px_1()
                        .rounded(px(5.0))
                        .border_color(colors.accent)
                        .children(
                            name_editor
                                .clone()
                                .map(|editor| div().flex_1().min_w_0().child(editor)),
                        )
                        .into_any_element(),
                    Shown::Error(message) => div()
                        .flex_1()
                        .min_w_0()
                        .px_1()
                        .text_color(colors.notification_error)
                        .one_line(message)
                        .into_any_element(),
                };
                // Each with its colour: the count of what is wrong, and the letter of what
                // happened. The name has that of the first.
                let mut ends = Vec::new();
                if let Some((mark, is_directory)) = marks[index] {
                    let count = match is_directory {
                        true => "\u{2022}".to_owned(),
                        false => mark.count.to_string(),
                    };
                    let selector = format!("explorer-mark-{row}-{:?}-{count}", mark.worst);
                    ends.push((count, mark_color(mark.worst, &colors), selector));
                }
                // One dot is enough for a directory.
                let state =
                    states[index].filter(|(_, is_directory)| ends.is_empty() || !is_directory);
                if let Some((state, is_directory)) = state {
                    let (letter, color) = state_mark(state, &colors);
                    let selector = format!("explorer-state-{row}-{letter}");
                    let letter = if is_directory { "\u{2022}" } else { letter };
                    ends.push((letter.to_owned(), color, selector));
                }
                let label = match ends.first().map(|(_, color, _)| *color) {
                    None => label,
                    Some(first) => div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .gap_2()
                        .text_color(first)
                        .child(div().flex_1().min_w_0().child(label))
                        .children(ends.into_iter().map(|(text, color, selector)| {
                            let end = div().debug_selector(|| selector);
                            end.flex_none().text_color(color).child(text)
                        }))
                        .into_any_element(),
                };
                let selected = entry.is_some() && entry == self.selected;
                div()
                    .id(("explorer-row", first + index))
                    // The whole width of the panel, so a click anywhere on the line counts.
                    .w_full()
                    .h(xm_theme::sizes(cx).row_height)
                    .flex()
                    .items_center()
                    .pl(px(8.0) + INDENT * depth as f32)
                    .pr_2()
                    .whitespace_nowrap()
                    .when(dimmed, |line| {
                        let says = || Tooltip("Hidden by files.exclude".into());
                        line.opacity(0.5)
                            .debug_selector(move || format!("explorer-dimmed-{row}"))
                            .tooltip(move |_, cx| cx.new(|_| says()).into())
                    })
                    .when(ignored && !dimmed, |line| {
                        line.opacity(0.5)
                            .debug_selector(move || format!("explorer-ignored-{row}"))
                    })
                    .when(selected, |row| row.bg(colors.list_selection_background))
                    .hover(|style| style.bg(colors.border))
                    .when_some(entry, |row, id| {
                        // On the click, not the press: a press may start a drag instead.
                        row.cursor_pointer().on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| this.activate(id, window, cx),
                        ))
                    })
                    .when_some(entry, |row, id| {
                        row.on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.open_context_menu(Some(id), event.position, window, cx)
                            }),
                        )
                    })
                    .when_some(dragged, |row, dragged| {
                        row.on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                    })
                    .when_some(target, |row, into| {
                        row.drag_over::<DraggedEntry>(move |style, _, _, _| {
                            style.bg(colors.list_selection_background)
                        })
                        .on_drop(cx.listener(
                            move |this, dragged: &DraggedEntry, window, cx| {
                                this.drop_entry(dragged.id, Some(into), window, cx)
                            },
                        ))
                    })
                    // The mark and the picture have each a place of a fixed width, so the
                    // names of files line up with those of directories.
                    .child(div().w(px(12.0)).flex_none().child(marker))
                    .child(
                        div()
                            .w(ICON_SIZE)
                            .mr(px(5.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(picture),
                    )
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
                    let dimmed = self.is_excluded(entry.path(), entry.is_directory());
                    let dimmed = if dimmed { " (excluded)" } else { "" };
                    let name = folder_label(project, *id);
                    format!("{}{name}{end}{dimmed}", "  ".repeat(*depth))
                }
                Row::Unreadable { depth, .. } => format!("{}(unreadable)", "  ".repeat(*depth)),
                Row::Loading { depth } => format!("{}(loading)", "  ".repeat(*depth)),
                Row::NameField { depth } => {
                    let name = self.name_edit.as_ref().unwrap().name_editor.read(cx);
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let project = self.workspace.upgrade().and_then(|workspace| {
            let workspace = workspace.read(cx);
            self.exclude_patterns = workspace.file_excludes(cx);
            self.nesting = workspace.file_nesting(cx);
            self.show_excluded = workspace.show_excluded_files;
            self.read_rows(workspace.project()?);
            Some(())
        });
        if project.is_none() {
            self.rows.clear();
            self.expanded.clear();
            self.selected = None;
            self.name_edit = None;
            self.project_path = None;
            self.folders.clear();
            return self.render_prompt(cx);
        }
        if let Some(name_edit) = &self.name_edit {
            let row_of = |entry: EntryId| {
                let is_it = |row: &Row| matches!(row, Row::Entry { id, .. } if *id == entry);
                self.rows.iter().position(is_it)
            };
            let (at, depth) = match &name_edit.renaming {
                // In place of the entry being renamed.
                Some((id, _)) => match row_of(*id).map(|at| (at, self.rows.remove(at))) {
                    Some((at, Row::Entry { depth, .. })) => (at, depth),
                    _ => (0, 0),
                },
                // First in the directory it goes in.
                None => match row_of(name_edit.parent).map(|at| (at, &self.rows[at])) {
                    Some((at, Row::Entry { depth, .. })) => (at + 1, depth + 1),
                    _ => (0, 0),
                },
            };
            self.rows.insert(at, Row::NameField { depth });
            if let Some(message) = &name_edit.error {
                let message = message.clone();
                self.rows.insert(at + 1, Row::NameError { depth, message });
            }
        }

        if std::mem::take(&mut self.scroll_to_selected) {
            let is_it =
                |row: &Row| matches!(row, Row::Entry { id, .. } if Some(*id) == self.selected);
            if let Some(row) = self.rows.iter().position(is_it) {
                self.scroll_handle
                    .scroll_to_item(row, ScrollStrategy::Center);
            }
        }

        let filter = self.render_filter(window, cx);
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
            .key_context(Self::KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::show_history))
            .on_action(cx.listener(Self::show_commits))
            // Not on an entry: the root.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.open_context_menu(None, event.position, window, cx)
                }),
            )
            // Not dropped on an entry: to the root.
            .on_drop(cx.listener(|this, dragged: &DraggedEntry, window, cx| {
                this.drop_entry(dragged.id, None, window, cx)
            }))
            .child(filter)
            .child(tree)
            .children(
                self.context_menu
                    .as_ref()
                    .map(|(menu, _)| ContextMenu::overlay(menu, cx)),
            )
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
    fn folders_of_the_same_name_say_where_they_are() {
        let mut project = Worktree::new("/a/x/app".into());
        let first = project.root();
        assert_eq!(folder_label(&project, first), "app");
        let second = project.add_folder("/a/y/app".into()).unwrap();
        assert_eq!(folder_label(&project, first), "app (x)");
        assert_eq!(folder_label(&project, second), "app (y)");
        project.add_folder("/b/x/app".into()).unwrap();
        assert_eq!(folder_label(&project, first), "app (/a/x)");
        assert_eq!(folder_label(&project, second), "app (y)");
    }

    #[test]
    fn only_expanded_directories_show_their_entries() {
        let folder =
            std::env::temp_dir().join(format!("xmide-explorer-rows-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("src/deep")).unwrap();
        std::fs::write(folder.join("src/deep/file.rs"), "").unwrap();
        std::fs::write(folder.join("src/main.rs"), "").unwrap();
        std::fs::write(folder.join("readme.md"), "").unwrap();

        let files: std::sync::Arc<dyn xm_project::Files> =
            std::sync::Arc::new(xm_project::LocalFiles);
        let load = |worktree: &mut Worktree, id| {
            let path = worktree.start_loading(id).unwrap();
            let folder = futures::executor::block_on(files.folder(&path));
            worktree.listed(id, &path, folder);
        };
        let mut worktree = Worktree::new(folder.canonicalize().unwrap());
        let root = worktree.root();
        // Asked for and not there yet: the tree says so, and then shows it.
        worktree.start_loading(root);
        let rows = |worktree: &Worktree| {
            let (hidden, nesting) = (Excludes::default(), FileNesting::default());
            visible_rows(worktree, &HashSet::new(), &hidden, &nesting, None).0
        };
        assert_eq!(rows(&worktree), [Row::Loading { depth: 0 }]);
        let path = worktree.entry(root).path().to_path_buf();
        let listed = futures::executor::block_on(files.folder(&path));
        worktree.listed(root, &path, listed);
        let (src, readme) = (worktree.children(root)[0], worktree.children(root)[1]);
        let entry = |id, depth| Row::Entry { id, depth };
        let mut expanded = HashSet::new();
        assert_eq!(
            visible_rows(
                &worktree,
                &expanded,
                &Excludes::default(),
                &FileNesting::default(),
                None
            )
            .0,
            [entry(src, 0), entry(readme, 0)]
        );

        load(&mut worktree, src);
        let (deep, main) = (worktree.children(src)[0], worktree.children(src)[1]);
        expanded.insert(src);
        assert_eq!(
            visible_rows(
                &worktree,
                &expanded,
                &Excludes::default(),
                &FileNesting::default(),
                None
            )
            .0,
            [
                entry(src, 0),
                entry(deep, 1),
                entry(main, 1),
                entry(readme, 0)
            ]
        );

        // Expanded inside a collapsed directory: hidden, and back when the parent reopens.
        load(&mut worktree, deep);
        let file = worktree.children(deep)[0];
        expanded.insert(deep);
        expanded.remove(&src);
        assert_eq!(
            visible_rows(
                &worktree,
                &expanded,
                &Excludes::default(),
                &FileNesting::default(),
                None
            )
            .0,
            [entry(src, 0), entry(readme, 0)]
        );
        expanded.insert(src);
        assert_eq!(
            visible_rows(
                &worktree,
                &expanded,
                &Excludes::default(),
                &FileNesting::default(),
                None
            )
            .0,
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
