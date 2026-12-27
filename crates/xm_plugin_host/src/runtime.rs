//! Runs every installed plugin on one background thread, so no plugin call is ever made on
//! the thread that draws the IDE.

use std::{
    collections::{HashMap, VecDeque},
    env, fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use xm_plugin_api::{MANIFEST_FILE, Manifest};

use crate::{
    EditorInstanceId, EditorRequest, FolderElsewhere, FolderWindow, HostHandler, LogLevel,
    MessageLevel, NotificationId, OpenFolder, OutputStream, Plugin, PluginError, PluginHost,
    PluginIcon, PluginSettings, ProfileResult, ProgressChange, SidecarAsks, SidecarEvent,
    SidecarId, SidecarQuestion, SidecarSpec, TextEdit,
    decorations::{DecorationSet, DocumentId},
    platform,
    profiling::{Measure, ProfileId},
    questions::{Answer, QuestionChange, QuestionId},
    run::{RunConfiguration, RunDebug},
    scm::{
        ActionRun, ActionTarget, ChangeGroup, ChangeSet, CommitName, HistoryPage, HistoryQuery,
        HistoryRequest, HistoryTarget, ItemList, NamesRequest, Repository, RepositoryChanges,
        RepositoryId, SetEvent, VersionRequest,
    },
    suggestions::{FileId, RequestId, Suggestion, SuggestionOutcome, SuggestionRequest},
    tests::{FileCoverage, RunId, TestItem, TestResult},
    view,
};

/// Overrides [`plugins_dir`]: for development and tests.
pub const PLUGINS_DIR_VARIABLE: &str = "XMIDE_PLUGINS_DIR";

/// Where the user's plugins are installed, one folder per plugin: `xmide/plugins` in the
/// system's folder for application data, or the folder named by [`PLUGINS_DIR_VARIABLE`].
#[must_use]
pub fn plugins_dir() -> Option<PathBuf> {
    match env::var_os(PLUGINS_DIR_VARIABLE) {
        Some(folder) if !folder.is_empty() => Some(PathBuf::from(folder)),
        _ => Some(platform::user_data_dir()?.join("xmide").join("plugins")),
    }
}

/// The plugin folders inside `plugins_dir`: its direct subfolders that hold a manifest, in
/// name order. A folder that does not exist has no plugins.
#[must_use]
#[allow(
    clippy::disallowed_methods,
    reason = "the folder of the plugins is on this machine"
)]
pub fn discover(plugins_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(plugins_dir) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.join(MANIFEST_FILE).is_file())
        .collect();
    folders.sort();
    folders
}

