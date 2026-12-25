//! The list of the files of a page of changes, beside their texts: a tree of folders, filtered by
//! name, where a click goes to a file and the one that is read is marked. It is there where there
//! is room for it and the texts, or when the user asks for it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use gpui::{
    AnyElement, App, AppContext, Context, Div, Entity, Focusable, KeyDownEvent, Pixels,
    ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, Window, div, prelude::*,
    px, uniform_list,
};
use xm_editor::{Editor, EditorEvent};
use xm_icons::{Icon, icon};
use xm_theme::OneLine;

use crate::changes_page::{ChangesPage, PageFile, render_counts};
use crate::icon_button::{Tooltip, row_button};
use crate::source_control_panel::state_mark;
use crate::source_control_rows::{TreeRow, tree};

const WIDTH: Pixels = px(240.0);
/// With so much for all of it, it is there until the user says something else.
const ROOMY: Pixels = px(1040.0);
const ROW_HEIGHT: Pixels = px(24.0);
/// How far what is in a folder is moved in.
const INDENT: f32 = 12.0;
/// What is deeper is moved in no more: its name needs the room.
const DEEPEST: usize = 8;

#[derive(Default)]
pub(crate) struct FilesSide {
    /// What the user chose.
    is_shown: Option<bool>,
    /// Whether it was when the page was last drawn.
    is_drawn: bool,
    /// Made the first time it is shown.
    filter: Option<(Entity<Editor>, Subscription)>,
    /// The paths of the folders that are closed.
    closed: HashSet<String>,
    /// `None` when they are to be made again.
    rows: Option<Vec<Row>>,
    /// The row of the file that is read, as last shown.
    followed: Option<usize>,
    /// The path of that file: its row is brought into view when it is another.
    seen: Option<String>,
    scroll: UniformListScrollHandle,
}

struct Row {
    depth: usize,
    kind: Kind,
}

enum Kind {
    Folder {
        name: String,
        path: String,
        is_open: bool,
        /// How many of the files in it are not marked as read, if any on the page is.
        left: Option<usize>,
    },
    File(usize),
}

/// The files in the order that their tree has them.
pub(crate) fn in_tree_order(files: Vec<PageFile>) -> Vec<PageFile> {
    let paths: Vec<&str> = files.iter().map(|it| it.path.as_str()).collect();
    let rows = tree(&paths, |_| false).into_iter();
    let order: Vec<usize> = rows
        .filter_map(|(_, row)| match row {
            TreeRow::File(at) => Some(at),
            TreeRow::Folder { .. } => None,
        })
        .collect();
    let mut files: Vec<_> = files.into_iter().map(Some).collect();
    let files = order.into_iter().filter_map(|at| files[at].take());
    files.collect()
}

impl FilesSide {
    pub(crate) fn forget_rows(&mut self) {
        self.rows = None;
    }

    /// The rows of the files at `paths`: those with the words of the filter, all of them open, or
    /// everything that is in no closed folder.
    /// `is_left` says which are not marked as read, if any is.
    fn make_rows(&self, paths: &[&str], filter: &str, is_left: Option<&[bool]>) -> Vec<Row> {
        let words: Vec<String> = filter.split_whitespace().map(str::to_lowercase).collect();
        let has_words = |path: &str| {
            let path = path.to_lowercase();
            words.iter().all(|word| path.contains(word))
        };
        let kept: Vec<usize> = (0..paths.len())
            .filter(|at| has_words(paths[*at]))
            .collect();
        // Of all that is in a folder, whatever the filter leaves of it.
        let all = paths;
        let paths: Vec<&str> = kept.iter().map(|at| paths[*at]).collect();
        let mut left: HashMap<&str, usize> = HashMap::new();
        let its = all.iter().enumerate();
        for (_, path) in its.filter(|(at, _)| is_left.is_some_and(|it| it[*at])) {
            for (end, _) in path.match_indices('/') {
                *left.entry(&path[..end]).or_default() += 1;
            }
        }
        let is_closed = |path: &str| words.is_empty() && self.closed.contains(path);
        let rows = tree(&paths, &is_closed).into_iter().map(|(depth, row)| {
            let kind = match row {
                TreeRow::Folder { name, path } => Kind::Folder {
                    name: name.to_owned(),
                    path: path.to_owned(),
                    is_open: !is_closed(path),
                    left: is_left.map(|_| left.get(path).copied().unwrap_or_default()),
                },
                TreeRow::File(at) => Kind::File(kept[at]),
            };
            Row { depth, kind }
        });
        rows.collect()
    }

