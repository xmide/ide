//! The Run and Debug side panel. For now it has one section: the project's breakpoints.
//!
//! The breakpoints are the workspace's (see `breakpoints.rs`); the panel only lists them,
//! by file, and asks the workspace for what the user does to them: enable or not, remove,
//! go to the line.

use std::path::PathBuf;

use gpui::{
    AnyElement, AnyView, App, Context, SharedString, Subscription, WeakEntity, Window, div,
    prelude::*,
};
use xm_project::{Breakpoint, BreakpointId, BreakpointShown};

use crate::{Workspace, breakpoints::breakpoint_says};

/// One breakpoint as the panel lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct BreakpointRow {
    pub id: BreakpointId,
    /// The file, from the project's folder when it is inside it.
    pub file: String,
    /// Counted from zero.
    pub line: usize,
    /// Its condition, hit count and log message, each with its name.
    pub says: String,
    /// Not enabled, verified, or not confirmed by what is being debugged.
    pub shown: BreakpointShown,
}

pub struct DebugPanel {
    workspace: WeakEntity<Workspace>,
    _workspace_changed: Option<Subscription>,
}

impl DebugPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "debug";

    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _window, cx| {
            cx.new(|cx| {
                let changed = workspace
                    .upgrade()
                    .map(|workspace| cx.observe(&workspace, |_, _, cx| cx.notify()));
                Self {
                    workspace,
                    _workspace_changed: changed,
                }
            })
            .into()
        }
    }

    /// Every breakpoint of the project: by file, and in a file by line.
    pub fn rows(&self, cx: &App) -> Vec<BreakpointRow> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let root: Option<PathBuf> = workspace
            .project()
            .map(|project| project.entry(project.root()).path().to_path_buf());
        let breakpoints = workspace.breakpoints();
        let mut rows = Vec::new();
        for file in breakpoints.files() {
            let inside = root.as_ref().and_then(|root| file.strip_prefix(root).ok());
            let name = inside.unwrap_or(file).to_string_lossy().into_owned();
            let unsupported = workspace.unsupported_breakpoint_options(file, cx);
            let mut of_file: Vec<_> = breakpoints.in_file(file).iter().collect();
            // Where each is shown: its line, or the one what is being debugged took it on.
            let line = |id: &BreakpointId, breakpoint: &Breakpoint| {
                breakpoints.shown_line(*id).unwrap_or(breakpoint.line)
            };
            of_file.sort_by_key(|(id, breakpoint)| line(id, breakpoint));
            rows.extend(of_file.into_iter().map(|(id, breakpoint)| BreakpointRow {
                id: *id,
                file: name.clone(),
                line: line(id, breakpoint),
                says: breakpoint_says(breakpoint, &unsupported),
                shown: breakpoints.shown(*id).unwrap_or(BreakpointShown::Verified),
            }));
        }
        rows
    }

    /// A row of the list: a box to enable it or not, how it stands, its file and line,
    /// what it says, and a button to remove it. A click anywhere else on it goes to its line.
    fn render_row(&self, index: usize, row: &BreakpointRow, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let id = row.id;
        let enabled = row.shown != BreakpointShown::Disabled;
        let (icon, color, state) = match row.shown {
            BreakpointShown::Disabled => ("\u{25cf}", colors.breakpoint_disabled, "disabled"),
            BreakpointShown::Unverified => ("\u{25cb}", colors.breakpoint, "unverified"),
            BreakpointShown::Verified => ("\u{25cf}", colors.breakpoint, "verified"),
        };
        let button = |name: String| {
            div()
                .id(SharedString::from(name.clone()))
                .debug_selector(move || name)
                .px_1()
                .rounded_sm()
                .hover(|button| button.bg(colors.list_selection_background))
        };
        let name = std::path::Path::new(&row.file).file_name();
        let name = name.map_or(row.file.clone(), |name| name.to_string_lossy().into_owned());
        let workspace = self.workspace.clone();
        let check = button(format!("breakpoint-check-{index}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let _ = this.workspace.update(cx, |workspace, cx| {
                    workspace.enable_breakpoint(id, !enabled, cx)
                });
            }))
            .child(if enabled { "\u{2611}" } else { "\u{2610}" });
        let remove = button(format!("breakpoint-remove-{index}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let _ = this
                    .workspace
                    .update(cx, |workspace, cx| workspace.remove_breakpoint(id, cx));
            }))
            .child("\u{d7}");
        div()
            .id(SharedString::from(format!("breakpoint-row-{index}")))
            .debug_selector(move || format!("breakpoint-row-{index}"))
            .flex()
            .items_center()
            .gap_1()
            .pl_2()
            .pr_1()
            .hover(|row| row.bg(colors.list_selection_background))
            .on_click(move |_, window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.open_breakpoint(id, window, cx)
                });
            })
            .child(check)
            .child(
                div()
                    .id(SharedString::from(format!("breakpoint-state-{index}")))
                    .debug_selector(move || format!("breakpoint-{state}-{index}"))
                    .text_color(color)
                    .child(icon),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .flex()
                    .gap_2()
                    .child(format!("{name}:{}", row.line + 1))
                    .child(div().text_color(colors.text_muted).child(row.says.clone())),
            )
            .child(remove)
            .into_any_element()
    }
}

impl Render for DebugPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let rows = self.rows(cx);
        let action = |name: &'static str, label: &'static str| {
            div()
                .id(name)
                .debug_selector(move || name.into())
                .px_1()
                .rounded_sm()
                .hover(|button| button.bg(colors.list_selection_background))
                .child(label)
        };
        let all = |enabled: bool| {
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                let _ = this.workspace.update(cx, |workspace, cx| {
                    workspace.enable_all_breakpoints(enabled, cx)
                });
            })
        };
        let actions = div()
            .flex()
            .gap_1()
            .text_color(colors.text_muted)
            .child(action("breakpoints-enable-all", "Enable All").on_click(all(true)))
            .child(action("breakpoints-disable-all", "Disable All").on_click(all(false)))
            .child(
                action("breakpoints-remove-all", "Remove All").on_click(cx.listener(
                    |this, _, _, cx| {
                        let _ = this
                            .workspace
                            .update(cx, |workspace, cx| workspace.remove_all_breakpoints(cx));
                    },
                )),
            );
        let mut list: Vec<AnyElement> = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            // Each file's name stands once, over its breakpoints.
            if index == 0 || rows[index - 1].file != row.file {
                let file = div()
                    .px_2()
                    .pt_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(colors.text_muted)
                    .child(row.file.clone());
                list.push(file.into_any_element());
            }
            list.push(self.render_row(index, row, cx));
        }
        if rows.is_empty() {
            let none = div().px_2().py_1().text_color(colors.text_muted);
            list.push(none.child("No breakpoints.").into_any_element());
        }
        div()
            .id("debug-panel")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_1()
                    .text_xs()
                    .child("BREAKPOINTS")
                    .child(actions),
            )
            .children(list)
    }
}
