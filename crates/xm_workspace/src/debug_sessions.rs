//! Debug sessions: which debuggers can be started, and the sessions of this window.
//!
//! Whoever knows a debugger that has a debug adapter (a plugin, from its manifest,
//! decision-34) declares it in the [`DebuggerRegistry`]: the languages it debugs, the
//! adapter's program, and the configurations it can be started on. Start Debugging starts
//! a configuration of a declared debugger for the language of the file in the active tab,
//! with the adapter running in the folder of that file's project. Where there are several
//! to start the user chooses one from a list, once: the choice is kept for the project,
//! with what is open in the folder, until Start Debugging With... is used to choose again.
//!
//! A run configuration that says what it is debugged with (see `run_configurations.rs`)
//! is debugged from its row of the Debug panel: the debugger it names is started
//! in the configuration's root, with the arguments the configuration gives its adapter.
//!
//! A session lasts while its adapter runs: it begins in the project's breakpoints when the
//! adapter is started, and ends there when the adapter's process ends, whether Stop
//! Debugging asked for it, the program being debugged finished, or the adapter died, of
//! which the user is told. The sessions are stopped when another folder is opened and when
//! the window closes.
//!
//! Several sessions can run at once, each with its adapter; only what is already being
//! debugged in the same folder is not started again. One of them is the selected one: the
//! one started last, or the one whose program stopped last, unless the user selects
//! another; when it ends, another takes its place. The stop that is shown, the step
//! controls and the status bar are those of the selected session. Each can be stopped on
//! its own, and restarted: stopped, and started again on what it was started on once its
//! adapter has ended.
//!
//! A session is told where to stop: once its adapter is ready to be configured it is sent
//! the enabled breakpoints of every file it stops in, file by file (`setBreakpoints`), and
//! those of a file again each time they change. It stops in the files written in a
//! language of its debugger that are inside the folder it runs in, at any depth: also
//! those of a project root nested in it, which may have a session of its own. Only the
//! sessions that stop in a file are waited for to confirm its breakpoints. What the
//! adapter answers about each is kept with the breakpoints, which are drawn by it. An
//! adapter may change its mind later, as when the code a breakpoint is in gets loaded: it
//! says so (a `breakpoint` event) by the id its answer gave the breakpoint. A condition,
//! hit count or log message is sent only to an adapter that says it can honour it; where
//! one cannot, the breakpoint is shown to have something that will not be done.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext, Context, Global, SharedString, Task, Window};
use serde_json::{Value, json};
use xm_dap::{AdapterEvent, AdapterSpec, DebugAdapter, Exit, ResponseError};
use xm_project::{BreakpointId, BreakpointState, Breakpoints, DebugSessionId, is_in_folder};

pub use xm_dap::Start as DebugStart;

use crate::breakpoint_edit::BreakpointOption;
use crate::debug_builds::DebugBuild;
use crate::debug_changes::CodeChanges;
use crate::debug_control::DebugControl;
use crate::debug_stop::{DebugStop, StopAnswer};
use crate::debug_variables::VariablesAnswer;
use crate::debug_waits::WaitingRun;
use crate::missing_program::{
    NeverReady, how_to_get, how_to_get_if_missing, never_ready, not_installed,
};
use crate::output::OutputChannels;
use crate::run_before::ThenDo;
use crate::{
    CommandPalette, Notification, NotificationLevel, PaletteEvent, RunConfiguration,
    RunConfigurations, RunDebug, Workspace, language_id, notify,
};

/// Makes the arguments of a configuration: it is given a function that says what each
/// variable is, by name (`file`, `root`).
pub type DebugArguments = Rc<dyn Fn(&dyn Fn(&str) -> String) -> Value>;

/// Something a debugger can be started on.
#[derive(Clone)]
pub struct DeclaredDebugConfiguration {
    /// Its name for the user.
    pub name: SharedString,
    pub start: DebugStart,
    /// What the adapter is told with the request, in its own terms.
    pub arguments: DebugArguments,
}

/// A debugger with a debug adapter, as someone declared it.
#[derive(Clone)]
pub struct DeclaredDebugger {
    /// Who declared it: a plugin's id.
    pub owner: Arc<str>,
    /// The owner's name for the user, which problems with the debugger are reported under.
    pub owner_name: SharedString,
    /// Unique among the owner's debuggers.
    pub id: Arc<str>,
    /// The ids of the languages it debugs.
    pub languages: Vec<String>,
    /// The adapter: a path, or a name looked up in `PATH`.
    pub program: String,
    pub args: Vec<String>,
    /// How to get the adapter, a line for the user when it is not there.
    pub install: Option<String>,
    /// What Start Debugging starts it on; without any, only run configurations do.
    pub configurations: Vec<DeclaredDebugConfiguration>,
    /// Which fields of a launch take what a run configuration has.
    pub launch: DebugLaunchFields,
    /// What its adapter is told with an attach to the process with the id given, in the
    /// open folder given as `root`: without it, it is not attached to a process the user
    /// chooses among those that run (decision-85).
    pub attach: Option<DebugAttach>,
    /// For a debugger of programs that wait for it (decision-87): the line by which such
    /// a program says that it waits. See `debug_waits.rs`.
    pub ready: Option<regex::Regex>,
    /// The request of its adapter that applies changed code to the program (decision-93),
    /// if it has one. See `debug_changes.rs`.
    pub apply_changes: Option<String>,
}

/// What an adapter is told with an attach to the process with that id; its texts are
/// filled as those of [`DebugArguments`].
pub type DebugAttach = Rc<dyn Fn(u32, &dyn Fn(&str) -> String) -> Value>;

/// The names an adapter gives, in the arguments of a launch, to what every program is
/// started with (decision-56). A run configuration that is debugged has those filled from
/// its own program, arguments, folder and environment where its debug part leaves them
/// out: see [`DebugLaunchFields::fill`]. One the debugger does not name is never filled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DebugLaunchFields {
    pub program: Option<String>,
    pub args: Option<String>,
    pub cwd: Option<String>,
    pub env: Option<String>,
    /// Whether the environment is a list of `NAME=value` texts, and not an object.
    pub env_as_list: bool,
}

