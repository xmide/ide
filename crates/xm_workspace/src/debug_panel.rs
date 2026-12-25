//! The Debug side panel: what can be run in the project, what is being debugged,
//! the call stack of the program of the selected debug session, while it is stopped, and
//! the project's breakpoints.
//!
//! What can be run is what the providers said for the workspace's roots (see
//! `run_configurations.rs`), by root; each is started, stopped and started again from its
//! row, which says how its last run stands (see `running.rs`). One that says what it is
//! debugged with is also debugged from its row. Before them stand the compounds of the
//! folder (see `run_compounds.rs`), each run, debugged and stopped whole from its row.
//!
//! What is being debugged is the workspace's debug sessions (see `debug_sessions.rs`),
//! with how each stands. A click selects one, which the variables, the call stack and
//! the controls beside the tabs are then of; each is restarted or stopped from its row.
//!
//! The variables are those of the frame chosen in the call stack (see
//! `debug_variables.rs`): its scopes and, under each scope or variable that is open, what
//! is in it. A click opens or closes one. They have a place of their own that scrolls, as
//! high with many as with none: those of another frame come a moment after it is chosen,
//! and the call stack under them must not move meanwhile, with the mouse on it.
//!
//! The call stack is what the workspace knows of the stop (see `debug_stop.rs`): the
//! threads and, under the one that stopped, its frames, innermost first. A click on a
//! frame goes to its line.
//!
//! The breakpoints are the workspace's (see `breakpoints.rs`); the panel only lists them,
//! by file, and asks the workspace for what the user does to them: enable or not, remove,
//! go to the line.
//!
//! Each of these is a section with a header that folds it (see `debug_sections.rs`).

use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, AnyView, App, ClickEvent, Context, Div, ScrollHandle, SharedString, Stateful,
    Subscription, WeakEntity, Window, div, prelude::*, px, relative,
};
use xm_project::{Breakpoint, BreakpointId, BreakpointShown, DebugSessionId};
use xm_theme::OneLine;

use crate::debug_sections::{Section, name_color, value_color};
use crate::debug_sessions::DebugSessionState;
use crate::debug_stop::{DebugFrame, DebugThread};
use crate::icon_button::{no_row_button, row_button, sign_row_button};
use crate::run_controls::paused_text;
use crate::{PanelButton, RunConfigurations, RunStatus, Workspace, breakpoints::breakpoint_says};
use xm_icons::Icon;

/// How much of the height of the panel the variables have.
const VARIABLES_HEIGHT: f32 = 0.3;

/// The least they have, in a low panel: some four rows.
const VARIABLES_MIN_HEIGHT: f32 = 96.0;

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

/// A debug session as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRow {
    pub id: DebugSessionId,
    /// The name of the configuration it was started on.
    pub name: String,
    pub state: DebugSessionState,
    /// Whether it is the one the variables, the call stack and the controls beside the tabs are of.
    pub selected: bool,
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

/// A scope or a variable as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariableRow {
    /// How deep it is: 0 for a scope.
    pub depth: usize,
    /// What the adapter knows by what is in it.
    pub reference: i64,
    /// Whether it is open, if something is in it.
    pub open: Option<bool>,
    pub name: String,
    /// Empty for a scope.
    pub value: String,
}

/// A row of what can be run as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunRow {
    /// A project root with something to run: what follows is of it.
    Root {
        /// Its folder, from the open folder; the open folder itself by its name.
        name: String,
    },
    Configuration {
        /// Who found it, the root it is of, and its id there.
        owner: String,
        root: PathBuf,
        id: String,
        label: String,
        /// How its last run stands, if it was started.
        status: Option<RunStatus>,
        /// Whether it says what it is debugged with.
        debuggable: bool,
        /// Whether a provider still says it: otherwise it only goes on until it ends, as
        /// what builds a program to debug does.
        said: bool,
    },
}

