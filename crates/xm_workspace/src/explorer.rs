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

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;

use gpui::{
    AnyElement, AnyView, App, Context, MouseButton, MouseDownEvent, Pixels, SharedString,
    Subscription, UniformListScrollHandle, WeakEntity, Window, div, prelude::*, px, uniform_list,
};
use xm_project::{EntryId, Listing, Worktree};

use crate::{OpenFolder, Workspace};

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
            _workspace_subscription: subscription,
        }
    }

    /// Expands a collapsed directory or collapses an expanded one. Its content is read from
    /// disk the first time; what was expanded inside it is remembered while it is collapsed.
    pub(crate) fn toggle(&mut self, id: EntryId, cx: &mut Context<Self>) {
        if !self.expanded.remove(&id) {
            self.workspace
                .update(cx, |workspace, _| {
                    if let Some(project) = workspace.project_mut() {
                        project.load(id);
                    }
                })
                .ok();
            self.expanded.insert(id);
        }
        cx.notify();
    }

    /// A click on an entry: a directory expands or collapses, a file opens in a tab.
    fn activate(&mut self, id: EntryId, window: &mut Window, cx: &mut Context<Self>) {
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
            None => self.toggle(id, cx),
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
        let shown: Vec<(usize, Option<EntryId>, &'static str, SharedString)> = {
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
                        (*depth, Some(*id), marker, entry.name().to_string().into())
                    }
                    Row::Unreadable { depth, reason } => (*depth, None, "", reason.clone().into()),
                })
                .collect()
        };
        shown
            .into_iter()
            .map(|(depth, entry, marker, label)| {
                div()
                    // The whole width of the panel, so a click anywhere on the line counts.
                    .w_full()
                    .h(ROW_HEIGHT)
                    .flex()
                    .items_center()
                    .pl(px(8.0) + INDENT * depth as f32)
                    .pr_2()
                    .whitespace_nowrap()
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
            self.project_path = None;
            return self.render_prompt(cx);
        };
        self.rows = rows;

        let header = div()
            .h(ROW_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .px_3()
            .text_xs()
            .text_color(colors.text_muted)
            .whitespace_nowrap()
            .child(title);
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
            .child(header)
            .child(tree)
            .into_any_element()
    }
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
