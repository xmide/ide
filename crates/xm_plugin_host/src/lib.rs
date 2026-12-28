//! Runs xmide plugins: WebAssembly components of the `xmide:plugin/plugin` world
//! (`xm_plugin_api/wit`), executed with wasmtime.
//!
//! A [`PluginHost`] loads a plugin folder into a [`Plugin`], whose exports the IDE calls. What
//! the plugin calls back (`log`, `show-message`, `show-notification`, `show-progress`, `update-view`, `set-view-badge`, the editor's `update`) goes to the [`HostHandler`]
//! given at load time.
//!
//! A plugin is isolated. It gets an empty WASI context, so it has no files, environment,
//! arguments, network or standard streams, whatever capabilities its manifest declares:
//! capabilities only gate functions of the plugin API. Those of the `files` interface read the
//! files of the projects the IDE asked the plugin about, and no others. Each call has a time budget and the
//! instance a memory cap ([`Limits`]); a plugin that crashes or overruns is marked failed and
//! not run again.
//!
//! No GPUI here. [`Plugin`] calls are synchronous; the IDE does not make them itself but starts
//! a [`PluginRuntime`], which owns every plugin on one background thread and reports what
//! happens there as [`PluginEvent`]s.
//!
//! A plugin with the `process` capability can have the host run processes for it
//! ([`Sidecars`], one set per plugin, stopped with it). What they print is reported to
//! [`HostHandler::sidecar_events`]; whoever receives it gives it back to the plugin with
//! [`Plugin::process_output`] and [`Plugin::process_exited`].

// Tests make the folders they work on, on this disk. Outside them, see clippy.toml.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt, fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use tempfile::TempDir;
use wasmtime::{
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder, Trap, UpdateDeadline,
    component::{Component, HasSelf, Linker, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
use xm_plugin_api::{
    Capability, MANIFEST_FILE, Manifest, ManifestError, ProfileMeasure, SettingKind, SettingValue,
};
use xm_profile::{Builder, Profile, Unit};
pub use xm_project::FolderElsewhere;

mod files;
mod icon;
mod platform;
mod runtime;
mod sidecar;
mod wakes;

pub use icon::{IconImage, PluginIcon};
pub use runtime::{PLUGINS_DIR_VARIABLE, PluginEvent, PluginRuntime, discover, plugins_dir};
pub use sidecar::{
    OutputStream, SidecarAsks, SidecarError, SidecarEvent, SidecarId, SidecarQuestion, SidecarSpec,
    Sidecars,
};
pub use wakes::{MAX_WAKES, WakeId};

// Generated code: not ours to lint.
#[allow(clippy::all)]
mod bindings {
    wasmtime::component::bindgen!({
        world: "plugin",
        path: "../xm_plugin_api/wit",
    });
}

pub use bindings::xmide::plugin::host::{FolderWindow, LogLevel, MessageLevel, NotificationId};

/// The most buttons a notification of `show-notification` has: more are left out.
pub const MAX_NOTIFICATION_ACTIONS: usize = 3;

/// What a plugin does with a progress notification (`show-progress`, `update-progress`,
/// `close-progress`). A percentage is at most 100.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProgressChange {
    Show {
        title: String,
        message: Option<String>,
        percentage: Option<u8>,
        cancellable: bool,
    },
    Update {
        message: Option<String>,
        percentage: Option<u8>,
    },
    Close,
}

/// The id of the next notification a plugin shows: unique for as long as the IDE runs, so
/// that an answer for a notification of an unloaded plugin never names one of the plugin
/// loaded in its place.
static NEXT_NOTIFICATION: AtomicU64 = AtomicU64::new(1);

/// The same for the questions plugins ask.
static NEXT_QUESTION: AtomicU64 = AtomicU64::new(1);

/// The types of a view's UI tree, its patches and its events, as the host sees them.
pub mod view {
    pub use super::bindings::xmide::plugin::view::{
        CanvasSize, Event, FilterRequest, InputChange, LinkClick, Modifiers, Node, NodeId,
        NodeKind, Patch, PointerAction, PointerButton, PointerEvent, RowPage, RowRange,
        SortRequest, Table, TableColumn, TableSort, TextInput, Tree,
    };
}

/// One change a plugin asks for in the text of one of its editors: bytes `start..end` of the
/// text, as UTF-8, are replaced by `text`.
pub use bindings::xmide::plugin::editor::TextEdit;

/// What a plugin draws on the text of the documents it decorates (decision-33): the types
/// of the `decorations` interface.
pub mod decorations {
    pub use super::bindings::xmide::plugin::decorations::{
        Color, DecorationSet, DocumentId, GutterMarker, InlineText, LineText, MarkerIcon,
        RangeDecoration, RangeStyle, ThemeColor,
    };
}
use decorations::{DecorationSet, DocumentId};

/// What a plugin suggests to write next, while the user types (decision-126): the types of the
/// `suggestions` interface.
pub mod suggestions {
    pub use super::bindings::xmide::plugin::suggestions::{
        FileId, RequestId, Suggestion, SuggestionOutcome, SuggestionRequest,
    };
}
use suggestions::Suggestion;

/// What a canvas node of a view shows (decision-43): the types of the `drawing` interface.
pub mod drawing {
    pub use super::bindings::xmide::plugin::drawing::{
        Command, PathStep, Point, Stroke, TextAlign,
    };
}

/// The tests a plugin finds in a project, and what running them says (decision-35): the
/// types of the `tests` interface.
pub mod tests {
    pub use super::bindings::xmide::plugin::tests::{
        FileCoverage, LineCoverage, RunId, TestItem, TestResult, TestState,
    };
}
use tests::{FileCoverage, RunId, TestItem, TestResult};

/// What can be run in a project, as a plugin finds it (decision-36): the type of the `run`
/// interface.
pub mod run {
    pub use super::bindings::xmide::plugin::run::{
        BuildStep, DebugRequest, RunConfiguration, RunDebug,
    };
}
use run::{RunConfiguration, RunDebug};

/// What a plugin's profilers record (decision-92): the types of the `profiling` interface.
/// What came of it is a [`Profile`].
pub mod profiling {
    pub use super::bindings::xmide::plugin::profiling::{
        Frame, Measure, ProfileId, ProfileRequest, Sample,
    };
}

/// What was recorded, or why nothing was: a message for the user.
pub type ProfileResult = Result<Profile, String>;
use profiling::{Frame, Measure, ProfileId, ProfileRequest, Sample};

/// What the IDE does for a command of a language server that its plugin ran (decision-84):
/// the types of the `language-servers` interface.
pub mod language_servers {
    pub use super::bindings::xmide::plugin::language_servers::{CommandOutcome, Locations};
}
use language_servers::CommandOutcome;

/// The repositories a provider of source control looks after (decision-82): the types of the
/// `scm` interface.
pub mod scm {
    pub use super::bindings::xmide::plugin::scm::{
        ActionRun, ActionTarget, ChangeGroup, ChangeSet, ChangedFile, ChosenLines, Commit,
        CommitName, Comparison, FileState, FileVersion, Head, HistoryPage, HistoryQuery,
        HistoryRequest, HistoryTarget, ItemList, LineBlock, LineCounts, LineRange, ListItem,
        NameKind, NamesRequest, Repository, RepositoryChanges, RepositoryId, RepositoryKind,
        SetEvent, SetFile, SetSwitch, VersionRequest,
    };
}
use scm::{ActionRun, ActionTarget, ChangeGroup, ChangeSet, HistoryPage, HistoryQuery, ItemList};
use scm::{CommitName, HistoryRequest, NamesRequest, Repository, RepositoryId, VersionRequest};

/// A folder that is open in a window: how it is reached, if it is on another machine.
#[derive(Clone)]
pub struct OpenFolder {
    pub path: PathBuf,
    pub there: Option<Arc<dyn FolderElsewhere>>,
}

/// What a plugin asks the user (decision-96): the types of the `questions` interface.
pub mod questions {
    pub use super::bindings::xmide::plugin::questions::{
        Answer, Choice, ChoiceQuestion, QuestionId, TextMessage, TextQuestion,
    };

    /// What a plugin does with a question.
    #[derive(Debug)]
    pub enum QuestionChange {
        AskChoice(ChoiceQuestion),
        AskText(TextQuestion),
        /// With the dialog of the system, whose button says this.
        AskFolder(String),
        /// Of a text that is being asked.
        Message(Option<TextMessage>),
        Close,
    }
}
use questions::{Answer, QuestionChange, QuestionId};

/// What the IDE asks of an open editor that keeps the file's data: save, undo, redo, reload.
pub use bindings::xmide::plugin::editor::Request as EditorRequest;

/// The first instance id the host gives to a view tab a plugin opens. Whoever opens editors
/// for files with [`Plugin::open_editor`] stays below it.
pub const FIRST_TAB_INSTANCE: EditorInstanceId = 1 << 63;

/// The largest state, in bytes, a plugin may give a view tab to restore it from.
pub const MAX_TAB_STATE: usize = 64 * 1024;

/// The most bytes that a plugin can write in one of its settings.
pub const MAX_SETTING: usize = 64 * 1024;

/// Identifies one open editor of a plugin: one tab. Chosen by whoever calls
/// [`Plugin::open_editor`], and not to be reused while the plugin runs.
pub type EditorInstanceId = u64;

/// The values of a plugin's settings, by key without the plugin's id: the user's, with no
/// folder, and those in each open project, with its folder. Each with the default where no
/// file gives one.
pub type PluginSettings = Vec<(Option<PathBuf>, BTreeMap<String, SettingValue>)>;

/// Receives what a plugin asks of the IDE. One handler per loaded plugin; every call names the
/// plugin by its manifest id.
pub trait HostHandler: Send + 'static {
    /// A line for the IDE's log.
    fn log(&mut self, plugin_id: &str, level: LogLevel, message: &str);

    /// Text for the plugin's channel in the Output panel. By default it is dropped.
    fn write_output(&mut self, _plugin_id: &str, _text: String) {}

    /// A short message to show to the user.
    fn show_message(&mut self, plugin_id: &str, level: MessageLevel, message: &str);

    /// The plugin opens a folder, on the machine of `root` if there is one: that of a project
    /// or of a repository it was asked about. By default it is dropped.
    fn open_folder(
        &mut self,
        _plugin_id: &str,
        _folder: PathBuf,
        _root: Option<PathBuf>,
        _window: FolderWindow,
    ) {
    }

    /// A short message to show to the user with a button for each of `actions` (at most
    /// [`MAX_NOTIFICATION_ACTIONS`]), named `id`. Whoever shows it answers with
    /// [`Plugin::notification_closed`]. By default it is dropped.
    fn show_notification(
        &mut self,
        _plugin_id: &str,
        _id: NotificationId,
        _level: MessageLevel,
        _message: &str,
        _actions: Vec<String>,
    ) {
    }

    /// The plugin shows, changes or takes away a progress notification named `id`. Whoever
    /// shows it tells the plugin of a cancel with [`Plugin::notification_closed`], with no
    /// action. Changes for an id that is gone, or not one of this plugin's progress
    /// notifications, are to be ignored. By default it is dropped.
    fn progress(&mut self, _plugin_id: &str, _id: NotificationId, _change: ProgressChange) {}

    /// The plugin asks the user something, as `id`, says something about its question, or
    /// takes it away. Whoever shows it answers once with [`Plugin::question_answered`], also
    /// when it could not be shown. By default nobody answers.
    fn question(&mut self, _plugin_id: &str, _id: QuestionId, _change: QuestionChange) {}

    /// Changes to the tree of one of the plugin's views.
    fn update_view(&mut self, plugin_id: &str, view_id: &str, patches: Vec<view::Patch>);

    /// The count to show as a badge on one of the plugin's views, or 0 for none. The view may
    /// be one the plugin does not have. By default it is dropped.
    fn set_view_badge(&mut self, _plugin_id: &str, _view_id: &str, _count: u32) {}

    /// Changes to the tree of one of the plugin's open editors. By default they are dropped.
    fn update_editor(
        &mut self,
        _plugin_id: &str,
        _instance: EditorInstanceId,
        _patches: Vec<view::Patch>,
    ) {
    }

    /// The plugin asks to change the text of one of its open editors: `edits` are for the
    /// text it was given as `version` with [`Plugin::editor_text`]. Whoever keeps the text
    /// drops them if it has another version by now. By default they are dropped.
    fn edit_editor_text(
        &mut self,
        _plugin_id: &str,
        _instance: EditorInstanceId,
        _version: u64,
        _edits: Vec<TextEdit>,
    ) {
    }

    /// One of the plugin's open editors says whether it has unsaved changes. By default it
    /// is dropped.
    fn set_editor_modified(
        &mut self,
        _plugin_id: &str,
        _instance: EditorInstanceId,
        _modified: bool,
    ) {
    }

    /// The plugin replaces its set of decorations called `name` on one of the documents it
    /// was told is open: `decorations` are for the text it was given as `version` with
    /// [`Plugin::document_text`]. Whoever keeps the text drops them if it has another
    /// version by now. By default they are dropped.
    fn set_decorations(
        &mut self,
        _plugin_id: &str,
        _document: DocumentId,
        _version: u64,
        _name: &str,
        _decorations: DecorationSet,
    ) {
    }

    /// The plugin takes its set called `name` away from one of those documents. By default
    /// it is dropped.
    fn clear_decorations(&mut self, _plugin_id: &str, _document: DocumentId, _name: &str) {}

    /// The plugin answers what it was asked with [`Plugin::suggest`]: once for each request,
    /// and not after [`Plugin::cancel_suggestion`]. By default it is dropped.
    fn give_suggestion(
        &mut self,
        _plugin_id: &str,
        _request: suggestions::RequestId,
        _suggestion: Option<Suggestion>,
    ) {
    }

    /// The plugin says what the tests of the project at `root` are, one it was asked about
    /// with [`Plugin::discover_tests`]: all of them, replacing what it said before. By
    /// default they are dropped, as are the three calls below.
    fn set_test_items(&mut self, _plugin_id: &str, _root: &str, _items: Vec<TestItem>) {}

    /// The plugin says how a test is going, or went, in a run started with
    /// [`Plugin::run_tests`] that it has not finished.
    fn report_test(&mut self, _plugin_id: &str, _run: RunId, _test: &str, _result: TestResult) {}

    /// The plugin passes on what such a run printed.
    fn test_output(&mut self, _plugin_id: &str, _run: RunId, _text: &str) {}

    /// The plugin says what to debug for a run started with [`Plugin::debug_test`]: once
    /// for a run, before it finishes it.
    fn debug_test(&mut self, _plugin_id: &str, _run: RunId, _how: RunDebug) {}

    /// The plugin says which lines the tests of a run started with
    /// [`Plugin::cover_tests`] ran, before it finishes it.
    fn test_coverage(&mut self, _plugin_id: &str, _run: RunId, _files: Vec<FileCoverage>) {}

    /// The plugin ends such a run: nothing more is taken for it.
    fn finish_test_run(&mut self, _plugin_id: &str, _run: RunId) {}

    /// A profile asked for with [`Plugin::start_profile`] is over: what was recorded, or why
    /// nothing was. Once for each that was started, also if the plugin fails or is dropped.
    fn finish_profile(&mut self, _plugin_id: &str, _profile: ProfileId, _result: ProfileResult) {}

    /// The plugin says what can be run in the project at `root`, one it was asked about
    /// with [`Plugin::discover_run_configurations`]: all of it, replacing what it said
    /// before. By default it is dropped.
    fn set_run_configurations(
        &mut self,
        _plugin_id: &str,
        _root: &str,
        _configurations: Vec<RunConfiguration>,
    ) {
    }

    /// The plugin says what the repository `repository` is, one it was asked to look after
    /// with [`Plugin::open_repository`] and that is still open: all of it, replacing what it
    /// said before. By default it is dropped.
    fn set_repository(&mut self, _plugin_id: &str, _repository: RepositoryId, _info: Repository) {}

    /// The plugin says what changed in such a repository: every group, replacing what it
    /// said before. By default it is dropped.
    fn set_repository_changes(
        &mut self,
        _plugin_id: &str,
        _repository: RepositoryId,
        _groups: Vec<ChangeGroup>,
    ) {
    }

    /// The plugin says what else such a repository has: every list, replacing what it said
    /// before. By default it is dropped.
    fn set_repository_lists(
        &mut self,
        _plugin_id: &str,
        _repository: RepositoryId,
        _lists: Vec<ItemList>,
    ) {
    }

    /// The plugin says which files are ignored in such a repository, a folder with all that is
    /// in it, replacing what it said before. By default it is dropped.
    fn set_ignored_files(&mut self, _plugin_id: &str, _repository: RepositoryId, _: Vec<String>) {}

    /// An action that the plugin was asked for with [`Plugin::run_repository_action`] has
    /// ended, or failed with this error. By default nobody waits for it.
    fn repository_action_finished(
        &mut self,
        _plugin_id: &str,
        _run: ActionRun,
        _error: Option<String>,
    ) {
    }

    /// Sets what is written in the message box of a repository, if it is `instead_of`, or
    /// whatever it is without that. By default there is no box.
    fn set_repository_message(
        &mut self,
        _plugin_id: &str,
        _repository: RepositoryId,
        _text: String,
        _instead_of: Option<String>,
    ) {
    }

    /// What a file is in a version that the plugin was asked for with
    /// [`Plugin::read_file_version`]: all it holds, `None` if it is not in it, or why that
    /// is not known. By default nobody waits for it.
    fn file_version_read(
        &mut self,
        _plugin_id: &str,
        _request: VersionRequest,
        _content: Result<Option<Vec<u8>>, String>,
    ) {
    }

    /// The plugin says what is in a set of changes of `repository`, one the plugin was asked to
    /// look after: to show it, or if it is shown. By default it is dropped.
    fn set_change_set(
        &mut self,
        _plugin_id: &str,
        _repository: RepositoryId,
        _set: ChangeSet,
        _shows: bool,
    ) {
    }

    /// The page of a history that the plugin was asked for with [`Plugin::read_history`], or
    /// why it is not known. By default nobody waits for it.
    fn history_read(
        &mut self,
        _plugin_id: &str,
        _request: HistoryRequest,
        _page: Result<HistoryPage, String>,
    ) {
    }

    /// The names that the plugin was asked for with [`Plugin::read_names`], or why they are not
    /// known. By default nobody waits for them.
    fn names_read(
        &mut self,
        _plugin_id: &str,
        _request: NamesRequest,
        _names: Result<Vec<CommitName>, String>,
    ) {
    }

    /// The plugin gives its language server `server` settings of its own, a JSON object, in
    /// the project at `root`, replacing what it gave before; `None` when they are forgotten,
    /// as the project is closed. By default it is dropped.
    fn set_language_server_settings(
        &mut self,
        _plugin_id: &str,
        _server: &str,
        _root: &str,
        _settings: Option<serde_json::Value>,
    ) {
    }

    /// The plugin writes its setting `key`, without its id, in the user's file: one of its
    /// manifest, with a value that is allowed. By default it is dropped.
    fn set_setting(&mut self, _plugin_id: &str, _key: &str, _value: SettingValue) {}

    /// The plugin opens a view tab: an editor instance without a file, named `instance`
    /// (chosen by the host, from [`FIRST_TAB_INSTANCE`] up), with its title and first tree.
    /// By default it is dropped, as are the three calls below.
    fn open_tab(
        &mut self,
        _plugin_id: &str,
        _instance: EditorInstanceId,
        _title: &str,
        _tree: view::Tree,
    ) {
    }

    /// The plugin changes the title of one of its view tabs.
    fn set_tab_title(&mut self, _plugin_id: &str, _instance: EditorInstanceId, _title: &str) {}

    /// The plugin wants one of its view tabs in front, with the keyboard.
    fn focus_tab(&mut self, _plugin_id: &str, _instance: EditorInstanceId) {}

    /// The plugin closes one of its view tabs. Whoever shows it answers with
    /// [`Plugin::close_editor`] once it is gone.
    fn close_tab(&mut self, _plugin_id: &str, _instance: EditorInstanceId) {}

    /// The plugin gives one of its view tabs the state to restore it from, or takes it
    /// away: what to hand to [`Plugin::restore_tab`] in a later run. By default it is
    /// dropped.
    fn set_tab_state(
        &mut self,
        _plugin_id: &str,
        _instance: EditorInstanceId,
        _state: Option<&str>,
    ) {
    }

    /// The plugin started the process `process` of its own, as `spec` says. Called on the
    /// plugin's thread, before anything the process does is handed to what
    /// [`Self::sidecar_events`] gave. Not called for one it started in the background
    /// (decision-48), whose events are handed over all the same. By default nothing is done.
    fn process_started(&mut self, _plugin_id: &str, _process: SidecarId, _spec: &SidecarSpec) {}

    /// Where what the plugin's sidecars do is reported. Asked once, when the plugin is
    /// loaded; the result is called on background threads, so it should only hand the event
    /// over. By default the events are dropped.
    fn sidecar_events(&mut self, _plugin_id: &str) -> Box<dyn Fn(SidecarEvent) + Send + Sync> {
        Box::new(|_| {})
    }

    /// Where what a sidecar that runs `program` asks the user is reported, on a background
    /// thread. The plugin is told nothing of it. By default it gets no answer.
    fn sidecar_questions(
        &mut self,
        _plugin_id: &str,
        _program: &str,
    ) -> Box<dyn Fn(SidecarAsks) + Send> {
        Box::new(|_| {})
    }
}