/// A compound as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompoundRow {
    pub name: String,
    /// Whether something of it is running or being debugged.
    pub going: bool,
    /// Whether something of it says how it is debugged.
    pub debuggable: bool,
}

pub struct DebugPanel {
    /// How far the variables are scrolled in their place.
    variables_scroll: ScrollHandle,
    /// The sections that are folded.
    pub(crate) folded: Vec<Section>,
    workspace: WeakEntity<Workspace>,
    _workspace_changed: Option<Subscription>,
    _runs_changed: Subscription,
}

impl DebugPanel {
    /// The id the panel is registered under.
    pub const ID: &'static str = "debug";

    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register).
    /// What to give [`SidePanelRegistry::set_buttons`](crate::SidePanelRegistry::set_buttons).
    pub fn buttons() -> Vec<PanelButton> {
        let edit = |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let workspace = &panel.workspace;
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.edit_run_configurations(window, cx);
            });
        };
        let add = |panel: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            let workspace = &panel.workspace;
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.add_run_configuration(window, cx);
            });
        };
        vec![
            PanelButton::new("run-add", "Add Run Configuration", Icon::Plus, add),
            PanelButton::new("run-edit", "Edit Run Configurations", Icon::Settings, edit),
        ]
    }

    pub fn build() -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        |workspace, _window, cx| {
            cx.new(|cx| {
                let changed = workspace
                    .upgrade()
                    .map(|workspace| cx.observe(&workspace, |_, _, cx| cx.notify()));
                Self {
                    variables_scroll: ScrollHandle::new(),
                    folded: Vec::new(),
                    workspace,
                    _workspace_changed: changed,
                    _runs_changed: cx.observe_global::<RunConfigurations>(|_, cx| cx.notify()),
                }
            })
            .into()
        }
    }

    /// What can be run, by project root: the configurations the providers said, in their
    /// order, and after them what is still running of a root though it is no longer said.
    /// A root is listed once, with the user's own configurations after the plugins'; a
    /// root with nothing to run is left out.
    pub fn run_rows(&self, cx: &App) -> Vec<RunRow> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let all = cx.try_global::<RunConfigurations>();
        let project = workspace.project();
        let folder = project.map(|project| project.entry(project.root()).path());
        let mut groups: Vec<(&std::path::Path, Vec<RunRow>)> = Vec::new();
        for (owner, root) in workspace.run_roots() {
            let said = all.and_then(|all| all.of(owner, root)).unwrap_or_default();
            let row = |id: &str, label: &str, debuggable: bool, said: bool| RunRow::Configuration {
                owner: owner.into(),
                root: root.into(),
                id: id.into(),
                label: label.into(),
                status: workspace.run_status(owner, root, id).cloned(),
                debuggable,
                said,
            };
            let said_row =
                |it: &crate::RunConfiguration| row(&it.id, &it.label, it.debug.is_some(), true);
            let mut of_root: Vec<_> = said.iter().map(said_row).collect();
            let unsaid = workspace.runs().filter(|run| {
                (run.owner.as_str(), run.root.as_path()) == (owner, root)
                    && run.status == RunStatus::Running
                    && !said.iter().any(|it| it.id == run.id)
            });
            of_root.extend(unsaid.map(|run| row(&run.id, &run.label, false, false)));
            match groups.iter_mut().find(|(its, _)| *its == root) {
                Some((_, rows)) => rows.extend(of_root),
                None => groups.push((root, of_root)),
            }
        }
        let mut rows = Vec::new();
        for (root, of_root) in groups {
            if of_root.is_empty() {
                continue;
            }
            let inside = folder.and_then(|folder| root.strip_prefix(folder).ok());
            let name = match inside {
                Some(inside) if !inside.as_os_str().is_empty() => inside.to_string_lossy(),
                _ => root
                    .file_name()
                    .unwrap_or(root.as_os_str())
                    .to_string_lossy(),
            };
            rows.push(RunRow::Root {
                name: name.into_owned(),
            });
            rows.extend(of_root);
        }
        rows
    }

    /// The compounds of the open folder, in the order of the user's file.
    pub fn compound_rows(&self, cx: &App) -> Vec<CompoundRow> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let row = |it: &crate::RunCompound| {
            let (going, debuggable) = workspace.compound_state(&it.name, cx);
            let name = it.name.clone();
            CompoundRow {
                name,
                going,
                debuggable,
            }
        };
        workspace.run_compounds().iter().map(row).collect()
    }

    /// A compound, with its buttons: run it and, if something of it can be, debug it;
    /// or, while something of it goes, stop it.
    fn render_compound_row(&self, index: usize, row: &CompoundRow, cx: &App) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let name = &row.name;
        let button = |id: String, title: String, drawing: Icon, debug: Option<bool>| {
            let (compound, workspace) = (name.clone(), self.workspace.clone());
            let button = row_button(id, title, drawing, cx).on_click(move |_, window, cx| {
                let _ = workspace.update(cx, |workspace, cx| match debug {
                    Some(debug) => workspace.start_compound(&compound, debug, window, cx),
                    None => workspace.stop_compound(&compound, cx),
                });
            });
            button.into_any_element()
        };
        let start = match row.going {
            true => {
                let (id, title) = (format!("compound-stop-{index}"), format!("Stop {name}"));
                button(id, title, Icon::Square, None)
            }
            false => {
                let (id, title) = (format!("compound-start-{index}"), format!("Run {name}"));
                button(id, title, Icon::Play, Some(false))
            }
        };
        let debug = match row.debuggable && !row.going {
            true => {
                let (id, title) = (format!("compound-debug-{index}"), format!("Debug {name}"));
                button(id, title, Icon::Bug, Some(true))
            }
            false => no_row_button().into_any_element(),
        };
        let says = if row.going { "running" } else { "" };
        div()
            .id(SharedString::from(format!("compound-row-{index}")))
            .pl_2()
            .pr_1()
            .flex()
            .items_center()
            .gap_1()
            .hover(|row| row.bg(colors.list_selection_background))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .flex()
                    .gap_2()
                    .child(row.name.clone())
                    .child(div().text_color(colors.text_muted).child(says)),
            )
            .child(start)
            .child(debug)
            .into_any_element()
    }

    /// A row of what can be run: a root's name, or under it a configuration with how its
    /// last run stands and its buttons: run it or, while it runs, start it again or stop
    /// it; and debug it, if it says with what.
    fn render_run_row(&self, index: usize, row: &RunRow, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let (owner, root, id, label, status, debuggable, said) = match row {
            RunRow::Root { name } => {
                let row = div().px_2().overflow_hidden().whitespace_nowrap();
                let name = row.text_color(colors.text_muted).child(name.clone());
                return name.into_any_element();
            }
            RunRow::Configuration {
                owner,
                root,
                id,
                label,
                status,
                debuggable,
                said,
            } => (owner, root, id, label, status, *debuggable, *said),
        };
        let says = match status {
            None => String::new(),
            Some(RunStatus::Running) => "running".into(),
            Some(RunStatus::Exited(Some(0))) => "done".into(),
            Some(RunStatus::Exited(Some(code))) => format!("exit code {code}"),
            Some(RunStatus::Exited(None)) => "ended".into(),
            Some(RunStatus::Stopped) => "stopped".into(),
            Some(RunStatus::Failed(_)) => "could not start".into(),
        };
        let running = *status == Some(RunStatus::Running);
        type Act = fn(&mut Workspace, &str, &Path, &str, &mut Window, &mut Context<Workspace>);
        let button = |what: &str, title: &str, drawing: Icon, act: Act| {
            let (owner, root, id) = (owner.clone(), root.clone(), id.clone());
            let workspace = self.workspace.clone();
            let (name, title) = (format!("run-{what}-{index}"), format!("{title} {label}"));
            let button = row_button(name, title, drawing, cx).on_click(move |_, window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    act(workspace, &owner, &root, &id, window, cx);
                });
            });
            button.into_any_element()
        };
        let mut buttons = Vec::new();
        if running {
            // Only what is still found can be started again.
            if said {
                buttons.push(button(
                    "restart",
                    "Restart",
                    Icon::RotateCw,
                    |workspace, owner, root, id, _, cx| {
                        workspace.restart_run(owner, root, id, cx);
                    },
                ));
            }
            buttons.push(button(
                "stop",
                "Stop",
                Icon::Square,
                |workspace, owner, root, id, _, _| {
                    workspace.stop_run(owner, root, id);
                },
            ));
        } else {
            buttons.push(button(
                "start",
                "Run",
                Icon::Play,
                |workspace, owner, root, id, _, cx| {
                    workspace.start_run(owner, root, id, cx);
                },
            ));
        }
        buttons.push(match debuggable {
            true => button(
                "debug",
                "Debug",
                Icon::Bug,
                |workspace, owner, root, id, window, cx| {
                    workspace.debug_run(owner, root, id, window, cx);
                },
            ),
            false => no_row_button().into_any_element(),
        });
        div()
            .id(SharedString::from(format!("run-row-{index}")))
            .debug_selector(move || format!("run-row-{index}"))
            .pl_5()
            .pr_1()
            .flex()
            .items_center()
            .gap_1()
            .hover(|row| row.bg(colors.list_selection_background))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .flex()
                    .gap_2()
                    .child(label.clone())
                    .child(div().text_color(colors.text_muted).child(says)),
            )
            .children(buttons)
            .into_any_element()
    }

    /// What is being debugged from the window, in the order it was started.
    pub fn sessions(&self, cx: &App) -> Vec<SessionRow> {
        let Some(workspace) = self.workspace.upgrade() else {
            return Vec::new();
        };
        let workspace = workspace.read(cx);
        let selected = workspace.selected_debug_session();
        let sessions = workspace.debug_sessions().into_iter();
        let row = |session: crate::RunningDebugSession| SessionRow {
            id: session.id,
            name: session.configuration.to_string(),
            state: session.state,
            selected: selected == Some(session.id),
        };
        sessions.map(row).collect()
    }

    /// A debug session: its name, how it stands, and its buttons, to restart it and to
    /// stop it. A click anywhere else on it selects it.
    fn render_session_row(&self, row: &SessionRow, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let id = row.id;
        let number = id.0;
        let says = match row.state {
            DebugSessionState::Starting => "starting",
            DebugSessionState::Running => "running",
            DebugSessionState::Stopped => "paused",
        };
        let button =
            |what: &str, title: &str, drawing: Icon, act: fn(&mut Workspace, DebugSessionId)| {
                let name = format!("debug-session-{what}-{number}");
                let title = format!("{title} {}", row.name);
                row_button(name, title, drawing, cx).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let _ = this.workspace.update(cx, |workspace, _| act(workspace, id));
                }))
            };
        let restart = Workspace::restart_debug_session;
        let restart = button("restart", "Restart", Icon::RotateCw, restart);
        let stop = button("stop", "Stop", Icon::Square, Workspace::stop_debug_session);
        let workspace = self.workspace.clone();
        div()
            .id(SharedString::from(format!("debug-session-{number}")))
            .debug_selector(move || format!("debug-session-{number}"))
            .when(row.selected, |row| row.bg(colors.list_selection_background))
            .pl_5()
            .pr_1()
            .flex()
            .items_center()
            .gap_1()
            .hover(|row| row.bg(colors.list_selection_background))
            .on_click(move |_, window, cx| {
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.select_debug_session(id, window, cx);
                });
            })
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .flex()
                    .gap_2()
                    .child(row.name.clone())
                    .child(div().text_color(colors.text_muted).child(says)),
            )
            .child(restart)
            .child(stop)
            .into_any_element()
    }

    /// The variables of the frame chosen in the call stack: its scopes and, under each
    /// scope or variable that is open, what is in it. Empty unless the program is stopped.
    pub fn variables(&self, cx: &App) -> Vec<VariableRow> {
        let workspace = self.workspace.upgrade();
        let Some(stop) = workspace.as_ref().and_then(|it| it.read(cx).debug_stop()) else {
            return Vec::new();
        };
        let all = &stop.variables;
        let mut rows = Vec::new();
        for scope in &all.scopes {
            let open = all.children.contains_key(&scope.reference);
            rows.push(VariableRow {
                depth: 0,
                reference: scope.reference,
                open: Some(open),
                name: scope.name.clone(),
                value: String::new(),
            });
            if open {
                rows.extend(all.rows_in(scope.reference, 1));
            }
        }
        rows
    }

    fn render_variable_row(&self, index: usize, row: &VariableRow, cx: &App) -> AnyElement {
        let reference = row.reference;
        let workspace = self.workspace.clone();
        let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.open_variables(reference, cx);
            });
        };
        render_variable("variable", index, row, open, cx)
            .px_2()
            .whitespace_nowrap()
            .into_any_element()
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
                let workspace = self.workspace.upgrade();
                let stop = workspace.as_ref().and_then(|it| it.read(cx).debug_stop());
                let why = stop.filter(|_| *stopped).map(|stop| {
                    let why = paused_text(Some(&stop.reason));
                    div()
                        .max_w(relative(0.6))
                        .one_line()
                        .debug_selector(|| "call-stack-why".into())
                        .text_xs()
                        .text_color(colors.debug_stopped_line)
                        .child(why)
                });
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
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().one_line().child(name.clone()))
                    .children(why)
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
                // At the end: the file, and its line in a mark.
                let place = place.as_deref().and_then(|place| place.rsplit_once(':'));
                let place = place.map(|(file, line)| {
                    let line = div()
                        .px_1()
                        .rounded(px(4.0))
                        .bg(colors.border)
                        .child(line.to_owned());
                    div()
                        .debug_selector(move || format!("call-stack-place-{thread}-{index}"))
                        .flex_none()
                        .max_w(relative(0.6))
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(colors.text_muted)
                        .child(div().min_w_0().one_line().child(file.to_owned()))
                        .child(line)
                });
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
                    .items_center()
                    .gap_2()
                    .hover(|row| row.bg(colors.list_selection_background))
                    .on_click(move |_, window, cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            workspace.go_to_frame(thread, index, window, cx)
                        });
                    })
                    .child(div().flex_1().min_w_0().one_line().child(name.clone()))
                    .children(place)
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

