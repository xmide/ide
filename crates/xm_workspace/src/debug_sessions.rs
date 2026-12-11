//! Debug sessions: which debuggers can be started, and the sessions of this window.
//!
//! Whoever knows a debugger that has a debug adapter (a plugin, from its manifest,
//! decision-34) declares it in the [`DebuggerRegistry`]: the languages it debugs, the
//! adapter's program, and the configurations it can be started on. Start Debugging starts
//! the first configuration of the first declared debugger for the language of the file in
//! the active tab, with the adapter running in the folder of that file's project.
//!
//! A session lasts while its adapter runs: it begins in the project's breakpoints when the
//! adapter is started, and ends there when the adapter's process ends, whether Stop
//! Debugging asked for it, the program being debugged finished, or the adapter died, of
//! which the user is told. The sessions are stopped when another folder is opened and when
//! the window closes. For now a window has one session at a time.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyView, Context, Global, SharedString, Task};
use serde_json::Value;
use xm_dap::{AdapterEvent, AdapterSpec, DebugAdapter, Exit, ResponseError};
use xm_project::DebugSessionId;

pub use xm_dap::Start as DebugStart;

use crate::{Notification, NotificationLevel, Workspace, language_id, notify};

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
    /// At least one.
    pub configurations: Vec<DeclaredDebugConfiguration>,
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