/// How often the clock that enforces [`Limits::call_timeout`] ticks: a call is interrupted at
/// most this long after its budget.
const TICK: Duration = Duration::from_millis(10);

/// What a plugin may use of the machine it runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// How long one call into the plugin may run. Time spent inside the host's own functions
    /// is not interrupted, and that of the `files` and `profiling` interfaces and of reading
    /// and writing the file of an editor does not count.
    pub call_timeout: Duration,
    /// How long the functions of the `files` and `profiling` interfaces may take, together, in
    /// one call.
    pub files_timeout: Duration,
    /// The most memory, in bytes, the plugin's instance may hold.
    pub max_memory: usize,
}

impl Default for Limits {
    /// Five seconds per call, ten more to read files, and 256 MiB: generous for glue code, which is what a plugin is
    /// (heavy work belongs in sidecar processes).
    fn default() -> Self {
        Self {
            call_timeout: Duration::from_secs(5),
            files_timeout: Duration::from_secs(10),
            max_memory: 256 * 1024 * 1024,
        }
    }
}

/// Why a plugin could not be loaded or a call to it failed.
#[derive(Debug)]
pub enum PluginError {
    /// The manifest is missing or cannot be read.
    ManifestUnreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The manifest is not a valid `xmide-plugin.toml`.
    Manifest {
        path: PathBuf,
        source: ManifestError,
    },
    /// An icon the manifest names is missing or is not an image the IDE can show.
    Icon { path: PathBuf, reason: String },
    /// The entry file is missing, is not a component, or is not of the plugin world.
    Component { path: PathBuf, reason: String },
    /// The plugin's code failed while running: a panic, an out-of-bounds access, more memory
    /// than [`Limits::max_memory`]... The plugin is now failed.
    Trap { plugin_id: String, reason: String },
    /// A call ran longer than [`Limits::call_timeout`] and was interrupted. The plugin is now
    /// failed.
    Timeout { plugin_id: String, budget: Duration },
    /// The plugin failed earlier (`reason` says how) and was not run. Load it again to use it.
    Failed { plugin_id: String, reason: String },
    /// The plugin has no component: it is only its manifest and its files, and cannot be
    /// asked anything.
    NoComponent { plugin_id: String },
    /// The command ran and reported an error: a message for the user.
    Command { plugin_id: String, message: String },
    /// A view the plugin's manifest does not declare was asked for. The plugin was not
    /// called and stays usable.
    UnknownView { plugin_id: String, view_id: String },
    /// A call named an editor the plugin's manifest does not declare.
    UnknownEditor {
        plugin_id: String,
        editor_id: String,
    },
    /// A document was opened for a plugin whose manifest decorates nothing.
    NoDecorations { plugin_id: String },
    /// The plugin was asked for a suggestion in a file its manifest suggests nothing in.
    NoSuggestions { plugin_id: String },
    /// The plugin was asked for the tests of a kind of project its manifest does not name
    /// in `contributes.tests`, or to run tests of a root it was not asked about: `place`
    /// is that kind, or that root.
    NoTests { plugin_id: String, place: String },
    /// The plugin was asked what can be run in a kind of project its manifest does not
    /// name in `contributes.run`.
    NoRunConfigurations { plugin_id: String, project: String },
    /// The plugin was asked to look after a repository that `marker` marks, which its
    /// manifest's `contributes.scm` does not name, or it has no `contributes.scm`.
    NoScm { plugin_id: String, marker: String },
    /// The plugin was asked to look after a repository as one it already looks after.
    RepositoryOpen {
        plugin_id: String,
        repository: RepositoryId,
    },
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ManifestUnreadable { path, source } => {
                write!(f, "cannot read {}: {source}", path.display())
            }
            Self::Manifest { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Icon { path, reason } => {
                write!(f, "cannot load plugin icon {}: {reason}", path.display())
            }
            Self::Component { path, reason } => {
                write!(
                    f,
                    "cannot load plugin component {}: {reason}",
                    path.display()
                )
            }
            Self::Trap { plugin_id, reason } => write!(f, "plugin {plugin_id} crashed: {reason}"),
            Self::Timeout { plugin_id, budget } => {
                write!(
                    f,
                    "plugin {plugin_id} did not answer within {budget:?} and was stopped"
                )
            }
            Self::Failed { plugin_id, reason } => {
                write!(
                    f,
                    "plugin {plugin_id} is stopped because it failed earlier: {reason}"
                )
            }
            Self::NoComponent { plugin_id } => {
                write!(f, "plugin {plugin_id} has no component to call")
            }
            Self::Command { plugin_id, message } => write!(f, "{plugin_id}: {message}"),
            Self::UnknownView { plugin_id, view_id } => {
                write!(f, "plugin {plugin_id} declares no view {view_id}")
            }
            Self::UnknownEditor {
                plugin_id,
                editor_id,
            } => {
                write!(f, "plugin {plugin_id} declares no editor {editor_id}")
            }
            Self::NoDecorations { plugin_id } => {
                write!(f, "plugin {plugin_id} declares no decorations")
            }
            Self::NoSuggestions { plugin_id } => {
                write!(f, "plugin {plugin_id} declares no suggestions there")
            }
            Self::NoTests { plugin_id, place } => {
                write!(f, "plugin {plugin_id} finds no tests in {place}")
            }
            Self::NoRunConfigurations { plugin_id, project } => {
                write!(f, "plugin {plugin_id} finds nothing to run in {project}")
            }
            Self::NoScm { plugin_id, marker } => {
                write!(
                    f,
                    "plugin {plugin_id} has no repositories marked by {marker}"
                )
            }
            Self::RepositoryOpen {
                plugin_id,
                repository,
            } => {
                write!(
                    f,
                    "plugin {plugin_id} already has a repository {repository}"
                )
            }
        }
    }
}