/// What the plugin thread tells the IDE.
#[derive(Debug)]
pub enum PluginEvent {
    /// A plugin was loaded and its `activate` returned.
    Activated {
        manifest: Box<Manifest>,
        folder: PathBuf,
        icon: Option<PluginIcon>,
    },
    /// The icons a plugin gives its languages, by the language's id: just before its
    /// [`Self::Activated`], and only if it gives any.
    LanguageIcons {
        plugin_id: String,
        icons: Vec<(String, PluginIcon)>,
    },
    /// The icons a plugin gives its agents, by the agent's id: as those of its languages.
    AgentIcons {
        plugin_id: String,
        icons: Vec<(String, PluginIcon)>,
    },
    /// The plugin in `folder` could not be loaded or activated, and is not running.
    Problem { folder: PathBuf, error: String },
    /// The answer to [`PluginRuntime::unload`]: the plugin is gone, with the processes it
    /// started. Nothing more is reported under its id unless it is loaded again.
    Unloaded { plugin_id: String },
    /// Every plugin folder found at startup has been reported as activated or as a problem.
    Ready,
    /// A plugin wrote a line for the IDE's log.
    Log {
        plugin_id: String,
        level: LogLevel,
        message: String,
    },
    /// A plugin has text for its channel in the Output panel.
    Output { plugin_id: String, text: String },
    /// A plugin has a short message for the user.
    Message {
        plugin_id: String,
        level: MessageLevel,
        message: String,
    },
    /// A plugin opens a folder, on the machine of `root` if there is one.
    OpenFolder {
        plugin_id: String,
        folder: PathBuf,
        root: Option<PathBuf>,
        window: FolderWindow,
    },
    /// A plugin has a short message for the user with buttons, named `id`: to be answered
    /// with [`PluginRuntime::close_notification`] when the user clicks one or closes it.
    Notification {
        plugin_id: String,
        id: NotificationId,
        level: MessageLevel,
        message: String,
        actions: Vec<String>,
    },
    /// A plugin shows, changes or takes away a progress notification named `id`; a cancel
    /// is answered with [`PluginRuntime::close_notification`], with no action.
    Progress {
        plugin_id: String,
        id: NotificationId,
        change: ProgressChange,
    },
    /// The answer to a notification sent with [`PluginRuntime::close_notification`] could
    /// not be delivered: the plugin crashed on it, overran or is stopped.
    NotificationFailed { plugin_id: String, error: String },
    /// A plugin asks the user something as `id`, says something about its question or takes it
    /// away. To be answered once with [`PluginRuntime::answer_question`].
    Question {
        plugin_id: String,
        id: QuestionId,
        change: QuestionChange,
    },
    /// What the user typed for a question, or its answer, could not be delivered: the plugin
    /// crashed on it, overran or is stopped.
    QuestionFailed { plugin_id: String, error: String },
    /// A plugin changed the tree of one of its views.
    ViewUpdate {
        plugin_id: String,
        view_id: String,
        patches: Vec<view::Patch>,
    },
    /// A plugin set the badge of one of its views, or took it away (0). If it did so in its
    /// `activate`, this comes before its [`PluginEvent::Activated`].
    ViewBadgeSet {
        plugin_id: String,
        view_id: String,
        count: u32,
    },
    /// The answer to [`PluginRuntime::render_view`]: the view's whole tree, or why the plugin
    /// could not give it.
    ViewRendered {
        plugin_id: String,
        view_id: String,
        result: Result<view::Tree, String>,
    },
    /// An event sent with [`PluginRuntime::send_event`] could not be delivered: the plugin
    /// crashed on it, overran, is stopped or has no such view. Nothing is reported when it
    /// was taken; what it changes arrives as [`PluginEvent::ViewUpdate`].
    ViewEventFailed {
        plugin_id: String,
        view_id: String,
        error: String,
    },
    /// The answer to [`PluginRuntime::open_editor`]: the editor's whole tree, or why the
    /// plugin could not give it.
    EditorOpened {
        plugin_id: String,
        instance: EditorInstanceId,
        result: Result<view::Tree, String>,
    },
    /// A plugin changed the tree of one of its open editors.
    EditorUpdate {
        plugin_id: String,
        instance: EditorInstanceId,
        patches: Vec<view::Patch>,
    },
    /// A plugin asks to change the text of one of its open editors: `edits` are for the text
    /// it was sent as `version` with [`PluginRuntime::send_editor_text`], and are to be
    /// dropped if the text has another version by now.
    EditorTextEdit {
        plugin_id: String,
        instance: EditorInstanceId,
        version: u64,
        edits: Vec<TextEdit>,
    },
    /// A plugin replaced its set of decorations called `name` on a document it was told is
    /// open with [`PluginRuntime::open_document`]: they are for the text it was sent as
    /// `version`, and are to be dropped if the text has another version by now.
    DecorationsSet {
        plugin_id: String,
        document: DocumentId,
        version: u64,
        name: String,
        decorations: DecorationSet,
    },
    /// A plugin took its set called `name` away from such a document.
    DecorationsCleared {
        plugin_id: String,
        document: DocumentId,
        name: String,
    },
    /// A call about a document, made with [`PluginRuntime::open_document`] or one of the
    /// calls that follow it, could not be delivered, as [`PluginEvent::ViewEventFailed`].
    DocumentEventFailed {
        plugin_id: String,
        document: DocumentId,
        error: String,
    },
    /// What a plugin suggests to write for a request made with [`PluginRuntime::suggest`], or
    /// that it suggests nothing.
    SuggestionGiven {
        plugin_id: String,
        request: RequestId,
        suggestion: Option<Suggestion>,
    },
    /// A plugin failed when it was asked for a suggestion, or told something of one. Said once:
    /// what follows is not delivered to it.
    SuggestionCallFailed { plugin_id: String, error: String },
    /// A plugin said what the tests of the project at `root` are, one it was asked about
    /// with [`PluginRuntime::discover_tests`]: all of them, replacing what it said before.
    TestItemsSet {
        plugin_id: String,
        root: PathBuf,
        items: Vec<TestItem>,
    },
    /// A plugin said how a test is going, or went, in a run started with
    /// [`PluginRuntime::run_tests`].
    TestReported {
        plugin_id: String,
        run: RunId,
        test: String,
        result: TestResult,
    },
    /// A plugin passed on what such a run printed.
    TestOutput {
        plugin_id: String,
        run: RunId,
        text: String,
    },
    /// A plugin said which lines the tests of a run started with
    /// [`PluginRuntime::cover_tests`] ran.
    TestCoverage {
        plugin_id: String,
        run: RunId,
        files: Vec<FileCoverage>,
    },
    /// A plugin said what to debug for a run started with [`PluginRuntime::debug_test`].
    TestDebug {
        plugin_id: String,
        run: RunId,
        how: RunDebug,
    },
    /// Such a run is over: the plugin finished it, or it could not be started, or the
    /// plugin could not be told to cancel it. Nothing more comes for it.
    TestRunFinished { plugin_id: String, run: RunId },
    /// A plugin could not be asked for the tests of a root (no `run`), or to run tests or
    /// cancel a run, as [`PluginEvent::ViewEventFailed`]. For a run,
    /// [`PluginEvent::TestRunFinished`] follows.
    TestCallFailed {
        plugin_id: String,
        run: Option<RunId>,
        error: String,
    },
    /// A profile asked for with [`PluginRuntime::start_profile`] is over: what was recorded, or
    /// why nothing was. Nothing more comes for it.
    ProfileFinished {
        plugin_id: String,
        profile: ProfileId,
        result: ProfileResult,
    },
    /// A plugin said what can be run in the project at `root`, one it was asked about with
    /// [`PluginRuntime::discover_run_configurations`]: all of it, replacing what it said
    /// before.
    RunConfigurationsSet {
        plugin_id: String,
        root: PathBuf,
        configurations: Vec<RunConfiguration>,
    },
    /// A plugin gave its language server `server` settings in the project at `root`, as
    /// [`HostHandler::set_language_server_settings`]; `None` when they are forgotten.
    LanguageServerSettingsSet {
        plugin_id: String,
        server: String,
        root: PathBuf,
        settings: Option<serde_json::Value>,
    },
    /// A plugin writes one of its settings in the user's file, as [`HostHandler::set_setting`].
    SettingWritten {
        plugin_id: String,
        key: String,
        value: xm_plugin_api::SettingValue,
    },
    /// A plugin could not be asked what can be run in `root`, as
    /// [`PluginEvent::ViewEventFailed`].
    RunDiscoveryFailed {
        plugin_id: String,
        root: PathBuf,
        error: String,
    },
    /// A plugin failed when it was told with [`PluginRuntime::set_settings`] that some of its
    /// settings changed.
    SettingsChangeFailed { plugin_id: String, error: String },
    /// A plugin failed when it was called after the time it asked for.
    WakeFailed { plugin_id: String, error: String },
    /// A plugin failed when it was told with [`PluginRuntime::close_project`] that the
    /// project at `root` is closed.
    ProjectCloseFailed {
        plugin_id: String,
        root: PathBuf,
        error: String,
    },
    /// A plugin, a provider of source control, said what a repository is, one it was asked to
    /// look after with [`PluginRuntime::open_repository`] and that is still open: all of it,
    /// replacing what it said before.
    RepositorySet {
        plugin_id: String,
        repository: RepositoryId,
        info: Repository,
    },
    /// A plugin said what changed in such a repository: every group, replacing what it said
    /// before.
    RepositoryChangesSet {
        plugin_id: String,
        repository: RepositoryId,
        groups: Vec<ChangeGroup>,
    },
    /// A plugin said what else such a repository has: every list, replacing what it said before.
    RepositoryListsSet {
        plugin_id: String,
        repository: RepositoryId,
        lists: Vec<ItemList>,
    },
    /// A plugin said which files are ignored in such a repository, a folder with all that is in
    /// it, replacing what it said before.
    IgnoredFilesSet {
        plugin_id: String,
        repository: RepositoryId,
        paths: Vec<String>,
    },
    /// A plugin said what is in a set of changes of such a repository: to show it, or only for
    /// where it is shown.
    ChangeSetSaid {
        plugin_id: String,
        repository: RepositoryId,
        set: ChangeSet,
        shows: bool,
    },
    /// A plugin set what is written in the message box of such a repository, if it is
    /// `instead_of`, or whatever it is without that.
    RepositoryMessageSet {
        plugin_id: String,
        repository: RepositoryId,
        text: String,
        instead_of: Option<String>,
    },
    /// What a plugin was asked for with [`PluginRuntime::run_repository_action`] has ended, or
    /// failed: also because the plugin crashed on it, overran or is not running.
    RepositoryActionFinished {
        plugin_id: String,
        run: ActionRun,
        error: Option<String>,
    },
    /// What a plugin was asked for with [`PluginRuntime::read_file_version`]: all the file
    /// holds, `None` if it is not in that version, or why it is not known, also because the
    /// plugin crashed on it, overran or is not running.
    FileVersionRead {
        plugin_id: String,
        request: VersionRequest,
        content: Result<Option<Vec<u8>>, String>,
    },
    /// The page that a plugin was asked for with [`PluginRuntime::read_history`], or why it is
    /// not known, as above.
    HistoryRead {
        plugin_id: String,
        request: HistoryRequest,
        page: Result<HistoryPage, String>,
    },
    /// The names that a plugin was asked for with [`PluginRuntime::read_names`], or why they are
    /// not known, as above.
    NamesRead {
        plugin_id: String,
        request: NamesRequest,
        names: Result<Vec<CommitName>, String>,
    },
    /// A plugin could not be asked to look after a repository, or told that it is closed, as
    /// [`PluginEvent::ViewEventFailed`]. Nothing more arrives for a repository that could not
    /// be opened.
    RepositoryCallFailed {
        plugin_id: String,
        repository: RepositoryId,
        error: String,
    },
    /// A plugin opened a view tab: an editor instance without a file, to be shown in a tab
    /// with this title and tree. Events, requests and the close go to it as to any editor.
    TabOpened {
        plugin_id: String,
        instance: EditorInstanceId,
        title: String,
        tree: view::Tree,
    },
    /// A plugin changed the title of one of its view tabs.
    TabTitled {
        plugin_id: String,
        instance: EditorInstanceId,
        title: String,
    },
    /// A plugin wants one of its view tabs in front, with the keyboard.
    TabFocused {
        plugin_id: String,
        instance: EditorInstanceId,
    },
    /// A plugin closes one of its view tabs: to be closed without asking the user, and
    /// answered with [`PluginRuntime::close_editor`].
    TabClosed {
        plugin_id: String,
        instance: EditorInstanceId,
    },
    /// A plugin gave one of its view tabs the state to restore it from, or took it away
    /// (`None`): what to keep for [`PluginRuntime::restore_tab`] in a later run.
    TabStateSet {
        plugin_id: String,
        instance: EditorInstanceId,
        state: Option<String>,
    },
    /// The answer to [`PluginRuntime::restore_tab`], named by the caller's `id`: the new
    /// instance of the tab and its tree, or why there is no such tab (the plugin refused,
    /// failed or is not running).
    TabRestored {
        plugin_id: String,
        id: u64,
        result: Result<(EditorInstanceId, view::Tree), String>,
    },
    /// One of a plugin's open editors says whether it has unsaved changes.
    EditorModified {
        plugin_id: String,
        instance: EditorInstanceId,
        modified: bool,
    },
    /// The answer to [`PluginRuntime::send_editor_request`], with the `id` given there: the
    /// editor did it, or why not (its own reason, or that the plugin could not be asked).
    EditorRequestAnswered {
        plugin_id: String,
        instance: EditorInstanceId,
        id: u64,
        result: Result<(), String>,
    },
    /// An event sent with [`PluginRuntime::send_editor_event`], or a text sent with
    /// [`PluginRuntime::send_editor_text`], could not be delivered, as
    /// [`PluginEvent::ViewEventFailed`].
    EditorEventFailed {
        plugin_id: String,
        instance: EditorInstanceId,
        error: String,
    },
    /// A plugin started a process, which is `process` among its own. What it prints and its
    /// end follow, unless the plugin is unloaded first. One started in the background is not
    /// announced, but its output and its end are reported too: they are for nobody to show.
    ProcessStarted {
        plugin_id: String,
        process: SidecarId,
        program: String,
        args: Vec<String>,
    },
    /// A process of a plugin printed something: what the plugin is given too, in order for
    /// each stream.
    ProcessOutput {
        plugin_id: String,
        process: SidecarId,
        stream: OutputStream,
        bytes: Vec<u8>,
    },
    /// A process of a plugin that runs `program` asks the user something. The answer goes to it
    /// with the question's own reply, and not to the plugin.
    ProcessAsks {
        plugin_id: String,
        program: String,
        question: SidecarQuestion,
    },
    /// Nobody waits for the answer to that question any more. Also told of a plugin that is not
    /// there by then.
    ProcessAsked { question: u64 },
    /// The process that asked with this number ended, and asks nothing more.
    ProcessAsksNoMore { process: u64 },
    /// A process of a plugin ended, after all it printed. `code` is its exit code, or `None`
    /// if it was killed.
    ProcessExited {
        plugin_id: String,
        process: SidecarId,
        code: Option<i32>,
    },
    /// A plugin could not take what one of its processes printed, or its exit: it crashed on
    /// it or overran. Reported once: nothing more is delivered to a plugin that failed.
    ProcessEventFailed { plugin_id: String, error: String },
    /// A command of a language server given with [`PluginRuntime::run_server_command`]
    /// ended: what the IDE does next, or a message for the user. `token` is the one it was
    /// given with.
    ServerCommandFinished {
        plugin_id: String,
        token: u64,
        result: Result<crate::language_servers::CommandOutcome, String>,
    },
    /// A command asked for with [`PluginRuntime::run_command`] ended; an error is a message
    /// for the user.
    CommandFinished {
        plugin_id: String,
        command_id: String,
        result: Result<(), String>,
    },
}

type Emit = Arc<dyn Fn(PluginEvent) + Send + Sync>;

/// Turns what a plugin asks of the host into events, and puts what its sidecars do in the
/// plugin thread's queue.
struct Forward {
    emit: Emit,
    requests: mpsc::Sender<Request>,
    /// Which loaded plugin this is: see [`Running::instance`].
    instance: u64,
}

impl HostHandler for Forward {
    fn log(&mut self, plugin_id: &str, level: LogLevel, message: &str) {
        (self.emit)(PluginEvent::Log {
            plugin_id: plugin_id.into(),
            level,
            message: message.into(),
        });
    }

    fn write_output(&mut self, plugin_id: &str, text: String) {
        (self.emit)(PluginEvent::Output {
            plugin_id: plugin_id.into(),
            text,
        });
    }

    fn show_message(&mut self, plugin_id: &str, level: MessageLevel, message: &str) {
        (self.emit)(PluginEvent::Message {
            plugin_id: plugin_id.into(),
            level,
            message: message.into(),
        });
    }

    fn open_folder(
        &mut self,
        plugin_id: &str,
        folder: PathBuf,
        root: Option<PathBuf>,
        window: FolderWindow,
    ) {
        (self.emit)(PluginEvent::OpenFolder {
            plugin_id: plugin_id.into(),
            folder,
            root,
            window,
        });
    }

    fn show_notification(
        &mut self,
        plugin_id: &str,
        id: NotificationId,
        level: MessageLevel,
        message: &str,
        actions: Vec<String>,
    ) {
        (self.emit)(PluginEvent::Notification {
            plugin_id: plugin_id.into(),
            id,
            level,
            message: message.into(),
            actions,
        });
    }

    fn progress(&mut self, plugin_id: &str, id: NotificationId, change: ProgressChange) {
        (self.emit)(PluginEvent::Progress {
            plugin_id: plugin_id.into(),
            id,
            change,
        });
    }

    fn question(&mut self, plugin_id: &str, id: QuestionId, change: QuestionChange) {
        (self.emit)(PluginEvent::Question {
            plugin_id: plugin_id.into(),
            id,
            change,
        });
    }

    fn update_view(&mut self, plugin_id: &str, view_id: &str, patches: Vec<view::Patch>) {
        (self.emit)(PluginEvent::ViewUpdate {
            plugin_id: plugin_id.into(),
            view_id: view_id.into(),
            patches,
        });
    }