impl DebugLaunchFields {
    /// Fills in `arguments`, what the adapter is told with a launch, what `run` is run
    /// with in `root`, where `arguments` does not say it already.
    ///
    /// The folder and the environment are the program's however it is started. The
    /// program and its arguments are filled only together, and only if `arguments` names no
    /// program: one that does debugs something else than what the configuration runs (what
    /// `cargo run` builds, say), and the arguments of the one are not those of the other.
    pub fn fill(&self, arguments: &mut serde_json::Value, run: &RunConfiguration, root: &Path) {
        use serde_json::Value;
        if arguments.is_null() {
            *arguments = Value::Object(serde_json::Map::new());
        }
        let Value::Object(told) = arguments else {
            return;
        };
        let text = |path: &Path| Value::String(path.to_string_lossy().into_owned());
        let cwd = run
            .cwd
            .as_ref()
            .map_or(root.to_path_buf(), |cwd| root.join(cwd));
        if let Some(program) = self.program.as_ref().filter(|it| !told.contains_key(*it)) {
            // A name is looked for in the PATH by the adapter too; a path is from the folder.
            let is_path = Path::new(&run.program).components().count() > 1;
            let path = if is_path {
                cwd.join(&run.program)
            } else {
                run.program.clone().into()
            };
            told.insert(program.clone(), text(&path));
            if let Some(args) = self.args.as_ref().filter(|it| !told.contains_key(*it)) {
                told.insert(args.clone(), run.args.clone().into());
            }
        }
        if let Some(field) = self.cwd.as_ref().filter(|it| !told.contains_key(*it)) {
            told.insert(field.clone(), text(&cwd));
        }
        let field = self.env.as_ref().filter(|it| !told.contains_key(*it));
        if let Some(field) = field.filter(|_| !run.env.is_empty()) {
            let env = run.env.iter();
            let env = match self.env_as_list {
                true => env.map(|(name, value)| format!("{name}={value}")).collect(),
                false => Value::Object(
                    env.map(|(name, value)| (name.clone(), value.clone().into()))
                        .collect(),
                ),
            };
            told.insert(field.clone(), env);
        }
    }
}

/// The debuggers that can be started, in declaration order.
#[derive(Default)]
pub struct DebuggerRegistry {
    debuggers: Vec<DeclaredDebugger>,
}

impl Global for DebuggerRegistry {}

impl DebuggerRegistry {
    pub fn register(&mut self, debugger: DeclaredDebugger) {
        self.debuggers.push(debugger);
    }

    /// The debuggers that can be started, in declaration order.
    pub fn debuggers(&self) -> &[DeclaredDebugger] {
        &self.debuggers
    }

    /// Removes every debugger of `owner`, as when a plugin is unloaded. What is being
    /// debugged with them goes on.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.debuggers.retain(|debugger| &*debugger.owner != owner);
    }
}

/// Something Start Debugging can start: a debugger, on one of its configurations.
pub(crate) type DebugCandidate = (DeclaredDebugger, DeclaredDebugConfiguration);

/// How far a debug session has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugSessionState {
    /// Its adapter runs and is being greeted and told what to debug.
    Starting,
    /// The adapter launched the program, or attached to it.
    Running,
    /// The program is stopped: see `debug_stop.rs`.
    Stopped,
}

/// A debug session of a workspace, for whoever wants to show or check them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningDebugSession {
    pub id: DebugSessionId,
    pub owner: Arc<str>,
    pub debugger: Arc<str>,
    /// The name of the configuration it was started on.
    pub configuration: SharedString,
    pub state: DebugSessionState,
    /// The id of its adapter's process.
    pub process: u32,
}

/// A session this workspace started.
pub(crate) struct DebugSession {
    pub(crate) id: DebugSessionId,
    owner: Arc<str>,
    pub(crate) owner_name: SharedString,
    debugger: Arc<str>,
    pub(crate) configuration: SharedString,
    /// The folder its adapter runs in.
    root: PathBuf,
    /// The file it was started for (none for a run configuration), and what on: what it
    /// is started on again, in its folder.
    started_on: (PathBuf, DebugCandidate),
    /// What built its program, to do it again.
    build: Option<DebugBuild>,
    /// The run whose program it debugs, where the program was started first and waited
    /// for it (see `debug_waits.rs`): they end together.
    waiting: Option<WaitingRun>,
    /// Whether it is to be started again when its adapter has ended.
    restarting: bool,
    /// The ids of the languages its debugger debugs.
    languages: Vec<String>,
    /// The id of the output channel with what the program and the adapter print.
    channel: SharedString,
    /// Who printed the last of it.
    printed_by: Option<Printer>,
    pub(crate) state: DebugSessionState,
    /// Where the program is stopped, if it is, and which of the session's stops it is.
    pub(crate) stop: Option<(u64, DebugStop)>,
    /// How many times the program stopped.
    pub(crate) stops: u64,
    /// Whether the adapter said it can be told the breakpoints.
    configurable: bool,
    /// By file, which of the requests with its breakpoints was the last: the only one
    /// whose answer counts.
    breakpoints_sent: HashMap<PathBuf, u64>,
    /// How many of those requests were sent.
    breakpoint_requests: u64,
    /// By file, what the adapter calls the breakpoints in its last answer that counts:
    /// its id of each. None for a file whose breakpoints were sent and not answered yet.
    adapter_ids: HashMap<PathBuf, Vec<(i64, BreakpointId)>>,
    /// The changed code it was asked to apply.
    pub(crate) changes: CodeChanges,
    /// Dropping it ends the process, unless it was told to stop.
    pub(crate) adapter: DebugAdapter,
    /// Where what happens to the session on other threads is put.
    pub(crate) news: async_channel::Sender<SessionNews>,
    /// Brings that news to this thread.
    _events: Task<()>,
}