impl std::error::Error for PluginError {}

/// What a plugin's instance can reach: its handler and an empty WASI context.
struct State {
    plugin_id: String,
    /// The folder the plugin was loaded from.
    folder: PathBuf,
    handler: Box<dyn HostHandler>,
    /// The processes the plugin asked for. Killed when the plugin is dropped.
    sidecars: Sidecars,
    /// What marks a repository that the plugin looks after.
    markers: Vec<String>,
    /// Whether the manifest declares the `process` capability.
    may_spawn: bool,
    /// The file of every open editor that keeps the file's data: what the plugin may read
    /// and write, through that editor.
    editor_files: HashMap<EditorInstanceId, EditorFile>,
    /// How many view tabs the plugin has opened so far.
    tabs_opened: u64,
    /// The documents the plugin was told are open: those it may decorate.
    documents: HashSet<DocumentId>,
    /// The suggestions the plugin was asked for and that are not over: whether it gave each.
    suggestions: HashMap<suggestions::RequestId, bool>,
    /// The files it was asked for them in.
    suggestion_files: HashSet<suggestions::FileId>,
    /// The project roots the plugin was asked the tests of: those it may say them of.
    test_roots: HashSet<String>,
    /// The project roots the plugin was asked what can be run in.
    run_roots: HashSet<String>,
    /// The repositories the plugin was asked to look after and that are open, each with its
    /// folder: those it may say something of.
    repositories: HashMap<RepositoryId, String>,
    /// What it was asked to do in them and has not said the end of.
    action_runs: HashSet<ActionRun>,
    /// The versions of files it was asked for and has not given, each with its repository.
    version_requests: HashMap<VersionRequest, RepositoryId>,
    /// The same of the pages of histories.
    history_requests: HashMap<HistoryRequest, RepositoryId>,
    /// And of the names of repositories.
    names_requests: HashMap<NamesRequest, RepositoryId>,
    /// The questions of the plugin that are open.
    questions: HashMap<QuestionId, AskedFor>,
    /// When it wants to be called again.
    wakes: Wakes,
    /// The machine of those roots and folders: how it is reached, or `None` for this one
    /// (decision-73). See [`State::there`].
    machines: HashMap<String, Option<Arc<dyn FolderElsewhere>>>,
    /// The folders of the window that the last command was run in.
    open_folders: Vec<String>,
    /// Those of them whose machine is only known because of that.
    lent_folders: Vec<String>,
    /// The language servers of the manifest that take settings.
    settable_servers: HashSet<String>,
    /// Those the plugin gave settings to, each with the root.
    set_servers: HashSet<(String, String)>,
    /// The projects, as a root and its kind, the plugin was asked about in either way and
    /// not told are closed.
    projects: HashSet<(String, String)>,
    /// The runs of tests the plugin was asked for and has not finished.
    test_runs: HashSet<RunId>,
    /// Those of them that are to say what to debug, and have not.
    debug_runs: HashSet<RunId>,
    /// Those of them that are with coverage.
    coverage_runs: HashSet<RunId>,
    /// The profiles it was asked for and that are not over.
    profiles: HashMap<ProfileId, Recording>,
    /// The values of its settings, as the IDE last gave them, or their defaults until then.
    settings: PluginSettings,
    /// What each of them can be.
    setting_kinds: BTreeMap<String, SettingKind>,
    files_time: FilesTime,
    wasi: WasiCtx,
    table: ResourceTable,
    limits: StoreLimits,
    /// The largest file, in bytes, that `read-file` gives an editor (decision-78).
    max_editor_file: u64,
}

/// A profile that a plugin is recording.
struct Recording {
    /// Where its profiler writes, for the plugin to read. Deleted with this.
    folder: TempDir,
    said: Builder,
}

/// How long reading and writing files took, and putting together what a profiler recorded.
struct FilesTime {
    /// What is left for the functions of the `files` and `profiling` interfaces in the call
    /// that is running.
    left: Duration,
    /// What they, and `read-file` and `write-file` of an editor, took and the deadline of the
    /// call was not yet moved for.
    owed: Duration,
}

impl FilesTime {
    fn spend(&mut self, spent: Duration) {
        self.left = self.left.saturating_sub(spent);
        self.owed += spent;
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl bindings::xmide::plugin::view::Host for State {}
impl bindings::xmide::plugin::drawing::Host for State {}

impl bindings::xmide::plugin::host::Host for State {
    fn log(&mut self, level: LogLevel, message: String) {
        self.handler.log(&self.plugin_id, level, &message);
    }

    fn write_output(&mut self, text: String) {
        self.handler.write_output(&self.plugin_id, text);
    }

    fn show_message(&mut self, level: MessageLevel, message: String) {
        self.handler.show_message(&self.plugin_id, level, &message);
    }

    fn open_folder(
        &mut self,
        folder: String,
        root: Option<String>,
        window: FolderWindow,
    ) -> Result<(), String> {
        if !Path::new(&folder).is_absolute() {
            return Err(format!("{folder} is not an absolute path"));
        }
        if let Some(root) = &root
            && !self.repositories.values().any(|of| of == root)
        {
            self.check_root(root)?;
        }
        let (folder, root) = (PathBuf::from(folder), root.map(PathBuf::from));
        self.handler
            .open_folder(&self.plugin_id, folder, root, window);
        Ok(())
    }

    fn open_folders(&mut self) -> Vec<String> {
        self.open_folders.clone()
    }

    fn show_notification(
        &mut self,
        level: MessageLevel,
        message: String,
        mut actions: Vec<String>,
    ) -> NotificationId {
        let id = NEXT_NOTIFICATION.fetch_add(1, Ordering::Relaxed);
        actions.truncate(MAX_NOTIFICATION_ACTIONS);
        self.handler
            .show_notification(&self.plugin_id, id, level, &message, actions);
        id
    }

    fn show_progress(
        &mut self,
        title: String,
        message: Option<String>,
        percentage: Option<u8>,
        cancellable: bool,
    ) -> NotificationId {
        let id = NEXT_NOTIFICATION.fetch_add(1, Ordering::Relaxed);
        let change = ProgressChange::Show {
            title,
            message,
            percentage: percentage.map(|percentage| percentage.min(100)),
            cancellable,
        };
        self.handler.progress(&self.plugin_id, id, change);
        id
    }

    fn update_progress(
        &mut self,
        id: NotificationId,
        message: Option<String>,
        percentage: Option<u8>,
    ) {
        let percentage = percentage.map(|percentage| percentage.min(100));
        let change = ProgressChange::Update {
            message,
            percentage,
        };
        self.handler.progress(&self.plugin_id, id, change);
    }

    fn close_progress(&mut self, id: NotificationId) {
        self.handler
            .progress(&self.plugin_id, id, ProgressChange::Close);
    }

    fn update_view(&mut self, view_id: String, patches: Vec<view::Patch>) {
        self.handler.update_view(&self.plugin_id, &view_id, patches);
    }

    fn set_view_badge(&mut self, view_id: String, count: u32) {
        self.handler
            .set_view_badge(&self.plugin_id, &view_id, count);
    }

    fn get_setting(&mut self, key: String, path: Option<String>) -> Option<WitSettingValue> {
        setting_in(&self.settings, &key, path.as_deref().map(Path::new)).map(to_wit)
    }

    fn set_setting(&mut self, key: String, value: WitSettingValue) -> Result<(), String> {
        let Some(kind) = self.setting_kinds.get(&key) else {
            return Err(format!("{key} is not a setting in the manifest"));
        };
        let size = match &value {
            WitSettingValue::Text(it) => it.len(),
            WitSettingValue::Texts(all) => all.iter().map(|it| it.len() + 1).sum(),
            _ => 0,
        };
        if size > MAX_SETTING {
            return Err(format!(
                "{key} may have {MAX_SETTING} bytes at most, not {size}"
            ));
        }
        let value = from_wit(value);
        kind.check(&value).map_err(|why| format!("{key} {why}"))?;
        self.handler.set_setting(&self.plugin_id, &key, value);
        Ok(())
    }

    fn wake_after(&mut self, seconds: u32) -> Result<WakeId, String> {
        self.wakes.add(seconds, Now::read())
    }

    fn cancel_wake(&mut self, wake: WakeId) {
        self.wakes.remove(wake);
    }
}

/// What a question is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AskedFor {
    Choice,
    Text,
    Folder,
}

impl State {
    fn ask(&mut self, what: AskedFor, question: QuestionChange) -> QuestionId {
        let id = NEXT_QUESTION.fetch_add(1, Ordering::Relaxed);
        self.questions.insert(id, what);
        self.handler.question(&self.plugin_id, id, question);
        id
    }
}

impl bindings::xmide::plugin::questions::Host for State {
    fn ask_choice(&mut self, question: questions::ChoiceQuestion) -> QuestionId {
        self.ask(AskedFor::Choice, QuestionChange::AskChoice(question))
    }

    fn ask_text(&mut self, question: questions::TextQuestion) -> QuestionId {
        self.ask(AskedFor::Text, QuestionChange::AskText(question))
    }

    fn ask_folder(&mut self, action: String) -> QuestionId {
        self.ask(AskedFor::Folder, QuestionChange::AskFolder(action))
    }

    fn set_text_message(&mut self, id: QuestionId, message: Option<questions::TextMessage>) {
        if self.questions.get(&id) == Some(&AskedFor::Text) {
            let message = QuestionChange::Message(message);
            self.handler.question(&self.plugin_id, id, message);
        }
    }

    fn close_question(&mut self, id: QuestionId) {
        if self.questions.remove(&id).is_some() {
            self.handler
                .question(&self.plugin_id, id, QuestionChange::Close);
        }
    }
}

use bindings::xmide::plugin::host::SettingValue as WitSettingValue;
use wakes::{Now, Wakes};

/// The value of `key` among `settings` for `path`: in the project with the longest folder that
/// has it, else the user's.
fn setting_in<'a>(
    settings: &'a PluginSettings,
    key: &str,
    path: Option<&Path>,
) -> Option<&'a SettingValue> {
    let has = |folder: &Option<PathBuf>| match (folder, path) {
        (Some(folder), Some(path)) => path.starts_with(folder),
        _ => false,
    };
    let depth = |folder: &Option<PathBuf>| folder.as_ref().map_or(0, |it| it.components().count());
    let project = settings.iter().filter(|(folder, _)| has(folder));
    let project = project.max_by_key(|(folder, _)| depth(folder));
    let user = settings.iter().find(|(folder, _)| folder.is_none());
    project
        .and_then(|(_, values)| values.get(key))
        .or_else(|| user.and_then(|(_, values)| values.get(key)))
}

fn to_wit(value: &SettingValue) -> WitSettingValue {
    match value {
        SettingValue::Bool(it) => WitSettingValue::Boolean(*it),
        SettingValue::Integer(it) => WitSettingValue::Integer(*it),
        SettingValue::Number(it) => WitSettingValue::Number(*it),
        SettingValue::Text(it) => WitSettingValue::Text(it.clone()),
        SettingValue::List(it) => WitSettingValue::Texts(it.clone()),
    }
}

fn from_wit(value: WitSettingValue) -> SettingValue {
    match value {
        WitSettingValue::Boolean(it) => SettingValue::Bool(it),
        WitSettingValue::Integer(it) => SettingValue::Integer(it),
        WitSettingValue::Number(it) => SettingValue::Number(it),
        WitSettingValue::Text(it) => SettingValue::Text(it),
        WitSettingValue::Texts(it) => SettingValue::List(it),
    }
}

impl bindings::xmide::plugin::editor::Host for State {
    fn update(&mut self, instance: EditorInstanceId, patches: Vec<view::Patch>) {
        self.handler
            .update_editor(&self.plugin_id, instance, patches);
    }

    fn edit_text(&mut self, instance: EditorInstanceId, version: u64, edits: Vec<TextEdit>) {
        self.handler
            .edit_editor_text(&self.plugin_id, instance, version, edits);
    }

    fn set_modified(&mut self, instance: EditorInstanceId, modified: bool) {
        self.handler
            .set_editor_modified(&self.plugin_id, instance, modified);
    }

    fn read_file(&mut self, instance: EditorInstanceId) -> Result<Vec<u8>, String> {
        let start = Instant::now();
        let (path, there) = self.editor_file(instance)?;
        let read = |files: &dyn xm_project::Files, limit| {
            let read = futures::executor::block_on(files.read(path, limit));
            read.map_err(|error| match error {
                xm_project::OpenError::Io(error) => error.to_string(),
                other => other.to_string(),
            })
        };
        let limit = self.max_editor_file;
        let read = match there {
            None => read(&xm_project::LocalFiles, limit),
            // On the machine of the file, and nothing of it on this one (decision-73).
            Some(there) => there_files(&**there)
                .and_then(|files| read(&*files, limit.min(xm_project::MAX_FILE_SIZE))),
        };
        let read = read.map_err(|error| format!("cannot read {}: {error}", path.display()));
        self.files_time.owed += start.elapsed();
        read
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "this disk only for a file of this machine; one of another is written through its files"
    )]
    fn write_file(&mut self, instance: EditorInstanceId, bytes: Vec<u8>) -> Result<(), String> {
        let start = Instant::now();
        let (path, there) = self.editor_file(instance)?;
        let written = match there {
            None => fs::write(path, bytes).map_err(|error| error.to_string()),
            Some(there) => there_files(&**there).and_then(|files| {
                let written = futures::executor::block_on(files.write(path, bytes));
                written.map_err(|error| error.to_string())
            }),
        };
        let written = written.map_err(|error| format!("cannot write {}: {error}", path.display()));
        self.files_time.owed += start.elapsed();
        written
    }
}