    fn set_view_badge(&mut self, plugin_id: &str, view_id: &str, count: u32) {
        (self.emit)(PluginEvent::ViewBadgeSet {
            plugin_id: plugin_id.into(),
            view_id: view_id.into(),
            count,
        });
    }

    fn update_editor(
        &mut self,
        plugin_id: &str,
        instance: EditorInstanceId,
        patches: Vec<view::Patch>,
    ) {
        (self.emit)(PluginEvent::EditorUpdate {
            plugin_id: plugin_id.into(),
            instance,
            patches,
        });
    }

    fn edit_editor_text(
        &mut self,
        plugin_id: &str,
        instance: EditorInstanceId,
        version: u64,
        edits: Vec<TextEdit>,
    ) {
        (self.emit)(PluginEvent::EditorTextEdit {
            plugin_id: plugin_id.into(),
            instance,
            version,
            edits,
        });
    }

    fn set_decorations(
        &mut self,
        plugin_id: &str,
        document: DocumentId,
        version: u64,
        name: &str,
        decorations: DecorationSet,
    ) {
        (self.emit)(PluginEvent::DecorationsSet {
            plugin_id: plugin_id.into(),
            document,
            version,
            name: name.into(),
            decorations,
        });
    }

    fn clear_decorations(&mut self, plugin_id: &str, document: DocumentId, name: &str) {
        (self.emit)(PluginEvent::DecorationsCleared {
            plugin_id: plugin_id.into(),
            document,
            name: name.into(),
        });
    }

    fn give_suggestion(
        &mut self,
        plugin_id: &str,
        request: RequestId,
        suggestion: Option<Suggestion>,
    ) {
        (self.emit)(PluginEvent::SuggestionGiven {
            plugin_id: plugin_id.into(),
            request,
            suggestion,
        });
    }

    fn set_test_items(&mut self, plugin_id: &str, root: &str, items: Vec<TestItem>) {
        (self.emit)(PluginEvent::TestItemsSet {
            plugin_id: plugin_id.into(),
            root: root.into(),
            items,
        });
    }

    fn report_test(&mut self, plugin_id: &str, run: RunId, test: &str, result: TestResult) {
        (self.emit)(PluginEvent::TestReported {
            plugin_id: plugin_id.into(),
            run,
            test: test.into(),
            result,
        });
    }

    fn test_output(&mut self, plugin_id: &str, run: RunId, text: &str) {
        (self.emit)(PluginEvent::TestOutput {
            plugin_id: plugin_id.into(),
            run,
            text: text.into(),
        });
    }

    fn test_coverage(&mut self, plugin_id: &str, run: RunId, files: Vec<FileCoverage>) {
        (self.emit)(PluginEvent::TestCoverage {
            plugin_id: plugin_id.into(),
            run,
            files,
        });
    }

    fn debug_test(&mut self, plugin_id: &str, run: RunId, how: RunDebug) {
        let plugin_id = plugin_id.into();
        (self.emit)(PluginEvent::TestDebug {
            plugin_id,
            run,
            how,
        });
    }

    fn finish_test_run(&mut self, plugin_id: &str, run: RunId) {
        let plugin_id = plugin_id.into();
        (self.emit)(PluginEvent::TestRunFinished { plugin_id, run });
    }

    fn finish_profile(&mut self, plugin_id: &str, profile: ProfileId, result: ProfileResult) {
        (self.emit)(PluginEvent::ProfileFinished {
            plugin_id: plugin_id.into(),
            profile,
            result,
        });
    }

    fn set_run_configurations(
        &mut self,
        plugin_id: &str,
        root: &str,
        configurations: Vec<RunConfiguration>,
    ) {
        (self.emit)(PluginEvent::RunConfigurationsSet {
            plugin_id: plugin_id.into(),
            root: root.into(),
            configurations,
        });
    }

    fn set_repository(&mut self, plugin_id: &str, repository: RepositoryId, info: Repository) {
        (self.emit)(PluginEvent::RepositorySet {
            plugin_id: plugin_id.into(),
            repository,
            info,
        });
    }

    fn set_repository_changes(
        &mut self,
        plugin_id: &str,
        repository: RepositoryId,
        groups: Vec<ChangeGroup>,
    ) {
        (self.emit)(PluginEvent::RepositoryChangesSet {
            plugin_id: plugin_id.into(),
            repository,
            groups,
        });
    }

    fn set_repository_lists(
        &mut self,
        plugin_id: &str,
        repository: RepositoryId,
        lists: Vec<ItemList>,
    ) {
        (self.emit)(PluginEvent::RepositoryListsSet {
            plugin_id: plugin_id.into(),
            repository,
            lists,
        });
    }

    fn set_ignored_files(&mut self, plugin_id: &str, repository: RepositoryId, paths: Vec<String>) {
        (self.emit)(PluginEvent::IgnoredFilesSet {
            plugin_id: plugin_id.into(),
            repository,
            paths,
        });
    }

    fn set_change_set(
        &mut self,
        plugin_id: &str,
        repository: RepositoryId,
        set: ChangeSet,
        shows: bool,
    ) {
        (self.emit)(PluginEvent::ChangeSetSaid {
            plugin_id: plugin_id.into(),
            repository,
            set,
            shows,
        });
    }

    fn set_repository_message(
        &mut self,
        plugin_id: &str,
        repository: RepositoryId,
        text: String,
        instead_of: Option<String>,
    ) {
        (self.emit)(PluginEvent::RepositoryMessageSet {
            plugin_id: plugin_id.into(),
            repository,
            text,
            instead_of,
        });
    }

    fn repository_action_finished(
        &mut self,
        plugin_id: &str,
        run: ActionRun,
        error: Option<String>,
    ) {
        (self.emit)(PluginEvent::RepositoryActionFinished {
            plugin_id: plugin_id.into(),
            run,
            error,
        });
    }

    fn file_version_read(
        &mut self,
        plugin_id: &str,
        request: VersionRequest,
        content: Result<Option<Vec<u8>>, String>,
    ) {
        (self.emit)(PluginEvent::FileVersionRead {
            plugin_id: plugin_id.into(),
            request,
            content,
        });
    }

    fn history_read(
        &mut self,
        plugin_id: &str,
        request: HistoryRequest,
        page: Result<HistoryPage, String>,
    ) {
        (self.emit)(PluginEvent::HistoryRead {
            plugin_id: plugin_id.into(),
            request,
            page,
        });
    }

    fn names_read(
        &mut self,
        plugin_id: &str,
        request: NamesRequest,
        names: Result<Vec<CommitName>, String>,
    ) {
        (self.emit)(PluginEvent::NamesRead {
            plugin_id: plugin_id.into(),
            request,
            names,
        });
    }

    fn set_language_server_settings(
        &mut self,
        plugin_id: &str,
        server: &str,
        root: &str,
        settings: Option<serde_json::Value>,
    ) {
        (self.emit)(PluginEvent::LanguageServerSettingsSet {
            plugin_id: plugin_id.into(),
            server: server.into(),
            root: root.into(),
            settings,
        });
    }

    fn set_setting(&mut self, plugin_id: &str, key: &str, value: xm_plugin_api::SettingValue) {
        (self.emit)(PluginEvent::SettingWritten {
            plugin_id: plugin_id.into(),
            key: key.into(),
            value,
        });
    }

    fn open_tab(
        &mut self,
        plugin_id: &str,
        instance: EditorInstanceId,
        title: &str,
        tree: view::Tree,
    ) {
        (self.emit)(PluginEvent::TabOpened {
            plugin_id: plugin_id.into(),
            instance,
            title: title.into(),
            tree,
        });
    }

    fn set_tab_title(&mut self, plugin_id: &str, instance: EditorInstanceId, title: &str) {
        (self.emit)(PluginEvent::TabTitled {
            plugin_id: plugin_id.into(),
            instance,
            title: title.into(),
        });
    }

    fn focus_tab(&mut self, plugin_id: &str, instance: EditorInstanceId) {
        (self.emit)(PluginEvent::TabFocused {
            plugin_id: plugin_id.into(),
            instance,
        });
    }

    fn close_tab(&mut self, plugin_id: &str, instance: EditorInstanceId) {
        (self.emit)(PluginEvent::TabClosed {
            plugin_id: plugin_id.into(),
            instance,
        });
    }

    fn set_tab_state(&mut self, plugin_id: &str, instance: EditorInstanceId, state: Option<&str>) {
        (self.emit)(PluginEvent::TabStateSet {
            plugin_id: plugin_id.into(),
            instance,
            state: state.map(Into::into),
        });
    }

    fn set_editor_modified(&mut self, plugin_id: &str, instance: EditorInstanceId, modified: bool) {
        (self.emit)(PluginEvent::EditorModified {
            plugin_id: plugin_id.into(),
            instance,
            modified,
        });
    }

    fn process_started(&mut self, plugin_id: &str, process: SidecarId, spec: &SidecarSpec) {
        (self.emit)(PluginEvent::ProcessStarted {
            plugin_id: plugin_id.into(),
            process,
            program: spec.program.clone(),
            args: spec.args.clone(),
        });
    }

    fn sidecar_events(&mut self, plugin_id: &str) -> Box<dyn Fn(SidecarEvent) + Send + Sync> {
        let (requests, plugin_id) = (self.requests.clone(), plugin_id.to_owned());
        let instance = self.instance;
        Box::new(move |event| {
            // Fails once the plugin thread has stopped: nobody is left to tell.
            let _ = requests.send(Request::Sidecar {
                plugin_id: plugin_id.clone(),
                instance,
                event,
            });
        })
    }

    fn sidecar_questions(
        &mut self,
        plugin_id: &str,
        program: &str,
    ) -> Box<dyn Fn(SidecarAsks) + Send> {
        let (emit, plugin_id, program) =
            (self.emit.clone(), plugin_id.to_owned(), program.to_owned());
        // Not through the plugin's thread, which may be waiting for something.
        Box::new(move |asks| {
            emit(match asks {
                SidecarAsks::Question(question) => PluginEvent::ProcessAsks {
                    plugin_id: plugin_id.clone(),
                    program: program.clone(),
                    question,
                },
                SidecarAsks::Over(question) => PluginEvent::ProcessAsked { question },
                SidecarAsks::NoMore(process) => PluginEvent::ProcessAsksNoMore { process },
            });
        })
    }
}

/// What a plugin is asked about the tests of a project.
enum TestsCall {
    Discover {
        root: PathBuf,
        project: String,
    },
    Run {
        run: RunId,
        root: PathBuf,
        tests: Vec<String>,
    },
    Cover {
        run: RunId,
        root: PathBuf,
        tests: Vec<String>,
    },
    Debug {
        run: RunId,
        root: PathBuf,
        test: String,
    },
    Cancel(RunId),
}