/// A row of the variables, the `index`th of `list`: indented by its depth, with a
/// mark if something is in it, which a click opens or closes with `open`.
pub(crate) fn render_variable(
    list: &'static str,
    index: usize,
    row: &VariableRow,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let colors = xm_theme::colors(cx);
    let mark = match row.open {
        Some(true) => "\u{25be}",
        Some(false) => "\u{25b8}",
        None => "",
    };
    #[allow(clippy::cast_precision_loss)]
    let indent = px(12.0 * row.depth as f32);
    let color = value_color(&row.value, &colors).unwrap_or(colors.text_muted);
    let value = div().min_w_0().text_color(color);
    // A scope is no variable.
    let name = match row.depth == 0 && row.value.is_empty() {
        true => div(),
        false => div().text_color(name_color(cx)),
    };
    div()
        .id(SharedString::from(format!("{list}-{index}")))
        .debug_selector(move || format!("{list}-{index}"))
        .flex()
        .gap_1()
        .overflow_hidden()
        .when(row.open.is_some(), |element| {
            element
                .hover(|row| row.bg(colors.list_selection_background))
                .on_click(open)
        })
        .child(div().ml(indent).w_3().flex_none().child(mark))
        .child(name.flex_none().child(row.name.clone()))
        .child(value.child(row.value.clone()))
}