impl State {
    /// An error for a root the plugin was not asked about, or that is closed.
    fn check_root(&self, root: &str) -> Result<(), String> {
        let asked = self.test_roots.contains(root) || self.run_roots.contains(root);
        match asked || self.is_of_profile(root) {
            true => Ok(()),
            false => Err(format!(
                "{root} is not a project the plugin was asked about"
            )),
        }
    }

    /// Whether `folder` is the one of a profile that is being recorded.
    fn is_of_profile(&self, folder: &str) -> bool {
        let mut profiles = self.profiles.values();
        profiles.any(|it| it.folder.path() == Path::new(folder))
    }

    /// The profile `id` is over.
    fn end_profile(&mut self, id: ProfileId, result: impl FnOnce(Builder) -> ProfileResult) {
        if let Some(Recording { folder, said }) = self.profiles.remove(&id) {
            // What the profiler wrote may be large, or cannot be deleted: so be it.
            drop(folder);
            self.handler
                .finish_profile(&self.plugin_id, id, result(said));
        }
    }

    /// Nobody is left to say anything of the profiles that are being recorded: `reason`.
    fn fail_profiles(&mut self, reason: &str) {
        let profiles: Vec<ProfileId> = self.profiles.keys().copied().collect();
        for id in profiles {
            self.end_profile(id, |_| Err(reason.to_owned()));
        }
    }

    /// What was being done in a repository as `run` has ended, unless it had already.
    fn end_action(&mut self, run: ActionRun, error: Option<String>) {
        if self.action_runs.remove(&run) {
            self.handler
                .repository_action_finished(&self.plugin_id, run, error);
        }
    }

    /// The file version asked for as `request` is known, unless it already was.
    fn end_version_request(
        &mut self,
        request: VersionRequest,
        content: Result<Option<Vec<u8>>, String>,
    ) {
        if self.version_requests.remove(&request).is_some() {
            self.handler
                .file_version_read(&self.plugin_id, request, content);
        }
    }

    /// The page of a history asked for as `request` is known, unless it already was.
    fn end_history_request(&mut self, request: HistoryRequest, page: Result<HistoryPage, String>) {
        if self.history_requests.remove(&request).is_some() {
            self.handler.history_read(&self.plugin_id, request, page);
        }
    }

    /// The names asked for as `request` are known, unless they already were.
    fn end_names_request(&mut self, request: NamesRequest, names: Result<Vec<CommitName>, String>) {
        if self.names_requests.remove(&request).is_some() {
            self.handler.names_read(&self.plugin_id, request, names);
        }
    }

    /// Nobody is left to give what was asked for of `repository`, or of any: `reason`.
    fn fail_reads(&mut self, repository: Option<RepositoryId>, reason: &str) {
        let of_it = |asked: &HashMap<u64, RepositoryId>| -> Vec<u64> {
            let asked = asked.iter();
            let asked = asked.filter(|(_, of)| repository.is_none_or(|it| it == **of));
            asked.map(|(request, _)| *request).collect()
        };
        for request in of_it(&self.version_requests) {
            self.end_version_request(request, Err(reason.to_owned()));
        }
        for request in of_it(&self.history_requests) {
            self.end_history_request(request, Err(reason.to_owned()));
        }
        for request in of_it(&self.names_requests) {
            self.end_names_request(request, Err(reason.to_owned()));
        }
    }

    /// Nobody is left to end what was being done in the repositories: `reason`.
    fn fail_actions(&mut self, reason: &str) {
        let runs: Vec<ActionRun> = self.action_runs.iter().copied().collect();
        for run in runs {
            self.end_action(run, Some(reason.to_owned()));
        }
    }

    /// Has `folder` be on that machine, unless a project or a repository there says it.
    fn lend(&mut self, folder: &str, there: Option<Arc<dyn FolderElsewhere>>) {
        let is_lent = self.lent_folders.iter().any(|it| it == folder);
        if is_lent || !self.machines.contains_key(folder) {
            self.machines.insert(folder.to_owned(), there);
        }
        if !is_lent && !self.is_used(folder) {
            self.lent_folders.push(folder.to_owned());
        }
    }

    /// A folder that the user chose on this machine is of this one, also inside the path of one
    /// that is open on another. Whether that can be said: not if it is that very path.
    fn is_lent_here(&mut self, folder: &str) -> bool {
        if matches!(self.machines.get(folder), Some(Some(_))) {
            return false;
        }
        self.lend(folder, None);
        true
    }

    /// Whether it is the folder of a project or a repository that is open.
    fn is_used(&self, folder: &str) -> bool {
        self.repositories.values().any(|of| of == folder)
            || self.projects.iter().any(|(of, _)| of == folder)
    }

    /// How `folder` is reached, if it is on another machine: nothing of it is read or run on
    /// this one. The nearest root it is in says so, since a folder of one machine may have
    /// the path of one inside a folder of another.
    fn there(&self, folder: &Path) -> Option<&Arc<dyn FolderElsewhere>> {
        let roots = self.machines.iter().map(|(root, it)| (Path::new(root), it));
        let around = roots.filter(|(root, _)| folder.starts_with(root));
        let nearest = around.max_by_key(|(root, _)| root.components().count())?;
        nearest.1.as_ref()
    }

    /// Does something with the files of `root`, if the plugin was asked about it and has time
    /// left for that: until when is given to `work`.
    fn with_files<T>(
        &mut self,
        root: &str,
        work: impl FnOnce(&Path, Option<&dyn FolderElsewhere>, Instant) -> Result<T, String>,
    ) -> Result<T, String> {
        self.check_root(root)?;
        // What a profiler wrote is always on this machine.
        let there = match self.is_of_profile(root) {
            true => None,
            false => self.there(Path::new(root)).cloned(),
        };
        let time = &mut self.files_time;
        if time.left.is_zero() {
            return Err(files::OUT_OF_TIME.into());
        }
        let start = Instant::now();
        let result = work(Path::new(root), there.as_deref(), start + time.left);
        time.spend(start.elapsed());
        result
    }
}

impl bindings::xmide::plugin::files::Host for State {
    fn list_files(
        &mut self,
        root: String,
        patterns: Vec<String>,
    ) -> Result<Vec<bindings::xmide::plugin::files::FileInfo>, String> {
        self.with_files(&root, |root, there, until| match there {
            Some(there) => files::list_elsewhere(there, root, &patterns, until),
            None => files::list(root, &patterns, until),
        })
    }

    fn read_file(&mut self, root: String, path: String) -> Result<Vec<u8>, String> {
        let max = match self.is_of_profile(&root) {
            true => files::MAX_PROFILE_FILE_SIZE,
            false => files::MAX_FILE_SIZE,
        };
        self.with_files(&root, |root, there, _| match there {
            Some(there) => files::read_elsewhere(there, root, &path),
            None => files::read(root, &path, max),
        })
    }
}

/// What is said to a plugin of a profile it was not asked for, or that is over.
const NO_PROFILE: &str = "there is no such profile, or it is over";

impl bindings::xmide::plugin::profiling::Host for State {
    fn add_frames(&mut self, profile: ProfileId, frames: Vec<Frame>) -> Result<u32, String> {
        let recording = self.profiles.get_mut(&profile).ok_or(NO_PROFILE)?;
        let frames = frames.into_iter().map(|frame| xm_profile::Frame {
            name: frame.name,
            module: frame.module,
            file: frame.file.map(PathBuf::from),
            line: frame.line,
        });
        let first = recording.said.add_frames(frames.collect());
        first.map_err(|error| error.to_string())
    }

    fn add_samples(&mut self, profile: ProfileId, samples: Vec<Sample>) -> Result<(), String> {
        let recording = self.profiles.get_mut(&profile).ok_or(NO_PROFILE)?;
        let time = &mut self.files_time;
        if time.left.is_zero() {
            return Err("adding samples takes too long".into());
        }
        let start = Instant::now();
        let mut samples = samples.iter();
        let added =
            samples.try_for_each(|sample| recording.said.add_sample(&sample.stack, sample.weight));
        time.spend(start.elapsed());
        added.map_err(|error| error.to_string())
    }

    fn finish(&mut self, profile: ProfileId) {
        let start = Instant::now();
        self.end_profile(profile, |said| Ok(said.finish()));
        self.files_time.spend(start.elapsed());
    }

    fn fail(&mut self, profile: ProfileId, message: String) {
        self.end_profile(profile, |_| Err(message));
    }
}

/// Why a version of a file is not known when its repository is gone.
const CLOSED: &str = "the repository is not open any more";

impl Drop for State {
    fn drop(&mut self) {
        // First: a profiler that still writes would keep its folder from being deleted.
        self.sidecars.kill_all();
        self.fail_profiles("the plugin that recorded it was stopped");
    }
}

/// What is said of a root the plugin was not asked about is dropped here.
impl bindings::xmide::plugin::run::Host for State {
    fn set_configurations(&mut self, root: String, configurations: Vec<RunConfiguration>) {
        if self.run_roots.contains(&root) {
            let plugin_id = &self.plugin_id;
            self.handler
                .set_run_configurations(plugin_id, &root, configurations);
        }
    }
}

impl bindings::xmide::plugin::language_servers::Host for State {
    fn set_settings(
        &mut self,
        server: String,
        root: String,
        settings: String,
    ) -> Result<(), String> {
        if !self.settable_servers.contains(&server) {
            return Err(format!(
                "{server} is not a language server with settings in the manifest"
            ));
        }
        self.check_root(&root)?;
        let settings: serde_json::Value = serde_json::from_str(&settings)
            .map_err(|error| format!("the settings are not JSON: {error}"))?;
        if !settings.is_object() {
            return Err("the settings are not a JSON object".into());
        }
        self.handler
            .set_language_server_settings(&self.plugin_id, &server, &root, Some(settings));
        self.set_servers.insert((server, root));
        Ok(())
    }
}

/// What is said of a repository that is not open, or not any more, is dropped here.
impl bindings::xmide::plugin::scm::Host for State {
    fn set_repository(&mut self, repository: RepositoryId, info: Repository) {
        if self.repositories.contains_key(&repository) {
            self.handler
                .set_repository(&self.plugin_id, repository, info);
        }
    }

    fn set_changes(&mut self, repository: RepositoryId, groups: Vec<ChangeGroup>) {
        if self.repositories.contains_key(&repository) {
            self.handler
                .set_repository_changes(&self.plugin_id, repository, groups);
        }
    }

    fn set_lists(&mut self, repository: RepositoryId, lists: Vec<ItemList>) {
        if self.repositories.contains_key(&repository) {
            self.handler
                .set_repository_lists(&self.plugin_id, repository, lists);
        }
    }

    fn set_ignored(&mut self, repository: RepositoryId, paths: Vec<String>) {
        if self.repositories.contains_key(&repository) {
            self.handler
                .set_ignored_files(&self.plugin_id, repository, paths);
        }
    }

    fn has_bin(&mut self, repository: RepositoryId) -> bool {
        let root = self.repositories.get(&repository);
        root.is_some_and(|it| self.there(Path::new(it)).is_none()) && xm_project::has_trash()
    }

    fn move_to_bin(&mut self, repository: RepositoryId, paths: Vec<String>) -> Result<(), String> {
        if !self.may_spawn {
            return Err("the plugin's manifest does not declare the process capability".into());
        }
        let root = self.repositories.get(&repository).cloned();
        let root = root.ok_or("the repository is not open")?;
        if !self.has_bin(repository) {
            return Err("there is no bin on that system".into());
        }
        let start = Instant::now();
        let until = start + self.files_time.left;
        let moved = files::move_to_bin(
            Path::new(&root),
            &paths,
            &self.markers,
            until,
            xm_project::move_to_trash,
        );
        self.files_time.spend(start.elapsed());
        moved
    }

    fn show_changes(&mut self, repository: RepositoryId, set: ChangeSet) {
        if self.repositories.contains_key(&repository) {
            self.handler
                .set_change_set(&self.plugin_id, repository, set, true);
        }
    }

    fn update_changes(&mut self, repository: RepositoryId, set: ChangeSet) {
        if self.repositories.contains_key(&repository) {
            self.handler
                .set_change_set(&self.plugin_id, repository, set, false);
        }
    }

    fn set_message(&mut self, repository: RepositoryId, text: String, instead_of: Option<String>) {
        if self.repositories.contains_key(&repository) {
            self.handler
                .set_repository_message(&self.plugin_id, repository, text, instead_of);
        }
    }

    fn finish_action(&mut self, run: ActionRun, error: Option<String>) {
        self.end_action(run, error);
    }

    fn give_file_version(
        &mut self,
        request: VersionRequest,
        content: Result<Option<Vec<u8>>, String>,
    ) {
        self.end_version_request(request, content);
    }

    fn give_history(&mut self, request: HistoryRequest, page: Result<HistoryPage, String>) {
        self.end_history_request(request, page);
    }

    fn give_names(&mut self, request: NamesRequest, names: Result<Vec<CommitName>, String>) {
        self.end_names_request(request, names);
    }
}

/// The tests of a root the plugin was not asked about, and what is said of a run that is
/// not going, are dropped here.
impl bindings::xmide::plugin::tests::Host for State {
    fn set_items(&mut self, root: String, items: Vec<TestItem>) {
        if self.test_roots.contains(&root) {
            self.handler.set_test_items(&self.plugin_id, &root, items);
        }
    }