/// How far a debug session has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugSessionState {
    /// Its adapter runs and is being greeted and told what to debug.
    Starting,
    /// The adapter launched the program, or attached to it.
    Running,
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
    id: DebugSessionId,
    owner: Arc<str>,
    owner_name: SharedString,
    debugger: Arc<str>,
    configuration: SharedString,
    state: DebugSessionState,
    /// Dropping it ends the process, unless it was told to stop.
    adapter: DebugAdapter,
    /// Brings the adapter's events to this thread.
    _events: Task<()>,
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

    /// What the status bar says while something is being debugged.
    pub(crate) fn debug_status(&self) -> Option<SharedString> {
        let session = self.debug_sessions.first()?;
        let name = &session.configuration;
        Some(match session.state {
            DebugSessionState::Starting => format!("Starting debugger: {name}").into(),
            DebugSessionState::Running => format!("Debugging: {name}").into(),
        })
    }

    /// Start Debugging: on the file of the active tab, with the first debugger declared
    /// for its language. Where that cannot be, the user is told why.
    pub fn start_debugging(&mut self, cx: &mut Context<Self>) {
        let started = match self.debug_sessions.is_empty() {
            true => self.start_debug_session(cx),
            false => Err("Something is being debugged already: stop it first.".to_string()),
        };
        if let Err(refusal) = started {
            let level = NotificationLevel::Info;
            notify(Notification::new(level, "Debug", refusal), cx);
        }
    }

    fn start_debug_session(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let view = self.pane.read(cx).active_view().map(AnyView::entity_id);
        let editor = view.and_then(|view| self.editor_of(view, cx));
        let view = editor.map(|editor| editor.entity_id());
        let mut files = self.open_files.iter();
        let file = files.find(|file| view.is_some_and(|view| file.views.contains(&view)));
        let Some(file) = file.map(|file| file.path.clone()) else {
            return Err("Open the file to debug in the text editor first.".to_string());
        };
        let language = language_id(&file, cx);
        let registry = cx.try_global::<DebuggerRegistry>();
        let mut debuggers = registry.iter().flat_map(|registry| &registry.debuggers);
        let debugger = debuggers.find(|debugger| {
            let language = language.as_deref();
            language.is_some_and(|language| debugger.languages.iter().any(|id| id == language))
        });
        let chosen = debugger.and_then(|debugger| {
            let configuration = debugger.configurations.first()?;
            Some((debugger.clone(), configuration.clone()))
        });
        let Some((debugger, configuration)) = chosen else {
            return Err(match language {
                Some(language) => {
                    format!("No installed debugger can be started on {language} files.")
                }
                None => "No installed debugger can be started on this kind of file.".to_string(),
            });
        };

        let (file, root) = self.debug_place(&file);
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let arguments = (configuration.arguments)(&|variable| match variable {
            "file" => text(&file),
            "root" => text(&root),
            _ => String::new(),
        });
        let spec = AdapterSpec {
            program: debugger.program.clone(),
            args: debugger.args.clone(),
            cwd: root,
            env: Vec::new(),
            adapter_id: debugger.id.to_string(),
            start: configuration.start,
            configuration: arguments,
        };
        // The adapter's events come on threads of its own.
        let (sender, events) = async_channel::unbounded();
        let adapter = DebugAdapter::start(spec, move |event| {
            let _ = sender.send_blocking(event);
        });
        let adapter = adapter.map_err(|error| {
            let id = &debugger.id;
            format!("The debugger {id} was not started: {}.", error.reason)
        })?;

        self.debug_sessions_started += 1;
        let id = DebugSessionId(self.debug_sessions_started);
        let listening = cx.spawn(async move |workspace, cx| {
            while let Ok(event) = events.recv().await {
                let handled = workspace.update(cx, |workspace, cx| {
                    workspace.debug_adapter_event(id, event, cx);
                });
                if handled.is_err() {
                    break;
                }
            }
        });
        self.debug_sessions.push(DebugSession {
            id,
            owner: debugger.owner,
            owner_name: debugger.owner_name,
            debugger: debugger.id,
            configuration: configuration.name,
            state: DebugSessionState::Starting,
            adapter,
            _events: listening,
        });
        // From now on a breakpoint counts only once the adapter has confirmed it.
        self.breakpoints.begin_session(id);
        self.refresh_breakpoints(cx);
        Ok(())
    }

    /// Where a debugger started on `file` works: the file, and the folder it runs in, that
    /// of the nearest project root holding the file, else the open folder, else the file's
    /// own. In the open folder both are named as the folder is, however the file was
    /// opened, so that one starts with the other.
    fn debug_place(&self, file: &Path) -> (PathBuf, PathBuf) {
        let outside = || {
            let folder = file.parent().unwrap_or(file).to_path_buf();
            (file.to_path_buf(), folder)
        };
        let Some(project) = &self.project else {
            return outside();
        };
        let folder = project.entry(project.root()).path();
        let real = std::fs::canonicalize(file).ok();
        let inside = file.strip_prefix(folder).ok();
        let inside = inside.or_else(|| real.as_ref()?.strip_prefix(folder).ok());
        let Some(inside) = inside else {
            return outside();
        };
        let roots = self.project_roots();
        let holding = roots.iter().filter(|root| inside.starts_with(&root.path));
        let nearest = holding.max_by_key(|root| root.path.len());
        let root = nearest.map_or_else(|| folder.to_path_buf(), |root| folder.join(&root.path));
        (folder.join(inside), root)
    }

    /// Stop Debugging: the adapters are told to end, and the sessions end when they do.
    pub fn stop_debugging(&mut self) {
        for session in &self.debug_sessions {
            session.adapter.stop();
        }
    }

    /// Another folder is opened, or the window closes: the sessions are over now, and
    /// their adapters are told to stop.
    pub(crate) fn stop_debug_sessions(&mut self, cx: &mut Context<Self>) {
        let sessions = std::mem::take(&mut self.debug_sessions);
        if sessions.is_empty() {
            return;
        }
        for session in sessions {
            session.adapter.stop();
            self.breakpoints.end_session(session.id);
        }
        self.refresh_breakpoints(cx);
    }

    /// The application quits, which drops nothing: the adapters are ended now, or they
    /// would outlive it.
    pub(crate) fn end_debug_sessions(&mut self) {
        self.debug_sessions.clear();
    }

    /// What the adapter of the session `id` did. Nothing, if the session is over.
    fn debug_adapter_event(
        &mut self,
        id: DebugSessionId,
        event: AdapterEvent,
        cx: &mut Context<Self>,
    ) {
        let is_it = |session: &DebugSession| session.id == id;
        let Some(at) = self.debug_sessions.iter().position(is_it) else {
            return;
        };
        let session = &mut self.debug_sessions[at];
        match event {
            // The breakpoints are not sent yet: there is nothing to configure.
            AdapterEvent::Initialized => session.adapter.configuration_done(),
            AdapterEvent::Started => {
                session.state = DebugSessionState::Running;
                cx.notify();
            }
            // Nothing an adapter asks for is done yet.
            AdapterEvent::Request { id, command, .. } => {
                let refusal = ResponseError::unknown_command(&command);
                session.adapter.respond(&id, Err(refusal));
            }
            // What the adapter says and prints has nowhere to be shown yet.
            AdapterEvent::Event { .. } | AdapterEvent::Stderr(_) => {}
            AdapterEvent::Exited(exit) => {
                let session = self.debug_sessions.remove(at);
                self.breakpoints.end_session(id);
                self.refresh_breakpoints(cx);
                if failed(&exit) {
                    let debugger = &session.debugger;
                    eprintln!("xmide: [{}] debugger {debugger} {exit}", session.owner);
                    let text = format!("The debugger {debugger} {exit}.");
                    let level = NotificationLevel::Error;
                    notify(Notification::new(level, session.owner_name, text), cx);
                }
            }
        }
    }
}

/// Whether an adapter's end is something to tell the user: it was not asked for, and
/// something went wrong or the adapter says so with its exit code.
fn failed(exit: &Exit) -> bool {
    !exit.requested && (exit.error.is_some() || exit.code != Some(0))
}