/// What a plugin is told about a document it decorates.
enum DocumentCall {
    Opened {
        path: PathBuf,
        language: Option<String>,
    },
    Text {
        version: u64,
        text: String,
    },
    Visible(u32, u32),
    Action(String),
    Closed,
}

/// What a plugin is asked and told of what it suggests to write.
enum SuggestionCall {
    Ask(Box<SuggestionRequest>),
    Cancel(RequestId),
    Outcome(RequestId, SuggestionOutcome),
    FileClosed(FileId),
}

enum Request {
    Load {
        folder: PathBuf,
    },
    Unload {
        plugin_id: String,
    },
    RunServerCommand {
        plugin_id: String,
        token: u64,
        /// The server, the folder it runs in, the command and its arguments.
        given: [String; 4],
    },
    OpenFolders {
        plugin_id: String,
        folders: Vec<OpenFolder>,
    },
    RunCommand {
        plugin_id: String,
        command_id: String,
    },
    RenderView {
        plugin_id: String,
        view_id: String,
    },
    SendEvent {
        plugin_id: String,
        view_id: String,
        event: view::Event,
    },
    OpenEditor {
        plugin_id: String,
        editor_id: String,
        instance: EditorInstanceId,
        path: PathBuf,
        there: Option<Arc<dyn FolderElsewhere>>,
    },
    SendEditorEvent {
        plugin_id: String,
        instance: EditorInstanceId,
        event: view::Event,
    },
    SendEditorText {
        plugin_id: String,
        instance: EditorInstanceId,
        version: u64,
        text: String,
    },
    Document {
        plugin_id: String,
        document: DocumentId,
        call: DocumentCall,
    },
    Suggestion {
        plugin_id: String,
        call: SuggestionCall,
    },
    Tests {
        plugin_id: String,
        call: TestsCall,
    },
    StartProfile {
        plugin_id: String,
        profile: ProfileId,
        profiler: String,
        measure: Measure,
        root: PathBuf,
        configuration: Box<RunConfiguration>,
    },
    StopProfile {
        plugin_id: String,
        profile: ProfileId,
    },
    DiscoverRun {
        plugin_id: String,
        root: PathBuf,
        project: String,
    },
    OpenRepository {
        plugin_id: String,
        repository: RepositoryId,
        root: PathBuf,
        marker: String,
    },
    RepositoryChanged {
        plugin_id: String,
        repository: RepositoryId,
        changes: RepositoryChanges,
    },
    ChangeSetEvent {
        plugin_id: String,
        repository: RepositoryId,
        set: String,
        event: SetEvent,
    },
    RunRepositoryAction {
        plugin_id: String,
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        targets: Vec<ActionTarget>,
        message: Option<String>,
    },
    RunHistoryAction {
        plugin_id: String,
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        target: HistoryTarget,
        file: Option<String>,
    },
    ReadFileVersion {
        plugin_id: String,
        request: VersionRequest,
        repository: RepositoryId,
        version: String,
        path: String,
    },
    ReadHistory {
        plugin_id: String,
        request: HistoryRequest,
        repository: RepositoryId,
        query: HistoryQuery,
        after: Option<String>,
        count: u32,
    },
    ReadNames {
        plugin_id: String,
        request: NamesRequest,
        repository: RepositoryId,
    },
    CloseRepository {
        plugin_id: String,
        repository: RepositoryId,
    },
    RootElsewhere {
        plugin_id: String,
        root: PathBuf,
        there: Option<Arc<dyn FolderElsewhere>>,
    },
    CloseProject {
        plugin_id: String,
        root: PathBuf,
        project: String,
    },
    SetSettings {
        plugin_id: String,
        settings: PluginSettings,
    },
    AskEditor {
        plugin_id: String,
        instance: EditorInstanceId,
        id: u64,
        request: EditorRequest,
    },
    MoveEditor {
        plugin_id: String,
        instance: EditorInstanceId,
        path: PathBuf,
    },
    RestoreTab {
        plugin_id: String,
        id: u64,
        state: String,
    },
    CloseEditor {
        plugin_id: String,
        instance: EditorInstanceId,
    },
    QuestionText {
        plugin_id: String,
        id: QuestionId,
        text: String,
    },
    AnswerQuestion {
        plugin_id: String,
        id: QuestionId,
        answer: Answer,
    },
    CloseNotification {
        plugin_id: String,
        id: NotificationId,
        action: Option<u32>,
    },
    /// One of the plugin's sidecars printed something or ended. Queued with the other
    /// requests, so a plugin gets everything in the order it happened.
    Sidecar {
        plugin_id: String,
        instance: u64,
        event: SidecarEvent,
    },
    /// The runtime was dropped.
    Stop,
}

/// Where a canvas is: in a view, or in an editor or tab.
#[derive(PartialEq, Eq)]
enum Place<'a> {
    View(&'a str),
    Editor(EditorInstanceId),
}

/// A canvas: its plugin, where it is, and its node.
type PointerTarget<'a> = (&'a str, Place<'a>, view::NodeId);

impl Request {
    /// What the pointer did on a canvas, and which one that is, if this tells the plugin so.
    fn pointer(&self) -> Option<(PointerTarget<'_>, view::PointerAction)> {
        let (plugin_id, place, event) = match self {
            Request::SendEvent {
                plugin_id,
                view_id,
                event,
            } => (plugin_id, Place::View(view_id), event),
            Request::SendEditorEvent {
                plugin_id,
                instance,
                event,
            } => (plugin_id, Place::Editor(*instance), event),
            _ => return None,
        };
        match event {
            view::Event::CanvasPointer(event) => {
                Some(((plugin_id, place, event.node), event.action))
            }
            _ => None,
        }
    }

    /// Whether this is the text or the visible lines of a document while a newer one for
    /// the same document is among `waiting`: the plugin is busy or the user types faster
    /// than it works, and only the last one matters (decision-33). The same for a question
    /// about the tests of a root while a later one for that root waits (decision-35), or
    /// about what can be run in it (decision-36). And for a move of the pointer followed by
    /// another one on the same canvas, with nothing else the pointer did between them
    /// (decision-44). A request for a suggestion is outdated by any later one to the plugin, or
    /// by its own cancel (decision-126).
    fn is_outdated_by(&self, waiting: &VecDeque<Request>) -> bool {
        if let Some((canvas, action)) = self.pointer() {
            let mut later = waiting.iter().filter_map(Request::pointer);
            let next = later.find(|(its, _)| *its == canvas);
            let moved = view::PointerAction::Moved;
            return action == moved && next.is_some_and(|(_, next)| next == moved);
        }
        if let Request::DiscoverRun {
            plugin_id, root, ..
        } = self
        {
            return waiting.iter().any(|later| match later {
                Request::DiscoverRun {
                    plugin_id: its,
                    root: of,
                    ..
                } => its == plugin_id && of == root,
                _ => false,
            });
        }
        if let Request::Tests {
            plugin_id,
            call: TestsCall::Discover { root, .. },
        } = self
        {
            return waiting.iter().any(|later| match later {
                Request::Tests {
                    plugin_id: its,
                    call: TestsCall::Discover { root: of, .. },
                } => its == plugin_id && of == root,
                _ => false,
            });
        }
        if let Request::Suggestion {
            plugin_id,
            call: SuggestionCall::Ask(asked),
        } = self
        {
            return waiting.iter().any(|later| match later {
                Request::Suggestion {
                    plugin_id: its,
                    call,
                } if its == plugin_id => match call {
                    SuggestionCall::Ask(_) => true,
                    SuggestionCall::Cancel(request) => *request == asked.id,
                    _ => false,
                },
                _ => false,
            });
        }
        let Request::Document {
            plugin_id,
            document,
            call,
        } = self
        else {
            return false;
        };
        if !matches!(call, DocumentCall::Text { .. } | DocumentCall::Visible(..)) {
            return false;
        }
        waiting.iter().any(|later| match later {
            Request::Document {
                plugin_id: its,
                document: of,
                call: newer,
            } => {
                its == plugin_id
                    && of == document
                    && std::mem::discriminant(newer) == std::mem::discriminant(call)
            }
            _ => false,
        })
    }
}