    fn report(&mut self, run: RunId, test: String, outcome: TestResult) {
        if self.test_runs.contains(&run) {
            self.handler
                .report_test(&self.plugin_id, run, &test, outcome);
        }
    }

    fn output(&mut self, run: RunId, text: String) {
        if self.test_runs.contains(&run) {
            self.handler.test_output(&self.plugin_id, run, &text);
        }
    }

    fn debug(&mut self, run: RunId, how: RunDebug) {
        if self.test_runs.contains(&run) && self.debug_runs.remove(&run) {
            self.handler.debug_test(&self.plugin_id, run, how);
        }
    }

    fn with_coverage(&mut self, run: RunId) -> bool {
        self.test_runs.contains(&run) && self.coverage_runs.contains(&run)
    }

    fn coverage(&mut self, run: RunId, files: Vec<FileCoverage>) {
        if self.test_runs.contains(&run) && self.coverage_runs.contains(&run) {
            self.handler.test_coverage(&self.plugin_id, run, files);
        }
    }

    fn finish(&mut self, run: RunId) {
        self.debug_runs.remove(&run);
        self.coverage_runs.remove(&run);
        if self.test_runs.remove(&run) {
            self.handler.finish_test_run(&self.plugin_id, run);
        }
    }
}

/// An answer to what the plugin was not asked, or that is no longer wanted, is dropped here.
impl bindings::xmide::plugin::suggestions::Host for State {
    fn give(&mut self, request: suggestions::RequestId, suggestion: Option<Suggestion>) {
        if self.suggestions.get(&request) != Some(&false) {
            return;
        }
        match suggestion {
            Some(_) => self.suggestions.insert(request, true),
            None => self.suggestions.remove(&request),
        };
        self.handler
            .give_suggestion(&self.plugin_id, request, suggestion);
    }
}

/// Decorations for a document the plugin was not told is open, or was told is closed, are
/// dropped here.
impl bindings::xmide::plugin::decorations::Host for State {
    fn set(&mut self, document: DocumentId, version: u64, name: String, set: DecorationSet) {
        if self.documents.contains(&document) {
            self.handler
                .set_decorations(&self.plugin_id, document, version, &name, set);
        }
    }

    fn clear(&mut self, document: DocumentId, name: String) {
        if self.documents.contains(&document) {
            self.handler
                .clear_decorations(&self.plugin_id, document, &name);
        }
    }
}

impl bindings::xmide::plugin::tab::Host for State {
    fn open(&mut self, title: String, tree: view::Tree) -> EditorInstanceId {
        let instance = FIRST_TAB_INSTANCE + self.tabs_opened;
        self.tabs_opened += 1;
        self.handler
            .open_tab(&self.plugin_id, instance, &title, tree);
        instance
    }

    fn set_title(&mut self, instance: EditorInstanceId, title: String) {
        self.handler
            .set_tab_title(&self.plugin_id, instance, &title);
    }

    fn focus(&mut self, instance: EditorInstanceId) {
        self.handler.focus_tab(&self.plugin_id, instance);
    }

    fn close(&mut self, instance: EditorInstanceId) {
        self.handler.close_tab(&self.plugin_id, instance);
    }

    fn set_state(
        &mut self,
        instance: EditorInstanceId,
        state: Option<String>,
    ) -> Result<(), String> {
        let size = state.as_ref().map_or(0, String::len);
        if size > MAX_TAB_STATE {
            return Err(format!(
                "the state is {size} bytes, over the {MAX_TAB_STATE} a tab's state may be"
            ));
        }
        self.handler
            .set_tab_state(&self.plugin_id, instance, state.as_deref());
        Ok(())
    }
}

impl State {
    /// The file a plugin may reach through one of its editors.
    fn editor_file(&self, instance: EditorInstanceId) -> Result<&EditorFile, String> {
        self.editor_files.get(&instance).ok_or_else(|| {
            format!("editor {instance} is not open, or is an editor of the file's text")
        })
    }
}

/// The file of an editor that keeps the file's data: its path and, for a file of
/// another machine, how that machine is reached.
type EditorFile = (PathBuf, Option<Arc<dyn FolderElsewhere>>);

/// The files of another machine, or why they are not reached.
fn there_files(there: &dyn FolderElsewhere) -> Result<Arc<dyn xm_project::Files>, String> {
    let files = there.files();
    files.ok_or_else(|| "the machine of the file is not connected".to_owned())
}

impl State {
    /// Starts a process for the plugin, if its manifest lets it.
    fn start_sidecar(
        &mut self,
        options: bindings::xmide::plugin::process::SpawnOptions,
        ask_with: &[String],
    ) -> Result<(SidecarId, SidecarSpec), String> {
        if !self.may_spawn {
            let capability = "the plugin's manifest does not declare the process capability";
            return Err(format!("cannot start {}: {capability}", options.program));
        }
        // Its folder says where a process runs (decision-73).
        let folder = options.cwd.as_deref().map(Path::new);
        let programs = match folder.and_then(|folder| self.there(folder)) {
            // What comes with the plugin is a program of this machine, and is not copied.
            Some(_) if Path::new(&options.program).starts_with(&self.folder) => {
                let why = "it comes with the plugin, on this machine, and its folder is on \
                           another machine";
                return Err(format!("cannot start {}: {why}", options.program));
            }
            Some(there) => Some(there.programs().ok_or_else(|| {
                let why = "the machine of its folder is not connected";
                format!("cannot start {}: {why}", options.program)
            })?),
            None => None,
        };
        let spec = SidecarSpec {
            program: options.program,
            args: options.args,
            cwd: options.cwd.map(Into::into),
            env: options.env,
        };
        let started = match programs {
            Some(programs) if ask_with.is_empty() => self.sidecars.start_through(&*programs, &spec),
            Some(programs) => {
                let questions = self
                    .handler
                    .sidecar_questions(&self.plugin_id, &spec.program);
                self.sidecars
                    .start_asking_through(&programs, &spec, ask_with, questions)
            }
            None if ask_with.is_empty() => self.sidecars.start(&spec),
            None => {
                let asker = std::env::current_exe().map_err(|error| error.to_string())?;
                let questions = self
                    .handler
                    .sidecar_questions(&self.plugin_id, &spec.program);
                self.sidecars
                    .start_asking(&spec, (&asker, ask_with), questions)
            }
        };
        let process = started.map_err(|error| error.to_string())?;
        Ok((process, spec))
    }
}

impl bindings::xmide::plugin::process::Host for State {
    fn spawn(
        &mut self,
        options: bindings::xmide::plugin::process::SpawnOptions,
    ) -> Result<u64, String> {
        let (process, spec) = self.start_sidecar(options, &[])?;
        self.handler
            .process_started(&self.plugin_id, process, &spec);
        Ok(process)
    }

    fn spawn_background(
        &mut self,
        options: bindings::xmide::plugin::process::SpawnOptions,
    ) -> Result<u64, String> {
        self.start_sidecar(options, &[]).map(|(process, _)| process)
    }

    fn spawn_asking(
        &mut self,
        options: bindings::xmide::plugin::process::SpawnOptions,
        ask_with: Vec<String>,
    ) -> Result<u64, String> {
        self.start_sidecar(options, &ask_with)
            .map(|(process, _)| process)
    }

    fn write_stdin(&mut self, process: u64, bytes: Vec<u8>) -> Result<(), String> {
        let written = self.sidecars.write(process, &bytes);
        written.map_err(|error| error.to_string())
    }

    fn close_stdin(&mut self, process: u64) {
        self.sidecars.close_stdin(process);
    }

    fn interrupt(&mut self, process: u64) {
        self.sidecars.interrupt(process);
    }

    fn kill(&mut self, process: u64) {
        self.sidecars.kill(process);
    }
}

/// Loads plugins. Holds what they share (the compiler and the host functions), so create one
/// and keep it.
pub struct PluginHost {
    engine: Engine,
    linker: Linker<State>,
    limits: Limits,
}

impl PluginHost {
    /// A host with the default [`Limits`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(Limits::default())
    }

    /// # Panics
    /// If the engine cannot be configured or the host functions registered, which would be a
    /// bug in this crate.
    #[must_use]
    pub fn with_limits(limits: Limits) -> Self {
        let mut config = Config::new();
        config.epoch_interruption(true);
        let engine = Engine::new(&config).expect("the engine configuration is valid");

        // The clock behind `Limits::call_timeout`: running plugin code checks the engine's
        // epoch and stops once it passes the deadline set before the call. The thread ends when
        // the host and its plugins are gone.
        let clock = engine.weak();
        thread::Builder::new()
            .name("xm-plugin-clock".into())
            .spawn(move || {
                while let Some(engine) = clock.upgrade() {
                    engine.increment_epoch();
                    drop(engine);
                    thread::sleep(TICK);
                }
            })
            .expect("the plugin clock thread starts");

        let mut linker = Linker::new(&engine);
        // Rust plugins use std, which imports WASI. What WASI can reach is decided by each
        // plugin's context (see `load`), not here.
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker).expect("WASI links");
        bindings::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            .expect("the host interface links");
        Self {
            engine,
            linker,
            limits,
        }
    }

    /// Loads the plugin in `folder`: reads its manifest and its icons, compiles its entry
    /// component and instantiates it. Does not call `activate`.
    ///
    /// # Errors
    /// See [`PluginError`]; load errors name the file that is wrong.
    #[allow(
        clippy::disallowed_methods,
        reason = "the folder of a plugin is on this machine"
    )]
    pub fn load(
        &self,
        folder: &Path,
        mut handler: Box<dyn HostHandler>,
    ) -> Result<Plugin, PluginError> {
        let manifest_path = folder.join(MANIFEST_FILE);
        let text = fs::read_to_string(&manifest_path).map_err(|source| {
            PluginError::ManifestUnreadable {
                path: manifest_path.clone(),
                source,
            }
        })?;
        let manifest = Manifest::parse(&text).map_err(|source| PluginError::Manifest {
            path: manifest_path,
            source,
        })?;

        let icon = PluginIcon::load(&manifest, folder)?;
        let language_icons = PluginIcon::of_languages(&manifest, folder)?;
        let agent_icons = PluginIcon::of_agents(&manifest, folder)?;

        // A plugin without a component is its manifest and its files: nothing is run.
        let entry = manifest.entry_path(folder);
        let component_error = |error: wasmtime::Error| PluginError::Component {
            path: entry.clone().unwrap_or_default(),
            reason: format!("{error:#}"),
        };
        let component = match &entry {
            Some(entry) => {
                Some(Component::from_file(&self.engine, entry).map_err(component_error)?)
            }
            None => None,
        };
        let state = State {
            plugin_id: manifest.id.clone(),
            folder: folder.to_path_buf(),
            sidecars: Sidecars::new(handler.sidecar_events(&manifest.id)),
            editor_files: HashMap::new(),
            tabs_opened: 0,
            documents: HashSet::new(),
            suggestions: HashMap::new(),
            suggestion_files: HashSet::new(),
            open_folders: Vec::new(),
            lent_folders: Vec::new(),
            test_roots: HashSet::new(),
            run_roots: HashSet::new(),
            repositories: HashMap::new(),
            action_runs: HashSet::new(),
            version_requests: HashMap::new(),
            history_requests: HashMap::new(),
            names_requests: HashMap::new(),
            questions: HashMap::new(),
            wakes: Wakes::default(),
            machines: HashMap::new(),
            settable_servers: {
                let servers = manifest.language_servers.iter();
                let settable = servers.filter(|server| server.settings.is_some());
                settable.map(|server| server.id.clone()).collect()
            },
            set_servers: HashSet::new(),
            projects: HashSet::new(),
            test_runs: HashSet::new(),
            debug_runs: HashSet::new(),
            coverage_runs: HashSet::new(),
            profiles: HashMap::new(),
            settings: {
                let defaults = manifest.settings.iter();
                let defaults = defaults.map(|it| (it.key.clone(), it.default.clone()));
                vec![(None, defaults.collect())]
            },
            setting_kinds: {
                let all = manifest.settings.iter();
                all.map(|it| (it.key.clone(), it.kind.clone())).collect()
            },
            markers: manifest
                .scm
                .as_ref()
                .map_or_else(Vec::new, |it| it.markers.clone()),
            may_spawn: manifest.capabilities.contains(&Capability::Process),
            handler,
            files_time: FilesTime {
                left: self.limits.files_timeout,
                owed: Duration::ZERO,
            },
            // Nothing granted: no preopened folders, environment, arguments, network or stdio.
            // The manifest's capabilities do not change this: they gate functions of the plugin
            // API, never direct access to the machine.
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limits: StoreLimitsBuilder::new()
                .memory_size(self.limits.max_memory)
                .trap_on_grow_failure(true)
                .build(),
            // Half of the memory: the plugin holds what it reads, and a file that does not
            // fit stops it.
            max_editor_file: self.limits.max_memory as u64 / 2,
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|state| &mut state.limits);
        // A call is over its budget only if it is without the time it spent on files.
        store.epoch_deadline_callback(|mut store| {
            let owed = std::mem::take(&mut store.data_mut().files_time.owed);
            Ok(match owed.is_zero() {
                true => UpdateDeadline::Interrupt,
                false => UpdateDeadline::Continue(ticks(owed)),
            })
        });
        let budget = self.limits.call_timeout;
        store.set_epoch_deadline(ticks(budget));
        let exports = match &component {
            Some(component) => Some(
                bindings::Plugin::instantiate(&mut store, component, &self.linker)
                    .map_err(component_error)?,
            ),
            None => None,
        };

        Ok(Plugin {
            manifest,
            icon,
            language_icons,
            agent_icons,
            store,
            exports,
            budget,
            files_timeout: self.limits.files_timeout,
            failure: None,
        })
    }
}

