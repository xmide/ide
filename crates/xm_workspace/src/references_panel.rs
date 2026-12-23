//! The References panel of the bottom dock: where a symbol is used, as a tree of files with
//! the lines under them, the symbol marked in each.
//!
//! What it lists is what Find All References last found ([`Workspace::found_references`]),
//! which stays until it is asked again. The panel itself only remembers the files the user
//! closed and the row they are on, and forgets both when there is something new to list.
//!
//! A click on a line shows it in its file, and Enter does and goes there; on a file, they
//! close or open it. Up and Down walk the rows, Left and Right close and open a file, and
//! Left on a line goes to its file.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, FocusHandle, KeyDownEvent, MouseButton,
    ScrollStrategy, SharedString, StyledText, Subscription, UniformListScrollHandle, WeakEntity,
    Window, div, prelude::*, px, uniform_list,
};
use xm_icons::{Icon, icon};

use crate::Workspace;
use crate::lsp_references::Reference;
use crate::problems_panel::file_words;
use crate::rail::render_badge;
use crate::search_panel::Mark;

/// What Find All References found.
pub(crate) struct FoundReferences {
    /// Which finding it is: another for each.
    pub(crate) serial: u64,
    /// The symbol, as it is written where it was asked about.
    pub(crate) name: String,
    /// In the order of their files, and of the text in each.
    pub(crate) references: Vec<Reference>,
}

/// A row of the panel: a file, or the reference at an index of those found.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    File(PathBuf, usize),
    Reference(usize),
}

pub struct ReferencesPanel {
    workspace: WeakEntity<Workspace>,
    /// The finding the rest is about.
    shown: u64,
    /// The files whose references the user does not want to see.
    closed: HashSet<PathBuf>,
    /// The row the user is on.
    selected: Option<usize>,
    scroll_handle: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _changed: Option<Subscription>,
}