/// Who prints to the channel of a session. What one prints never goes on with a line that
/// another left open.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Printer {
    Program,
    Debugger,
    /// The debugger too, with something the user should not miss: a whole text each time,
    /// whether it ends its line or not.
    DebuggerWarning,
    AdapterError,
}

impl DebugSession {
    /// Adds what `printer` printed to the channel of the session.
    pub(crate) fn print(&mut self, printer: Printer, text: &str, cx: &mut App) {
        if text.is_empty() {
            return;
        }
        let channels = cx.default_global::<OutputChannels>();
        let goes_on = self.printed_by == Some(printer) && printer != Printer::DebuggerWarning;
        if !goes_on {
            channels.end_line(&self.channel);
        }
        self.printed_by = Some(printer);
        channels.append(&self.channel, text);
    }
}

/// What happens to a session on the threads of its adapter.
pub(crate) enum SessionNews {
    Adapter(AdapterEvent),
    Breakpoints(BreakpointsAnswer),
    /// The threads of the stopped program.
    Threads(StopAnswer),
    /// The stack of a thread of the stopped program.
    Stack(StopAnswer),
    /// The scopes of a frame, or what is in one of them or in a variable.
    Variables(VariablesAnswer),
    /// The adapter answered a request to continue or step: what was asked and why not, if it
    /// refused.
    Resumed(StopAnswer, Option<(DebugControl, String)>),
    /// The threads of the running program, asked for in order to pause it. `None` if the
    /// adapter refused, or is gone.
    ThreadsToPause(Option<Value>),
    /// The adapter answered the request to apply changed code: why not, if it refused.
    ChangesApplied(Result<Value, String>),
}

/// The adapter answered a request with the breakpoints of a file.
pub(crate) struct BreakpointsAnswer {
    file: PathBuf,
    /// Which request to the session it answers.
    request: u64,
    /// The breakpoints it was told, in the order of the request and of the answer.
    ids: Vec<BreakpointId>,
    /// What it says. `None` if it refused, or is gone.
    body: Option<Value>,
}

impl Workspace {
    /// The debug sessions of this window, in the order they were started.
    pub fn debug_sessions(&self) -> Vec<RunningDebugSession> {
        let shown = |session: &DebugSession| RunningDebugSession {
            id: session.id,
            owner: session.owner.clone(),
            debugger: session.debugger.clone(),
            configuration: session.configuration.clone(),
            state: session.state,
            process: session.adapter.process_id(),
        };
        self.debug_sessions.iter().map(shown).collect()
    }

    /// The session the stop shown, the step controls and the status bar are of, while
    /// something is being debugged.
    pub fn selected_debug_session(&self) -> Option<DebugSessionId> {
        self.selected_debug_session
    }

    pub(crate) fn selected_session(&self) -> Option<&DebugSession> {
        let selected = self.selected_debug_session?;
        let mut sessions = self.debug_sessions.iter();
        sessions.find(|session| session.id == selected)
    }

    pub(crate) fn selected_session_mut(&mut self) -> Option<&mut DebugSession> {
        let selected = self.selected_debug_session?;
        let mut sessions = self.debug_sessions.iter_mut();
        sessions.find(|session| session.id == selected)
    }

    /// Selects the session `id`: where its program is stopped, if it is, is shown in
    /// place of what was. Nothing, if the session is over.
    pub fn select_debug_session(
        &mut self,
        id: DebugSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.debug_sessions.iter().any(|session| session.id == id) {
            return;
        }
        self.selected_debug_session = Some(id);
        self.show_selected_stop(window, cx);
        cx.notify();
    }

    /// What the status bar says while something is being debugged: how the selected
    /// session is doing, and how many more there are.
    pub(crate) fn debug_status(&self) -> Option<SharedString> {
        let session = self.selected_session()?;
        let name = &session.configuration;
        let status = match session.state {
            DebugSessionState::Starting => format!("Starting debugger: {name}"),
            DebugSessionState::Running => format!("Debugging: {name}"),
            DebugSessionState::Stopped => format!("Paused: {name}"),
        };
        Some(match self.debug_sessions.len() - 1 {
            0 => status.into(),
            others => format!("{status} (+{others})").into(),
        })
    }

    /// Start Debugging: on the file of the active tab, with a debugger declared for its
    /// language. With several, or several things one can be started on, the one chosen
    /// last for the file's project is started, and the first time the user chooses from
    /// a list. Where the debuggers of the language are only for run configurations
    /// (decision-51), what is chosen beside the tabs is debugged (see `run_controls.rs`).
    /// Where nothing can be started, the user is told why. While the program
    /// of the selected session is stopped, it continues instead.
    pub fn start_debugging(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.debug_control_applies(DebugControl::Continue) {
            return self.debug_control(DebugControl::Continue);
        }
        self.begin_debugging(false, window, cx);
    }

    /// Start Debugging With...: as Start Debugging, but the user chooses again.
    pub fn start_debugging_with(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_debugging(true, window, cx);
    }

    fn begin_debugging(&mut self, choose: bool, window: &mut Window, cx: &mut Context<Self>) {
        let started = self.start_or_choose(choose, window, cx);
        self.say_debug_refusal(started, cx);
    }

    pub(crate) fn say_debug_refusal(
        &mut self,
        started: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if let Err(refusal) = started {
            let level = NotificationLevel::Info;
            notify(Notification::new(level, "Debug", refusal), cx);
        }
    }