impl Default for PluginHost {
    fn default() -> Self {
        Self::new()
    }
}

/// The epoch deadline for a time budget: its ticks, rounded up, plus the tick in progress.
fn ticks(budget: Duration) -> u64 {
    u64::try_from(budget.as_nanos().div_ceil(TICK.as_nanos())).unwrap_or(u64::MAX - 1) + 1
}

/// A loaded plugin: one instance of its component.
pub struct Plugin {
    manifest: Manifest,
    icon: Option<PluginIcon>,
    language_icons: Vec<(String, PluginIcon)>,
    agent_icons: Vec<(String, PluginIcon)>,
    store: Store<State>,
    /// `None` for a plugin without a component, which is never called.
    exports: Option<bindings::Plugin>,
    budget: Duration,
    files_timeout: Duration,
    /// Why the plugin is no longer run, once a call crashed or overran.
    failure: Option<String>,
}

impl Plugin {
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The plugin's icon, if its manifest names one.
    #[must_use]
    pub fn icon(&self) -> Option<&PluginIcon> {
        self.icon.as_ref()
    }

    /// The icons the manifest gives its languages, by the language's id.
    #[must_use]
    pub fn language_icons(&self) -> &[(String, PluginIcon)] {
        &self.language_icons
    }

    /// The icons the manifest gives its agents, by the agent's id.
    #[must_use]
    pub fn agent_icons(&self) -> &[(String, PluginIcon)] {
        &self.agent_icons
    }

    /// Whether a call crashed or overran. A failed plugin is not run again: every call returns
    /// [`PluginError::Failed`].
    #[must_use]
    pub fn is_failed(&self) -> bool {
        self.failure.is_some()
    }

    /// Calls the plugin's `activate`. Call it once, before anything else.
    ///
    /// # Errors
    /// [`PluginError::Trap`], [`PluginError::Timeout`] or [`PluginError::Failed`].
    pub fn activate(&mut self) -> Result<(), PluginError> {
        // Nothing to activate in a plugin that is only its manifest.
        if self.exports.is_none() {
            return Ok(());
        }
        self.call(|exports, store| exports.call_activate(store))
    }

    /// Runs one of the plugin's commands; `id` is the command id as written in the manifest.
    ///
    /// # Errors
    /// [`PluginError::Command`] if the command reported an error (the plugin stays usable);
    /// [`PluginError::Trap`], [`PluginError::Timeout`] or [`PluginError::Failed`] otherwise.
    pub fn run_command(&mut self, id: &str) -> Result<(), PluginError> {
        self.call(|exports, store| exports.call_run_command(store, id))?
            .map_err(|message| PluginError::Command {
                plugin_id: self.manifest.id.clone(),
                message,
            })
    }

    /// Gives the plugin a command of its language server `server`, running in the folder
    /// `root`, to run (decision-84): `arguments` is a JSON array as text. The answer is
    /// what the IDE does next.
    ///
    /// # Errors
    /// As [`Self::run_command`].
    pub fn run_server_command(
        &mut self,
        server: &str,
        root: &str,
        command: &str,
        arguments: &str,
    ) -> Result<CommandOutcome, PluginError> {
        self.call(|exports, store| {
            exports.call_run_server_command(store, server, root, command, arguments)
        })?
        .map_err(|message| PluginError::Command {
            plugin_id: self.manifest.id.clone(),
            message,
        })
    }

    /// Asks the plugin for the whole tree of one of its views, as it starts being shown;
    /// `view_id` is the view id as written in the manifest. Later changes arrive through the
    /// handler's [`HostHandler::update_view`].
    ///
    /// # Errors
    /// [`PluginError::UnknownView`] for a view the manifest does not declare (the plugin is
    /// not called); [`PluginError::Trap`], [`PluginError::Timeout`] or
    /// [`PluginError::Failed`] otherwise.
    pub fn render_view(&mut self, view_id: &str) -> Result<view::Tree, PluginError> {
        self.check_view(view_id)?;
        self.call(|exports, store| exports.call_render_view(store, view_id))
    }

    /// Tells the plugin what the user did in one of its views. What it changes in the view
    /// arrives through the handler's [`HostHandler::update_view`], during this call or later.
    ///
    /// # Errors
    /// As [`Plugin::render_view`].
    pub fn handle_event(&mut self, view_id: &str, event: &view::Event) -> Result<(), PluginError> {
        self.check_view(view_id)?;
        self.call(|exports, store| exports.call_handle_event(store, view_id, event))
    }

    /// Opens one of the plugin's editors for the file at `path` and returns its tree;
    /// `editor_id` is the editor id as written in the manifest, and `instance` names this
    /// editor in [`Plugin::editor_event`], [`Plugin::close_editor`] and the handler's
    /// [`HostHandler::update_editor`].
    ///
    /// # Errors
    /// [`PluginError::UnknownEditor`] for an editor the manifest does not declare (the plugin
    /// is not called); [`PluginError::Trap`], [`PluginError::Timeout`] or
    /// [`PluginError::Failed`] otherwise.
    pub fn open_editor(
        &mut self,
        editor_id: &str,
        instance: EditorInstanceId,
        path: &Path,
    ) -> Result<view::Tree, PluginError> {
        self.open_editor_there(editor_id, instance, path, None)
    }

    /// [`Self::open_editor`] for a file that may be of another machine: `there` is how
    /// it is reached, and what the plugin reads and writes through the editor is read
    /// and written there (decision-73). The plugin is told nothing of it.
    ///
    /// # Errors
    /// As [`Self::open_editor`].
    pub fn open_editor_there(
        &mut self,
        editor_id: &str,
        instance: EditorInstanceId,
        path: &Path,
        there: Option<Arc<dyn FolderElsewhere>>,
    ) -> Result<view::Tree, PluginError> {
        let Some(editor) = self.manifest.editors.iter().find(|e| e.id == editor_id) else {
            return Err(PluginError::UnknownEditor {
                plugin_id: self.manifest.id.clone(),
                editor_id: editor_id.into(),
            });
        };
        // Before the call, which may read the file already. The text of an editor of the
        // file's text is the IDE's to read and write.
        if !editor.text {
            let files = &mut self.store.data_mut().editor_files;
            files.insert(instance, (path.to_path_buf(), there));
        }
        let path = path.to_string_lossy();
        self.call(|exports, store| exports.call_open_editor(store, editor_id, instance, &path))
    }

    /// Tells the plugin what the user did in one of its open editors. The host does not keep
    /// track of which instances are open: the caller sends events only for those it opened.
    ///
    /// # Errors
    /// [`PluginError::Trap`], [`PluginError::Timeout`] or [`PluginError::Failed`].
    pub fn editor_event(
        &mut self,
        instance: EditorInstanceId,
        event: &view::Event,
    ) -> Result<(), PluginError> {
        self.call(|exports, store| exports.call_handle_editor_event(store, instance, event))
    }