    /// The row of a file, or that of the closed folder that it is in.
    fn row_of(&self, file: usize, path: &str) -> Option<usize> {
        let is_it = |row: &Row| match &row.kind {
            Kind::File(at) => *at == file,
            Kind::Folder {
                path: folder,
                is_open,
                ..
            } => {
                let inside = path.strip_prefix(folder.as_str());
                !is_open && inside.is_some_and(|rest| rest.starts_with('/'))
            }
        };
        self.rows.as_ref()?.iter().position(is_it)
    }
}

impl ChangesPage {
    fn filter(&self, cx: &App) -> String {
        let filter = self.side.filter.as_ref();
        filter.map_or_else(String::new, |it| it.0.read(cx).buffer().text())
    }

    /// Shows the list of the files, or not any more.
    fn toggle_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.is_shown = Some(!self.side.is_drawn);
        // The filter may have the keyboard.
        self.focus_page(window);
        cx.notify();
    }

    pub(crate) fn render_side_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let button = row_button(
            "changes-files".into(),
            "List of Files".into(),
            Icon::Logs,
            cx,
        );
        let button = button.when(self.side.is_drawn, |it| {
            it.bg(colors.list_selection_background)
        });
        button.on_click(cx.listener(|this, _, window, cx| this.toggle_side(window, cx)))
    }

    fn on_key_in_side(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            // To the next of those that are listed, around and around.
            "enter" => {
                let rows = self.side.rows.iter().flatten();
                let files = rows.filter_map(|row| match row.kind {
                    Kind::File(at) => Some(at),
                    Kind::Folder { .. } => None,
                });
                let files: Vec<usize> = files.collect();
                let current = self.file_at_hand(window, cx);
                let at = files.iter().position(|it| *it == current);
                let next = at.map_or(0, |at| (at + 1) % files.len());
                if let Some(next) = files.get(next) {
                    self.go_to_file(*next, cx);
                }
            }
            "escape" if !self.filter(cx).is_empty() => {
                if let Some((editor, _)) = &self.side.filter {
                    let document = editor.read(cx).document().clone();
                    let all = 0..document.read(cx).buffer().len();
                    document.update(cx, |document, cx| document.replace(&[(all, "")], cx));
                }
                self.side.forget_rows();
                self.side.seen = None;
                cx.notify();
            }
            "escape" => self.focus_page(window),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The list, if it is to be there. Where the page is is known by now.
    pub(crate) fn render_side(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let all = self.width() + if self.side.is_drawn { WIDTH } else { px(0.0) };
        let is_shown = self.side.is_shown.unwrap_or(all >= ROOMY);
        self.side.is_drawn = is_shown;
        if !is_shown {
            let filter = self.side.filter.as_ref();
            if filter.is_some_and(|it| it.0.focus_handle(cx).is_focused(window)) {
                self.focus_page(window);
            }
            return None;
        }
        let editor = match &self.side.filter {
            Some((editor, _)) => editor.clone(),
            None => {
                let editor = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    editor.set_placeholder("Filter files by name");
                    editor
                });
                let edited = cx.subscribe(&editor, |this, _, event, cx| {
                    if matches!(event, EditorEvent::Edited) {
                        this.side.forget_rows();
                        this.side.seen = None;
                        cx.notify();
                    }
                });
                self.side.filter = Some((editor.clone(), edited));
                editor
            }
        };
        if self.side.rows.is_none() {
            let paths: Vec<&str> = self.files().map(|(file, _)| file.path.as_str()).collect();
            let is_left = self.left_to_view().map(|_| {
                let files = self.files();
                files.map(|(it, _)| !self.is_viewed(it)).collect::<Vec<_>>()
            });
            let rows = self
                .side
                .make_rows(&paths, &self.filter(cx), is_left.as_deref());
            self.side.rows = Some(rows);
        }
        // Only for another file: the user may have scrolled, or closed a folder.
        let file = self.file_at_hand(window, cx);
        let path = self.file(file).map(|(file, _)| file.path.clone());
        let row = path.as_ref().and_then(|path| self.side.row_of(file, path));
        self.side.followed = row;
        if path != self.side.seen {
            self.side.seen = path;
            if let Some(row) = row {
                self.side.scroll.scroll_to_item(row, ScrollStrategy::Center);
            }
        }

        let colors = xm_theme::colors(cx);
        let count = self.side.rows.as_ref().map_or(0, Vec::len);
        let rows = cx.processor(|this: &mut Self, range: Range<usize>, _, cx| {
            let rows = range.filter_map(|at| this.render_side_row(at, cx));
            rows.collect::<Vec<_>>()
        });
        let list = uniform_list("changes-files-list", count, rows);
        let list = list.track_scroll(self.side.scroll.clone()).flex_1();
        let field = xm_theme::field(cx).debug_selector(|| "changes-files-filter".into());
        let field = field
            .flex_1()
            .min_w_0()
            .child(div().flex_1().min_w_0().child(editor));
        let is_filtered_out = count == 0 && self.files().len() > 0;
        let nothing = is_filtered_out.then(|| {
            let nothing = div().px_3().text_color(colors.text_muted);
            nothing.child("No file has that in its name.")
        });
        let side = div()
            .debug_selector(|| "changes-files-side".into())
            .on_key_down(cx.listener(Self::on_key_in_side))
            .flex_none()
            .w(WIDTH)
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .border_r_1()
            .border_color(colors.surface_border)
            .child(div().flex_none().flex().w_full().px_2().child(field))
            .children(nothing)
            .child(list);
        Some(side.into_any_element())
    }

    fn render_side_row(&self, at: usize, cx: &mut Context<Self>) -> Option<gpui::Stateful<Div>> {
        let colors = xm_theme::colors(cx);
        let row = self.side.rows.as_ref()?.get(at)?;
        // The name of a file is further in than that of its folder, which has a chevron.
        let own = match row.kind {
            Kind::Folder { .. } => 8.0,
            Kind::File(_) => 18.0,
        };
        let line = div()
            .id(("changes-files-row", at))
            .debug_selector(|| format!("changes-files-row-{at}"))
            .w_full()
            .h(ROW_HEIGHT)
            .pl(px(own + INDENT * row.depth.min(DEEPEST) as f32))
            .pr_2()
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .hover(|it| it.bg(colors.list_selection_background))
            .when(self.side.followed == Some(at), |it| {
                it.bg(colors.list_selection_background)
            });
        let says = |path: &str| {
            let path = SharedString::from(path.to_owned());
            move |_: &mut Window, cx: &mut App| cx.new(|_| Tooltip(path.clone())).into()
        };
        let name = |name: &str| div().flex_1().min_w_0().one_line(name.to_owned());
        let line = match &row.kind {
            Kind::Folder {
                name: folder,
                path,
                is_open,
                left,
            } => {
                let left = left.map(|left| match left {
                    0 => "✓".to_owned(),
                    left => left.to_string(),
                });
                let left = left.map(|it| div().flex_none().text_color(colors.text_muted).child(it));
                let chevron = match is_open {
                    true => Icon::ChevronDown,
                    false => Icon::ChevronRight,
                };
                let path = path.clone();
                line.child(icon(chevron, px(12.0), colors.text_muted))
                    .child(name(folder).text_color(colors.text_muted))
                    .children(left)
                    .tooltip(says(&path))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // All of them are open for what the filter finds.
                        if !this.filter(cx).trim().is_empty() {
                            return;
                        }
                        if !this.side.closed.remove(&path) {
                            this.side.closed.insert(path.clone());
                        }
                        this.side.forget_rows();
                        cx.notify();
                    }))
            }
            Kind::File(index) => {
                let (index, (file, counts)) = (*index, self.file(*index)?);
                let (letter, color) = state_mark(file.state, &colors);
                let own = file.path.rsplit('/').next().unwrap_or_default();
                let is_viewed = self.is_viewed(file);
                let counts = match is_viewed {
                    true => Vec::new(),
                    false => render_counts(counts, &colors),
                };
                let mark = is_viewed.then(|| div().flex_none().child("✓"));
                line.when(is_viewed, |it| it.opacity(0.6))
                    .child(name(own).text_color(color))
                    .children(counts)
                    .children(mark)
                    .child(div().flex_none().text_color(color).child(letter))
                    .tooltip(says(&file.path))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.go_to_file(index, cx);
                        this.focus_page(window);
                    }))
            }
        };
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext, size};
    use xm_scm::FileState;

    use super::*;
    use crate::change_tabs::tests::press;
    use crate::changes_page::tests::{file, open, versions};

    /// The rows, each moved in as far as it is under others.
    fn rows(page: &Entity<ChangesPage>, cx: &mut VisualTestContext) -> Vec<String> {
        cx.run_until_parked();
        page.read_with(cx, |page, _| {
            let rows = page.side.rows.iter().flatten().map(|row| {
                let name = match &row.kind {
                    Kind::Folder { name, .. } => format!("{name}/"),
                    Kind::File(at) => page.file(*at).unwrap().0.path.clone(),
                };
                format!("{}{name}", "  ".repeat(row.depth))
            });
            rows.collect()
        })
    }

    /// The row that is marked.
    fn marked(page: &Entity<ChangesPage>, cx: &mut VisualTestContext) -> Option<usize> {
        cx.run_until_parked();
        page.read_with(cx, |page, _| page.side.followed)
    }

    fn files(paths: &[&str]) -> Vec<PageFile> {
        let files = paths.iter().enumerate().map(|(at, path)| PageFile {
            path: (*path).to_owned(),
            state: FileState::Added,
            ..file(at)
        });
        in_tree_order(files.collect())
    }

    #[gpui::test]
    fn a_file_is_gone_to_from_the_list_which_marks_the_one_that_is_read(cx: &mut TestAppContext) {
        let paths = [
            "readme",
            "src/b",
            "src/a",
            "src/deep/in/c",
            "docs/x",
            "src.rs",
        ];
        // By their paths: folders come first.
        let (page, _, cx) = open(files(&paths), |_| versions(0, 100), cx);
        let all = [
            "docs/",
            "  docs/x",
            "src/",
            "  deep/in/",
            "    src/deep/in/c",
            "  src/a",
            "  src/b",
            "readme",
            "src.rs",
        ];
        let is_there = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            page.read_with(cx, |page, _| page.side.is_drawn)
        };
        // Not where the texts need the room, until it is asked for.
        assert!(!is_there(cx));
        cx.simulate_resize(size(px(1100.0), px(632.0)));
        assert!(is_there(cx));
        cx.simulate_resize(size(px(1000.0), px(632.0)));
        assert!(!is_there(cx));
        press("changes-files", 1, cx);
        assert!(is_there(cx));
        assert_eq!(rows(&page, cx), all);
        let filter = cx.debug_bounds("changes-files-filter").unwrap();
        assert!(filter.size.width > px(200.0), "{filter:?}");
        let at = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            page.update_in(cx, |page, window, cx| page.file_at_hand(window, cx))
        };
        assert_eq!((at(cx), marked(&page, cx)), (0, Some(1)));

        // A click goes there, and the wheel moves the mark on.
        press("changes-files-row-5", 1, cx);
        assert_eq!((at(cx), marked(&page, cx)), (2, Some(5)));
        page.update(cx, |page, cx| page.scroll_by(1.0, cx));
        assert_eq!((at(cx), marked(&page, cx)), (2, Some(5)));
        page.update(cx, |page, cx| page.scroll_by(5000.0, cx));
        let last = marked(&page, cx);
        assert!(last > Some(5), "{last:?}");

        // A folder that is closed is marked for what is in it.
        press("changes-files-row-5", 1, cx);
        press("changes-files-row-2", 1, cx);
        assert_eq!(
            rows(&page, cx),
            ["docs/", "  docs/x", "src/", "readme", "src.rs"]
        );
        assert_eq!(marked(&page, cx), Some(2));

        // The filter looks in closed folders too; Enter goes through what is left.
        press("changes-files-filter", 1, cx);
        cx.simulate_input("SRC/ b");
        assert_eq!(rows(&page, cx), ["src/", "  src/b"]);
        assert_eq!(marked(&page, cx), None);
        // The folders are open for it, whatever is clicked.
        press("changes-files-row-0", 1, cx);
        assert_eq!(rows(&page, cx), ["src/", "  src/b"]);
        press("changes-files-filter", 1, cx);
        cx.simulate_keystrokes("enter");
        assert_eq!((at(cx), marked(&page, cx)), (3, Some(1)));
        cx.simulate_keystrokes("escape");
        cx.simulate_input("src/");
        assert_eq!(rows(&page, cx).len(), 5);
        cx.simulate_keystrokes("enter enter");
        assert_eq!(at(cx), 2);
        cx.simulate_input("nothing");
        assert_eq!(rows(&page, cx), [""; 0]);
        cx.simulate_keystrokes("enter escape");
        assert_eq!(rows(&page, cx).len(), 5);
        let has_keyboard = |cx: &mut VisualTestContext| {
            page.update_in(cx, |page, window, cx| {
                page.focus_handle(cx).is_focused(window)
            })
        };
        assert!(!has_keyboard(cx));
        cx.simulate_keystrokes("escape");
        assert!(has_keyboard(cx));

        // With the keyboard in the text of a file, it is that one, whatever is at the top.
        page.update(cx, |page, cx| page.go_to_file(2, cx));
        page.update_in(cx, |page, window, cx| page.step(true, window, cx));
        cx.run_until_parked();
        page.update(cx, |page, cx| page.scroll_by(-40.0, cx));
        cx.run_until_parked();
        assert_eq!((at(cx), page.read_with(cx, |page, _| page.at.0)), (2, 1));

        // Other files are listed at once.
        page.update_in(cx, |page, window, cx| {
            let titles = page.titles();
            page.set_files(titles, files(&["docs/x", "docs/y"]), window, cx);
        });
        assert_eq!(rows(&page, cx), ["docs/", "  docs/x", "  docs/y"]);
        press("changes-files", 1, cx);
        assert!(!is_there(cx));
    }
}