/// The running plugins. They live on their own thread; this is the handle to ask things of
/// them. Dropping it waits for the call in progress, if any, then stops the thread, the
/// plugins and the processes they started.
pub struct PluginRuntime {
    requests: mpsc::Sender<Request>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for PluginRuntime {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl PluginRuntime {
    /// Starts the plugin thread, which loads and activates every plugin of `plugins_dir` and
    /// then waits for requests. Returns at once.
    ///
    /// `on_event` is called on the plugin thread for everything that happens there; it should
    /// only hand the event over to the thread that wants it.
    ///
    /// # Errors
    /// If the thread cannot be started.
    pub fn start(
        plugins_dir: PathBuf,
        on_event: impl Fn(PluginEvent) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let (requests, incoming) = mpsc::channel();
        let emit: Emit = Arc::new(on_event);
        let mut plugins = Plugins {
            host: PluginHost::new(),
            running: HashMap::new(),
            loaded: 0,
            emit,
            requests: requests.clone(),
        };
        let thread = thread::Builder::new()
            .name("xm-plugins".into())
            .spawn(move || {
                plugins.activate_all(&plugins_dir);
                (plugins.emit)(PluginEvent::Ready);
                let mut waiting = VecDeque::new();
                loop {
                    if waiting.is_empty() {
                        let next = match plugins.time_to_wake() {
                            Some(time) => incoming.recv_timeout(time),
                            None => incoming.recv().map_err(Into::into),
                        };
                        match next {
                            Ok(request) => waiting.push_back(request),
                            Err(RecvTimeoutError::Timeout) => {}
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    // Everything asked while the last call ran, to see what is out of date.
                    waiting.extend(incoming.try_iter());
                    let Some(request) = waiting.pop_front() else {
                        plugins.wake();
                        continue;
                    };
                    if matches!(request, Request::Stop) {
                        break;
                    }
                    if !request.is_outdated_by(&waiting) {
                        plugins.serve(request);
                    }
                    plugins.wake();
                }
                // The plugins are dropped here, and their sidecars killed.
            })?;
        Ok(Self {
            requests,
            thread: Some(thread),
        })
    }

    /// Asks for the plugin in `folder` to be loaded and activated, next to those already
    /// running. The answer arrives later as [`PluginEvent::Activated`], or as
    /// [`PluginEvent::Problem`] if it cannot be loaded or its id is already running.
    pub fn load(&self, folder: PathBuf) {
        let _ = self.requests.send(Request::Load { folder });
    }

    /// Asks for a plugin to be stopped, with the processes it started; the others keep
    /// running. The answer arrives later as [`PluginEvent::Unloaded`]; there is none if the
    /// plugin is not running. Followed by [`Self::load`] of its folder, this runs the
    /// component that is on disk now.
    pub fn unload(&self, plugin_id: &str) {
        let _ = self.requests.send(Request::Unload {
            plugin_id: plugin_id.into(),
        });
    }

    /// Gives the plugin a command of its language server `server`, which runs in the folder
    /// `root`, to run (decision-84), with its arguments as a JSON array. The answer arrives
    /// later as [`PluginEvent::ServerCommandFinished`], with `token`.
    pub fn run_server_command(
        &self,
        plugin_id: &str,
        token: u64,
        server: &str,
        root: &str,
        command: &str,
        arguments: &str,
    ) {
        let given = [server, root, command, arguments].map(str::to_owned);
        let _ = self.requests.send(Request::RunServerCommand {
            plugin_id: plugin_id.into(),
            token,
            given,
        });
    }

    /// As [`Plugin::set_open_folders`]: before each command, since requests are served in order.
    pub fn set_open_folders(&self, plugin_id: &str, folders: Vec<OpenFolder>) {
        let _ = self.requests.send(Request::OpenFolders {
            plugin_id: plugin_id.into(),
            folders,
        });
    }

    /// Asks the plugin to run one of its commands. The answer arrives later as
    /// [`PluginEvent::CommandFinished`].
    pub fn run_command(&self, plugin_id: &str, command_id: &str) {
        // The thread only ends when this handle is dropped, so the request is always taken.
        let _ = self.requests.send(Request::RunCommand {
            plugin_id: plugin_id.into(),
            command_id: command_id.into(),
        });
    }

    /// Asks the plugin for the tree of one of its views. The answer arrives later as
    /// [`PluginEvent::ViewRendered`].
    pub fn render_view(&self, plugin_id: &str, view_id: &str) {
        let _ = self.requests.send(Request::RenderView {
            plugin_id: plugin_id.into(),
            view_id: view_id.into(),
        });
    }

    /// Tells the plugin what the user did in one of its views. Its changes to the view arrive
    /// as [`PluginEvent::ViewUpdate`]; a failure as [`PluginEvent::ViewEventFailed`].
    pub fn send_event(&self, plugin_id: &str, view_id: &str, event: view::Event) {
        let _ = self.requests.send(Request::SendEvent {
            plugin_id: plugin_id.into(),
            view_id: view_id.into(),
            event,
        });
    }

    /// Asks the plugin to open one of its editors for the file at `path`, as `instance`: a
    /// number the caller has not used before. The answer arrives later as
    /// [`PluginEvent::EditorOpened`].
    pub fn open_editor(
        &self,
        plugin_id: &str,
        editor_id: &str,
        instance: EditorInstanceId,
        path: PathBuf,
    ) {
        self.open_editor_there(plugin_id, editor_id, instance, path, None);
    }

    /// [`Self::open_editor`] for a file that may be of another machine, as
    /// [`Plugin::open_editor_there`].
    pub fn open_editor_there(
        &self,
        plugin_id: &str,
        editor_id: &str,
        instance: EditorInstanceId,
        path: PathBuf,
        there: Option<Arc<dyn FolderElsewhere>>,
    ) {
        let _ = self.requests.send(Request::OpenEditor {
            plugin_id: plugin_id.into(),
            editor_id: editor_id.into(),
            instance,
            path,
            there,
        });
    }

    /// Tells the plugin what the user did in one of its open editors. Its changes to the
    /// editor arrive as [`PluginEvent::EditorUpdate`]; a failure as
    /// [`PluginEvent::EditorEventFailed`].
    pub fn send_editor_event(
        &self,
        plugin_id: &str,
        instance: EditorInstanceId,
        event: view::Event,
    ) {
        let _ = self.requests.send(Request::SendEditorEvent {
            plugin_id: plugin_id.into(),
            instance,
            event,
        });
    }

    /// Gives the plugin the text of the file of one of its open editors, for an editor its
    /// manifest declares with `text = true`: after opening it and each time the text
    /// changes, with a greater `version` each time. The edits the plugin asks for arrive as
    /// [`PluginEvent::EditorTextEdit`]; a failure as [`PluginEvent::EditorEventFailed`].
    pub fn send_editor_text(
        &self,
        plugin_id: &str,
        instance: EditorInstanceId,
        version: u64,
        text: String,
    ) {
        let _ = self.requests.send(Request::SendEditorText {
            plugin_id: plugin_id.into(),
            instance,
            version,
            text,
        });
    }

    /// Asks one of the plugin's open editors to save, undo, redo or reload. Always answered,
    /// with a [`PluginEvent::EditorRequestAnswered`] carrying `id`, which is the caller's to
    /// choose.
    pub fn send_editor_request(
        &self,
        plugin_id: &str,
        instance: EditorInstanceId,
        id: u64,
        request: EditorRequest,
    ) {
        let _ = self.requests.send(Request::AskEditor {
            plugin_id: plugin_id.into(),
            instance,
            id,
            request,
        });
    }

    /// The file of one of the plugin's open editors was renamed or moved to `path`: the
    /// plugin is told, and reads and writes it there from now on. A failure arrives as
    /// [`PluginEvent::EditorEventFailed`].
    pub fn move_editor(&self, plugin_id: &str, instance: EditorInstanceId, path: PathBuf) {
        let _ = self.requests.send(Request::MoveEditor {
            plugin_id: plugin_id.into(),
            instance,
            path,
        });
    }

    /// Tells the plugin that a file it decorates (its manifest's `contributes.decorations`)
    /// is open in the text editor, as `document`, an id of the caller's that it does not
    /// use again for that plugin. What the plugin draws on it arrives as
    /// [`PluginEvent::DecorationsSet`] and [`PluginEvent::DecorationsCleared`]; a failure
    /// of this call or of those below as [`PluginEvent::DocumentEventFailed`].
    pub fn open_document(
        &self,
        plugin_id: &str,
        document: DocumentId,
        path: PathBuf,
        language: Option<String>,
    ) {
        self.document(plugin_id, document, DocumentCall::Opened { path, language });
    }

    /// Gives the plugin the text of an open document: after opening it and each time the
    /// text changes, with a greater `version` each time. A text still waiting for the plugin
    /// when a newer one of the document is sent is never delivered.
    pub fn send_document_text(
        &self,
        plugin_id: &str,
        document: DocumentId,
        version: u64,
        text: String,
    ) {
        self.document(plugin_id, document, DocumentCall::Text { version, text });
    }

    /// Tells the plugin which lines of an open document are on screen, the first being 0.
    /// As with the text, only the last of those waiting is delivered.
    pub fn send_document_visible(&self, plugin_id: &str, document: DocumentId, lines: (u32, u32)) {
        self.document(plugin_id, document, DocumentCall::Visible(lines.0, lines.1));
    }

    /// Tells the plugin that the user clicked one of its decorations of an open document
    /// that has this action.
    pub fn send_document_action(&self, plugin_id: &str, document: DocumentId, action: String) {
        self.document(plugin_id, document, DocumentCall::Action(action));
    }

    /// Tells the plugin that a document is closed: what it sets for it from then on is
    /// dropped. A failure is not reported.
    pub fn close_document(&self, plugin_id: &str, document: DocumentId) {
        self.document(plugin_id, document, DocumentCall::Closed);
    }

    fn document(&self, plugin_id: &str, document: DocumentId, call: DocumentCall) {
        let _ = self.requests.send(Request::Document {
            plugin_id: plugin_id.into(),
            document,
            call,
        });
    }

    /// Asks the plugin what to write next, in a file of those its manifest's
    /// `contributes.suggestions` names. The answer arrives as [`PluginEvent::SuggestionGiven`];
    /// a failure of this call or of the three below as [`PluginEvent::SuggestionCallFailed`].
    /// A request still waiting when a later one is made, or it is cancelled, is never delivered.
    pub fn suggest(&self, plugin_id: &str, request: SuggestionRequest) {
        self.suggestion(plugin_id, SuggestionCall::Ask(Box::new(request)));
    }

    /// Tells the plugin that the answer to a request is no longer wanted: see
    /// [`Plugin::cancel_suggestion`](crate::Plugin::cancel_suggestion).
    pub fn cancel_suggestion(&self, plugin_id: &str, request: RequestId) {
        self.suggestion(plugin_id, SuggestionCall::Cancel(request));
    }

    /// Tells the plugin what became of the suggestion it gave for a request.
    pub fn suggestion_outcome(
        &self,
        plugin_id: &str,
        request: RequestId,
        outcome: SuggestionOutcome,
    ) {
        self.suggestion(plugin_id, SuggestionCall::Outcome(request, outcome));
    }

    /// Tells the plugin that it is asked no more about a file.
    pub fn close_suggestion_file(&self, plugin_id: &str, file: FileId) {
        self.suggestion(plugin_id, SuggestionCall::FileClosed(file));
    }

    fn suggestion(&self, plugin_id: &str, call: SuggestionCall) {
        let _ = self.requests.send(Request::Suggestion {
            plugin_id: plugin_id.into(),
            call,
        });
    }

    /// Asks the plugin what the tests of the project at `root` are, a root of the kind
    /// `project`, which its manifest's `contributes.tests` names. The answer arrives, now
    /// or later and as often as the plugin likes, as [`PluginEvent::TestItemsSet`]; a
    /// failure of this call or of those below as [`PluginEvent::TestCallFailed`]. While
    /// the plugin is busy, only the last question about a root is put to it.
    pub fn discover_tests(&self, plugin_id: &str, root: PathBuf, project: String) {
        self.tests(plugin_id, TestsCall::Discover { root, project });
    }

    /// Asks the plugin to run tests of a root it was asked about, as the run `run`, an id
    /// of the caller's that it does not use again for that plugin: `tests` are ids the
    /// plugin gave, each standing for everything under it, or none for every test. How
    /// it goes arrives as [`PluginEvent::TestReported`] and [`PluginEvent::TestOutput`],
    /// and its end, always, as [`PluginEvent::TestRunFinished`].
    pub fn run_tests(&self, plugin_id: &str, run: RunId, root: PathBuf, tests: Vec<String>) {
        self.tests(plugin_id, TestsCall::Run { run, root, tests });
    }

    /// Asks the plugin to run tests with coverage, as the run `run`: as
    /// [`PluginRuntime::run_tests`], and the lines that were run arrive as
    /// [`PluginEvent::TestCoverage`], before its end.
    pub fn cover_tests(&self, plugin_id: &str, run: RunId, root: PathBuf, tests: Vec<String>) {
        self.tests(plugin_id, TestsCall::Cover { run, root, tests });
    }

    /// Asks the plugin to have one test of a root debugged, as the run `run`: as
    /// [`PluginRuntime::run_tests`], and what to debug arrives, once at most, as
    /// [`PluginEvent::TestDebug`].
    pub fn debug_test(&self, plugin_id: &str, run: RunId, root: PathBuf, test: String) {
        self.tests(plugin_id, TestsCall::Debug { run, root, test });
    }

    /// Tells the plugin that a run is no longer wanted: its end still arrives.
    pub fn cancel_test_run(&self, plugin_id: &str, run: RunId) {
        self.tests(plugin_id, TestsCall::Cancel(run));
    }

    fn tests(&self, plugin_id: &str, call: TestsCall) {
        let plugin_id = plugin_id.into();
        let _ = self.requests.send(Request::Tests { plugin_id, call });
    }

    /// Asks the plugin, a provider of source control, to look after the repository in the
    /// folder `root`, which holds `marker`, one of the names of its manifest's
    /// `contributes.scm`, as `repository`: an id of the caller's that it does not use again
    /// for that plugin. What the plugin says of it arrives, now or later and as often as it
    /// likes, as [`PluginEvent::RepositorySet`] and [`PluginEvent::RepositoryChangesSet`],
    /// until [`PluginRuntime::close_repository`]; a failure as
    /// [`PluginEvent::RepositoryCallFailed`].
    pub fn open_repository(
        &self,
        plugin_id: &str,
        repository: RepositoryId,
        root: PathBuf,
        marker: String,
    ) {
        let _ = self.requests.send(Request::OpenRepository {
            plugin_id: plugin_id.into(),
            repository,
            root,
            marker,
        });
    }

    /// Tells the plugin that something may have changed in a repository that is open, as
    /// [`Plugin::repository_changed`]. A plugin that is not running is not told.
    pub fn repository_changed(
        &self,
        plugin_id: &str,
        repository: RepositoryId,
        changes: RepositoryChanges,
    ) {
        let _ = self.requests.send(Request::RepositoryChanged {
            plugin_id: plugin_id.into(),
            repository,
            changes,
        });
    }

    /// Tells the plugin what the user did with a set of changes, as
    /// [`Plugin::change_set_event`]. A plugin that is not running is not told.
    pub fn change_set_event(
        &self,
        plugin_id: &str,
        repository: RepositoryId,
        set: String,
        event: SetEvent,
    ) {
        let _ = self.requests.send(Request::ChangeSetEvent {
            plugin_id: plugin_id.into(),
            repository,
            set,
            event,
        });
    }

    /// Asks the plugin to do one of its actions in a repository, as
    /// [`Plugin::run_repository_action`]. Its end is always told, once, as
    /// [`PluginEvent::RepositoryActionFinished`], unless the plugin is unloaded meanwhile.
    pub fn run_repository_action(
        &self,
        plugin_id: &str,
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        targets: Vec<ActionTarget>,
        message: Option<String>,
    ) {
        let _ = self.requests.send(Request::RunRepositoryAction {
            plugin_id: plugin_id.into(),
            run,
            repository,
            action,
            targets,
            message,
        });
    }

    /// Asks the plugin to do one of its actions to something of a history, as
    /// [`Plugin::run_history_action`]. Its end is told as that of the others.
    pub fn run_history_action(
        &self,
        plugin_id: &str,
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        target: HistoryTarget,
        file: Option<String>,
    ) {
        let _ = self.requests.send(Request::RunHistoryAction {
            plugin_id: plugin_id.into(),
            run,
            repository,
            action,
            target,
            file,
        });
    }

    /// Asks the plugin what a file is in one of its versions, as
    /// [`Plugin::read_file_version`]. The answer is always told, once, as
    /// [`PluginEvent::FileVersionRead`], unless the plugin is unloaded meanwhile.
    pub fn read_file_version(
        &self,
        plugin_id: &str,
        request: VersionRequest,
        repository: RepositoryId,
        version: String,
        path: String,
    ) {
        let _ = self.requests.send(Request::ReadFileVersion {
            plugin_id: plugin_id.into(),
            request,
            repository,
            version,
            path,
        });
    }

    /// Asks the plugin for a page of a history, as [`Plugin::read_history`]. The answer is
    /// always told, once, as [`PluginEvent::HistoryRead`], unless the plugin is unloaded
    /// meanwhile.
    pub fn read_history(
        &self,
        plugin_id: &str,
        request: HistoryRequest,
        repository: RepositoryId,
        query: HistoryQuery,
        after: Option<String>,
        count: u32,
    ) {
        let _ = self.requests.send(Request::ReadHistory {
            plugin_id: plugin_id.into(),
            request,
            repository,
            query,
            after,
            count,
        });
    }

    /// Asks the plugin for the names of a repository, as [`Plugin::read_names`]. The answer is
    /// always told, once, as [`PluginEvent::NamesRead`], unless the plugin is unloaded
    /// meanwhile.
    pub fn read_names(&self, plugin_id: &str, request: NamesRequest, repository: RepositoryId) {
        let _ = self.requests.send(Request::ReadNames {
            plugin_id: plugin_id.into(),
            request,
            repository,
        });
    }

    /// Tells the plugin that a repository is not open any more: nothing it says of it
    /// arrives after that. A plugin that is not running is not told.
    pub fn close_repository(&self, plugin_id: &str, repository: RepositoryId) {
        let _ = self.requests.send(Request::CloseRepository {
            plugin_id: plugin_id.into(),
            repository,
        });
    }

    /// Says where the project at `root` is, as [`Plugin::set_root_elsewhere`]: before the
    /// plugin is asked about it, every time, since requests are served in order.
    pub fn set_root_elsewhere(
        &self,
        plugin_id: &str,
        root: PathBuf,
        there: Option<Arc<dyn FolderElsewhere>>,
    ) {
        let _ = self.requests.send(Request::RootElsewhere {
            plugin_id: plugin_id.into(),
            root,
            there,
        });
    }

    /// Asks the plugin what can be run in the project at `root`, a root of the kind
    /// `project`, which its manifest's `contributes.run` names. The answer arrives, now or
    /// later and as often as the plugin likes, as [`PluginEvent::RunConfigurationsSet`]; a
    /// failure as [`PluginEvent::RunDiscoveryFailed`]. While the plugin is busy, only the
    /// last question about a root is put to it.
    pub fn discover_run_configurations(&self, plugin_id: &str, root: PathBuf, project: String) {
        let _ = self.requests.send(Request::DiscoverRun {
            plugin_id: plugin_id.into(),
            root,
            project,
        });
    }

    /// Asks the plugin to record the program of a run configuration, as
    /// [`Plugin::start_profile`]. What comes of it arrives, always and once, as
    /// [`PluginEvent::ProfileFinished`].
    pub fn start_profile(
        &self,
        plugin_id: &str,
        profile: ProfileId,
        profiler: String,
        measure: Measure,
        root: PathBuf,
        configuration: RunConfiguration,
    ) {
        let _ = self.requests.send(Request::StartProfile {
            plugin_id: plugin_id.into(),
            profile,
            profiler,
            measure,
            root,
            configuration: Box::new(configuration),
        });
    }

    /// Tells the plugin that no more is to be recorded of a profile: its end still arrives.
    pub fn stop_profile(&self, plugin_id: &str, profile: ProfileId) {
        let _ = self.requests.send(Request::StopProfile {
            plugin_id: plugin_id.into(),
            profile,
        });
    }

    /// Gives the plugin the values of its settings, as [`Plugin::set_settings`]: it is told
    /// which changed. A failure arrives as [`PluginEvent::SettingsChangeFailed`]; a plugin
    /// that is not running is not told.
    pub fn set_settings(&self, plugin_id: &str, settings: PluginSettings) {
        let _ = self.requests.send(Request::SetSettings {
            plugin_id: plugin_id.into(),
            settings,
        });
    }

    /// Tells the plugin that the project at `root`, of the kind `project`, is not open in any
    /// window any more. The plugin is only called if it was asked about that project, and
    /// once until it is asked again. A failure arrives as
    /// [`PluginEvent::ProjectCloseFailed`]; a plugin that is not running is not told.
    pub fn close_project(&self, plugin_id: &str, root: PathBuf, project: String) {
        let _ = self.requests.send(Request::CloseProject {
            plugin_id: plugin_id.into(),
            root,
            project,
        });
    }

    /// Asks the plugin to open again a view tab from the state it gave it in an earlier
    /// run, as [`PluginEvent::TabStateSet`]. The answer arrives as
    /// [`PluginEvent::TabRestored`] with this `id`, which is the caller's to choose.
    pub fn restore_tab(&self, plugin_id: &str, id: u64, state: String) {
        let _ = self.requests.send(Request::RestoreTab {
            plugin_id: plugin_id.into(),
            id,
            state,
        });
    }

    /// Tells the plugin that one of its notifications is gone: `action` is the index of the
    /// button the user clicked, `None` if it was closed without one. A failure arrives as
    /// [`PluginEvent::NotificationFailed`].
    pub fn close_notification(&self, plugin_id: &str, id: NotificationId, action: Option<u32>) {
        let _ = self.requests.send(Request::CloseNotification {
            plugin_id: plugin_id.into(),
            id,
            action,
        });
    }

    /// Tells the plugin what the user typed so far for a question of its own. A failure
    /// arrives as [`PluginEvent::QuestionFailed`].
    pub fn send_question_text(&self, plugin_id: &str, id: QuestionId, text: String) {
        let _ = self.requests.send(Request::QuestionText {
            plugin_id: plugin_id.into(),
            id,
            text,
        });
    }

    /// Tells the plugin how a question of its own ended. A failure arrives as
    /// [`PluginEvent::QuestionFailed`].
    pub fn answer_question(&self, plugin_id: &str, id: QuestionId, answer: Answer) {
        let _ = self.requests.send(Request::AnswerQuestion {
            plugin_id: plugin_id.into(),
            id,
            answer,
        });
    }

    /// Tells the plugin that one of its editors is closed. Nothing is reported, also if the
    /// plugin is no longer running or fails on it: there is no tab left to say it in.
    pub fn close_editor(&self, plugin_id: &str, instance: EditorInstanceId) {
        let _ = self.requests.send(Request::CloseEditor {
            plugin_id: plugin_id.into(),
            instance,
        });
    }
}

/// A plugin on the plugin thread.
struct Running {
    plugin: Plugin,
    folder: PathBuf,
    /// Different for every plugin loaded, also for the same folder loaded again: what the
    /// processes of an unloaded plugin still report must not reach the one that replaced it.
    instance: u64,
}

/// The state of the plugin thread.
struct Plugins {
    host: PluginHost,
    /// By plugin id. A plugin that failed stays here, refusing calls, until it is unloaded.
    running: HashMap<String, Running>,
    /// How many plugins have been loaded so far.
    loaded: u64,
    emit: Emit,
    requests: mpsc::Sender<Request>,
}

impl Plugins {
    /// How long to wait for a request before calling [`Self::wake`]; `None` for as long as it
    /// takes.
    fn time_to_wake(&self) -> Option<Duration> {
        let running = self.running.values();
        running.filter_map(|it| it.plugin.time_to_wake()).min()
    }

    /// Calls one of the plugins that asked for it and whose time has passed. Only one: after the
    /// computer slept there may be many, and what the user asks goes before the rest.
    fn wake(&mut self) {
        for (plugin_id, running) in &mut self.running {
            match running.plugin.wake() {
                Ok(false) => {}
                Ok(true) => return,
                Err(error) => {
                    return (self.emit)(PluginEvent::WakeFailed {
                        plugin_id: plugin_id.clone(),
                        error: error.to_string(),
                    });
                }
            }
        }
    }

    /// Reads the plugin of a folder and compiles it, without running it.
    fn load(&mut self, folder: &Path) -> Result<(Plugin, u64), PluginError> {
        self.loaded += 1;
        let forward = Forward {
            emit: self.emit.clone(),
            requests: self.requests.clone(),
            instance: self.loaded,
        };
        let plugin = self.host.load(folder, Box::new(forward))?;
        Ok((plugin, self.loaded))
    }

    /// Activates a loaded plugin unless `refusal` says why not, and reports how it went.
    fn activate(&mut self, folder: PathBuf, loaded: (Plugin, u64), refusal: Option<String>) {
        let (mut plugin, instance) = loaded;
        let result = match refusal {
            None => plugin.activate().map_err(|error| error.to_string()),
            Some(refusal) => Err(refusal),
        };
        match result {
            Ok(()) => {
                let manifest = plugin.manifest().clone();
                let icon = plugin.icon().cloned();
                let language_icons = plugin.language_icons().to_vec();
                let agent_icons = plugin.agent_icons().to_vec();
                let running = Running {
                    plugin,
                    folder: folder.clone(),
                    instance,
                };
                self.running.insert(manifest.id.clone(), running);
                if !language_icons.is_empty() {
                    (self.emit)(PluginEvent::LanguageIcons {
                        plugin_id: manifest.id.clone(),
                        icons: language_icons,
                    });
                }
                if !agent_icons.is_empty() {
                    (self.emit)(PluginEvent::AgentIcons {
                        plugin_id: manifest.id.clone(),
                        icons: agent_icons,
                    });
                }
                let manifest = Box::new(manifest);
                (self.emit)(PluginEvent::Activated {
                    manifest,
                    folder,
                    icon,
                });
            }
            Err(error) => (self.emit)(PluginEvent::Problem { folder, error }),
        }
    }

    /// Loads every plugin of the folder, then activates those whose id is theirs alone.
    fn activate_all(&mut self, plugins_dir: &Path) {
        let mut loaded = Vec::new();
        for folder in discover(plugins_dir) {
            match self.load(&folder) {
                Ok(plugin) => loaded.push((folder, plugin)),
                Err(error) => (self.emit)(PluginEvent::Problem {
                    folder,
                    error: error.to_string(),
                }),
            }
        }

        let mut folders_by_id: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for (folder, (plugin, _)) in &loaded {
            let folders = folders_by_id.entry(plugin.manifest().id.clone());
            folders.or_default().push(folder.clone());
        }

        for (folder, plugin) in loaded {
            let id = &plugin.0.manifest().id;
            let others: Vec<String> = folders_by_id[id]
                .iter()
                .filter(|other| **other != folder)
                .map(|other| other.display().to_string())
                .collect();
            // Neither is run: which one the user meant cannot be known.
            let refusal = (!others.is_empty()).then(|| {
                format!(
                    "the plugin id {id} is used by more than one installed plugin: {} and {}",
                    folder.display(),
                    others.join(", ")
                )
            });
            self.activate(folder, plugin, refusal);
        }
    }

    /// Loads and activates one more plugin, unless its id is already running.
    fn load_one(&mut self, folder: PathBuf) {
        match self.load(&folder) {
            Ok(plugin) => {
                let id = &plugin.0.manifest().id;
                let refusal = self.running.get(id).map(|running| {
                    format!(
                        "the plugin id {id} is already used by the plugin running from {}",
                        running.folder.display()
                    )
                });
                self.activate(folder, plugin, refusal);
            }
            Err(error) => (self.emit)(PluginEvent::Problem {
                folder,
                error: error.to_string(),
            }),
        }
    }

    /// Calls the plugin `plugin_id`, or says it is not running. Errors become messages.
    fn call<T>(
        &mut self,
        plugin_id: &str,
        call: impl FnOnce(&mut Plugin) -> Result<T, PluginError>,
    ) -> Result<T, String> {
        match self.running.get_mut(plugin_id) {
            Some(running) => call(&mut running.plugin).map_err(|error| error.to_string()),
            None => Err(format!("the plugin {plugin_id} is not running")),
        }
    }

    fn serve(&mut self, request: Request) {
        match request {
            Request::Load { folder } => self.load_one(folder),
            Request::Unload { plugin_id } => {
                // Dropping the plugin kills its processes.
                if self.running.remove(&plugin_id).is_some() {
                    (self.emit)(PluginEvent::Unloaded { plugin_id });
                }
            }
            Request::RenderView { plugin_id, view_id } => {
                let result = self.call(&plugin_id, |plugin| plugin.render_view(&view_id));
                (self.emit)(PluginEvent::ViewRendered {
                    plugin_id,
                    view_id,
                    result,
                });
            }
            Request::SendEvent {
                plugin_id,
                view_id,
                event,
            } => {
                let result = self.call(&plugin_id, |plugin| plugin.handle_event(&view_id, &event));
                if let Err(error) = result {
                    (self.emit)(PluginEvent::ViewEventFailed {
                        plugin_id,
                        view_id,
                        error,
                    });
                }
            }
            Request::OpenEditor {
                plugin_id,
                editor_id,
                instance,
                path,
                there,
            } => {
                let result = self.call(&plugin_id, |plugin| {
                    plugin.open_editor_there(&editor_id, instance, &path, there)
                });
                (self.emit)(PluginEvent::EditorOpened {
                    plugin_id,
                    instance,
                    result,
                });
            }
            Request::SendEditorEvent {
                plugin_id,
                instance,
                event,
            } => {
                let result = self.call(&plugin_id, |plugin| plugin.editor_event(instance, &event));
                if let Err(error) = result {
                    (self.emit)(PluginEvent::EditorEventFailed {
                        plugin_id,
                        instance,
                        error,
                    });
                }
            }
            Request::SendEditorText {
                plugin_id,
                instance,
                version,
                text,
            } => {
                let result = self.call(&plugin_id, |plugin| {
                    plugin.editor_text(instance, version, &text)
                });
                if let Err(error) = result {
                    (self.emit)(PluginEvent::EditorEventFailed {
                        plugin_id,
                        instance,
                        error,
                    });
                }
            }
            Request::Document {
                plugin_id,
                document,
                call,
            } => {
                let closing = matches!(call, DocumentCall::Closed);
                let result = self.call(&plugin_id, |plugin| match &call {
                    DocumentCall::Opened { path, language } => {
                        plugin.document_opened(document, path, language.as_deref())
                    }
                    DocumentCall::Text { version, text } => {
                        plugin.document_text(document, *version, text)
                    }
                    DocumentCall::Visible(first, last) => {
                        plugin.document_visible(document, *first, *last)
                    }
                    DocumentCall::Action(action) => plugin.document_action(document, action),
                    DocumentCall::Closed => plugin.document_closed(document),
                });
                if let (Err(error), false) = (result, closing) {
                    (self.emit)(PluginEvent::DocumentEventFailed {
                        plugin_id,
                        document,
                        error,
                    });
                }
            }
            Request::Suggestion { plugin_id, call } => {
                // One that failed, or is gone, is asked at every pause: that is no news.
                let running = self.running.get_mut(&plugin_id);
                let Some(running) = running.filter(|it| !it.plugin.is_failed()) else {
                    return;
                };
                let plugin = &mut running.plugin;
                let result = match call {
                    SuggestionCall::Ask(request) => plugin.suggest(&request),
                    SuggestionCall::Cancel(request) => plugin.cancel_suggestion(request),
                    SuggestionCall::Outcome(request, outcome) => {
                        plugin.suggestion_outcome(request, outcome)
                    }
                    SuggestionCall::FileClosed(file) => plugin.suggestion_file_closed(file),
                };
                if let Err(error) = result {
                    let error = error.to_string();
                    (self.emit)(PluginEvent::SuggestionCallFailed { plugin_id, error });
                }
            }
            Request::Tests { plugin_id, call } => {
                let result = self.call(&plugin_id, |plugin| match &call {
                    TestsCall::Discover { root, project } => plugin.discover_tests(root, project),
                    TestsCall::Run { run, root, tests } => plugin.run_tests(*run, root, tests),
                    TestsCall::Cover { run, root, tests } => plugin.cover_tests(*run, root, tests),
                    TestsCall::Debug { run, root, test } => plugin.debug_test(*run, root, test),
                    TestsCall::Cancel(run) => plugin.cancel_test_run(*run),
                });
                if let Err(error) = result {
                    let run = match call {
                        TestsCall::Discover { .. } => None,
                        TestsCall::Run { run, .. }
                        | TestsCall::Cover { run, .. }
                        | TestsCall::Debug { run, .. }
                        | TestsCall::Cancel(run) => Some(run),
                    };
                    (self.emit)(PluginEvent::TestCallFailed {
                        plugin_id: plugin_id.clone(),
                        run,
                        error,
                    });
                    // A run that was not started, or cannot be stopped, is over.
                    if let Some(run) = run {
                        (self.emit)(PluginEvent::TestRunFinished { plugin_id, run });
                    }
                }
            }
            Request::RootElsewhere {
                plugin_id,
                root,
                there,
            } => {
                if let Some(running) = self.running.get_mut(&plugin_id) {
                    running.plugin.set_root_elsewhere(&root, there);
                }
            }
            Request::StartProfile {
                plugin_id,
                profile,
                profiler,
                measure,
                root,
                configuration,
            } => {
                let asked = |plugin: &mut Plugin| {
                    plugin.start_profile(profile, &profiler, measure, &root, *configuration);
                    Ok(())
                };
                if let Err(error) = self.call(&plugin_id, asked) {
                    (self.emit)(PluginEvent::ProfileFinished {
                        plugin_id,
                        profile,
                        result: Err(error),
                    });
                }
            }
            Request::StopProfile { plugin_id, profile } => {
                if let Some(running) = self.running.get_mut(&plugin_id) {
                    running.plugin.stop_profile(profile);
                }
            }
            Request::DiscoverRun {
                plugin_id,
                root,
                project,
            } => {
                let asked =
                    |plugin: &mut Plugin| plugin.discover_run_configurations(&root, &project);
                if let Err(error) = self.call(&plugin_id, asked) {
                    (self.emit)(PluginEvent::RunDiscoveryFailed {
                        plugin_id,
                        root,
                        error,
                    });
                }
            }
            Request::OpenRepository {
                plugin_id,
                repository,
                root,
                marker,
            } => {
                let asked =
                    |plugin: &mut Plugin| plugin.open_repository(repository, &root, &marker);
                if let Err(error) = self.call(&plugin_id, asked) {
                    (self.emit)(PluginEvent::RepositoryCallFailed {
                        plugin_id,
                        repository,
                        error,
                    });
                }
            }
            Request::RepositoryChanged {
                plugin_id,
                repository,
                changes,
            } => {
                if !self.running.contains_key(&plugin_id) {
                    return;
                }
                let told = |plugin: &mut Plugin| plugin.repository_changed(repository, changes);
                if let Err(error) = self.call(&plugin_id, told) {
                    (self.emit)(PluginEvent::RepositoryCallFailed {
                        plugin_id,
                        repository,
                        error,
                    });
                }
            }
            Request::ChangeSetEvent {
                plugin_id,
                repository,
                set,
                event,
            } => {
                if !self.running.contains_key(&plugin_id) {
                    return;
                }
                let told = |plugin: &mut Plugin| plugin.change_set_event(repository, &set, &event);
                if let Err(error) = self.call(&plugin_id, told) {
                    (self.emit)(PluginEvent::RepositoryCallFailed {
                        plugin_id,
                        repository,
                        error,
                    });
                }
            }
            Request::RunRepositoryAction {
                plugin_id,
                run,
                repository,
                action,
                targets,
                message,
            } => {
                let asked = |plugin: &mut Plugin| {
                    let message = message.as_deref();
                    plugin.run_repository_action(run, repository, &action, &targets, message);
                    Ok(())
                };
                if let Err(error) = self.call(&plugin_id, asked) {
                    (self.emit)(PluginEvent::RepositoryActionFinished {
                        plugin_id,
                        run,
                        error: Some(error),
                    });
                }
            }
            Request::RunHistoryAction {
                plugin_id,
                run,
                repository,
                action,
                target,
                file,
            } => {
                let asked = |plugin: &mut Plugin| {
                    let file = file.as_deref();
                    plugin.run_history_action(run, repository, &action, &target, file);
                    Ok(())
                };
                if let Err(error) = self.call(&plugin_id, asked) {
                    (self.emit)(PluginEvent::RepositoryActionFinished {
                        plugin_id,
                        run,
                        error: Some(error),
                    });
                }
            }
            Request::ReadFileVersion {
                plugin_id,
                request,
                repository,
                version,
                path,
            } => {
                let asked = |plugin: &mut Plugin| {
                    plugin.read_file_version(request, repository, &version, &path);
                    Ok(())
                };
                if let Err(error) = self.call(&plugin_id, asked) {
                    (self.emit)(PluginEvent::FileVersionRead {
                        plugin_id,
                        request,
                        content: Err(error),
                    });
                }
            }
            Request::ReadNames {
                plugin_id,
                request,
                repository,
            } => {
                let asked = |plugin: &mut Plugin| {
                    plugin.read_names(request, repository);
                    Ok(())
                };
                if let Err(error) = self.call(&plugin_id, asked) {
                    (self.emit)(PluginEvent::NamesRead {
                        plugin_id,
                        request,
                        names: Err(error),
                    });
                }
            }
            Request::ReadHistory {
                plugin_id,
                request,
                repository,
                query,
                after,
                count,
            } => {
                let asked = |plugin: &mut Plugin| {
                    plugin.read_history(request, repository, &query, after.as_deref(), count);
                    Ok(())
                };
                if let Err(error) = self.call(&plugin_id, asked) {
                    (self.emit)(PluginEvent::HistoryRead {
                        plugin_id,
                        request,
                        page: Err(error),
                    });
                }
            }
            Request::CloseRepository {
                plugin_id,
                repository,
            } => {
                if !self.running.contains_key(&plugin_id) {
                    return;
                }
                let told = |plugin: &mut Plugin| plugin.close_repository(repository);
                if let Err(error) = self.call(&plugin_id, told) {
                    (self.emit)(PluginEvent::RepositoryCallFailed {
                        plugin_id,
                        repository,
                        error,
                    });
                }
            }
            Request::SetSettings {
                plugin_id,
                settings,
            } => {
                if !self.running.contains_key(&plugin_id) {
                    return;
                }
                let set = |plugin: &mut Plugin| plugin.set_settings(settings);
                if let Err(error) = self.call(&plugin_id, set) {
                    (self.emit)(PluginEvent::SettingsChangeFailed { plugin_id, error });
                }
            }
            Request::CloseProject {
                plugin_id,
                root,
                project,
            } => {
                if !self.running.contains_key(&plugin_id) {
                    return;
                }
                let told = |plugin: &mut Plugin| plugin.project_closed(&root, &project);
                if let Err(error) = self.call(&plugin_id, told) {
                    (self.emit)(PluginEvent::ProjectCloseFailed {
                        plugin_id,
                        root,
                        error,
                    });
                }
            }
            Request::AskEditor {
                plugin_id,
                instance,
                id,
                request,
            } => {
                let result = self
                    .call(&plugin_id, |plugin| {
                        plugin.editor_request(instance, request)
                    })
                    .and_then(|answer| answer);
                (self.emit)(PluginEvent::EditorRequestAnswered {
                    plugin_id,
                    instance,
                    id,
                    result,
                });
            }
            Request::RestoreTab {
                plugin_id,
                id,
                state,
            } => {
                let result = self
                    .call(&plugin_id, |plugin| plugin.restore_tab(&state))
                    .and_then(|answer| answer);
                (self.emit)(PluginEvent::TabRestored {
                    plugin_id,
                    id,
                    result,
                });
            }
            Request::MoveEditor {
                plugin_id,
                instance,
                path,
            } => {
                let result = self.call(&plugin_id, |plugin| plugin.editor_moved(instance, &path));
                if let Err(error) = result {
                    (self.emit)(PluginEvent::EditorEventFailed {
                        plugin_id,
                        instance,
                        error,
                    });
                }
            }
            Request::CloseEditor {
                plugin_id,
                instance,
            } => {
                let _ = self.call(&plugin_id, |plugin| plugin.close_editor(instance));
            }
            Request::QuestionText {
                plugin_id,
                id,
                text,
            } => {
                let result = self.call(&plugin_id, |plugin| plugin.question_text(id, &text));
                if let Err(error) = result {
                    (self.emit)(PluginEvent::QuestionFailed { plugin_id, error });
                }
            }
            Request::AnswerQuestion {
                plugin_id,
                id,
                answer,
            } => {
                let result = self.call(&plugin_id, |plugin| plugin.question_answered(id, &answer));
                if let Err(error) = result {
                    (self.emit)(PluginEvent::QuestionFailed { plugin_id, error });
                }
            }
            Request::CloseNotification {
                plugin_id,
                id,
                action,
            } => {
                let result = self.call(&plugin_id, |plugin| plugin.notification_closed(id, action));
                if let Err(error) = result {
                    (self.emit)(PluginEvent::NotificationFailed { plugin_id, error });
                }
            }
            Request::Sidecar {
                plugin_id,
                instance,
                event,
            } => {
                // What the sidecars of an unloaded plugin report is of no use to the one
                // loaded in its place.
                let running = self.running.get_mut(&plugin_id);
                let Some(running) = running.filter(|running| running.instance == instance) else {
                    return;
                };
                // For whoever shows it, also when the plugin itself can no longer take it.
                let of = plugin_id.clone();
                (self.emit)(match &event {
                    SidecarEvent::Output { id, stream, bytes } => PluginEvent::ProcessOutput {
                        plugin_id: of,
                        process: *id,
                        stream: *stream,
                        bytes: bytes.clone(),
                    },
                    SidecarEvent::Exited { id, code } => PluginEvent::ProcessExited {
                        plugin_id: of,
                        process: *id,
                        code: *code,
                    },
                });
                // A plugin that failed has had its sidecars killed; what they still report is
                // of no use to it.
                let plugin = &mut running.plugin;
                if plugin.is_failed() {
                    return;
                }
                let delivered = match event {
                    SidecarEvent::Output { id, stream, bytes } => {
                        plugin.process_output(id, stream, &bytes)
                    }
                    SidecarEvent::Exited { id, code } => plugin.process_exited(id, code),
                };
                if let Err(error) = delivered {
                    let error = error.to_string();
                    (self.emit)(PluginEvent::ProcessEventFailed { plugin_id, error });
                }
            }
            // Taken by the thread's loop.
            Request::Stop => {}
            Request::RunServerCommand {
                plugin_id,
                token,
                given: [server, root, command, arguments],
            } => {
                let result = self.call(&plugin_id, |plugin| {
                    plugin.run_server_command(&server, &root, &command, &arguments)
                });
                (self.emit)(PluginEvent::ServerCommandFinished {
                    plugin_id,
                    token,
                    result,
                });
            }
            Request::OpenFolders { plugin_id, folders } => {
                if let Some(running) = self.running.get_mut(&plugin_id) {
                    running.plugin.set_open_folders(folders);
                }
            }
            Request::RunCommand {
                plugin_id,
                command_id,
            } => {
                let result = self.call(&plugin_id, |plugin| plugin.run_command(&command_id));
                (self.emit)(PluginEvent::CommandFinished {
                    plugin_id,
                    command_id,
                    result,
                });
            }
        }
    }
}