    /// Gives the plugin the text of the file of one of its open editors, for an editor the
    /// manifest declares with `text = true`: after opening it and each time the text
    /// changes, with a `version` greater than the one before.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn editor_text(
        &mut self,
        instance: EditorInstanceId,
        version: u64,
        text: &str,
    ) -> Result<(), PluginError> {
        self.call(|exports, store| exports.call_handle_editor_text(store, instance, version, text))
    }

    /// Asks one of the plugin's open editors, one that keeps the file's data, to save, undo,
    /// redo or reload. The inner error is the plugin's answer that it could not: a message
    /// for the user.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn editor_request(
        &mut self,
        instance: EditorInstanceId,
        request: EditorRequest,
    ) -> Result<Result<(), String>, PluginError> {
        self.call(|exports, store| exports.call_handle_editor_request(store, instance, request))
    }

    /// Asks the plugin to open again a view tab from the state it gave it in an earlier
    /// run. The tab gets a new instance id, as one the plugin opens itself; with the
    /// plugin's tree it is one of its open view tabs. The inner error is the plugin's
    /// answer that it cannot restore it: there is then no such tab.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn restore_tab(
        &mut self,
        state: &str,
    ) -> Result<Result<(EditorInstanceId, view::Tree), String>, PluginError> {
        let tabs_opened = &mut self.store.data_mut().tabs_opened;
        let instance = FIRST_TAB_INSTANCE + *tabs_opened;
        *tabs_opened += 1;
        let tree = self.call(|exports, store| exports.call_restore_tab(store, instance, state))?;
        Ok(tree.map(|tree| (instance, tree)))
    }

    /// The file of one of the plugin's open editors is now at `path`: the plugin is told,
    /// and what it reads and writes through that editor is the file there.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn editor_moved(
        &mut self,
        instance: EditorInstanceId,
        path: &Path,
    ) -> Result<(), PluginError> {
        // On the machine it was on.
        if let Some((file, _)) = self.store.data_mut().editor_files.get_mut(&instance) {
            *file = path.to_path_buf();
        }
        let path = path.to_string_lossy();
        self.call(|exports, store| exports.call_handle_editor_moved(store, instance, &path))
    }

    /// Tells the plugin that one of its editors is closed: the last call for `instance`.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn close_editor(&mut self, instance: EditorInstanceId) -> Result<(), PluginError> {
        let closed = self.call(|exports, store| exports.call_close_editor(store, instance));
        // After the call: the plugin can still write what it kept for the file.
        self.store.data_mut().editor_files.remove(&instance);
        closed
    }

    /// Asks the plugin what the tests of the project at `root` are, a root of the kind
    /// `project`: from now on what it says of that root reaches the handler, whenever it
    /// says it.
    ///
    /// # Errors
    /// [`PluginError::NoTests`] for a kind the plugin's manifest does not name in
    /// `contributes.tests` (the plugin is not called); otherwise as
    /// [`Plugin::editor_event`].
    pub fn discover_tests(&mut self, root: &Path, project: &str) -> Result<(), PluginError> {
        let tests = self.manifest.tests.as_ref();
        if !tests.is_some_and(|tests| tests.projects.iter().any(|kind| kind == project)) {
            return Err(self.no_tests(project));
        }
        let root = root.to_string_lossy().into_owned();
        let state = self.store.data_mut();
        state.test_roots.insert(root.clone());
        state.projects.insert((root.clone(), project.into()));
        self.call(|exports, store| exports.call_discover_tests(store, &root, project))
    }

    /// Asks the plugin to run tests of the project at `root`, as the run `run`, an id of
    /// the caller's that it does not use again for this plugin: `tests` are ids the
    /// plugin gave, each standing for everything under it, or none for every test. Until
    /// the plugin finishes the run, what it says of it reaches the handler.
    ///
    /// # Errors
    /// [`PluginError::NoTests`] for a root the plugin was not asked the tests of (the
    /// plugin is not called); otherwise as [`Plugin::editor_event`]. After an error there
    /// is no such run.
    pub fn run_tests(
        &mut self,
        run: RunId,
        root: &Path,
        tests: &[String],
    ) -> Result<(), PluginError> {
        let root = root.to_string_lossy().into_owned();
        if !self.store.data().test_roots.contains(&root) {
            return Err(self.no_tests(&root));
        }
        self.store.data_mut().test_runs.insert(run);
        let result = self.call(|exports, store| exports.call_run_tests(store, run, &root, tests));
        if result.is_err() {
            self.store.data_mut().test_runs.remove(&run);
        }
        result
    }

    /// Asks the plugin to run tests with coverage, as the run `run`: as
    /// [`Plugin::run_tests`], and the plugin, which is told that the run is one with
    /// coverage when it asks, says which lines were run, which reaches the handler too.
    ///
    /// # Errors
    /// As [`Plugin::run_tests`], and [`PluginError::NoTests`] too for a plugin whose
    /// manifest does not say that its tests are run with coverage.
    pub fn cover_tests(
        &mut self,
        run: RunId,
        root: &Path,
        tests: &[String],
    ) -> Result<(), PluginError> {
        let covers = self.manifest.tests.as_ref();
        if !covers.is_some_and(|tests| tests.coverage) {
            return Err(self.no_tests(&root.to_string_lossy()));
        }
        self.store.data_mut().coverage_runs.insert(run);
        let result = self.run_tests(run, root, tests);
        if result.is_err() {
            self.store.data_mut().coverage_runs.remove(&run);
        }
        result
    }

    /// Asks the plugin to have the test `test` of the project at `root` debugged, as the
    /// run `run`: as [`Plugin::run_tests`], and what the plugin says to debug, once,
    /// reaches the handler too.
    ///
    /// # Errors
    /// As [`Plugin::run_tests`], and [`PluginError::NoTests`] too for a plugin whose
    /// manifest does not say that its tests are debugged.
    pub fn debug_test(&mut self, run: RunId, root: &Path, test: &str) -> Result<(), PluginError> {
        let root = root.to_string_lossy().into_owned();
        let debugs = self
            .manifest
            .tests
            .as_ref()
            .is_some_and(|tests| tests.debug);
        if !debugs || !self.store.data().test_roots.contains(&root) {
            return Err(self.no_tests(&root));
        }
        let state = self.store.data_mut();
        state.test_runs.insert(run);
        state.debug_runs.insert(run);
        let result = self.call(|exports, store| exports.call_debug_test(store, run, &root, test));
        if result.is_err() {
            let state = self.store.data_mut();
            state.test_runs.remove(&run);
            state.debug_runs.remove(&run);
        }
        result
    }

    /// Tells the plugin that a run is no longer wanted: it is to stop it and finish it.
    /// Does nothing for a run that is not going.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn cancel_test_run(&mut self, run: RunId) -> Result<(), PluginError> {
        match self.store.data().test_runs.contains(&run) {
            true => self.call(|exports, store| exports.call_cancel_test_run(store, run)),
            false => Ok(()),
        }
    }

    /// Asks the plugin what can be run in the project at `root`, a root of the kind
    /// `project`: from now on what it says of that root reaches the handler, whenever it
    /// says it.
    ///
    /// # Errors
    /// [`PluginError::NoRunConfigurations`] for a kind the plugin's manifest does not name
    /// in `contributes.run` (the plugin is not called); otherwise as
    /// [`Plugin::editor_event`].
    pub fn discover_run_configurations(
        &mut self,
        root: &Path,
        project: &str,
    ) -> Result<(), PluginError> {
        let run = self.manifest.run.as_ref();
        if !run.is_some_and(|run| run.projects.iter().any(|kind| kind == project)) {
            return Err(PluginError::NoRunConfigurations {
                plugin_id: self.manifest.id.clone(),
                project: project.into(),
            });
        }
        let root = root.to_string_lossy().into_owned();
        let state = self.store.data_mut();
        state.run_roots.insert(root.clone());
        state.projects.insert((root.clone(), project.into()));
        self.call(|exports, store| exports.call_discover_run_configurations(store, &root, project))
    }

    /// Says where the project at `root` is, before the plugin is asked about it: on
    /// another machine, reached as `there` says, or on this one. The files the plugin
    /// reads of that root are then that machine's, and never this one's (decision-73). Of
    /// two roots, one inside the other, the inner one says it for what is in it.
    pub fn set_root_elsewhere(&mut self, root: &Path, there: Option<Arc<dyn FolderElsewhere>>) {
        let state = self.store.data_mut();
        // What the user chose before may be of another machine than what is in it now.
        for chosen in state
            .lent_folders
            .extract_if(.., |it| Path::new(it).starts_with(root))
        {
            state.machines.remove(&chosen);
        }
        let root = root.to_string_lossy().into_owned();
        state.machines.insert(root, there);
    }

    /// Says which folders are open in the window in use, and where each is, before the user's
    /// command is run there (decision-118): the plugin may ask for them until the next one, and
    /// what it runs in them runs on their machine.
    pub fn set_open_folders(&mut self, folders: Vec<OpenFolder>) {
        let state = self.store.data_mut();
        // What a question is about may be in the last ones.
        if state.questions.is_empty() {
            for folder in std::mem::take(&mut state.lent_folders) {
                state.machines.remove(&folder);
            }
        }
        state.open_folders.clear();
        for OpenFolder { path, there } in folders {
            let path = path.to_string_lossy().into_owned();
            state.lend(&path, there);
            state.open_folders.push(path);
        }
    }

    /// Tells the plugin that the project at `root`, of the kind `project`, is not open any
    /// more, if it was asked about it: from now on what it says of that root is dropped, the
    /// files there are out of its reach and the settings it gave its language servers there
    /// are forgotten, unless it was also asked about a project of
    /// another kind there. What it says of runs that are going still reaches the handler.
    /// Does nothing for a project it was not asked about, or was told of already.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn project_closed(&mut self, root: &Path, project: &str) -> Result<(), PluginError> {
        let root = root.to_string_lossy().into_owned();
        let state = self.store.data_mut();
        if !state.projects.remove(&(root.clone(), project.to_owned())) {
            return Ok(());
        }
        if !state.projects.iter().any(|(other, _)| *other == root) {
            state.test_roots.remove(&root);
            state.run_roots.remove(&root);
            // A repository in the same folder still runs its tool there.
            if !state.repositories.values().any(|of| *of == root) {
                state.machines.remove(&root);
            }
            for (server, _) in state.set_servers.extract_if(|(_, of)| *of == root) {
                state
                    .handler
                    .set_language_server_settings(&state.plugin_id, &server, &root, None);
            }
        }
        self.call(|exports, store| exports.call_handle_project_closed(store, &root, project))
    }

    /// Gives the plugin the values of its settings now, and tells it which keys changed in
    /// any place: also a project that was not there or is gone, where a value is not the
    /// user's. Keys the manifest does not declare are dropped. A plugin without settings, or
    /// without a component, is not called.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn set_settings(&mut self, mut settings: PluginSettings) -> Result<(), PluginError> {
        let declared: Vec<String> = self
            .manifest
            .settings
            .iter()
            .map(|it| it.key.clone())
            .collect();
        for (_, values) in &mut settings {
            values.retain(|key, _| declared.contains(key));
        }
        let state = self.store.data_mut();
        let old = std::mem::replace(&mut state.settings, settings);
        let new = &state.settings;
        let places: HashSet<_> = old
            .iter()
            .chain(new)
            .map(|(folder, _)| folder.clone())
            .collect();
        let changed: Vec<String> = declared
            .into_iter()
            .filter(|key| {
                places.iter().any(|folder| {
                    let folder = folder.as_deref();
                    setting_in(&old, key, folder) != setting_in(new, key, folder)
                })
            })
            .collect();
        if changed.is_empty() || self.exports.is_none() {
            return Ok(());
        }
        self.call(|exports, store| exports.call_handle_settings_changed(store, &changed))
    }

    /// Asks the plugin to record the program of a run configuration of the project at `root`,
    /// as the profile `id`, an id of the caller's that it does not use again for this plugin:
    /// `profiler` is one of its manifest's, and `measure` one of those it says for it. What
    /// comes of it reaches the handler, once: also why it cannot be recorded, without the
    /// plugin being called if the profiler, the measure or the root is not its own to record,
    /// or the project is on another machine.
    pub fn start_profile(
        &mut self,
        id: ProfileId,
        profiler: &str,
        measure: Measure,
        root: &Path,
        configuration: RunConfiguration,
    ) {
        let started = self.begin_profile(id, profiler, measure, root);
        let (root, folder) = match started {
            Ok(it) => it,
            Err(reason) => {
                let state = self.store.data_mut();
                let plugin_id = &state.plugin_id;
                state.handler.finish_profile(plugin_id, id, Err(reason));
                return;
            }
        };
        let request = ProfileRequest {
            profiler: profiler.into(),
            measure,
            root,
            configuration,
            folder,
        };
        if let Err(error) =
            self.call(|exports, store| exports.call_start_profile(store, id, &request))
        {
            // Already over if this call is the one that failed the plugin.
            let state = self.store.data_mut();
            state.end_profile(id, |_| Err(error.to_string()));
        }
    }

    /// From now on what the plugin says of the profile `id` counts: its root, as the plugin
    /// knows it, and the folder of its files. Or why it cannot be recorded.
    fn begin_profile(
        &mut self,
        id: ProfileId,
        profiler: &str,
        measure: Measure,
        root: &Path,
    ) -> Result<(String, String), String> {
        let mut profilers = self.manifest.profilers.iter();
        let it = profilers.find(|it| it.id == profiler);
        let it = it.ok_or_else(|| {
            let plugin_id = &self.manifest.id;
            format!("plugin {plugin_id} has no profiler {profiler}")
        })?;
        let as_said = match measure {
            Measure::Cpu => ProfileMeasure::Cpu,
            Measure::Memory => ProfileMeasure::Memory,
        };
        if !it.measures.contains(&as_said) {
            return Err(format!("{} does not measure that", it.name));
        }
        let root = root.to_string_lossy().into_owned();
        let state = self.store.data();
        let mut kinds = it.projects.iter();
        if !kinds.any(|kind| state.projects.contains(&(root.clone(), kind.clone()))) {
            return Err(format!("{} records nothing in {root}", it.name));
        }
        if state.there(Path::new(&root)).is_some() {
            return Err("programs on another machine cannot be profiled yet".into());
        }
        let mut folder = tempfile::Builder::new();
        // On Linux it is in `/tmp`, where others can look.
        #[cfg(unix)]
        folder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
        let folder = folder.prefix("xmide-profile-").tempdir();
        let folder =
            folder.map_err(|error| format!("cannot make a folder for the profile: {error}"))?;
        let path = folder.path().to_string_lossy().into_owned();
        let unit = match measure {
            Measure::Cpu => Unit::Microseconds,
            Measure::Memory => Unit::Bytes,
        };
        let said = Builder::new(unit);
        let recording = Recording { folder, said };
        self.store.data_mut().profiles.insert(id, recording);
        Ok((root, path))
    }

    /// Tells the plugin that no more is to be recorded of a profile: what there is until then
    /// still reaches the handler, and so does the error if the plugin fails here. Does nothing
    /// for a profile that is over.
    pub fn stop_profile(&mut self, id: ProfileId) {
        if self.store.data().profiles.contains_key(&id) {
            let _ = self.call(|exports, store| exports.call_stop_profile(store, id));
        }
    }

    /// Asks the plugin, a provider of source control, to look after the repository in the
    /// folder `root`, which holds `marker`, as `repository`: an id of the caller's that it
    /// does not use again for this plugin. From now until [`Plugin::close_repository`] what
    /// the plugin says of it reaches the handler, whenever it says it.
    /// [`Plugin::set_root_elsewhere`] comes first, also for a folder of this machine, which
    /// may be inside the path of one of another.
    ///
    /// # Errors
    /// [`PluginError::NoScm`] for a marker the plugin's manifest does not name in
    /// `contributes.scm`, and [`PluginError::RepositoryOpen`] for an id that is open (the
    /// plugin is not called); otherwise as [`Plugin::editor_event`], and the repository is
    /// not open.
    pub fn open_repository(
        &mut self,
        repository: RepositoryId,
        root: &Path,
        marker: &str,
    ) -> Result<(), PluginError> {
        let plugin_id = || self.manifest.id.clone();
        if !self
            .manifest
            .scm
            .as_ref()
            .is_some_and(|scm| scm.marks(marker))
        {
            return Err(PluginError::NoScm {
                plugin_id: plugin_id(),
                marker: marker.into(),
            });
        }
        if self.store.data().repositories.contains_key(&repository) {
            return Err(PluginError::RepositoryOpen {
                plugin_id: plugin_id(),
                repository,
            });
        }
        let root = root.to_string_lossy().into_owned();
        let repositories = &mut self.store.data_mut().repositories;
        repositories.insert(repository, root.clone());
        let opened = self
            .call(|exports, store| exports.call_open_repository(store, repository, &root, marker));
        // It is not open for a plugin that failed: what it still says of it is dropped.
        if opened.is_err() {
            self.store.data_mut().repositories.remove(&repository);
        }
        opened
    }

    /// Tells the plugin that something may have changed in a repository. Does nothing for one
    /// that is not open.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn repository_changed(
        &mut self,
        repository: RepositoryId,
        changes: scm::RepositoryChanges,
    ) -> Result<(), PluginError> {
        if !self.store.data().repositories.contains_key(&repository) {
            return Ok(());
        }
        self.call(|exports, store| exports.call_repository_changed(store, repository, changes))
    }

    /// Tells the plugin what the user did with the set of changes `set` of a repository.
    /// Nothing for one that is not open.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn change_set_event(
        &mut self,
        repository: RepositoryId,
        set: &str,
        event: &scm::SetEvent,
    ) -> Result<(), PluginError> {
        if !self.store.data().repositories.contains_key(&repository) {
            return Ok(());
        }
        self.call(|exports, store| exports.call_handle_change_set(store, repository, set, event))
    }

    /// Asks the plugin to do the action `action` of its manifest in a repository, to
    /// `targets` or with `message`, as `run`: an id of the caller's that it does not use again
    /// for this plugin.
    /// Its end always reaches the handler, once, now or later, also if the plugin crashes in
    /// this call or in another. In a repository that is not open it ends at once, with
    /// nothing done.
    pub fn run_repository_action(
        &mut self,
        run: ActionRun,
        repository: RepositoryId,
        action: &str,
        targets: &[ActionTarget],
        message: Option<&str>,
    ) {
        let state = self.store.data_mut();
        state.action_runs.insert(run);
        if !state.repositories.contains_key(&repository) {
            return state.end_action(run, None);
        }
        let begun = self.call(|exports, store| {
            exports.call_run_repository_action(store, run, repository, action, targets, message)
        });
        // Told already if this is what failed, and not if the plugin had failed before.
        if let Err(error) = begun {
            self.store.data_mut().fail_actions(&error.to_string());
        }
    }

    /// Asks the plugin to do the action `action` of its manifest to something of the history of a
    /// repository, as `run`: all as with [`Self::run_repository_action`].
    pub fn run_history_action(
        &mut self,
        run: ActionRun,
        repository: RepositoryId,
        action: &str,
        target: &scm::HistoryTarget,
        file: Option<&str>,
    ) {
        let state = self.store.data_mut();
        state.action_runs.insert(run);
        if !state.repositories.contains_key(&repository) {
            return state.end_action(run, None);
        }
        let begun = self.call(|exports, store| {
            exports.call_run_history_action(store, run, repository, action, target, file)
        });
        // As there.
        if let Err(error) = begun {
            self.store.data_mut().fail_actions(&error.to_string());
        }
    }

    /// Asks the plugin what the file at `path` is in the version it calls `version`, as
    /// `request`: an id of the caller's that it does not use again for this plugin. The answer
    /// always reaches the handler, once, now or later, also if the plugin crashes in this
    /// call or in another, or the repository is closed meanwhile.
    pub fn read_file_version(
        &mut self,
        request: VersionRequest,
        repository: RepositoryId,
        version: &str,
        path: &str,
    ) {
        let state = self.store.data_mut();
        state.version_requests.insert(request, repository);
        if !state.repositories.contains_key(&repository) {
            return state.fail_reads(Some(repository), CLOSED);
        }
        let begun = self.call(|exports, store| {
            exports.call_read_file_version(store, request, repository, version, path)
        });
        // As with an action.
        if let Err(error) = begun {
            let state = self.store.data_mut();
            state.fail_reads(None, &error.to_string());
        }
    }

    /// Asks the plugin for `count` commits of a history, the first or those from `after` on, as
    /// `request`: an id as in [`Self::read_file_version`], and answered as there.
    pub fn read_history(
        &mut self,
        request: HistoryRequest,
        repository: RepositoryId,
        query: &HistoryQuery,
        after: Option<&str>,
        count: u32,
    ) {
        let state = self.store.data_mut();
        state.history_requests.insert(request, repository);
        if !state.repositories.contains_key(&repository) {
            return state.fail_reads(Some(repository), CLOSED);
        }
        let begun = self.call(|exports, store| {
            exports.call_read_history(store, request, repository, query, after, count)
        });
        // As with an action.
        if let Err(error) = begun {
            let state = self.store.data_mut();
            state.fail_reads(None, &error.to_string());
        }
    }

    /// Asks the plugin for the names that point at commits of a repository, as `request`: an id
    /// as in [`Self::read_file_version`], and answered as there.
    pub fn read_names(&mut self, request: NamesRequest, repository: RepositoryId) {
        let state = self.store.data_mut();
        state.names_requests.insert(request, repository);
        if !state.repositories.contains_key(&repository) {
            return state.fail_reads(Some(repository), CLOSED);
        }
        let begun = self.call(|exports, store| exports.call_read_names(store, request, repository));
        // As with an action.
        if let Err(error) = begun {
            let state = self.store.data_mut();
            state.fail_reads(None, &error.to_string());
        }
    }

    /// Tells the plugin that a repository is not open any more: from now on what it says of
    /// it is dropped. Does nothing for one that is not open.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn close_repository(&mut self, repository: RepositoryId) -> Result<(), PluginError> {
        let state = self.store.data_mut();
        let Some(root) = state.repositories.remove(&repository) else {
            return Ok(());
        };
        state.fail_reads(Some(repository), CLOSED);
        if !state.is_used(&root) {
            // The last command of the user, or a question, may be about it.
            if state.open_folders.contains(&root) || !state.questions.is_empty() {
                state.lent_folders.push(root);
            } else {
                state.machines.remove(&root);
            }
        }
        self.call(|exports, store| exports.call_close_repository(store, repository))
    }

    fn no_tests(&self, place: &str) -> PluginError {
        PluginError::NoTests {
            plugin_id: self.manifest.id.clone(),
            place: place.into(),
        }
    }

    /// Tells the plugin that a file it decorates is open in the text editor, as `document`:
    /// from now until [`Plugin::document_closed`] the plugin may decorate it. `language` is
    /// the id of the file's language, if one is known.
    ///
    /// # Errors
    /// [`PluginError::NoDecorations`] for a plugin whose manifest decorates nothing (the
    /// plugin is not called); otherwise as [`Plugin::editor_event`].
    pub fn document_opened(
        &mut self,
        document: DocumentId,
        path: &Path,
        language: Option<&str>,
    ) -> Result<(), PluginError> {
        if self.manifest.decorations.is_none() {
            let plugin_id = self.manifest.id.clone();
            return Err(PluginError::NoDecorations { plugin_id });
        }
        self.store.data_mut().documents.insert(document);
        let path = path.to_string_lossy();
        self.call(|exports, store| {
            exports.call_handle_document_opened(store, document, &path, language)
        })
    }

    /// Gives the plugin the text of an open document: after opening it and each time the
    /// text changes, with a `version` greater than the one before. Like the three calls
    /// below, it does nothing for a document that is not open.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn document_text(
        &mut self,
        document: DocumentId,
        version: u64,
        text: &str,
    ) -> Result<(), PluginError> {
        self.document_call(document, |exports, store| {
            exports.call_handle_document_text(store, document, version, text)
        })
    }

    /// Tells the plugin which lines of an open document are on screen, the first being 0.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn document_visible(
        &mut self,
        document: DocumentId,
        first_line: u32,
        last_line: u32,
    ) -> Result<(), PluginError> {
        self.document_call(document, |exports, store| {
            exports.call_handle_document_visible(store, document, first_line, last_line)
        })
    }

    /// Tells the plugin that the user clicked one of its decorations of an open document:
    /// `action` is the one the plugin gave it.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn document_action(
        &mut self,
        document: DocumentId,
        action: &str,
    ) -> Result<(), PluginError> {
        self.document_call(document, |exports, store| {
            exports.call_handle_document_action(store, document, action)
        })
    }

    /// Tells the plugin that a document is closed: the last call for it. What the plugin
    /// sets for it from then on, that call included, is dropped.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn document_closed(&mut self, document: DocumentId) -> Result<(), PluginError> {
        match self.store.data_mut().documents.remove(&document) {
            true => {
                self.call(|exports, store| exports.call_handle_document_closed(store, document))
            }
            false => Ok(()),
        }
    }

    /// One call about `document`, made only while it is open.
    fn document_call(
        &mut self,
        document: DocumentId,
        call: impl FnOnce(&bindings::Plugin, &mut Store<State>) -> wasmtime::Result<()>,
    ) -> Result<(), PluginError> {
        match self.store.data().documents.contains(&document) {
            true => self.call(call),
            false => Ok(()),
        }
    }

    /// Asks the plugin what to write next where the user is writing. It answers, now or later,
    /// with [`HostHandler::give_suggestion`].
    ///
    /// # Errors
    /// [`PluginError::NoSuggestions`] for a file its manifest suggests nothing in (the plugin is
    /// not called); otherwise as [`Plugin::editor_event`].
    pub fn suggest(&mut self, request: &suggestions::SuggestionRequest) -> Result<(), PluginError> {
        let declared = self.manifest.suggestions.as_ref();
        if !declared.is_some_and(|it| it.suggests_in(request.language.as_deref())) {
            let plugin_id = self.manifest.id.clone();
            return Err(PluginError::NoSuggestions { plugin_id });
        }
        let state = self.store.data_mut();
        // One at a time: what it still says of the one before is dropped.
        state.suggestions.retain(|_, given| *given);
        state.suggestions.insert(request.id, false);
        state.suggestion_files.insert(request.file);
        self.call(|exports, store| exports.call_suggest(store, request))
    }

    /// Tells the plugin that the answer to a request is no longer wanted. If it gave a
    /// suggestion already, which is still on its way, it is told that this is gone. Does
    /// nothing for a request that is over, or was not made.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn cancel_suggestion(
        &mut self,
        request: suggestions::RequestId,
    ) -> Result<(), PluginError> {
        let gone = suggestions::SuggestionOutcome::Gone;
        match self.store.data_mut().suggestions.remove(&request) {
            Some(false) => {
                self.call(|exports, store| exports.call_cancel_suggestion(store, request))
            }
            Some(true) => self.call(|exports, store| {
                exports.call_handle_suggestion_outcome(store, request, gone)
            }),
            None => Ok(()),
        }
    }

    /// Tells the plugin what became of the suggestion it gave for `request`. Does nothing for
    /// one that is over.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn suggestion_outcome(
        &mut self,
        request: suggestions::RequestId,
        outcome: suggestions::SuggestionOutcome,
    ) -> Result<(), PluginError> {
        use suggestions::SuggestionOutcome::{AcceptedPart, Shown};
        let state = self.store.data_mut();
        if state.suggestions.get(&request) != Some(&true) {
            return Ok(());
        }
        if !matches!(outcome, Shown | AcceptedPart(_)) {
            state.suggestions.remove(&request);
        }
        self.call(|exports, store| exports.call_handle_suggestion_outcome(store, request, outcome))
    }

    /// Tells the plugin that it is asked no more about a file. Does nothing for one it was not
    /// asked about.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn suggestion_file_closed(&mut self, file: suggestions::FileId) -> Result<(), PluginError> {
        match self.store.data_mut().suggestion_files.remove(&file) {
            true => {
                self.call(|exports, store| exports.call_handle_suggestion_file_closed(store, file))
            }
            false => Ok(()),
        }
    }

    /// Tells the plugin that a notification it showed is gone: `action` is the index of the
    /// button the user clicked, `None` if it was closed without one.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn notification_closed(
        &mut self,
        id: NotificationId,
        action: Option<u32>,
    ) -> Result<(), PluginError> {
        self.call(|exports, store| exports.call_handle_notification_closed(store, id, action))
    }

    /// Tells the plugin what is in the field of the text it asks for as `id`. Does nothing if
    /// that is not open.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn question_text(&mut self, id: QuestionId, text: &str) -> Result<(), PluginError> {
        match self.store.data().questions.contains_key(&id) {
            true => self.call(|exports, store| exports.call_handle_question_text(store, id, text)),
            false => Ok(()),
        }
    }

    /// Tells the plugin how the question `id` ended. Does nothing if it is over already.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub fn question_answered(
        &mut self,
        id: QuestionId,
        answer: &Answer,
    ) -> Result<(), PluginError> {
        let state = self.store.data_mut();
        let Some(what) = state.questions.remove(&id) else {
            return Ok(());
        };
        let answer = match answer {
            Answer::Text(folder) if what == AskedFor::Folder && !state.is_lent_here(folder) => {
                let text =
                    format!("{folder} is open on another machine too: choose another folder");
                let level = MessageLevel::Warning;
                state.handler.show_message(&state.plugin_id, level, &text);
                &Answer::None
            }
            answer => answer,
        };
        self.call(|exports, store| exports.call_handle_question_answered(store, id, answer))
    }

    /// How long to wait before calling [`Plugin::wake`]; `None` if it asked for no wake.
    pub(crate) fn time_to_wake(&self) -> Option<Duration> {
        self.store.data().wakes.wait(Now::read())
    }

    /// Calls the plugin for one of the wakes it asked for whose time has passed: whether there
    /// was one. The others come after what was asked meanwhile.
    ///
    /// # Errors
    /// As [`Plugin::editor_event`].
    pub(crate) fn wake(&mut self) -> Result<bool, PluginError> {
        let due = self.store.data().wakes.due(Now::read());
        let Some(id) = due.into_iter().next() else {
            return Ok(false);
        };
        self.store.data_mut().wakes.remove(id);
        self.call(|exports, store| exports.call_handle_wake(store, id))?;
        Ok(true)
    }

    /// Gives the plugin what one of its sidecars printed
    /// ([`SidecarEvent::Output`](crate::SidecarEvent::Output)).
    ///
    /// # Errors
    /// [`PluginError::Trap`], [`PluginError::Timeout`] or [`PluginError::Failed`].
    pub fn process_output(
        &mut self,
        process: SidecarId,
        stream: OutputStream,
        bytes: &[u8],
    ) -> Result<(), PluginError> {
        use bindings::xmide::plugin::process::OutputStream as Wit;
        let output = match stream {
            OutputStream::Stdout => Wit::Stdout,
            OutputStream::Stderr => Wit::Stderr,
        };
        self.call(|exports, store| {
            exports.call_handle_process_output(store, process, output, bytes)
        })
    }

    /// Tells the plugin that one of its sidecars ended
    /// ([`SidecarEvent::Exited`](crate::SidecarEvent::Exited)).
    ///
    /// # Errors
    /// As [`Plugin::process_output`].
    pub fn process_exited(
        &mut self,
        process: SidecarId,
        code: Option<i32>,
    ) -> Result<(), PluginError> {
        self.call(|exports, store| exports.call_handle_process_exit(store, process, code))
    }

    /// Refuses a view the manifest does not declare: the plugin only has to answer for its
    /// own.
    fn check_view(&self, view_id: &str) -> Result<(), PluginError> {
        match self.manifest.views.iter().any(|view| view.id == view_id) {
            true => Ok(()),
            false => Err(PluginError::UnknownView {
                plugin_id: self.manifest.id.clone(),
                view_id: view_id.into(),
            }),
        }
    }

    /// Runs one call into the plugin within the time budget, unless it already failed. If the
    /// call crashes or overruns, marks the plugin failed and kills its sidecars.
    fn call<T>(
        &mut self,
        call: impl FnOnce(&bindings::Plugin, &mut Store<State>) -> wasmtime::Result<T>,
    ) -> Result<T, PluginError> {
        let plugin_id = self.manifest.id.clone();
        if let Some(reason) = &self.failure {
            return Err(PluginError::Failed {
                plugin_id,
                reason: reason.clone(),
            });
        }

        // Its manifest contributes nothing that is asked of it.
        let Some(exports) = &self.exports else {
            return Err(PluginError::NoComponent { plugin_id });
        };

        self.store.data_mut().files_time = FilesTime {
            left: self.files_timeout,
            owed: Duration::ZERO,
        };
        self.store.set_epoch_deadline(ticks(self.budget));
        call(exports, &mut self.store).map_err(|error| {
            let error = if error.downcast_ref::<Trap>() == Some(&Trap::Interrupt) {
                PluginError::Timeout {
                    plugin_id,
                    budget: self.budget,
                }
            } else {
                // The cause alone: the full chain carries a WebAssembly backtrace, which is
                // of no use to the user this is shown to.
                PluginError::Trap {
                    plugin_id,
                    reason: error.root_cause().to_string(),
                }
            };
            self.failure = Some(error.to_string());
            // Nobody is left to run them for.
            self.store.data().sidecars.kill_all();
            self.store.data_mut().fail_profiles(&error.to_string());
            self.store.data_mut().fail_actions(&error.to_string());
            let state = self.store.data_mut();
            state.wakes.clear();
            state.fail_reads(None, &error.to_string());
            error
        })
    }
}