    /// Starts what there is to start on the file of the active tab, or what was chosen
    /// for its project; else, or to `choose` again, shows the list to choose from.
    fn start_or_choose(
        &mut self,
        choose: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let view = self.area.pane.read(cx).active_id();
        let editor = view.and_then(|view| self.editor_of(view, cx));
        let view = editor.map(|editor| editor.entity_id());
        let mut files = self.open_files.iter();
        let file = files.find(|file| view.is_some_and(|view| file.views.contains(&view)));
        let Some(file) = file.map(|file| file.path.clone()) else {
            return Err("Open the file to debug in the text editor first.".to_string());
        };
        let language = language_id(&file, cx);
        let registry = cx.try_global::<DebuggerRegistry>();
        let debuggers = registry.iter().flat_map(|registry| &registry.debuggers);
        let debuggers = debuggers.filter(|debugger| {
            let language = language.as_deref();
            language.is_some_and(|language| debugger.languages.iter().any(|id| id == language))
        });
        let debuggers: Vec<&DeclaredDebugger> = debuggers.collect();
        let candidates = debuggers.iter().flat_map(|debugger| {
            let configurations = debugger.configurations.iter();
            configurations.map(|configuration| ((*debugger).clone(), configuration.clone()))
        });
        let mut candidates: Vec<DebugCandidate> = candidates.collect();
        if candidates.is_empty() {
            return Err(match language {
                // Its debuggers are for what can be run: what is chosen beside the tabs.
                Some(language) if !debuggers.is_empty() => {
                    return self.debug_chosen_run(&language, window, cx);
                }
                Some(language) => {
                    format!("No installed debugger can be started on {language} files.")
                }
                None => "No installed debugger can be started on this kind of file.".to_string(),
            });
        }
        if candidates.len() == 1 {
            return self.start_debug_session(&file, candidates.remove(0), window, cx);
        }
        let (_, root) = self.debug_place(&file);
        let mut choices = self.debug_choices.iter();
        let choice = choices.find(|choice| choice.root == root && !choose);
        let chosen = choice.and_then(|choice| {
            candidates.iter().position(|(debugger, configuration)| {
                *debugger.owner == *choice.owner
                    && *debugger.id == *choice.debugger
                    && configuration.name.as_ref() == choice.configuration
            })
        });
        if let Some(chosen) = chosen {
            return self.start_debug_session(&file, candidates.remove(chosen), window, cx);
        }

        let title = |(debugger, configuration): &DebugCandidate| {
            SharedString::from(format!("{}: {}", debugger.id, configuration.name))
        };
        let item = |(index, it): (usize, &DebugCandidate)| (index.to_string().into(), title(it));
        let items: Vec<(SharedString, SharedString)> =
            candidates.iter().enumerate().map(item).collect();
        self.file_finder = None;
        let picker = cx.new(|cx| CommandPalette::pick(items, "Debug with what", window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let chosen = match event {
                    PaletteEvent::Confirmed(id) => {
                        id.parse().ok().and_then(|it: usize| candidates.get(it))
                    }
                    PaletteEvent::Dismissed => None,
                };
                let Some((debugger, configuration)) = chosen.cloned() else {
                    return;
                };
                // From now on this is what the project is debugged with.
                this.debug_choices.retain(|choice| choice.root != root);
                this.debug_choices.push(xm_project::DebugChoice {
                    root: root.clone(),
                    owner: debugger.owner.to_string(),
                    debugger: debugger.id.to_string(),
                    configuration: configuration.name.to_string(),
                });
                this.save_session(cx);
                let candidate = (debugger, configuration);
                let started = this.start_debug_session(&file, candidate, window, cx);
                this.say_debug_refusal(started, cx);
            },
        );
        self.command_palette = Some((picker, subscription));
        cx.notify();
        Ok(())
    }

    /// Debugs the run configuration `id` that `owner` found in `root`, with what it says
    /// it is debugged with: a session of that debugger, in the root, once it is built if
    /// it says how. Where it cannot be, the user is told why. What it says runs before it
    /// is run first (see `run_before.rs`).
    pub fn debug_run(
        &mut self,
        owner: &str,
        root: &Path,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .start_before(owner, root, id, ThenDo::Debug, cx)
            .is_none()
        {
            self.debug_run_alone(owner, root, id, window, cx);
        }
    }

    /// [`Self::debug_run`], without what runs before it.
    pub(crate) fn debug_run_alone(
        &mut self,
        owner: &str,
        root: &Path,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = cx.try_global::<RunConfigurations>();
        let found = all.and_then(|all| all.of(owner, root));
        let found = found.and_then(|all| all.iter().find(|it| it.id == id));
        match found.map(|it| (it.clone(), it.debug.clone())) {
            None => self.say_debug_refusal(Err("It can no longer be run.".to_string()), cx),
            Some((run, None)) => {
                let refusal = format!("{} does not say how it is debugged.", run.label);
                self.say_debug_refusal(Err(refusal), cx);
            }
            Some((run, Some(mut debug))) => {
                // What it is run with is what it is debugged with, where its debug part
                // does not say otherwise and its debugger says how (decision-56).
                let debugger = Self::debugger_called(owner, &debug.debugger, cx);
                // A program that waits for the debugger is started first (decision-87).
                let ready = debugger.as_ref().and_then(|it| it.ready.clone());
                if let Some(line) = ready.filter(|_| debug.start == DebugStart::Attach) {
                    let started = self.debug_when_ready(owner, root, run, line, window, cx);
                    return self.say_debug_refusal(started, cx);
                }
                if let Some(debugger) = debugger.filter(|_| debug.start == DebugStart::Launch) {
                    debugger.launch.fill(&mut debug.arguments, &run, root);
                }
                self.debug_as(owner, root, run.label, debug, window, cx);
            }
        }
    }

    /// Debugs something of `owner` in `root`, called `label`, with what `debug` says: a
    /// run configuration, or a test whose provider said what to debug (decision-52).
    /// Where it cannot be, the user is told why.
    pub fn debug_as(
        &mut self,
        owner: &str,
        root: &Path,
        label: String,
        debug: RunDebug,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let candidate = {
            let debugger = Self::debugger_called(owner, &debug.debugger, cx);
            let name = &debug.debugger;
            let missing = || format!("{label} is debugged with {name}, which is not installed.");
            debugger.ok_or_else(missing).map(|debugger| {
                let arguments = debug.arguments;
                let build = debug.build.map(|step| DebugBuild {
                    owner: owner.to_string(),
                    step,
                });
                let configuration = DeclaredDebugConfiguration {
                    name: label.into(),
                    start: debug.start,
                    arguments: Rc::new(move |_| arguments.clone()),
                };
                (build, (debugger, configuration))
            })
        };
        let started = candidate.and_then(|(build, candidate)| {
            let (file, root) = (PathBuf::new(), root.to_path_buf());
            self.build_and_debug(build, file, root, candidate, window, cx)
        });
        self.say_debug_refusal(started, cx);
    }

