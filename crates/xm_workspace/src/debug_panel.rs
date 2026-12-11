//! The Run and Debug side panel: the call stack of the program being debugged, while it
//! is stopped, and the project's breakpoints.
//!
//! The call stack is what the workspace knows of the stop (see `debug_stop.rs`): the
//! threads and, under the one that stopped, its frames, innermost first. A click on a
//! frame goes to its line.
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

use crate::debug_stop::{DebugFrame, DebugThread};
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

/// A row of the call stack as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallStackRow {
    Thread {
        id: i64,
        name: String,
        /// Whether it is the one that stopped the program: its frames follow, as do
        /// those of another thread the user opened.
        stopped: bool,
    },
    Frame {
        thread: i64,
        /// Which frame of the thread, counted from the innermost.
        index: usize,
        /// Whether it is the one the user went to last.
        chosen: bool,
        name: String,
        /// Its file's name and its line counted from 1, if it is in a file.
        place: Option<String>,
    },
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

    /// The call stack of the program being debugged: empty unless it is stopped.
    pub fn call_stack(&self, cx: &App) -> Vec<CallStackRow> {
        let workspace = self.workspace.upgrade();
        let Some(stop) = workspace.as_ref().and_then(|it| it.read(cx).debug_stop()) else {
            return Vec::new();
        };
        let frame = |thread: i64, index: usize, frame: &DebugFrame| {
            let name = frame.file.as_ref().and_then(|file| file.file_name());
            let name = name.map(|name| name.to_string_lossy());
            CallStackRow::Frame {
                thread,
                index,
                chosen: stop.chosen == Some((thread, index)),
                name: frame.name.clone(),
                place: name.map(|name| format!("{name}:{}", frame.line + 1)),
            }
        };

        let mut rows = Vec::new();
        // The thread that stopped is listed even if the adapter has not named it (yet).
        let known = |thread: &DebugThread| Some(thread.id) == stop.thread;
        let unnamed = stop.thread.filter(|_| !stop.threads.iter().any(known));
        let unnamed = unnamed.map(|id| DebugThread {
            id,
            name: format!("Thread {id}"),
        });
        for thread in unnamed.iter().chain(&stop.threads) {
            let stopped = Some(thread.id) == stop.thread;
            rows.push(CallStackRow::Thread {
                id: thread.id,
                name: thread.name.clone(),
                stopped,
            });
            let frames = stop.stack(thread.id).unwrap_or_default().iter().enumerate();
            rows.extend(frames.map(|(index, it)| frame(thread.id, index, it)));
        }
        rows
    }

    /// A row of the call stack: a thread, which a click opens or closes, or under it a
    /// frame, which a click goes to.
    fn render_call_stack_row(&self, row: &CallStackRow, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        match row {
            CallStackRow::Thread { id, name, stopped } => {
                let state = if *stopped { "paused" } else { "" };
                let id = *id;
                let workspace = self.workspace.clone();
                div()
                    .id(SharedString::from(format!("call-stack-thread-{id}")))
                    .debug_selector(move || format!("call-stack-thread-{id}"))
                    .hover(|row| row.bg(colors.list_selection_background))
                    .on_click(move |_, _, cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            workspace.open_thread(id, cx);
                        });
                    })
                    .px_2()
                    .flex()
                    .gap_2()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(name.clone())
                    .child(div().text_color(colors.text_muted).child(state))
                    .into_any_element()
            }
            CallStackRow::Frame {
                thread,
                index,
                chosen,
                name,
                place,
            } => {
                let (thread, index) = (*thread, *index);
                let workspace = self.workspace.clone();
                div()
                    .id(SharedString::from(format!(
                        "call-stack-frame-{thread}-{index}"
                    )))
                    .debug_selector(move || format!("call-stack-frame-{thread}-{index}"))
                    .when(*chosen, |row| row.bg(colors.list_selection_background))
                    .pl_5()
                    .pr_2()
                    .flex()
                    .gap_2()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .hover(|row| row.bg(colors.list_selection_background))
                    .on_click(move |_, window, cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            workspace.go_to_frame(thread, index, window, cx)
                        });
                    })
                    .child(name.clone())
                    .child(
                        div()
                            .text_color(colors.text_muted)
                            .child(place.clone().unwrap_or_default()),
                    )
                    .into_any_element()
            }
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
        // The call stack stands over the breakpoints while there is one.
        let call_stack = self.call_stack(cx);
        let mut stack: Vec<AnyElement> = Vec::new();
        if !call_stack.is_empty() {
            let title = div().px_2().py_1().text_xs().child("CALL STACK");
            stack.push(title.into_any_element());
        }
        for row in &call_stack {
            stack.push(self.render_call_stack_row(row, cx));
        }
        div()
            .id("debug-panel")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .children(stack)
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