impl Render for DebugPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let rows = self.rows(cx);
        // Those of a header are not a click on it.
        type Act = fn(&mut Workspace, &mut Context<Workspace>);
        let act = |act: Act| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                let _ = this.workspace.update(cx, act);
            })
        };
        let sign = |name: &str, title: &str, sign: &'static str, does: Act| {
            let button = sign_row_button(name.into(), title.into(), sign, cx);
            button.on_click(act(does)).into_any_element()
        };
        let actions = match rows.is_empty() {
            true => Vec::new(),
            false => vec![
                sign(
                    "breakpoints-enable-all",
                    "Enable All Breakpoints",
                    "\u{2611}",
                    |it, cx| it.enable_all_breakpoints(true, cx),
                ),
                sign(
                    "breakpoints-disable-all",
                    "Disable All Breakpoints",
                    "\u{2610}",
                    |it, cx| it.enable_all_breakpoints(false, cx),
                ),
                sign(
                    "breakpoints-remove-all",
                    "Remove All Breakpoints",
                    "\u{d7}",
                    Workspace::remove_all_breakpoints,
                ),
            ],
        };
        let refresh = row_button(
            "run-refresh".into(),
            "Refresh What Can Be Run".into(),
            Icon::RotateCw,
            cx,
        );
        let refresh = refresh.on_click(act(Workspace::refresh_run_configurations));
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
        // The variables and the call stack stand over the breakpoints while the program
        // is stopped.
        let call_stack = self.call_stack(cx);
        let mut sections: Vec<AnyElement> = Vec::new();
        let mut on_stop: Vec<AnyElement> = Vec::new();
        if !call_stack.is_empty() {
            let variables = self.variables(cx);
            let rows = variables.iter().enumerate();
            let rows = rows.map(|(index, row)| self.render_variable_row(index, row, cx));
            let scroll = self.variables_scroll.clone();
            let place = div()
                .id("debug-variables")
                .debug_selector(|| "debug-variables".into())
                .h(relative(VARIABLES_HEIGHT))
                .min_h(px(VARIABLES_MIN_HEIGHT))
                .overflow_y_scroll()
                .track_scroll(&self.variables_scroll)
                // GPUI would scroll the panel around them with the same wheel.
                .on_scroll_wheel(move |_, _, cx| {
                    if scroll.max_offset().height > px(0.0) {
                        cx.stop_propagation();
                    }
                })
                .children(rows);
            let variables = vec![place.into_any_element()];
            let rows = call_stack.iter();
            let stack = rows
                .map(|row| self.render_call_stack_row(row, cx))
                .collect();
            on_stop.extend(self.render_section(Section::Variables, Vec::new(), variables, cx));
            on_stop.extend(self.render_section(Section::CallStack, Vec::new(), stack, cx));
        }
        // What can be run stands first, when there is something.
        let run_rows = self.run_rows(cx);
        let mut run: Vec<AnyElement> = Vec::new();
        let compounds = self.compound_rows(cx);
        for (index, row) in compounds.iter().enumerate() {
            run.push(self.render_compound_row(index, row, cx));
        }
        for (index, row) in run_rows.iter().enumerate() {
            run.push(self.render_run_row(index, row, cx));
        }
        if !run.is_empty() {
            let refresh = vec![refresh.into_any_element()];
            sections.extend(self.render_section(Section::Run, refresh, run, cx));
        }
        // Then what is being debugged, while something is.
        let sessions = self.sessions(cx);
        if !sessions.is_empty() {
            let rows = sessions.iter();
            let rows = rows.map(|row| self.render_session_row(row, cx)).collect();
            sections.extend(self.render_section(Section::Sessions, Vec::new(), rows, cx));
        }
        sections.extend(on_stop);
        sections.extend(self.render_section(Section::Breakpoints, actions, list, cx));
        div()
            .id("debug-panel")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .children(sections)
    }
}
