//! The guest side: what a plugin crate uses to implement the `plugin` world of `wit/`.
//!
//! A plugin is a `cdylib` crate built for `wasm32-wasip2`. It implements [`Plugin`] on a type
//! and exports it once with [`export_plugin!`](crate::export_plugin):
//!
//! ```ignore
//! use xm_plugin_api::guest::{self, MessageLevel, Plugin};
//!
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn run_command(id: String) -> Result<(), String> {
//!         guest::show_message(MessageLevel::Info, &format!("ran {id}"));
//!         Ok(())
//!     }
//! }
//!
//! xm_plugin_api::export_plugin!(Hello);
//! ```

// Generated code: not ours to lint, and its exports need `unsafe`.
#[doc(hidden)]
#[allow(unsafe_code, clippy::all)]
pub mod bindings {
    wit_bindgen::generate!({
        world: "plugin",
        path: "wit",
        pub_export_macro: true,
        export_macro_name: "export_plugin",
        default_bindings_module: "xm_plugin_api::guest::bindings",
    });
}

use decorations::DocumentId;
use editor::{InstanceId, Request};
use language_servers::CommandOutcome;
use process::{OutputStream, ProcessId};
use profiling::{ProfileId, ProfileRequest};
use questions::{Answer, QuestionId};
use scm::{
    ActionRun, ActionTarget, HistoryQuery, HistoryRequest, HistoryTarget, NamesRequest,
    RepositoryChanges, RepositoryId, SetEvent, VersionRequest,
};
use suggestions::{FileId, SuggestionOutcome, SuggestionRequest};
use tests::RunId;
use view::{Event, Node, NodeKind, Tree};

/// The functions the IDE gives to every plugin: the `host` interface.
pub use bindings::xmide::plugin::host::{
    FolderWindow, LogLevel, MessageLevel, NotificationId, SettingValue, WakeId, cancel_wake,
    close_progress, get_setting, log, open_folder, open_folders, set_setting, set_view_badge,
    show_message, show_notification, show_progress, update_progress, update_view, wake_after,
    write_output,
};

/// What a plugin implements: the exports of the `plugin` world (decision-62).
///
/// Every method has a default, for a plugin that does not use it: it does nothing, or says so
/// if it has to answer. The IDE only calls what the manifest declares: the methods of views
/// for a plugin with a view, those of tests for one with `contributes.tests`. So a method left
/// out by mistake is seen as a view that is empty, or a project without tests.
///
/// What each is called with and when, in full, is in `wit/plugin.wit`.
#[allow(unused_variables)] // The names are for whoever implements them.
pub trait Plugin {
    /// Called once, after the component is loaded.
    fn activate() {}

    /// Runs a command of the manifest. An error is a message for the user.
    ///
    /// By default no command is known.
    fn run_command(id: String) -> Result<(), String> {
        Err(format!("unknown command: {id}"))
    }

    /// Runs a command of one of the plugin's language servers that the manifest says the
    /// plugin runs, for a code lens or a code action the user chose: the answer is what
    /// the IDE does next. An error is a message for the user.
    ///
    /// By default no command is known.
    fn run_server_command(
        server: String,
        root: String,
        command: String,
        arguments: String,
    ) -> Result<CommandOutcome, String> {
        let _ = (root, arguments);
        Err(format!("unknown command of {server}: {command}"))
    }

    /// The tree of a view of the manifest, each time the IDE starts showing it.
    fn render_view(view_id: String) -> Tree {
        empty_tree()
    }

    /// What the user did in a view.
    fn handle_event(view_id: String, event: Event) {}

    /// The tree of a custom editor of the manifest, opened for the file at `path` in a tab. The
    /// tab is `instance` from now on.
    fn open_editor(editor_id: String, instance: InstanceId, path: String) -> Tree {
        empty_tree()
    }

    /// What the user did in an open editor, or in a view tab.
    fn handle_editor_event(instance: InstanceId, event: Event) {}

    /// The text of the file of an editor declared with `text = true`, when it opens and after
    /// each change.
    fn handle_editor_text(instance: InstanceId, version: u64, text: String) {}

    /// Save, undo, redo or reload, asked of an editor that keeps the data of its file itself. An
    /// error is a message for the user.
    ///
    /// By default nothing is done and nothing is wrong, which is right for an editor that only
    /// shows its file. One that calls [`set_modified`](editor::set_modified) must implement it:
    /// the IDE takes the file as saved.
    fn handle_editor_request(instance: InstanceId, request: Request) -> Result<(), String> {
        Ok(())
    }

    /// The file of an open editor was renamed or moved.
    fn handle_editor_moved(instance: InstanceId, path: String) {}

    /// The tree of a view tab that was open the last time, from the state it was given with
    /// [`set_state`](tab::set_state). With an error it does not come back, as by default.
    fn restore_tab(instance: InstanceId, state: String) -> Result<Tree, String> {
        Err("the plugin has no tabs to restore".into())
    }

    /// The tab of an editor, or a view tab, was closed.
    fn close_editor(instance: InstanceId) {}

    /// A file the plugin decorates is open in the text editor.
    fn handle_document_opened(document: DocumentId, path: String, language: Option<String>) {}

    /// The text of such a file, after it is opened and after each change.
    fn handle_document_text(document: DocumentId, version: u64, text: String) {}

    /// The lines of such a file that are on screen.
    fn handle_document_visible(document: DocumentId, first_line: u32, last_line: u32) {}

    /// A decoration with an action was clicked.
    fn handle_document_action(document: DocumentId, action: String) {}

    /// A file the plugin decorates is not open any more.
    fn handle_document_closed(document: DocumentId) {}

    /// What to write next at the cursor of a text the user is writing. It is said with
    /// [`give`](suggestions::give), now or later. By default there is nothing to suggest.
    fn suggest(request: SuggestionRequest) {
        suggestions::give(request.id, None);
    }

    /// The answer to such a request is no longer wanted.
    fn cancel_suggestion(request: suggestions::RequestId) {}

    /// What became of the suggestion given for a request.
    fn handle_suggestion_outcome(request: suggestions::RequestId, outcome: SuggestionOutcome) {}

    /// The plugin is asked no more about a file: its text can be forgotten.
    fn handle_suggestion_file_closed(file: FileId) {}

    /// Asks for the tests of the project at `root`, of the kind `project`. They are given with
    /// [`set_items`](tests::set_items), now or later.
    fn discover_tests(root: String, project: String) {}

    /// Runs tests, by their ids. Every run has to be finished with [`finish`](tests::finish),
    /// which is all that is done by default.
    fn run_tests(run: RunId, root: String, tests: Vec<String>) {
        tests::finish(run);
    }

    /// Says how a test is debugged, with [`debug`](tests::debug). By default the run is finished
    /// without it.
    fn debug_test(run: RunId, root: String, test: String) {
        tests::finish(run);
    }

    /// The user stopped a run. It still has to be finished.
    fn cancel_test_run(run: RunId) {}

    /// Asks for what can be run in the project at `root`, of the kind `project`. It is given with
    /// [`set_configurations`](run::set_configurations), now or later.
    fn discover_run_configurations(root: String, project: String) {}

    /// Asks for the program of a run configuration to be recorded with one of the plugin's
    /// profilers. What was recorded is said with [`add_frames`](profiling::add_frames) and
    /// [`add_samples`](profiling::add_samples), and every profile has to be ended with
    /// [`finish`](profiling::finish) or [`fail`](profiling::fail), which is all that is done by
    /// default.
    fn start_profile(profile: ProfileId, request: ProfileRequest) {
        profiling::fail(profile, "the plugin records nothing");
    }

    /// The user wants no more recorded: the program is ended, and what there is until then is
    /// said. The profile still has to be ended.
    fn stop_profile(profile: ProfileId) {}

    /// Asks the plugin, a provider of source control, to look after the repository in the
    /// folder `root`, which holds `marker`. What it is and what changed in it are said with
    /// [`set_repository`](scm::set_repository) and [`set_changes`](scm::set_changes), now and
    /// whenever they change.
    fn open_repository(repository: RepositoryId, root: String, marker: String) {}

    /// Something may have changed in a repository: its files, or what the tool keeps of it.
    /// Looking again must change nothing there, or it is told of that too.
    fn repository_changed(repository: RepositoryId, changes: RepositoryChanges) {}

    /// The user chose the action `action` of the manifest in a repository, for these files or
    /// for all of it, with the message that the user wrote if it is done with one.
    /// [`finish_action`](scm::finish_action) says that it has ended, now or later. By default
    /// none can be done.
    fn run_repository_action(
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        targets: Vec<ActionTarget>,
        message: Option<String>,
    ) {
        scm::finish_action(run, Some("the plugin does not do it"));
    }

    /// The user chose one of the actions of the manifest on a commit, on two or on a name that
    /// points at one: it ends as the others do. With `file`, they look at the history of that
    /// one. By default it cannot be done.
    fn run_history_action(
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        target: HistoryTarget,
        file: Option<String>,
    ) {
        scm::finish_action(run, Some("the plugin does not do it"));
    }

    /// The IDE wants to know what the file at `path` is in a version the plugin named.
    /// [`give_file_version`](scm::give_file_version) says it, now or later. By default
    /// it cannot be read.
    fn read_file_version(
        request: VersionRequest,
        repository: RepositoryId,
        version: String,
        path: String,
    ) {
        scm::give_file_version(request, Err("the plugin does not read it"));
    }

    /// The IDE wants `count` commits of the history of a repository: the first ones or, with
    /// `after`, those that follow the page with that as its `next`.
    /// [`give_history`](scm::give_history) gives them, now or later. By default it cannot be
    /// read.
    fn read_history(
        request: HistoryRequest,
        repository: RepositoryId,
        query: HistoryQuery,
        after: Option<String>,
        count: u32,
    ) {
        scm::give_history(request, Err("the plugin does not read it"));
    }

    /// The IDE wants every name that points at a commit of a repository, for the user to choose
    /// from. [`give_names`](scm::give_names) gives them, now or later. By default they cannot
    /// be read.
    fn read_names(request: NamesRequest, repository: RepositoryId) {
        scm::give_names(request, Err("the plugin does not read them"));
    }

    /// The user did something with a set of changes that is shown with
    /// [`show_changes`](scm::show_changes): closed its page, or turned one of its switches, for
    /// which [`update_changes`](scm::update_changes) says what the set is now.
    fn handle_change_set(repository: RepositoryId, set: String, event: SetEvent) {}

    /// A repository is not open any more: what is said of it from now on is dropped.
    fn close_repository(repository: RepositoryId) {}

    /// A project the plugin was asked about, with one of the two above, is not open in any
    /// window any more: what is kept of it can be forgotten.
    fn handle_project_closed(root: String, project: String) {}

    /// Some of the plugin's settings may have another value: read them again with
    /// [`get_setting`].
    fn handle_settings_changed(keys: Vec<String>) {}

    /// A notification shown with [`show_notification`] is gone: `action` is the button the user
    /// chose, if any. Also called, without one, when the user cancels a [`show_progress`].
    fn handle_notification_closed(notification: NotificationId, action: Option<u32>) {}

    /// What is in the field of a question asked with [`questions::ask_text`] changed.
    fn handle_question_text(question: QuestionId, text: String) {}
    /// A question of the plugin was answered, or closed without an answer.
    fn handle_question_answered(question: QuestionId, answer: Answer) {}

    /// The time asked for with [`wake_after`] has passed. For the next one, ask again.
    fn handle_wake(wake: WakeId) {}

    /// What a process the plugin started printed.
    fn handle_process_output(process: ProcessId, output: OutputStream, bytes: Vec<u8>) {}

    /// A process the plugin started ended. Without a code if it was killed.
    fn handle_process_exit(process: ProcessId, exit_code: Option<i32>) {}
}

// Every plugin is what the generated code exports. A method added to the world has to be added
// here and, with its default, to `Plugin`: the plugins there are still compile.
impl<P: Plugin> bindings::Guest for P {
    fn activate() {
        <P as Plugin>::activate()
    }

    fn run_command(id: String) -> Result<(), String> {
        <P as Plugin>::run_command(id)
    }

    fn run_server_command(
        server: String,
        root: String,
        command: String,
        arguments: String,
    ) -> Result<CommandOutcome, String> {
        <P as Plugin>::run_server_command(server, root, command, arguments)
    }

    fn render_view(view_id: String) -> Tree {
        <P as Plugin>::render_view(view_id)
    }

    fn handle_event(view_id: String, event: Event) {
        <P as Plugin>::handle_event(view_id, event)
    }

    fn open_editor(editor_id: String, instance: InstanceId, path: String) -> Tree {
        <P as Plugin>::open_editor(editor_id, instance, path)
    }

    fn handle_editor_event(instance: InstanceId, event: Event) {
        <P as Plugin>::handle_editor_event(instance, event)
    }

    fn handle_editor_text(instance: InstanceId, version: u64, text: String) {
        <P as Plugin>::handle_editor_text(instance, version, text)
    }

    fn handle_editor_request(instance: InstanceId, request: Request) -> Result<(), String> {
        <P as Plugin>::handle_editor_request(instance, request)
    }

    fn handle_editor_moved(instance: InstanceId, path: String) {
        <P as Plugin>::handle_editor_moved(instance, path)
    }

    fn restore_tab(instance: InstanceId, state: String) -> Result<Tree, String> {
        <P as Plugin>::restore_tab(instance, state)
    }

    fn close_editor(instance: InstanceId) {
        <P as Plugin>::close_editor(instance)
    }

    fn handle_document_opened(document: DocumentId, path: String, language: Option<String>) {
        <P as Plugin>::handle_document_opened(document, path, language)
    }

    fn handle_document_text(document: DocumentId, version: u64, text: String) {
        <P as Plugin>::handle_document_text(document, version, text)
    }

    fn handle_document_visible(document: DocumentId, first_line: u32, last_line: u32) {
        <P as Plugin>::handle_document_visible(document, first_line, last_line)
    }

    fn handle_document_action(document: DocumentId, action: String) {
        <P as Plugin>::handle_document_action(document, action)
    }

    fn handle_document_closed(document: DocumentId) {
        <P as Plugin>::handle_document_closed(document)
    }

    fn suggest(request: SuggestionRequest) {
        <P as Plugin>::suggest(request)
    }

    fn cancel_suggestion(request: suggestions::RequestId) {
        <P as Plugin>::cancel_suggestion(request)
    }

    fn handle_suggestion_outcome(request: suggestions::RequestId, outcome: SuggestionOutcome) {
        <P as Plugin>::handle_suggestion_outcome(request, outcome)
    }

    fn handle_suggestion_file_closed(file: FileId) {
        <P as Plugin>::handle_suggestion_file_closed(file)
    }

    fn discover_tests(root: String, project: String) {
        <P as Plugin>::discover_tests(root, project)
    }

    fn run_tests(run: RunId, root: String, tests: Vec<String>) {
        <P as Plugin>::run_tests(run, root, tests)
    }

    fn debug_test(run: RunId, root: String, test: String) {
        <P as Plugin>::debug_test(run, root, test)
    }

    fn cancel_test_run(run: RunId) {
        <P as Plugin>::cancel_test_run(run)
    }

    fn discover_run_configurations(root: String, project: String) {
        <P as Plugin>::discover_run_configurations(root, project)
    }

    fn start_profile(profile: ProfileId, request: ProfileRequest) {
        <P as Plugin>::start_profile(profile, request)
    }

    fn stop_profile(profile: ProfileId) {
        <P as Plugin>::stop_profile(profile)
    }

    fn handle_project_closed(root: String, project: String) {
        <P as Plugin>::handle_project_closed(root, project)
    }

    fn open_repository(repository: RepositoryId, root: String, marker: String) {
        <P as Plugin>::open_repository(repository, root, marker)
    }

    fn repository_changed(repository: RepositoryId, changes: RepositoryChanges) {
        <P as Plugin>::repository_changed(repository, changes)
    }

    fn run_repository_action(
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        targets: Vec<ActionTarget>,
        message: Option<String>,
    ) {
        <P as Plugin>::run_repository_action(run, repository, action, targets, message)
    }

    fn run_history_action(
        run: ActionRun,
        repository: RepositoryId,
        action: String,
        target: HistoryTarget,
        file: Option<String>,
    ) {
        <P as Plugin>::run_history_action(run, repository, action, target, file)
    }

    fn read_file_version(
        request: VersionRequest,
        repository: RepositoryId,
        version: String,
        path: String,
    ) {
        <P as Plugin>::read_file_version(request, repository, version, path)
    }

    fn read_history(
        request: HistoryRequest,
        repository: RepositoryId,
        query: HistoryQuery,
        after: Option<String>,
        count: u32,
    ) {
        <P as Plugin>::read_history(request, repository, query, after, count)
    }

    fn read_names(request: NamesRequest, repository: RepositoryId) {
        <P as Plugin>::read_names(request, repository)
    }

    fn handle_change_set(repository: RepositoryId, set: String, event: SetEvent) {
        <P as Plugin>::handle_change_set(repository, set, event)
    }

    fn close_repository(repository: RepositoryId) {
        <P as Plugin>::close_repository(repository)
    }

    fn handle_settings_changed(keys: Vec<String>) {
        <P as Plugin>::handle_settings_changed(keys)
    }

    fn handle_notification_closed(notification: NotificationId, action: Option<u32>) {
        <P as Plugin>::handle_notification_closed(notification, action)
    }

    fn handle_question_text(question: QuestionId, text: String) {
        <P as Plugin>::handle_question_text(question, text)
    }

    fn handle_question_answered(question: QuestionId, answer: Answer) {
        <P as Plugin>::handle_question_answered(question, answer)
    }

    fn handle_wake(wake: WakeId) {
        <P as Plugin>::handle_wake(wake)
    }

    fn handle_process_output(process: ProcessId, output: OutputStream, bytes: Vec<u8>) {
        <P as Plugin>::handle_process_output(process, output, bytes)
    }

    fn handle_process_exit(process: ProcessId, exit_code: Option<i32>) {
        <P as Plugin>::handle_process_exit(process, exit_code)
    }
}

/// A tree with nothing to see, for what a plugin does not have.
fn empty_tree() -> Tree {
    let node = Node {
        id: 1,
        kind: NodeKind::Text(String::new()),
        children: Vec::new(),
    };
    Tree {
        root: 1,
        nodes: vec![node],
    }
}

/// The types of a view's UI tree, its patches and its events: the `view` interface.
pub mod view {
    pub use super::bindings::xmide::plugin::view::{
        CanvasSize, Code, Event, FilterRequest, Image, InputChange, LinkClick, Modifiers, Node,
        NodeId, NodeKind, Patch, PointerAction, PointerButton, PointerEvent, RowPage, RowRange,
        SortRequest, Table, TableColumn, TableSort, TextInput, Tree,
    };
}

/// Custom editors, the plugin's views that open files in tabs: the `editor` interface.
pub mod editor {
    pub use super::bindings::xmide::plugin::editor::{
        InstanceId, Request, TextEdit, edit_text, read_file, set_modified, update, write_file,
    };
}

/// View tabs, the tabs a plugin opens itself: the `tab` interface. A view tab is then one of
/// the plugin's open editors, without a file.
pub mod tab {
    pub use super::bindings::xmide::plugin::tab::{close, focus, open, set_state, set_title};
}

/// What a canvas node of a view shows: the `drawing` interface.
pub mod drawing {
    pub use super::bindings::xmide::plugin::drawing::{
        Canvas, Circle, Color, Command, CubicCurve, Line, Path, PathStep, Point, QuadraticCurve,
        Rectangle, Stroke, Text, TextAlign,
    };
}

/// Decorations on the text of the files the plugin decorates: the `decorations` interface.
pub mod decorations {
    pub use super::bindings::xmide::plugin::decorations::{
        Color, DecorationSet, DocumentId, GutterMarker, InlineText, LineText, MarkerIcon,
        RangeDecoration, RangeStyle, ThemeColor, clear, set,
    };
}

/// What to write next, suggested while the user types: the `suggestions` interface.
pub mod suggestions {
    pub use super::bindings::xmide::plugin::suggestions::{
        FileId, RequestId, Suggestion, SuggestionOutcome, SuggestionRequest, give,
    };
}

/// The tests of the projects the plugin finds tests in, and their runs: the `tests`
/// interface.
pub mod tests {
    pub use super::bindings::xmide::plugin::tests::{
        FileCoverage, LineCoverage, RunId, TestItem, TestResult, TestState, coverage, debug,
        finish, output, report, set_items, with_coverage,
    };
}

/// What can be run in the projects the plugin finds run configurations in: the `run`
/// interface.
pub mod run {
    pub use super::bindings::xmide::plugin::run::{
        BuildStep, DebugRequest, RunConfiguration, RunDebug, set_configurations,
    };
}

/// What the plugin's profilers record: the `profiling` interface.
pub mod profiling {
    pub use super::bindings::xmide::plugin::profiling::{
        Frame, Measure, ProfileId, ProfileRequest, Sample, add_frames, add_samples, fail, finish,
    };
}

/// The repositories a provider of source control looks after, and what changed in each: the
/// `scm` interface.
pub mod scm {
    pub use super::bindings::xmide::plugin::scm::{
        ActionRun, ActionTarget, ChangeGroup, ChangeSet, ChangedFile, ChosenLines, Commit,
        CommitName, Comparison, FileState, FileVersion, Head, HistoryPage, HistoryQuery,
        HistoryRequest, HistoryTarget, ItemList, LineBlock, LineCounts, LineRange, ListItem,
        NameKind, NamesRequest, Repository, RepositoryChanges, RepositoryId, RepositoryKind,
        SetEvent, SetFile, SetSwitch, VersionRequest, finish_action, give_file_version,
        give_history, give_names, has_bin, move_to_bin, set_changes, set_ignored, set_lists,
        set_message, set_repository, show_changes, update_changes,
    };
}

/// Questions to the user, to choose from a list or to type a text: the `questions`
/// interface.
pub mod questions {
    pub use super::bindings::xmide::plugin::questions::{
        Answer, Choice, ChoiceQuestion, QuestionId, TextMessage, TextQuestion, ask_choice,
        ask_folder, ask_text, close_question, set_text_message,
    };
}

/// The settings of the plugin's language servers in one project, and what the IDE does for
/// a command of one that the plugin runs: the `language-servers` interface.
pub mod language_servers {
    pub use super::bindings::xmide::plugin::language_servers::{
        CommandOutcome, Locations, set_settings,
    };
}

/// The files of the projects the IDE asked the plugin about, to list and read: the `files`
/// interface.
pub mod files {
    pub use super::bindings::xmide::plugin::files::{FileInfo, list_files, read_file};
}

/// Sidecars, the processes the IDE runs for a plugin: the `process` interface. Needs the
/// `process` capability.
pub mod process {
    pub use super::bindings::xmide::plugin::process::{
        OutputStream, ProcessId, SpawnOptions, close_stdin, interrupt, kill, spawn, spawn_asking,
        spawn_background, write_stdin,
    };
    pub use crate::collect::{Collector, Ended};

    impl<T> Collector<T> {
        /// Said of every process by [`Plugin::handle_process_output`](super::Plugin): kept if it
        /// is one of these.
        pub fn printed(&mut self, process: ProcessId, output: OutputStream, bytes: &[u8]) {
            self.add(process, output == OutputStream::Stderr, bytes);
        }
    }
}