    /// The debugger called `id`: one of `owner`, else the first so called.
    fn debugger_called(owner: &str, id: &str, cx: &App) -> Option<DeclaredDebugger> {
        let registry = cx.try_global::<DebuggerRegistry>();
        let debuggers = registry.map_or(&[][..], DebuggerRegistry::debuggers);
        let called = |it: &&DeclaredDebugger| *it.id == *id;
        let mut own = debuggers.iter().filter(called);
        let own = own.find(|it| &*it.owner == owner);
        own.or_else(|| debuggers.iter().find(called)).cloned()
    }

    /// Starts the adapter of a debugger on one of its configurations, for `file`, unless
    /// that is being debugged already in the folder the adapter would run in.
    fn start_debug_session(
        &mut self,
        file: &Path,
        candidate: DebugCandidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (file, root) = self.debug_place(file);
        self.start_debug_session_in(file, root, candidate, window, cx)
    }

    /// Refuses to debug in `root` what is being debugged there already.
    pub(crate) fn check_not_debugged(
        &self,
        root: &Path,
        (debugger, configuration): &DebugCandidate,
    ) -> Result<(), String> {
        let same = |session: &DebugSession| {
            session.owner == debugger.owner
                && session.debugger == debugger.id
                && session.configuration == configuration.name
                && session.root == root
        };
        match self.debug_sessions.iter().any(same) {
            true => {
                let name = &configuration.name;
                Err(format!("{name} is being debugged already: stop it first."))
            }
            false => Ok(()),
        }
    }

    /// Keeps with the session `id` the run whose program it debugs.
    pub(crate) fn waits_for(&mut self, id: DebugSessionId, waiting: WaitingRun) {
        let mut sessions = self.debug_sessions.iter_mut();
        if let Some(session) = sessions.find(|session| session.id == id) {
            session.waiting = Some(waiting);
        }
    }

    /// Keeps with the session that was started last what built its program.
    pub(crate) fn built_by(&mut self, build: DebugBuild) {
        if let Some(session) = self.debug_sessions.last_mut() {
            session.build = Some(build);
        }
    }

    /// As [`Self::start_debug_session`], with the adapter running in `root`.
    pub(crate) fn start_debug_session_in(
        &mut self,
        file: PathBuf,
        root: PathBuf,
        (debugger, configuration): DebugCandidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        // On another machine the adapter runs there, which needs the connection.
        if let Some(why) = self.not_connected() {
            return Err(why);
        }
        let started_on = (file.clone(), (debugger.clone(), configuration.clone()));
        self.check_not_debugged(&root, &started_on.1)?;
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let arguments = (configuration.arguments)(&|variable| match variable {
            "file" => text(&file),
            "root" => text(&root),
            _ => String::new(),
        });
        let spec = AdapterSpec {
            program: debugger.program.clone(),
            args: debugger.args.clone(),
            cwd: root.clone(),
            env: Vec::new(),
            adapter_id: debugger.id.to_string(),
            start: configuration.start,
            configuration: arguments,
        };
        // The adapter's events come on threads of its own.
        let (news, events) = async_channel::unbounded();
        let sender = news.clone();
        // Where the folder is: this machine, or the one the window is connected to. The
        // paths the adapter is given, and those it names, are paths of that machine.
        let programs = self.programs();
        let adapter = DebugAdapter::start_through(&*programs, spec, move |event| {
            let _ = sender.send_blocking(SessionNews::Adapter(event));
        });
        let adapter = adapter.map_err(|error| {
            let id = &debugger.id;
            let (why, install) = match error.not_found {
                true => (
                    not_installed(&error.program, None),
                    how_to_get(debugger.install.as_deref()),
                ),
                false => (error.reason, String::new()),
            };
            format!("The debugger {id} was not started: {why}.{install}")
        })?;

        self.debug_sessions_started += 1;
        let id = DebugSessionId(self.debug_sessions_started);
        let listening = cx.spawn_in(window, async move |workspace, cx| {
            while let Ok(news) = events.recv().await {
                let handled = workspace.update_in(cx, |workspace, window, cx| match news {
                    SessionNews::Adapter(event) => {
                        workspace.debug_adapter_event(id, event, window, cx);
                    }
                    SessionNews::Breakpoints(answer) => {
                        workspace.breakpoints_answered(id, answer, cx);
                    }
                    SessionNews::Threads(answer) => workspace.threads_answered(id, answer, cx),
                    SessionNews::Stack(answer) => {
                        workspace.stack_answered(id, answer, window, cx);
                    }
                    SessionNews::Variables(answer) => {
                        workspace.variables_answered(id, &answer, cx);
                    }
                    SessionNews::Resumed(answer, refused) => {
                        workspace.resumed(id, &answer, refused, cx);
                    }
                    SessionNews::ThreadsToPause(body) => {
                        workspace.threads_to_pause_answered(id, body.as_ref());
                    }
                    SessionNews::ChangesApplied(answer) => {
                        workspace.changes_applied(id, answer, cx);
                    }
                });
                if handled.is_err() {
                    break;
                }
            }
        });
        // What it prints is kept after it ended, until something else is debugged.
        let channel = SharedString::from(format!("debug:{}:{}", cx.entity_id(), id.0));
        let channels = cx.default_global::<OutputChannels>();
        for ended in self.ended_debug_channels.drain(..) {
            channels.remove(&ended);
        }
        channels.open(channel.clone(), format!("Debug: {}", configuration.name));
        // One that was running already prints where it was started.
        if configuration.start == DebugStart::Launch {
            self.show_output(channel.clone(), cx);
        }
        self.debug_sessions.push(DebugSession {
            id,
            channel,
            printed_by: None,
            owner: debugger.owner,
            owner_name: debugger.owner_name,
            debugger: debugger.id,
            configuration: configuration.name,
            root,
            started_on,
            build: None,
            waiting: None,
            restarting: false,
            languages: debugger.languages,
            state: DebugSessionState::Starting,
            stop: None,
            stops: 0,
            configurable: false,
            breakpoints_sent: HashMap::new(),
            breakpoint_requests: 0,
            adapter_ids: HashMap::new(),
            changes: CodeChanges::default(),
            adapter,
            news,
            _events: listening,
        });
        // From now on a breakpoint of a file it stops in counts only once the adapter
        // has confirmed it. It is sent them when it can be told.
        self.breakpoints.begin_session(id);
        let files = self.breakpoints.files().map(Path::to_path_buf);
        for file in files.collect::<Vec<_>>() {
            self.send_breakpoints_to(Some(id), &file, cx);
        }
        self.refresh_breakpoints(cx);
        // What was started last is what the user looks at.
        self.select_debug_session(id, window, cx);
        Ok(())
    }