impl ReferencesPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "references";

    /// What to give [`BottomPanelRegistry::register`](crate::BottomPanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _, cx| {
            cx.new(|cx| {
                let changed = workspace.upgrade();
                let changed = changed.map(|it| cx.observe(&it, |_, _, cx| cx.notify()));
                Self {
                    workspace,
                    shown: 0,
                    closed: HashSet::new(),
                    selected: None,
                    scroll_handle: UniformListScrollHandle::new(),
                    focus_handle: cx.focus_handle(),
                    _changed: changed,
                }
            })
            .into()
        }
    }

    /// What to give [`BottomPanelRegistry::set_focus`](crate::BottomPanelRegistry::set_focus).
    pub fn focus() -> impl Fn(&AnyView, &mut Window, &mut App) + 'static {
        |view, window, cx| {
            if let Ok(panel) = view.clone().downcast::<Self>() {
                window.focus(&panel.read(cx).focus_handle);
            }
        }
    }

    /// What `read` says of what was found, if anything was.
    fn with_found<T>(&self, cx: &App, read: impl FnOnce(&FoundReferences) -> T) -> Option<T> {
        let workspace = self.workspace.upgrade()?;
        workspace.read(cx).found_references().map(read)
    }

    /// Forgets what the user did to the list that was there before this one.
    fn follow(&mut self, cx: &App) {
        let serial = self
            .with_found(cx, |found| found.serial)
            .unwrap_or_default();
        if serial != self.shown {
            self.shown = serial;
            self.closed.clear();
            self.selected = None;
        }
    }

    /// The rows: each file with how many references it has, and those under it unless it
    /// is closed.
    fn rows(&self, cx: &App) -> Vec<Row> {
        let rows = |found: &FoundReferences| {
            let mut rows: Vec<Row> = Vec::new();
            let mut file: Option<usize> = None;
            for (index, reference) in found.references.iter().enumerate() {
                if file.is_none_or(|file| found.references[file].path != reference.path) {
                    let of_file = |it: &&Reference| it.path == reference.path;
                    let count = found.references.iter().filter(of_file).count();
                    rows.push(Row::File(reference.path.clone(), count));
                    file = Some(index);
                }
                if !self.closed.contains(&reference.path) {
                    rows.push(Row::Reference(index));
                }
            }
            rows
        };
        self.with_found(cx, rows).unwrap_or_default()
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        cx.notify();
    }

    fn set_open(&mut self, path: &Path, open: bool, cx: &mut Context<Self>) {
        match open {
            true => self.closed.remove(path),
            false => self.closed.insert(path.to_path_buf()),
        };
        cx.notify();
    }

    /// What a click or Enter does to a row. The keyboard goes to the editor only if
    /// `focus_editor`.
    fn activate(
        &mut self,
        index: usize,
        focus_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        let Some(row) = rows.get(index) else {
            return;
        };
        self.select(index, cx);
        match row {
            Row::File(path, _) => self.set_open(path, self.closed.contains(path), cx),
            Row::Reference(reference) => {
                let reference = self.with_found(cx, |found| found.references[*reference].clone());
                let _ = self.workspace.update(cx, |workspace, cx| {
                    workspace.go_to_reference(&reference?, window, cx);
                    Some(())
                });
            }
        }
        if matches!(row, Row::File(..)) || !focus_editor {
            self.focus_handle.focus(window);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let rows = self.rows(cx);
        if rows.is_empty() {
            return;
        }
        let at = self.selected.filter(|at| *at < rows.len());
        let next = match (event.keystroke.key.as_str(), at) {
            ("up", Some(at)) => at.saturating_sub(1),
            ("down", Some(at)) => (at + 1).min(rows.len() - 1),
            ("up" | "down", None) => 0,
            // To its file; from there, it closes that.
            ("left", Some(at)) if matches!(rows[at], Row::Reference(_)) => {
                let above = rows[..at]
                    .iter()
                    .rposition(|row| matches!(row, Row::File(..)));
                above.unwrap_or(0)
            }
            ("left" | "right", Some(at)) => {
                if let Row::File(path, _) = &rows[at] {
                    self.set_open(path, event.keystroke.key == "right", cx);
                }
                at
            }
            ("enter", Some(at)) => {
                self.activate(at, true, window, cx);
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.select(next, cx);
        self.scroll_handle.scroll_to_item(next, ScrollStrategy::Top);
        cx.stop_propagation();
    }

    fn render_rows(
        &self,
        rows: &[Row],
        range: Range<usize>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let Some(found) = workspace.found_references() else {
            return Vec::new();
        };
        let project = workspace.project();
        let folder = project.map(|project| project.entry(project.root()).path());
        let colors = xm_theme::colors(cx);
        let marked = crate::search_panel::mark_style(Mark::Matched, cx);
        let render = |index: usize| {
            let line = div()
                .id(("reference-row", index))
                .debug_selector(|| format!("reference-row-{index}"))
                .h(px(22.0))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .overflow_hidden()
                .whitespace_nowrap()
                .when(self.selected == Some(index), |line| {
                    line.bg(colors.list_selection_background)
                })
                .hover(|line| line.bg(colors.list_selection_background))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.activate(index, false, window, cx);
                }));
            let line = match rows.get(index)? {
                Row::File(path, count) => {
                    let mark = match self.closed.contains(path) {
                        true => Icon::ChevronRight,
                        false => Icon::ChevronDown,
                    };
                    let (name, inside) = file_words(path, folder);
                    line.child(icon(mark, px(14.0), colors.text_muted))
                        .child(name)
                        .child(div().text_color(colors.text_muted).child(inside))
                        .child(render_badge(*count, &colors))
                }
                Row::Reference(reference) => {
                    let reference = found.references.get(*reference)?;
                    let number = (reference.position.line + 1).to_string();
                    let text = SharedString::from(reference.text.clone());
                    let symbol = Some((reference.symbol.clone(), marked));
                    let symbol = symbol.filter(|(symbol, _)| !symbol.is_empty());
                    line.pl_8()
                        .child(
                            div()
                                .flex_none()
                                .text_color(colors.text_muted)
                                .child(number),
                        )
                        .child(StyledText::new(text).with_highlights(symbol))
                }
            };
            Some(line.into_any_element())
        };
        range.filter_map(render).collect()
    }

    /// What the line above the list says: how many references to what, in how many files.
    fn summary(&self, cx: &App) -> Option<String> {
        self.with_found(cx, |found| {
            let mut files: Vec<&Path> = found.references.iter().map(|it| &*it.path).collect();
            files.dedup();
            let plural = |count: usize, one: &str| match count {
                1 => format!("1 {one}"),
                _ => format!("{count} {one}s"),
            };
            let references = plural(found.references.len(), "reference");
            let files = plural(files.len(), "file");
            format!("{references} to {} in {files}", found.name)
        })
    }

    /// What the panel says, for tests: the summary, then the rows, the selected one after
    /// a `>`.
    #[cfg(test)]
    pub(crate) fn row_texts(&self, cx: &App) -> Vec<String> {
        let rows = self.rows(cx);
        let text = |(index, row): (usize, &Row)| {
            let mark = if self.selected == Some(index) {
                "> "
            } else {
                ""
            };
            let said = match row {
                Row::File(path, count) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    Some(format!("{name} {count}"))
                }
                Row::Reference(reference) => self.with_found(cx, |found| {
                    let reference = &found.references[*reference];
                    let symbol = &reference.text[reference.symbol.clone()];
                    let line = reference.position.line + 1;
                    format!("- {line} {} [{symbol}]", reference.text)
                }),
            };
            format!("{mark}{}", said.unwrap_or_default())
        };
        let rows = rows.iter().enumerate().map(text);
        self.summary(cx).into_iter().chain(rows).collect()
    }
}

impl Render for ReferencesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow(cx);
        let colors = xm_theme::colors(cx);
        let rows = self.rows(cx);
        let said = self.summary(cx);
        let said = said.unwrap_or_else(|| "Find All References lists them here.".into());
        let summary = div().p_2().text_color(colors.text_muted).child(said);
        let list = uniform_list(
            "references",
            rows.len(),
            cx.processor(move |this, range, _, cx| this.render_rows(&rows, range, cx)),
        );
        div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    // Not to the dock around it.
                    this.focus_handle.focus(window);
                    cx.stop_propagation();
                }),
            )
            .size_full()
            .flex()
            .flex_col()
            .text_xs()
            .child(summary)
            .child(list.track_scroll(self.scroll_handle.clone()).flex_1())
    }
}