    /// Where a debugger started on `file` works, and what else is about the project of one
    /// file: the file, and the folder it runs in, that
    /// of the nearest project root holding the file, else the open folder, else the file's
    /// own. In the open folder both are named as the folder is, however the file was
    /// opened, so that one starts with the other.
    pub(crate) fn debug_place(&self, file: &Path) -> (PathBuf, PathBuf) {
        let outside = || {
            let folder = file.parent().unwrap_or(file).to_path_buf();
            (file.to_path_buf(), folder)
        };
        let (Some(project), Some(path)) = (&self.project, self.path_in_project(file)) else {
            return outside();
        };
        let names = project.names();
        let (Some(folder), Some(name)) = (project.folder_of(path), names.name_of(path)) else {
            return outside();
        };
        let roots = self.project_roots();
        let holding = roots.iter().filter(|root| is_in_folder(&root.path, &name));
        let nearest = holding.max_by_key(|root| root.path.len());
        let folder = || project.entry(folder).path().to_path_buf();
        let root = nearest.map_or_else(folder, |root| names.path_of(&root.path));
        (path.to_path_buf(), root)
    }

    /// Stop Debugging: the adapter of the selected session is told to end, and the
    /// session ends when it does.
    pub fn stop_debugging(&mut self) {
        if let Some(session) = self.selected_session() {
            session.adapter.stop();
        }
    }

    /// The session that debugs what is called `name` in the folder `root`, if one does.
    pub(crate) fn debug_session_of(&self, root: &Path, name: &str) -> Option<DebugSessionId> {
        let mut sessions = self.debug_sessions.iter();
        let found = sessions.find(|it| it.root == root && it.configuration.as_ref() == name);
        found.map(|session| session.id)
    }

    /// Stops the session `id` alone: its adapter is told to end.
    pub fn stop_debug_session(&mut self, id: DebugSessionId) {
        let mut sessions = self.debug_sessions.iter();
        if let Some(session) = sessions.find(|session| session.id == id) {
            session.adapter.stop();
        }
    }

    /// Restarts the session `id` alone: its adapter is told to end, and when it has, what
    /// the session was started on is started again, as a new session.
    pub fn restart_debug_session(&mut self, id: DebugSessionId) {
        let mut sessions = self.debug_sessions.iter_mut();
        if let Some(session) = sessions.find(|session| session.id == id) {
            session.restarting = true;
            session.adapter.stop();
        }
    }

    /// Another folder is opened, or the window closes: the sessions are over now, and
    /// their adapters are told to stop.
    pub(crate) fn stop_debug_sessions(&mut self, cx: &mut Context<Self>) {
        let sessions = std::mem::take(&mut self.debug_sessions);
        self.selected_debug_session = None;
        // What they printed goes with the folder.
        let channels = cx.default_global::<OutputChannels>();
        let ended = self.ended_debug_channels.drain(..);
        for channel in ended.chain(sessions.iter().map(|session| session.channel.clone())) {
            channels.remove(&channel);
        }
        if sessions.is_empty() {
            return;
        }
        for session in sessions {
            session.adapter.stop();
            self.breakpoints.end_session(session.id);
        }
        self.clear_stopped_line(cx);
        self.clear_chosen_frame_line(cx);
        self.refresh_breakpoints(cx);
    }

    /// The application quits, which drops nothing: the adapters are ended now, or they
    /// would outlive it.
    pub(crate) fn end_debug_sessions(&mut self) {
        self.debug_sessions.clear();
        self.selected_debug_session = None;
    }

    /// What the adapter of the session `id` did. Nothing, if the session is over.
    fn debug_adapter_event(
        &mut self,
        id: DebugSessionId,
        event: AdapterEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_it = |session: &DebugSession| session.id == id;
        let Some(at) = self.debug_sessions.iter().position(is_it) else {
            return;
        };
        let session = &mut self.debug_sessions[at];
        match event {
            // It is told where to stop, and then that this is all.
            AdapterEvent::Initialized => {
                session.configurable = true;
                let files = self.breakpoints.files().map(Path::to_path_buf);
                for file in files.collect::<Vec<_>>() {
                    self.send_breakpoints_to(Some(id), &file, cx);
                }
                self.debug_sessions[at].adapter.configuration_done();
                // What the adapter cannot do with them is known now.
                self.refresh_breakpoints(cx);
            }
            // A program that stopped as it started stays stopped.
            AdapterEvent::Started => {
                if session.state == DebugSessionState::Starting {
                    session.state = DebugSessionState::Running;
                }
                cx.notify();
            }
            // Nothing an adapter asks for is done yet.
            AdapterEvent::Request { id, command, .. } => {
                let refusal = ResponseError::unknown_command(&command);
                session.adapter.respond(&id, Err(refusal));
            }
            AdapterEvent::Event { event, body } if event == "breakpoint" => {
                self.breakpoint_changed(id, &body, cx);
            }
            AdapterEvent::Event { event, body } if event == "stopped" => {
                self.program_stopped(id, &body, cx);
            }
            AdapterEvent::Event { event, body } if event == "continued" => {
                self.program_continued(id, &body, cx);
            }
            // The adapter has it already: what depends on it is drawn again.
            AdapterEvent::Event { event, .. } if event == "capabilities" => {
                self.refresh_breakpoints(cx);
            }
            // What the program prints, and what the adapter has to say to the user.
            AdapterEvent::Event { event, body } if event == "output" => {
                let printer = match body["category"].as_str() {
                    Some("telemetry") => return,
                    Some("stdout" | "stderr") => Printer::Program,
                    Some("important") => Printer::DebuggerWarning,
                    _ => Printer::Debugger,
                };
                if let Some(text) = body["output"].as_str() {
                    session.print(printer, text, cx);
                }
            }
            AdapterEvent::Stderr(text) => session.print(Printer::AdapterError, &text, cx),
            // What else the adapter says is of no use yet.
            AdapterEvent::Event { .. } => {}
            AdapterEvent::Exited(exit) => {
                let session = self.debug_sessions.remove(at);
                self.ended_debug_channels.push(session.channel.clone());
                self.breakpoints.end_session(id);
                if self.selected_debug_session == Some(id) {
                    // Another takes its place: one whose program is stopped, if any.
                    let mut latest = self.debug_sessions.iter().rev();
                    let stopped = latest.find(|session| session.stop.is_some());
                    let next = stopped.or(self.debug_sessions.last());
                    self.selected_debug_session = next.map(|session| session.id);
                    self.show_selected_stop(window, cx);
                }
                // One less is listed.
                cx.notify();
                self.refresh_breakpoints(cx);
                if failed(&exit) {
                    let debugger = &session.debugger;
                    eprintln!("xmide: [{}] debugger {debugger} {exit}", session.owner);
                    // Why is in what it printed, if it printed anything.
                    let channels = cx.default_global::<OutputChannels>();
                    let printed = channels.text(&session.channel);
                    let more = match printed.is_some_and(|text| !text.trim().is_empty()) {
                        true => format!(
                            " \u{201c}Debug: {}\u{201d} in the Output panel has what it printed.",
                            session.configuration
                        ),
                        false => String::new(),
                    };
                    let declared = &session.started_on.1.0;
                    // One that answered the greeting is there, whatever it ends with.
                    let ended = match session.adapter.capabilities() {
                        None => {
                            let machine = self.machine.as_ref().map(|it| it.as_ref());
                            never_ready(&exit, &declared.program, machine)
                        }
                        Some(_) => NeverReady::Installed,
                    };
                    let text = match ended {
                        NeverReady::NotInstalled(missing) => {
                            // What it printed is of use only when nobody says how to get it.
                            let more = match &declared.install {
                                Some(install) => how_to_get(Some(install)),
                                None => more,
                            };
                            format!("The debugger {debugger} was not started: {missing}.{more}")
                        }
                        NeverReady::Unknown => {
                            let install = how_to_get_if_missing(declared.install.as_deref());
                            format!(
                                "The debugger {debugger} {exit} before it was ready.{more}{install}"
                            )
                        }
                        NeverReady::Installed => {
                            format!("The debugger {debugger} {exit}.{more}")
                        }
                    };
                    let level = NotificationLevel::Error;
                    notify(
                        Notification::new(level, session.owner_name.clone(), text),
                        cx,
                    );
                }
                // It is over as it was asked to, but not where it runs.
                if let Some(left) = exit.left.as_ref().filter(|_| exit.requested) {
                    let text = format!("The debugger {} was stopped. {left}", session.debugger);
                    let owner = session.owner_name;
                    notify(
                        Notification::new(NotificationLevel::Warning, owner, text),
                        cx,
                    );
                }
                if let Some(waiting) = session.waiting {
                    self.waited_session_ended(waiting, session.restarting, window, cx);
                } else if session.restarting {
                    let (file, candidate) = session.started_on;
                    let root = session.root;
                    let build = session.build;
                    let started = self.build_and_debug(build, file, root, candidate, window, cx);
                    self.say_debug_refusal(started, cx);
                }
            }
        }
    }
}

impl DebugSession {
    /// Whether it stops in `file`, named as by `Workspace::debug_place` and written in
    /// `language`: a language of its debugger, and a file inside the folder it runs in.
    pub(crate) fn stops_in(&self, language: &str, file: &Path) -> bool {
        file.starts_with(&self.root) && self.debugs(language)
    }

    /// Its debugger, as it was declared when the session was started.
    pub(crate) fn declared(&self) -> &DeclaredDebugger {
        &self.started_on.1.0
    }

    /// Whether `language` is one of its debugger's.
    pub(crate) fn debugs(&self, language: &str) -> bool {
        self.languages.iter().any(|id| id == language)
    }
}

impl Workspace {
    /// The options of a breakpoint in `file` that would do nothing now: those that the
    /// adapter of a session that stops in the file says it cannot honour.
    pub(crate) fn unsupported_breakpoint_options(
        &self,
        file: &Path,
        cx: &App,
    ) -> Vec<BreakpointOption> {
        if self.debug_sessions.is_empty() {
            return Vec::new();
        }
        let Some(language) = language_id(file, cx) else {
            return Vec::new();
        };
        let (path, _) = self.debug_place(file);
        let sessions = self.debug_sessions.iter().filter(|session| {
            // Before that, what the adapter can do is not known.
            session.configurable && session.stops_in(&language, &path)
        });
        let adapters: Vec<&DebugAdapter> = sessions.map(|session| &session.adapter).collect();
        let unsupported = |option: &BreakpointOption| {
            let (_, capability) = option.in_protocol();
            adapters.iter().any(|adapter| !adapter.supports(capability))
        };
        BreakpointOption::ALL
            .into_iter()
            .filter(unsupported)
            .collect()
    }

    /// The breakpoints of `file` changed: every session that stops in it is sent those
    /// that are enabled, in place of what it had for the file.
    pub(crate) fn send_breakpoints(&mut self, file: &Path, cx: &mut Context<Self>) {
        self.send_breakpoints_to(None, file, cx);
    }

    /// Sends the enabled breakpoints of `file` to the session `only`, or to all, if the
    /// session stops in the file, which is noted, and its adapter can be told them.
    fn send_breakpoints_to(
        &mut self,
        only: Option<DebugSessionId>,
        file: &Path,
        cx: &mut Context<Self>,
    ) {
        if self.debug_sessions.is_empty() {
            return;
        }
        let Some(language) = language_id(file, cx) else {
            return;
        };
        // The file is named as it was to the adapter when the session started.
        let (path, _) = self.debug_place(file);
        let stops_in = |session: &DebugSession| {
            only.is_none_or(|only| only == session.id) && session.stops_in(&language, &path)
        };
        for session in self
            .debug_sessions
            .iter()
            .filter(|session| stops_in(session))
        {
            self.breakpoints.stops_in(session.id, file);
        }
        let of_file = self.breakpoints.in_file(file).iter();
        let enabled: Vec<_> = of_file
            .filter(|(_, breakpoint)| breakpoint.enabled)
            .collect();
        let ids: Vec<BreakpointId> = enabled.iter().map(|(id, _)| *id).collect();
        // What an adapter is told, without what it cannot honour.
        let told = |adapter: &DebugAdapter| {
            let told = enabled.iter().map(|(_, breakpoint)| {
                // The adapter was greeted with lines that start at 1.
                let mut told = json!({"line": breakpoint.line + 1});
                for option in BreakpointOption::ALL {
                    let (name, capability) = option.in_protocol();
                    if let Some(text) = option
                        .text_of(breakpoint)
                        .filter(|_| adapter.supports(capability))
                    {
                        told[name] = text.into();
                    }
                }
                told
            });
            told.collect::<Vec<_>>()
        };
        let name = path.file_name().map(|name| name.to_string_lossy());
        let source = json!({"name": name, "path": path.to_string_lossy()});
        for session in &mut self.debug_sessions {
            if !(stops_in(session) && session.configurable) {
                continue;
            }
            session.breakpoint_requests += 1;
            let request = session.breakpoint_requests;
            session.breakpoints_sent.insert(file.to_path_buf(), request);
            // The ids of the answer before are of breakpoints the adapter has no more.
            session.adapter_ids.remove(file);
            let (news, file, ids) = (session.news.clone(), file.to_path_buf(), ids.clone());
            let answered = move |answer: Result<Value, _>| {
                let body = answer.ok();
                let answer = BreakpointsAnswer {
                    file,
                    request,
                    ids,
                    body,
                };
                let _ = news.send_blocking(SessionNews::Breakpoints(answer));
            };
            let arguments = json!({"source": source, "breakpoints": told(&session.adapter)});
            session
                .adapter
                .request("setBreakpoints", arguments, answered);
        }
    }

    /// The adapter of the session `id` answered about the breakpoints of a file: each is
    /// verified, on the line the adapter will stop at, or not. An answer to a request that
    /// another one for the file followed says nothing any more.
    fn breakpoints_answered(
        &mut self,
        id: DebugSessionId,
        answer: BreakpointsAnswer,
        cx: &mut Context<Self>,
    ) {
        let mut sessions = self.debug_sessions.iter_mut();
        let Some(session) = sessions.find(|session| session.id == id) else {
            return;
        };
        if session.breakpoints_sent.get(&answer.file) != Some(&answer.request) {
            return;
        }
        let said = answer.body.as_ref().map(|body| &body["breakpoints"]);
        let mut adapter_ids = Vec::new();
        for (at, breakpoint) in answer.ids.into_iter().enumerate() {
            let said = said.map_or(&Value::Null, |said| &said[at]);
            if let Some(adapter_id) = said["id"].as_i64() {
                adapter_ids.push((adapter_id, breakpoint));
            }
            let state = said_state(said, &self.breakpoints, breakpoint);
            self.breakpoints.set_state(id, breakpoint, state);
        }
        session.adapter_ids.insert(answer.file, adapter_ids);
        self.refresh_breakpoints(cx);
    }

    /// The adapter of the session `id` says something about a breakpoint changed (the
    /// body of a `breakpoint` event): whether it is verified, or where. One it removed is
    /// not verified. Nothing, if it is not a breakpoint of its last answer for a file.
    fn breakpoint_changed(&mut self, id: DebugSessionId, body: &Value, cx: &mut Context<Self>) {
        let said = &body["breakpoint"];
        let mut sessions = self.debug_sessions.iter();
        let session = sessions.find(|session| session.id == id);
        let known = session
            .zip(said["id"].as_i64())
            .and_then(|(session, adapter_id)| {
                let mut ids = session.adapter_ids.values().flatten();
                ids.find(|(known, _)| *known == adapter_id)
            });
        let Some(&(_, breakpoint)) = known else {
            return;
        };
        let state = match body["reason"].as_str() {
            Some("changed") => said_state(said, &self.breakpoints, breakpoint),
            Some("removed") => BreakpointState::Unverified,
            _ => return,
        };
        self.breakpoints.set_state(id, breakpoint, state);
        self.refresh_breakpoints(cx);
    }
}

/// What an adapter says of the breakpoint `id` in `said`, a DAP `Breakpoint`: verified,
/// on the line it names (the breakpoint's own if it names none), or not.
fn said_state(said: &Value, breakpoints: &Breakpoints, id: BreakpointId) -> BreakpointState {
    let own = breakpoints.get(id).map(|(_, own)| own.line);
    match own {
        Some(own) if said["verified"] == true => {
            let line = said["line"].as_u64();
            let line = line.and_then(|line| usize::try_from(line).ok());
            // The adapter was greeted with lines that start at 1.
            let line = line.map_or(own, |line| line.saturating_sub(1));
            BreakpointState::Verified { line }
        }
        _ => BreakpointState::Unverified,
    }
}

/// Whether an adapter's end is something to tell the user: it was not asked for, and
/// something went wrong or the adapter says so with its exit code.
fn failed(exit: &Exit) -> bool {
    !exit.requested && (exit.error.is_some() || exit.code != Some(0))
}
