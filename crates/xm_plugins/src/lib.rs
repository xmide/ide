//! The installed plugins, as the IDE's UI thread sees them.
//!
//! [`init`] starts the plugin thread (`xm_plugin_host::PluginRuntime`) and returns at once:
//! plugins are loaded and activated in the background, and everything that happens there
//! arrives here as messages, applied to the [`Plugins`] global on the UI thread. No plugin
//! code ever runs on the UI thread.
//!
//! A plugin's commands become actions named `<plugin id>.<command id>`: they are listed in the
//! command palette, get their default key if it is free, and run on the plugin thread. What
//! a plugin has to tell the user (`show-message`, a command that failed) is a notification.
//!
//! A plugin's views become panels of the side dock, of the secondary side dock or of the
//! bottom dock, as their location says, named `<plugin id>.<view id>`, each a
//! [`PluginViewPanel`]: it asks the plugin for its tree when first shown, sends it what the
//! user does there, and is changed by the plugin's `update-view`.
//!
//! A plugin's coding agents are declared to the workspace, which looks for them on this machine
//! when something needs to know.
//!
//! A plugin's editors become custom editors of the workspace, named
//! `<plugin id>.<editor id>`, for the files their patterns name. Each tab is one more
//! [`PluginViewPanel`], showing an editor instance the plugin is asked to open and told to
//! close when the tab is gone. An editor declared with `text = true` works on the document
//! the workspace keeps for the file: the plugin is sent its text when the tab opens and each
//! time it changes, and the plugin's edits are made in the document, one undo step each.
//! Any other editor keeps the file's data itself: its tab comes with a
//! [`CustomEditorData`], which carries the plugin's word on unsaved changes to the workspace
//! and the workspace's requests (save, undo, redo, reload) to the plugin.
//!
//! A view tab a plugin opens itself is such an editor without a file: it opens in the window
//! the user is in, and the plugin's new title, its wish to have it in front and its closing
//! of it reach that tab.
//!
//! Two commands of the IDE itself ([`register_actions`]) install a plugin from a folder and
//! reload the plugins while it runs.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Action, AnyView, AnyWindowHandle, App, AppContext, BorrowAppContext, Context, Entity, Global,
    RenderImage, SharedString, Subscription, Task, WeakEntity, Window, WindowHandle,
};
use xm_actions::{ActionRegistry, Keymap};
use xm_editor::{CommentMarkers, Document, DocumentEvent};
use xm_icons::Icon;
use xm_plugin_api::{
    DebugConfiguration, DebugRequest, EditorPriority, Manifest, ViewButton, ViewContribution,
    ViewLocation,
};
use xm_plugin_host::questions::{self, QuestionChange, QuestionId};
use xm_plugin_host::{
    EditorInstanceId, EditorRequest as PluginEditorRequest, FIRST_TAB_INSTANCE, IconImage,
    MessageLevel, NotificationId, OpenFolder, OutputStream, PluginEvent, PluginRuntime,
    ProgressChange, SidecarId, SidecarQuestion, TextEdit, view,
};
use xm_scm::RepositoryId;
use xm_ui_tree::TreeError;
use xm_workspace::{
    ActionRun, BottomPanelRegistry, BreakpointLanguages, ClientCommands, CommandAnswer,
    CustomEditorData, CustomEditorRegistry, CustomEditorView, DebugArguments, DebugAttach,
    DebugLaunchFields, DebugStart, DebuggerRegistry, DeclaredDebugConfiguration, DeclaredDebugger,
    DeclaredGrammar, DeclaredLanguageServer, DecoratorRegistry, DocumentNews, EditorRequest,
    FileContent, GivenCommand, GrammarRegistry, HistoryRequest, LanguageIcons, LanguageIdRegistry,
    LanguageServerRegistry, Notification, NotificationCenter, NotificationLevel, OpenProjects,
    OutputChannels, OwnerIcon, OwnerIcons, PanelButton, PanelIcon, PanelProjects, ProfileId,
    ProfileMeasure, ProfileRequest, Profiler, Profilers, Progress, ProjectKindRegistry,
    RunConfigurations, RunDiscovery, RunId, SavedView, SecondarySidePanelRegistry,
    SidePanelRegistry, SourceControl, SourceControlRequest, StartAction, TestRequest, Tests,
    VersionRequest, ViewTabRestorers, Workspace, finish_profile,
};

mod agent_roles;
mod agents;
mod convert;
mod manage;
mod suggestions;
mod view_panel;

pub use manage::{InstallFromFolder, ReloadPlugins, install_from_folder, register_actions, reload};
pub use view_panel::PluginViewPanel;
use view_panel::Shown;

/// Runs a command of a plugin. One value per contributed command is registered in the
/// [`ActionRegistry`] under `<plugin id>.<command id>`.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = plugins, no_json)]
pub struct RunPluginCommand {
    pub plugin_id: String,
    /// The command id as written in the plugin's manifest.
    pub command_id: String,
}

/// A plugin that is loaded and activated.
#[derive(Clone, Debug)]
pub struct ActivePlugin {
    pub manifest: Manifest,
    pub folder: PathBuf,
}

/// The picture as GPUI draws it, which wants blue first.
fn render_image(icon: IconImage) -> Arc<RenderImage> {
    let IconImage {
        size,
        rgba: mut pixels,
    } = icon;
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(size, size, pixels).expect("the icon is complete");
    Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
}

/// A plugin folder that could not be loaded or activated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginProblem {
    pub folder: PathBuf,
    pub error: String,
}

/// The state of the installed plugins. A global: `cx.global::<Plugins>()`.
#[derive(Default)]
pub struct Plugins {
    /// `None` when there is no plugins folder on this system or the plugin thread did not
    /// start.
    runtime: Option<PluginRuntime>,
    /// Where plugins are installed, if anywhere.
    plugins_dir: Option<PathBuf>,
    active: Vec<ActivePlugin>,
    problems: Vec<PluginProblem>,
    ready: bool,
    /// The folders that are being loaded again. For each comes an answer, also if it fails.
    reloading: Vec<PathBuf>,
    /// The panels built so far for views and editors, in every window.
    panels: Vec<BuiltPanel>,
    /// How many editor instances have been opened so far, in all plugins: the next one's
    /// number.
    editors_opened: EditorInstanceId,
    /// How many requests have been sent to editors so far: the next one's number.
    requests_sent: u64,
    /// The requests no plugin has answered yet, each with its number, the plugin asked and
    /// where the answer goes.
    waiting: Vec<(u64, String, Answer)>,
    /// The view tabs of an earlier run that plugins were asked to restore and have not
    /// answered for yet, each with the number of the request and the window it was in.
    restoring: Vec<(u64, SavedView, AnyWindowHandle)>,
    /// The notifications with buttons and the progress notifications of plugins on screen.
    notifications: Vec<PluginNotification>,
    /// What plugins ask the user now.
    questions: Vec<PluginQuestion>,
    /// The badges a plugin gave its views (by their ids) in its `activate`, until it is
    /// known to be active and the views are registered.
    early_badges: Vec<(String, String, u32)>,
    /// The settings that plugins write, by their ids and keys, until the next turn of the event
    /// loop writes them all at once, or until the plugin is known to be active.
    settings_to_write: std::collections::BTreeMap<(String, String), xm_plugin_api::SettingValue>,
    /// Why they could not be written the last time, and those of which the user was told.
    settings_not_written: Option<(String, std::collections::BTreeSet<String>)>,
    /// The processes of plugins that have an output channel, in the order they started.
    processes: Vec<PluginProcess>,
    /// The commands of language servers given to plugins that have not answered yet, each
    /// with the number of the request and where the answer goes.
    commands_given: Vec<(u64, CommandAnswer)>,
}

/// How many processes that ended a plugin keeps the output channels of: the last ones. A
/// plugin may run a short one every few seconds.
pub const MAX_ENDED_PROCESSES: usize = 10;

/// The id of the output channel that a plugin writes in itself.
fn own_channel(plugin_id: &str) -> SharedString {
    format!("plugin:{plugin_id}").into()
}

/// How much of a process's command line the title of its output channel shows.
const MAX_COMMAND_LENGTH: usize = 60;

/// A process a plugin started, and where what it prints is shown.
struct PluginProcess {
    plugin_id: String,
    /// The plugin's number for it.
    id: SidecarId,
    /// The id of its output channel.
    channel: SharedString,
    /// For its standard output and its standard error: what was read and not shown yet, the
    /// start of a character at most.
    pending: [Vec<u8>; 2],
    ended: bool,
}

/// A notification of a plugin that the plugin is told about when it goes away, or that it
/// changes later.
struct PluginNotification {
    /// Its id in the notification centre.
    shown: u64,
    plugin_id: String,
    /// The plugin's id for it.
    id: NotificationId,
    /// Shown with `show-progress`: the plugin may change it and take it away.
    progress: bool,
}

/// A question of a plugin that the user is asked.
struct PluginQuestion {
    plugin_id: String,
    id: QuestionId,
    popup: WeakEntity<xm_workspace::QuestionPopup>,
}

/// Where the answer to a request made of an editor goes.
type Answer = async_channel::Sender<Result<(), String>>;

/// A panel showing a plugin view or editor, and the window it is in.
struct BuiltPanel {
    plugin_id: String,
    shown: Shown,
    /// What it is called in a message to the user: `view "greeter"`.
    name: String,
    window: AnyWindowHandle,
    panel: WeakEntity<PluginViewPanel>,
    /// For an editor of a file's text: the text, and what keeps the plugin told of its
    /// changes for as long as this is remembered.
    document: Option<(Entity<Document>, Subscription)>,
    /// For an editor that keeps the file's data: where the workspace is told of its unsaved
    /// changes.
    data: Option<WeakEntity<CustomEditorData>>,
}

impl Global for Plugins {}

impl Plugins {
    /// The plugins that are running, in the order they were activated.
    #[must_use]
    pub fn active(&self) -> &[ActivePlugin] {
        &self.active
    }

    /// The plugin folders that are not running, each with the reason.
    #[must_use]
    pub fn problems(&self) -> &[PluginProblem] {
        &self.problems
    }

    /// Whether every plugin found at startup is now in [`active`](Self::active) or in
    /// [`problems`](Self::problems).
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// Asks a plugin to run one of its commands, on the plugin thread. Returns at once; an
    /// error is reported when the command ends.
    pub fn run_command(plugin_id: &str, command_id: &str, cx: &mut App) {
        let (plugin_id, command_id) = (plugin_id.to_owned(), command_id.to_owned());
        // Later: while a window does something, as run an action, what is in it is not known.
        cx.defer(move |cx| {
            let folders = xm_workspace::folders_in_use(cx).into_iter();
            let folders = folders.map(|(path, there)| OpenFolder { path, there });
            let folders = folders.collect();
            let plugins = cx.try_global::<Plugins>();
            if let Some(runtime) = plugins.and_then(|it| it.runtime.as_ref()) {
                runtime.set_open_folders(&plugin_id, folders);
                runtime.run_command(&plugin_id, &command_id);
            }
        });
    }

    /// A plugin asks the user something, says something about it or takes it away. What the
    /// user types and answers goes back to the plugin.
    fn question(
        &mut self,
        plugin_id: String,
        id: QuestionId,
        change: QuestionChange,
        cx: &mut App,
    ) {
        let question = match change {
            QuestionChange::AskChoice(asked) => convert::choice_question(asked),
            QuestionChange::AskText(asked) => convert::text_question(asked),
            QuestionChange::AskFolder(action) => {
                let answered = move |folder: Option<PathBuf>, cx: &mut App| {
                    let answer = folder.map_or(questions::Answer::None, |folder| {
                        questions::Answer::Text(folder.to_string_lossy().into_owned())
                    });
                    let plugins = cx.try_global::<Plugins>();
                    if let Some(runtime) = plugins.and_then(|it| it.runtime.as_ref()) {
                        runtime.answer_question(&plugin_id, id, answer);
                    }
                };
                xm_workspace::ask_for_folder(action.into(), answered, cx);
                return;
            }
            QuestionChange::Message(message) => {
                let message = message.map(|it| (level_of(it.level), it.text.into()));
                let shown = self.questions.iter().find(|it| it.id == id);
                if let Some(popup) = shown.and_then(|it| it.popup.upgrade()) {
                    popup.update(cx, |popup, cx| popup.set_message(message, cx));
                }
                return;
            }
            QuestionChange::Close => {
                self.close_questions(|it| it.id == id, cx);
                return;
            }
        };
        let (of_typed, of_answer) = (plugin_id.clone(), plugin_id.clone());
        let typed = move |text: &str, cx: &mut App| {
            let plugins = cx.try_global::<Plugins>();
            if let Some(runtime) = plugins.and_then(|plugins| plugins.runtime.as_ref()) {
                runtime.send_question_text(&of_typed, id, text.to_owned());
            }
        };
        let answered = move |answer, cx: &mut App| {
            if !cx.has_global::<Plugins>() {
                return;
            }
            let plugins = cx.global_mut::<Plugins>();
            plugins.questions.retain(|it| it.id != id);
            if let Some(runtime) = &plugins.runtime {
                runtime.answer_question(&of_answer, id, convert::answer(answer));
            }
        };
        let popup = xm_workspace::ask_user(question, typed, answered, cx);
        self.questions.extend(popup.map(|popup| PluginQuestion {
            plugin_id,
            id,
            popup,
        }));
    }

    /// Takes these questions off the screen: their plugins do not wait for an answer.
    fn close_questions(&mut self, which: impl Fn(&PluginQuestion) -> bool, cx: &mut App) {
        for gone in self.questions.extract_if(.., |it| which(it)) {
            xm_workspace::close_question(&gone.popup, cx);
        }
    }

    /// Shows a plugin's notification with buttons; the user's answer goes back to the plugin.
    fn show_notification(
        &mut self,
        plugin_id: String,
        id: NotificationId,
        notification: Notification,
        cx: &mut App,
    ) {
        let progress = notification.progress.is_some();
        let shown = xm_workspace::notify_with_actions(
            notification,
            move |action, cx| {
                cx.update_global::<Plugins, _>(|plugins, _| {
                    plugins.notification_closed(id, action)
                });
            },
            cx,
        );
        self.notifications.push(PluginNotification {
            shown,
            plugin_id,
            id,
            progress,
        });
    }

    /// A plugin shows, changes or takes away a progress notification. A change for one that
    /// is gone (cancelled, say) or is not its own progress notification is ignored.
    fn progress(
        &mut self,
        plugin_id: String,
        id: NotificationId,
        change: ProgressChange,
        cx: &mut App,
    ) {
        let index = self
            .notifications
            .iter()
            .position(|shown| shown.progress && shown.id == id && shown.plugin_id == plugin_id);
        let center = NotificationCenter::global(cx);
        match (change, index) {
            (
                ProgressChange::Show {
                    title,
                    message,
                    percentage,
                    cancellable,
                },
                _,
            ) => {
                let progress = Progress {
                    message: message.map(Into::into),
                    percentage,
                    cancellable,
                };
                let source = self.display_name(&plugin_id);
                let notification = Notification::new(NotificationLevel::Info, source, title)
                    .with_progress(progress);
                self.show_notification(plugin_id, id, notification, cx);
            }
            (
                ProgressChange::Update {
                    message,
                    percentage,
                },
                Some(index),
            ) => {
                let shown = self.notifications[index].shown;
                center.update(cx, |center, cx| {
                    center.update_progress(shown, message.map(Into::into), percentage, cx);
                });
            }
            // Over: the plugin is not told, as it took it away itself.
            (ProgressChange::Close, Some(index)) => {
                let shown = self.notifications.remove(index).shown;
                center.update(cx, |center, cx| center.dismiss(shown, cx));
            }
            (ProgressChange::Update { .. } | ProgressChange::Close, None) => {}
        }
    }

    /// The user answered a plugin's notification, or closed it: the plugin is told, unless
    /// it was unloaded since.
    fn notification_closed(&mut self, id: NotificationId, action: Option<usize>) {
        let Some(index) = self.notifications.iter().position(|shown| shown.id == id) else {
            return;
        };
        let plugin_id = self.notifications.remove(index).plugin_id;
        let action = action.and_then(|action| u32::try_from(action).ok());
        if let Some(runtime) = &self.runtime {
            runtime.close_notification(&plugin_id, id, action);
        }
    }

    /// Tells a plugin what the user did in one of its views or editors, on the plugin thread.
    pub(crate) fn send_event(&self, plugin_id: &str, shown: &Shown, event: view::Event) {
        match (&self.runtime, shown) {
            (Some(runtime), Shown::View(view_id)) => runtime.send_event(plugin_id, view_id, event),
            (Some(runtime), Shown::Editor(instance)) => {
                runtime.send_editor_event(plugin_id, *instance, event);
            }
            (None, _) => {}
        }
    }

    /// A panel for a view was built: remembers it and asks the plugin for the view's tree.
    fn view_built(
        &mut self,
        plugin_id: &str,
        view_id: &str,
        window: AnyWindowHandle,
        panel: &Entity<PluginViewPanel>,
    ) {
        self.panels.push(BuiltPanel {
            plugin_id: plugin_id.to_owned(),
            shown: Shown::View(view_id.to_owned()),
            name: format!("view \"{view_id}\""),
            window,
            panel: panel.downgrade(),
            document: None,
            data: None,
        });
        if let Some(runtime) = &self.runtime {
            runtime.render_view(plugin_id, view_id);
        }
    }

    /// The number of the next editor instance. Never given twice, whatever the plugin.
    fn next_editor_instance(&mut self) -> EditorInstanceId {
        self.editors_opened += 1;
        self.editors_opened
    }

    /// A panel for an editor's tab was built: remembers it and asks the plugin to open the
    /// editor for that file. With a `document`, the editor is one of the file's text: the
    /// plugin is then sent the text, now and (`changes`) each time it changes.
    #[allow(clippy::too_many_arguments)]
    fn editor_built(
        &mut self,
        plugin_id: &str,
        editor_id: &str,
        instance: EditorInstanceId,
        path: &Path,
        window: AnyWindowHandle,
        panel: &Entity<PluginViewPanel>,
        document: Option<(Entity<Document>, Subscription)>,
        data: Option<WeakEntity<CustomEditorData>>,
        cx: &App,
    ) {
        let text = document.as_ref().map(|(document, _)| document.clone());
        self.panels.push(BuiltPanel {
            plugin_id: plugin_id.to_owned(),
            shown: Shown::Editor(instance),
            name: format!("editor \"{editor_id}\""),
            window,
            panel: panel.downgrade(),
            document,
            data,
        });
        if let Some(runtime) = &self.runtime {
            // A file in a folder of another machine is read and written there.
            let there = cx
                .try_global::<xm_workspace::FoldersElsewhere>()
                .and_then(|it| it.of_editor());
            runtime.open_editor_there(plugin_id, editor_id, instance, path.to_path_buf(), there);
        }
        if let Some(document) = text {
            self.send_text(plugin_id, instance, document.read(cx));
        }
    }

    /// Asks one of a plugin's editors to save, undo, redo or reload, on the plugin thread.
    /// The answer arrives through the returned channel; it closes without one if the plugin
    /// is unloaded first, or if there is no plugin thread.
    fn ask_editor(
        &mut self,
        plugin_id: &str,
        instance: EditorInstanceId,
        request: EditorRequest,
    ) -> async_channel::Receiver<Result<(), String>> {
        let (answer, answered) = async_channel::bounded(1);
        let Some(runtime) = &self.runtime else {
            return answered;
        };
        self.requests_sent += 1;
        let request = match request {
            EditorRequest::Save => PluginEditorRequest::Save,
            EditorRequest::Undo => PluginEditorRequest::Undo,
            EditorRequest::Redo => PluginEditorRequest::Redo,
            EditorRequest::Reload => PluginEditorRequest::Reload,
        };
        runtime.send_editor_request(plugin_id, instance, self.requests_sent, request);
        self.waiting
            .push((self.requests_sent, plugin_id.to_owned(), answer));
        answered
    }

    /// A plugin's editor says whether it has unsaved changes: the workspace is told, through
    /// the data of that tab.
    fn editor_modified(
        &self,
        plugin_id: &str,
        instance: EditorInstanceId,
        modified: bool,
        cx: &mut App,
    ) {
        let shown = Shown::Editor(instance);
        let of_editor = |built: &&BuiltPanel| built.plugin_id == plugin_id && built.shown == shown;
        let built = self.panels.iter().find(of_editor);
        let data = built.and_then(|built| built.data.as_ref()?.upgrade());
        if let Some(data) = data {
            data.update(cx, |data, cx| data.set_modified(modified, cx));
        }
    }

    /// A plugin opened a view tab: it is shown in a tab of the window the user is in, as an
    /// editor without a file. With no window to show it in, the plugin is told at once that
    /// it is closed.
    fn open_tab(
        &mut self,
        plugin_id: &str,
        instance: EditorInstanceId,
        title: String,
        tree: view::Tree,
        restored: Option<(AnyWindowHandle, SavedView)>,
        cx: &mut App,
    ) {
        let active = cx.active_window().and_then(|window| window.downcast());
        let any = || {
            let mut windows = cx.windows().into_iter();
            windows.find_map(|window| window.downcast::<Workspace>())
        };
        // A restored tab goes back to its window, or nowhere.
        let workspace = match &restored {
            Some((window, _)) => window.downcast(),
            None => active.or_else(any),
        };
        let saved = restored.map(|(_, saved)| saved);
        let Some(workspace) = workspace else {
            if let Some(runtime) = &self.runtime {
                runtime.close_editor(plugin_id, instance);
            }
            return;
        };
        let name = format!("tab \"{title}\"");
        let opened = workspace.update(cx, |workspace, window, cx| {
            let shown = Shown::Editor(instance);
            let panel = cx.new(|cx| PluginViewPanel::new(plugin_id.to_owned(), shown, cx));
            let data = editor_data(plugin_id, instance, cx);
            let built = CustomEditorView::new(panel.clone(), cx).with_data(data.clone());
            let before = workspace.pane().read(cx).active_id();
            workspace.open_view_tab(title, built, window, cx);
            if let Some(saved) = saved {
                // It has the state it had, and the user stays where they are unless they
                // were in this tab.
                let state = Some((plugin_id.to_owned(), saved.state));
                workspace.set_view_tab_state(panel.entity_id(), state, cx);
                if let Some(before) = before.filter(|_| !saved.active) {
                    workspace.show_tab(before, window, cx);
                }
            }
            let tree = convert::tree(tree);
            let shown = panel.update(cx, |panel, cx| panel.show_tree(tree, window, cx));
            (panel, data, shown)
        });
        let Ok((panel, data, shown)) = opened else {
            return;
        };
        self.panels.push(BuiltPanel {
            plugin_id: plugin_id.to_owned(),
            shown: Shown::Editor(instance),
            name,
            window: workspace.into(),
            panel: panel.downgrade(),
            document: None,
            data: Some(data.downgrade()),
        });
        if let Err(error) = shown {
            let problem = format!("was not shown: {error}");
            self.report_view(plugin_id, &Shown::Editor(instance), &problem, cx);
        }
    }

    /// Asks a plugin to open again a view tab it had in `window` in an earlier run. The
    /// answer is [`PluginEvent::TabRestored`].
    fn restore_tab(&mut self, saved: SavedView, window: AnyWindowHandle) {
        if let Some(runtime) = &self.runtime {
            self.requests_sent += 1;
            runtime.restore_tab(&saved.owner, self.requests_sent, saved.state.clone());
            self.restoring.push((self.requests_sent, saved, window));
        }
    }

    /// The plugin answered: the tab is shown where it was, or the user is told why not.
    fn tab_restored(
        &mut self,
        plugin_id: &str,
        id: u64,
        result: Result<(EditorInstanceId, view::Tree), String>,
        cx: &mut App,
    ) {
        let asked = |(waiting, ..): &(u64, _, _)| *waiting == id;
        let Some(index) = self.restoring.iter().position(asked) else {
            return;
        };
        let (_, saved, window) = self.restoring.remove(index);
        match result {
            Ok((instance, tree)) => {
                let title = saved.title.clone();
                self.open_tab(plugin_id, instance, title, tree, Some((window, saved)), cx);
            }
            Err(error) => {
                let text = format!("The tab \"{}\" was not opened again: {error}.", saved.title);
                eprintln!("xmide: [{plugin_id}] {text}");
                let source = self.display_name(plugin_id);
                let notification = Notification::new(NotificationLevel::Warning, source, text);
                xm_workspace::notify(notification, cx);
            }
        }
    }

    /// Runs `change` on the workspace and the tab of one of a plugin's open view tabs.
    /// Nothing happens for an instance that is not one.
    fn with_tab(
        &self,
        plugin_id: &str,
        instance: EditorInstanceId,
        cx: &mut App,
        change: impl FnOnce(&mut Workspace, gpui::EntityId, &mut Window, &mut Context<Workspace>),
    ) {
        let shown = Shown::Editor(instance);
        let of_tab = |built: &&BuiltPanel| built.plugin_id == plugin_id && built.shown == shown;
        let Some(built) = self.panels.iter().find(of_tab) else {
            return;
        };
        let workspace = built.window.downcast::<Workspace>();
        if let (true, Some(panel), Some(workspace)) = (
            instance >= FIRST_TAB_INSTANCE,
            built.panel.upgrade(),
            workspace,
        ) {
            let view = panel.entity_id();
            let _ = workspace.update(cx, |workspace, window, cx| {
                change(workspace, view, window, cx);
            });
        }
    }

    /// Sends a plugin the text of one of its editors as it is now, named by the document's
    /// version.
    fn send_text(&self, plugin_id: &str, instance: EditorInstanceId, document: &Document) {
        if let Some(runtime) = &self.runtime {
            let text = document.buffer().text();
            runtime.send_editor_text(plugin_id, instance, document.version(), text);
        }
    }

    /// The plugin asks to change the text of one of its editors. Done as one undo step, if
    /// the edits are for the text as it is now (`version`), do not overlap and fit it;
    /// dropped otherwise, as the API says. The plugin learns of the new text as of any
    /// change: through the document.
    fn edit_text(
        &self,
        plugin_id: &str,
        instance: EditorInstanceId,
        version: u64,
        mut edits: Vec<TextEdit>,
        cx: &mut App,
    ) {
        let shown = Shown::Editor(instance);
        let of_editor = |built: &&BuiltPanel| built.plugin_id == plugin_id && built.shown == shown;
        let built = self.panels.iter().find(of_editor);
        let Some((document, _)) = built.and_then(|built| built.document.as_ref()) else {
            return;
        };
        edits.sort_by_key(|edit| edit.start);
        let overlap = edits.windows(2).any(|pair| pair[0].end > pair[1].start);
        if overlap || document.read(cx).version() != version {
            return;
        }
        let range = |edit: &TextEdit| edit.start as usize..edit.end as usize;
        let edits: Vec<_> = edits
            .iter()
            .map(|edit| (range(edit), edit.text.as_str()))
            .collect();
        // A range that does not fit the text is refused by the document, which stays as it is.
        document.update(cx, |document, cx| document.replace(&edits, cx));
    }

    /// The panel of an editor's tab is gone: the plugin is told that the editor is closed,
    /// unless it is not the plugin that opened it any more (it was unloaded since, and its
    /// panels forgotten).
    pub(crate) fn editor_closed(&mut self, plugin_id: &str, instance: EditorInstanceId) {
        let shown = Shown::Editor(instance);
        let before = self.panels.len();
        self.panels
            .retain(|built| built.plugin_id != plugin_id || built.shown != shown);
        if self.panels.len() != before
            && let Some(runtime) = &self.runtime
        {
            runtime.close_editor(plugin_id, instance);
        }
    }

    /// Runs `change` on every panel of a view or editor, each in its window, and forgets the
    /// view panels that are gone. Returns a refusal if any panel refused.
    fn update_panels(
        &mut self,
        plugin_id: &str,
        shown: &Shown,
        cx: &mut App,
        change: impl Fn(
            &mut PluginViewPanel,
            &mut Window,
            &mut Context<PluginViewPanel>,
        ) -> Result<(), TreeError>,
    ) -> Result<(), TreeError> {
        // An editor's panel is forgotten when it is dropped, by `editor_closed`.
        let is_editor = |built: &BuiltPanel| matches!(built.shown, Shown::Editor(_));
        self.panels
            .retain(|built| is_editor(built) || built.panel.upgrade().is_some());
        let mut outcome = Ok(());
        for built in &self.panels {
            if built.plugin_id != plugin_id || built.shown != *shown {
                continue;
            }
            let Some(panel) = built.panel.upgrade() else {
                continue;
            };
            let changed = built.window.update(cx, |_, window, cx| {
                panel.update(cx, |panel, cx| change(panel, window, cx))
            });
            if let Ok(Err(error)) = changed {
                outcome = Err(error);
            }
        }
        outcome
    }

    /// Tells the user, under the plugin's name, why one of its views or editors was not shown
    /// or changed.
    fn report_view(&self, plugin_id: &str, shown: &Shown, problem: &str, cx: &mut App) {
        let of_shown = |built: &&BuiltPanel| built.plugin_id == plugin_id && built.shown == *shown;
        let name = match (shown, self.panels.iter().find(of_shown)) {
            (_, Some(built)) => built.name.clone(),
            (Shown::View(view_id), None) => format!("view \"{view_id}\""),
            (Shown::Editor(_), None) => "editor".to_owned(),
        };
        eprintln!("xmide: [{plugin_id}] {name}: {problem}");
        let text = format!("The {name} {problem}.");
        let source = self.display_name(plugin_id);
        xm_workspace::notify(
            Notification::new(NotificationLevel::Error, source, text),
            cx,
        );
    }

    /// A process of a plugin asks the user something: it is said which one, and the answer
    /// goes to it.
    fn process_asks(
        &self,
        plugin_id: &str,
        program: &str,
        question: SidecarQuestion,
        cx: &mut App,
    ) {
        let name = Path::new(program).file_name();
        let name = name.map_or(program.into(), |name| name.to_string_lossy());
        let SidecarQuestion {
            id,
            process,
            text,
            kind,
            reply,
        } = question;
        let asked = xm_workspace::ProcessQuestion {
            id,
            process,
            title: format!("{}: {name} asks", self.display_name(plugin_id)).into(),
            text: text.into(),
            kind,
        };
        let answered = xm_workspace::ask_for_process(asked, cx);
        cx.spawn(async move |_| {
            let answer = answered.recv().await.ok().flatten();
            reply.send(answer.as_deref());
        })
        .detach();
    }

    /// A plugin started a process: it gets an output channel, named after both.
    fn process_started(
        &mut self,
        plugin_id: String,
        id: SidecarId,
        program: &str,
        args: &[String],
        cx: &mut App,
    ) {
        // The program by its name, not by where it is.
        let name = Path::new(program).file_name();
        let name = name.map_or(program.into(), |name| name.to_string_lossy());
        let mut command = std::iter::once(&*name)
            .chain(args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        if command.chars().count() > MAX_COMMAND_LENGTH {
            command = command.chars().take(MAX_COMMAND_LENGTH - 1).collect();
            command.push('\u{2026}');
        }
        let title = format!("{}: {command}", self.display_name(&plugin_id));
        let channel = SharedString::from(format!("plugin-process:{plugin_id}/{id}"));
        let channels = cx.default_global::<OutputChannels>();
        // Not what a process of the same number printed, for the plugin as it was loaded
        // before.
        channels.remove(&channel);
        channels.open(channel.clone(), title);
        self.processes.push(PluginProcess {
            plugin_id,
            id,
            channel,
            pending: Default::default(),
            ended: false,
        });
    }

    /// A process of a plugin printed something: its channel shows it. The two streams go to
    /// the same channel, as they arrive.
    fn process_output(
        &mut self,
        plugin_id: &str,
        id: SidecarId,
        stream: OutputStream,
        bytes: &[u8],
        cx: &mut App,
    ) {
        let is_it =
            |process: &&mut PluginProcess| process.plugin_id == plugin_id && process.id == id;
        let Some(process) = self.processes.iter_mut().find(is_it) else {
            return;
        };
        let pending = &mut process.pending[usize::from(stream == OutputStream::Stderr)];
        pending.extend(bytes);
        // Not the start of a character the next bytes may complete.
        let whole = match std::str::from_utf8(pending) {
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            _ => pending.len(),
        };
        let text = String::from_utf8_lossy(&pending[..whole]).into_owned();
        pending.drain(..whole);
        cx.default_global::<OutputChannels>()
            .append(&process.channel, &text);
    }

    /// A process of a plugin ended: its channel says so and stays, until the plugin has had
    /// [`MAX_ENDED_PROCESSES`] more that ended.
    fn process_exited(&mut self, plugin_id: &str, id: SidecarId, code: Option<i32>, cx: &mut App) {
        let is_it =
            |process: &&mut PluginProcess| process.plugin_id == plugin_id && process.id == id;
        let Some(process) = self.processes.iter_mut().find(is_it) else {
            return;
        };
        process.ended = true;
        let rest = process.pending.concat();
        let end = match code {
            Some(code) => format!("exited with code {code}"),
            None => "was killed".into(),
        };
        let line = format!("{}\n[The process {end}.]\n", String::from_utf8_lossy(&rest));
        let channels = cx.default_global::<OutputChannels>();
        channels.append(&process.channel, &line);

        let ended = |process: &&PluginProcess| process.plugin_id == plugin_id && process.ended;
        let mut excess = self.processes.iter().filter(ended).count();
        self.processes.retain(|process| {
            let goes = excess > MAX_ENDED_PROCESSES && ended(&process);
            if goes {
                excess -= 1;
                channels.remove(&process.channel);
            }
            !goes
        });
    }

    /// The name a plugin shows to the user: its manifest name, or its id if it is not running.
    fn display_name(&self, plugin_id: &str) -> String {
        let plugin = self
            .active
            .iter()
            .find(|plugin| plugin.manifest.id == plugin_id);
        plugin.map_or_else(
            || plugin_id.to_owned(),
            |plugin| plugin.manifest.name.clone(),
        )
    }

    /// The plugin answered `render-view` or `open-editor`: the panels waiting for it show the
    /// tree, or that there is none.
    fn tree_arrived(
        &mut self,
        plugin_id: &str,
        shown: &Shown,
        result: Result<view::Tree, String>,
        cx: &mut App,
    ) {
        let outcome = match result.map(convert::tree) {
            Ok(tree) => self
                .update_panels(plugin_id, shown, cx, |panel, window, cx| {
                    panel.show_tree(tree.clone(), window, cx)
                })
                .map_err(|error| format!("was not shown: {error}")),
            Err(error) => {
                let _ = self.update_panels(plugin_id, shown, cx, |panel, _, cx| {
                    panel.show_failure(cx);
                    Ok(())
                });
                Err(format!("was not shown: {error}"))
            }
        };
        if let Err(problem) = outcome {
            self.report_view(plugin_id, shown, &problem, cx);
        }
    }

    /// The plugin changed the tree of a view or an editor.
    fn patches_arrived(
        &mut self,
        plugin_id: &str,
        shown: &Shown,
        patches: Vec<view::Patch>,
        cx: &mut App,
    ) {
        let patches: Vec<_> = patches.into_iter().map(convert::patch).collect();
        let applied = self.update_panels(plugin_id, shown, cx, |panel, window, cx| {
            panel.apply(patches.clone(), window, cx)
        });
        if let Err(error) = applied {
            let problem = format!("was not changed: {error}");
            self.report_view(plugin_id, shown, &problem, cx);
        }
    }

    /// Writes in the user's file what plugins that are active set, all at once. The plugins
    /// are told of the new values as of any change.
    fn write_settings(&mut self, cx: &mut App) {
        let active: Vec<&str> = self
            .active
            .iter()
            .map(|it| it.manifest.id.as_str())
            .collect();
        let all = std::mem::take(&mut self.settings_to_write);
        let (now, later) = all
            .into_iter()
            .partition(|((id, _), _)| active.contains(&id.as_str()));
        self.settings_to_write = later;
        let Some(settings) = xm_settings::Settings::global(cx) else {
            return;
        };
        let registry = settings.read(cx).registry();
        let mut values = std::collections::BTreeMap::new();
        for ((id, key), value) in now {
            let name = format!("{id}.{key}");
            // It has the name of a setting of the IDE or of another plugin, which has it.
            if !registry.is_of_plugin(&name, &id) {
                eprintln!("xmide: [{id}] {name} is not a setting of it: it was not written");
                continue;
            }
            values.insert(name.into(), convert::settings_value(value));
        }
        if values.is_empty() {
            return;
        }
        let written = settings.update(cx, |it, cx| it.set_values(&values, cx));
        let last = self.settings_not_written.take();
        let Err(why) = written else {
            return;
        };
        // Not again and again for the same. What a plugin sets in one call may come here in
        // parts, as each is an event of its own.
        let last = last.filter(|(it, _)| *it == why);
        let mut told = last.map(|(_, told)| told).unwrap_or_default();
        let names = values.keys().map(AsRef::as_ref);
        let names: Vec<&str> = names.filter(|it| told.insert((*it).to_owned())).collect();
        if !names.is_empty() {
            let text = format!(
                "{} could not be written in the settings: {why}",
                names.join(", ")
            );
            let notification = Notification::new(NotificationLevel::Error, "Plugins", text);
            xm_workspace::notify(notification, cx);
        }
        self.settings_not_written = Some((why, told));
    }

    /// The plugin set the badge of one of its views, or took it away.
    fn badge_arrived(&mut self, plugin_id: String, view_id: String, count: u32, cx: &mut App) {
        let running = |plugin: &&ActivePlugin| plugin.manifest.id == plugin_id;
        let Some(plugin) = self.active.iter().find(running) else {
            self.early_badges.push((plugin_id, view_id, count));
            return;
        };
        let mut views = plugin.manifest.views.iter();
        let Some(view) = views.find(|view| view.id == view_id) else {
            eprintln!("xmide: [{plugin_id}] a badge for \"{view_id}\", which is not a view of it");
            return;
        };
        let registry = panel_registry(view.location, cx);
        let count = (count > 0).then_some(count as usize);
        if registry.set_badge(&format!("{plugin_id}.{view_id}"), count) {
            cx.refresh_windows();
        }
    }

    /// What was asked of the plugin in `folder` when it was loaded again is answered.
    fn reloaded(&mut self, folder: &Path, cx: &mut App) {
        if let Some(at) = self.reloading.iter().position(|it| it == folder) {
            self.reloading.swap_remove(at);
            self.tell_loading(cx);
        }
    }

    /// The plugin thread is over: nothing more comes from it.
    fn stopped(&mut self, cx: &mut App) {
        self.runtime = None;
        self.reloading.clear();
        self.ready = true;
        self.tell_loading(cx);
    }

    fn tell_loading(&self, cx: &mut App) {
        agents::set_loading(!self.ready || !self.reloading.is_empty(), cx);
    }

    /// Applies one message from the plugin thread.
    fn apply(&mut self, event: PluginEvent, cx: &mut App) {
        match event {
            PluginEvent::Activated {
                manifest,
                folder,
                icon,
            } => {
                self.reloaded(&folder, cx);
                if let Some(icon) = icon {
                    let icon = OwnerIcon {
                        light: render_image(icon.light),
                        dark: render_image(icon.dark),
                    };
                    cx.default_global::<OwnerIcons>()
                        .register(manifest.id.as_str(), icon);
                }
                register_commands(&manifest, cx);
                register_views(&manifest, cx);
                register_editors(&manifest, cx);
                register_projects(&manifest, cx);
                register_languages(&manifest, &folder, cx);
                register_decorator(&manifest, cx);
                suggestions::register(&manifest, cx);
                register_tests(&manifest, cx);
                register_run(&manifest, cx);
                register_profilers(&manifest, cx);
                register_source_control(&manifest, cx);
                register_problems(&manifest, cx);
                register_language_servers(&manifest, &folder, cx);
                register_debuggers(&manifest, &folder, cx);
                agents::register(&manifest, &folder, cx);
                register_settings(&manifest, cx);
                register_excludes(&manifest, cx);
                // Its view tabs of an earlier run, in the folders that are open or will be.
                let restorers = cx.default_global::<ViewTabRestorers>();
                restorers.register(manifest.id.clone(), |saved, _, window, cx| {
                    let window = window.window_handle();
                    cx.update_global::<Plugins, _>(|plugins, _| plugins.restore_tab(saved, window));
                });
                let manifest = *manifest;
                give_settings(&manifest, cx);
                // What it wrote while it was activated had no name to go by yet.
                let its = own_channel(&manifest.id);
                let channels = cx.default_global::<OutputChannels>();
                if channels.text(&its).is_some() {
                    channels.open(its, manifest.name.clone());
                }
                self.active.push(ActivePlugin { manifest, folder });
                // Plugins are activated one at a time: these are all of this one.
                for (plugin_id, view_id, count) in std::mem::take(&mut self.early_badges) {
                    self.badge_arrived(plugin_id, view_id, count, cx);
                }
                if !self.settings_to_write.is_empty() {
                    write_settings_soon(cx);
                }
            }
            PluginEvent::LanguageIcons { plugin_id, icons } => {
                let registry = cx.default_global::<LanguageIcons>();
                for (language, icon) in icons {
                    let icon = xm_icons::ThemeIcon {
                        name: format!("{plugin_id}/{language}").into(),
                        light: render_image(icon.light),
                        dark: render_image(icon.dark),
                    };
                    registry.register(&plugin_id, &language, icon);
                }
            }
            PluginEvent::AgentIcons { plugin_id, icons } => {
                agents::set_icons(&plugin_id, icons, cx);
            }
            PluginEvent::Problem { folder, error } => {
                self.reloaded(&folder, cx);
                eprintln!("xmide: plugin in {} not started: {error}", folder.display());
                let text = format!(
                    "The plugin in {} was not started: {error}",
                    folder.display()
                );
                let notification = Notification::new(NotificationLevel::Error, "Plugins", text);
                xm_workspace::notify(notification, cx);
                self.problems.push(PluginProblem { folder, error });
                // If it was its `activate` that failed, what it said there is void.
                self.early_badges.clear();
                let active = &self.active;
                self.settings_to_write
                    .retain(|(id, _), _| active.iter().any(|it| it.manifest.id == *id));
            }
            PluginEvent::Ready => {
                self.ready = true;
                self.tell_loading(cx);
            }
            PluginEvent::Unloaded { plugin_id } => {
                let running = |plugin: &ActivePlugin| plugin.manifest.id == plugin_id;
                if let Some(index) = self.active.iter().position(running) {
                    let plugin = self.active.remove(index);
                    unregister_contributions(&plugin.manifest, cx);
                }
                // Loaded again, it must not answer to the panels of the one that is gone.
                self.panels.retain(|built| built.plugin_id != plugin_id);
                // Whoever waits for an answer from it learns that none will come.
                self.waiting.retain(|(_, asked, _)| *asked != plugin_id);
                self.restoring
                    .retain(|(_, saved, _)| saved.owner != plugin_id);
                // Its questions and its work are taken off the screen: nobody is left to
                // answer or to finish it.
                let (gone, kept): (Vec<_>, _) = std::mem::take(&mut self.notifications)
                    .into_iter()
                    .partition(|shown| shown.plugin_id == plugin_id);
                self.notifications = kept;
                self.close_questions(|it| it.plugin_id == plugin_id, cx);
                let center = NotificationCenter::global(cx);
                center.update(cx, |center, cx| {
                    for gone in gone {
                        center.dismiss(gone.shown, cx);
                    }
                });
                cx.default_global::<ViewTabRestorers>()
                    .unregister(&plugin_id);
                // Its processes were ended with it, and their ends are not reported.
                let channels = cx.default_global::<OutputChannels>();
                channels.remove(&own_channel(&plugin_id));
                self.processes.retain(|process| {
                    let gone = process.plugin_id == plugin_id;
                    if gone {
                        channels.remove(&process.channel);
                    }
                    !gone
                });
            }
            PluginEvent::Log {
                plugin_id,
                level,
                message,
            } => eprintln!("xmide: [{plugin_id}] {level:?}: {message}"),
            PluginEvent::Output { plugin_id, text } => {
                let (id, title) = (own_channel(&plugin_id), self.display_name(&plugin_id));
                let channels = cx.default_global::<OutputChannels>();
                channels.open(id.clone(), title);
                channels.append(&id, &text);
            }
            PluginEvent::Message {
                plugin_id,
                level,
                message,
            } => {
                let source = self.display_name(&plugin_id);
                xm_workspace::notify(Notification::new(level_of(level), source, message), cx);
            }
            PluginEvent::OpenFolder {
                plugin_id,
                folder,
                root,
                window,
            } => {
                let window = match window {
                    xm_plugin_host::FolderWindow::This => xm_workspace::FolderWindow::This,
                    xm_plugin_host::FolderWindow::New => xm_workspace::FolderWindow::New,
                };
                let source = self.display_name(&plugin_id);
                let what = xm_workspace::FolderToOpen {
                    folder,
                    root,
                    window,
                    owner: plugin_id,
                    source: source.into(),
                };
                xm_workspace::open_folder_in(what, cx);
            }
            PluginEvent::CommandFinished {
                plugin_id,
                command_id,
                result,
            } => {
                // The error says which it was: the command's own message, or that the plugin
                // crashed or was stopped.
                if let Err(error) = result {
                    eprintln!("xmide: [{plugin_id}] command {command_id} failed: {error}");
                    let source = self.display_name(&plugin_id);
                    let notification = Notification::new(NotificationLevel::Error, source, error);
                    xm_workspace::notify(notification, cx);
                }
            }
            // To the window the command came from.
            PluginEvent::ServerCommandFinished { token, result, .. } => {
                let asked = self.commands_given.iter().position(|(of, _)| *of == token);
                if let Some(asked) = asked {
                    let (_, answer) = self.commands_given.swap_remove(asked);
                    answer(result.map(convert::command_outcome), cx);
                }
            }
            PluginEvent::ViewEventFailed {
                plugin_id,
                view_id,
                error,
            } => {
                eprintln!("xmide: [{plugin_id}] view {view_id} failed: {error}");
                let source = self.display_name(&plugin_id);
                let notification = Notification::new(NotificationLevel::Error, source, error);
                xm_workspace::notify(notification, cx);
            }
            PluginEvent::Notification {
                plugin_id,
                id,
                level,
                message,
                actions,
            } => {
                let source = self.display_name(&plugin_id);
                let notification = Notification::new(level_of(level), source, message)
                    .with_actions(actions.into_iter().map(Into::into));
                self.show_notification(plugin_id, id, notification, cx);
            }
            PluginEvent::Progress {
                plugin_id,
                id,
                change,
            } => self.progress(plugin_id, id, change, cx),
            PluginEvent::Question {
                plugin_id,
                id,
                change,
            } => self.question(plugin_id, id, change, cx),
            PluginEvent::QuestionFailed { plugin_id, error } => {
                eprintln!("xmide: [{plugin_id}] answer not taken: {error}");
                // Once: it is not told more of what is typed.
                self.close_questions(|it| it.plugin_id == plugin_id, cx);
                let source = self.display_name(&plugin_id);
                let notification = Notification::new(NotificationLevel::Error, source, error);
                xm_workspace::notify(notification, cx);
            }
            PluginEvent::NotificationFailed { plugin_id, error } => {
                eprintln!("xmide: [{plugin_id}] notification answer not taken: {error}");
                let source = self.display_name(&plugin_id);
                let notification = Notification::new(NotificationLevel::Error, source, error);
                xm_workspace::notify(notification, cx);
            }
            PluginEvent::ProcessStarted {
                plugin_id,
                process,
                program,
                args,
            } => self.process_started(plugin_id, process, &program, &args, cx),
            PluginEvent::ProcessOutput {
                plugin_id,
                process,
                stream,
                bytes,
            } => self.process_output(&plugin_id, process, stream, &bytes, cx),
            PluginEvent::ProcessAsks {
                plugin_id,
                program,
                question,
            } => self.process_asks(&plugin_id, &program, question, cx),
            PluginEvent::ProcessAsked { question } => {
                xm_workspace::withdraw_process_question(question, cx);
            }
            PluginEvent::ProcessAsksNoMore { process } => {
                xm_workspace::process_asks_no_more(process, cx);
            }
            PluginEvent::ProcessExited {
                plugin_id,
                process,
                code,
            } => self.process_exited(&plugin_id, process, code, cx),
            PluginEvent::ProcessEventFailed { plugin_id, error } => {
                eprintln!("xmide: [{plugin_id}] process output not taken: {error}");
                let source = self.display_name(&plugin_id);
                let notification = Notification::new(NotificationLevel::Error, source, error);
                xm_workspace::notify(notification, cx);
            }
            PluginEvent::EditorEventFailed {
                plugin_id,
                instance,
                error,
            } => {
                eprintln!("xmide: [{plugin_id}] editor {instance} failed: {error}");
                let source = self.display_name(&plugin_id);
                let notification = Notification::new(NotificationLevel::Error, source, error);
                xm_workspace::notify(notification, cx);
            }
            PluginEvent::DecorationsSet {
                plugin_id,
                document,
                version,
                name,
                decorations,
            } => {
                let decorations = convert::decorations(decorations);
                xm_workspace::set_decorations(
                    &plugin_id,
                    document,
                    version,
                    &name,
                    decorations,
                    cx,
                );
            }
            PluginEvent::DecorationsCleared {
                plugin_id,
                document,
                name,
            } => xm_workspace::clear_decorations(&plugin_id, document, &name, cx),
            // Nothing to show the user: the plugin's failure itself is reported when it
            // happens, and without decorations the text is only plainer.
            PluginEvent::DocumentEventFailed {
                plugin_id,
                document,
                error,
            } => eprintln!("xmide: [{plugin_id}] document {document} failed: {error}"),
            PluginEvent::SuggestionGiven {
                plugin_id,
                request,
                suggestion,
            } => suggestions::given(plugin_id, request, suggestion, cx),
            // As above: without suggestions the user only types it all.
            PluginEvent::SuggestionCallFailed { plugin_id, error } => {
                eprintln!("xmide: [{plugin_id}] suggestions failed: {error}");
            }
            // What came of a profile is for the tab it was asked for (decision-92).
            PluginEvent::ProfileFinished {
                plugin_id,
                profile,
                result,
            } => finish_profile(&plugin_id, ProfileId(profile), result, cx),
            // What a plugin says can be run is kept for its root (decision-36).
            PluginEvent::RunConfigurationsSet {
                plugin_id,
                root,
                configurations,
            } => {
                let all = configurations.into_iter().map(|said| {
                    let (kept, wrong) = convert::run_configuration(said);
                    if let Some(wrong) = wrong {
                        let id = &kept.id;
                        eprintln!(
                            "xmide: [{plugin_id}] {id} cannot be debugged: its arguments: {wrong}"
                        );
                    }
                    kept
                });
                let all = all.collect();
                let kept = cx.default_global::<RunConfigurations>();
                kept.set(&plugin_id, &root, all);
            }
            // The workspaces that run the server tell it (decision-71).
            PluginEvent::LanguageServerSettingsSet {
                plugin_id,
                server,
                root,
                settings,
            } => cx
                .default_global::<LanguageServerRegistry>()
                .set_settings(&plugin_id, &server, &root, settings),
            PluginEvent::SettingWritten {
                plugin_id,
                key,
                value,
            } => {
                self.settings_to_write.insert((plugin_id, key), value);
                write_settings_soon(cx);
            }
            PluginEvent::RunDiscoveryFailed {
                plugin_id,
                root,
                error,
            } => {
                let root = root.display();
                eprintln!("xmide: [{plugin_id}] was not asked what runs in {root}: {error}");
            }
            PluginEvent::SettingsChangeFailed { plugin_id, error } => {
                eprintln!("xmide: [{plugin_id}] failed when its settings changed: {error}");
            }
            PluginEvent::WakeFailed { plugin_id, error } => {
                eprintln!("xmide: [{plugin_id}] failed when it was woken: {error}");
                let source = self.display_name(&plugin_id);
                let notification = Notification::new(NotificationLevel::Error, source, error);
                xm_workspace::notify(notification, cx);
            }
            // What a provider says of its repositories is kept for as long as they are open
            // (decision-82).
            PluginEvent::RepositorySet {
                plugin_id,
                repository,
                info,
            } => {
                let all = cx.default_global::<SourceControl>().repositories_mut();
                let info = convert::repository(info);
                all.set_info(&plugin_id, RepositoryId(repository), info);
            }
            PluginEvent::RepositoryChangesSet {
                plugin_id,
                repository,
                groups,
            } => {
                let all = cx.default_global::<SourceControl>().repositories_mut();
                let groups = groups.into_iter().map(convert::change_group).collect();
                all.set_changes(&plugin_id, RepositoryId(repository), groups);
            }
            PluginEvent::RepositoryListsSet {
                plugin_id,
                repository,
                lists,
            } => {
                let all = cx.default_global::<SourceControl>().repositories_mut();
                let lists = lists.into_iter().map(convert::item_list).collect();
                all.set_lists(&plugin_id, RepositoryId(repository), lists);
            }
            PluginEvent::IgnoredFilesSet {
                plugin_id,
                repository,
                paths,
            } => {
                let all = cx.default_global::<SourceControl>().repositories_mut();
                all.set_ignored(&plugin_id, RepositoryId(repository), &paths);
            }
            PluginEvent::ChangeSetSaid {
                plugin_id,
                repository,
                set,
                shows,
            } => {
                let (id, set) = (RepositoryId(repository), convert::change_set(set));
                xm_workspace::say_change_set(&plugin_id, id, set, shows, cx);
            }
            PluginEvent::RepositoryMessageSet {
                plugin_id,
                repository,
                text,
                instead_of,
            } => {
                let all = cx.default_global::<SourceControl>();
                let (id, instead_of) = (RepositoryId(repository), instead_of.as_deref());
                all.set_message(&plugin_id, id, &text, instead_of);
            }
            PluginEvent::RepositoryActionFinished {
                plugin_id,
                run,
                error,
            } => xm_workspace::finish_repository_action(&plugin_id, ActionRun(run), error, cx),
            PluginEvent::FileVersionRead {
                plugin_id,
                request,
                content,
            } => {
                let content = content.map(FileContent::of);
                xm_workspace::give_file_version(&plugin_id, VersionRequest(request), content, cx);
            }
            PluginEvent::HistoryRead {
                plugin_id,
                request,
                page,
            } => {
                let page = page.map(convert::history_page);
                xm_workspace::give_history(&plugin_id, HistoryRequest(request), page, cx);
            }
            PluginEvent::NamesRead {
                plugin_id,
                request,
                names,
            } => {
                let names = names.map(|it| it.into_iter().map(convert::commit_name).collect());
                xm_workspace::give_names(
                    &plugin_id,
                    xm_workspace::NamesRequest(request),
                    names,
                    cx,
                );
            }
            PluginEvent::RepositoryCallFailed {
                plugin_id,
                repository,
                error,
            } => {
                eprintln!("xmide: [{plugin_id}] failed with the repository {repository}: {error}");
            }
            PluginEvent::ProjectCloseFailed {
                plugin_id,
                root,
                error,
            } => {
                let root = root.display();
                eprintln!("xmide: [{plugin_id}] failed when {root} was closed: {error}");
            }
            // What a plugin says of tests goes to the model the test explorer shows, which
            // drops what does not fit it (decision-35).
            PluginEvent::TestItemsSet {
                plugin_id,
                root,
                items,
            } => {
                let items = items.into_iter().map(convert::test_item).collect();
                let tests = cx.default_global::<Tests>().explorer_mut();
                tests.set_items(&plugin_id, &root, items);
            }
            PluginEvent::TestReported {
                plugin_id,
                run,
                test,
                result,
            } => {
                let result = convert::test_result(result);
                let tests = cx.default_global::<Tests>().explorer_mut();
                tests.report(&plugin_id, RunId(run), &test, result);
            }
            PluginEvent::TestOutput {
                plugin_id,
                run,
                text,
            } => {
                xm_workspace::test_output(&plugin_id, RunId(run), &text, cx);
            }
            // Which lines the tests of a run with coverage ran (decision-86).
            PluginEvent::TestCoverage {
                plugin_id,
                run,
                files,
            } => {
                for file in files {
                    let lines = file.lines.iter().map(|it| (it.line, it.hits));
                    let path = Path::new(&file.file);
                    xm_workspace::test_coverage(&plugin_id, RunId(run), path, lines, cx);
                }
            }
            PluginEvent::TestDebug {
                plugin_id,
                run,
                how,
            } => debug_test(&plugin_id, RunId(run), how, cx),
            PluginEvent::TestRunFinished { plugin_id, run } => {
                xm_workspace::finish_test_run(&plugin_id, RunId(run), cx);
            }
            // The run, if it was about one, is ended by the event that follows.
            PluginEvent::TestCallFailed {
                plugin_id,
                run,
                error,
            } => {
                let what = run.map_or("its tests".to_string(), |run| format!("test run {run}"));
                eprintln!("xmide: [{plugin_id}] was not asked about {what}: {error}");
            }
            PluginEvent::ViewRendered {
                plugin_id,
                view_id,
                result,
            } => self.tree_arrived(&plugin_id, &Shown::View(view_id), result, cx),
            PluginEvent::EditorOpened {
                plugin_id,
                instance,
                result,
            } => self.tree_arrived(&plugin_id, &Shown::Editor(instance), result, cx),
            PluginEvent::ViewUpdate {
                plugin_id,
                view_id,
                patches,
            } => self.patches_arrived(&plugin_id, &Shown::View(view_id), patches, cx),
            PluginEvent::ViewBadgeSet {
                plugin_id,
                view_id,
                count,
            } => self.badge_arrived(plugin_id, view_id, count, cx),
            PluginEvent::EditorUpdate {
                plugin_id,
                instance,
                patches,
            } => self.patches_arrived(&plugin_id, &Shown::Editor(instance), patches, cx),
            PluginEvent::EditorTextEdit {
                plugin_id,
                instance,
                version,
                edits,
            } => self.edit_text(&plugin_id, instance, version, edits, cx),
            PluginEvent::EditorModified {
                plugin_id,
                instance,
                modified,
            } => self.editor_modified(&plugin_id, instance, modified, cx),
            PluginEvent::EditorRequestAnswered { id, result, .. } => {
                let asked = |(waiting, ..): &(u64, _, _)| *waiting == id;
                if let Some(index) = self.waiting.iter().position(asked) {
                    let (.., answer) = self.waiting.remove(index);
                    let _ = answer.try_send(result);
                }
            }
            PluginEvent::TabOpened {
                plugin_id,
                instance,
                title,
                tree,
            } => self.open_tab(&plugin_id, instance, title, tree, None, cx),
            PluginEvent::TabTitled {
                plugin_id,
                instance,
                title,
            } => self.with_tab(&plugin_id, instance, cx, |workspace, view, _, cx| {
                workspace.set_tab_title(view, title, cx);
            }),
            PluginEvent::TabFocused {
                plugin_id,
                instance,
            } => self.with_tab(&plugin_id, instance, cx, |workspace, view, window, cx| {
                workspace.show_tab(view, window, cx);
            }),
            // The tab's panel goes with it, which tells the plugin that it is closed.
            PluginEvent::TabClosed {
                plugin_id,
                instance,
            } => self.with_tab(&plugin_id, instance, cx, |workspace, view, window, cx| {
                workspace.close_view(view, window, cx);
            }),
            // Kept with the tab in its folder's session, to open it again from.
            PluginEvent::TabStateSet {
                plugin_id,
                instance,
                state,
            } => self.with_tab(&plugin_id, instance, cx, |workspace, view, _, cx| {
                let state = state.map(|state| (plugin_id.clone(), state));
                workspace.set_view_tab_state(view, state, cx);
            }),
            PluginEvent::TabRestored {
                plugin_id,
                id,
                result,
            } => self.tab_restored(&plugin_id, id, result, cx),
        }
    }
}

/// Makes the commands of a plugin that was just activated into actions: registered under
/// `<plugin id>.<command id>` with their title, so the command palette lists them, and bound
/// to their default key when it is valid and free. A command that cannot be registered or a
/// key that cannot be bound is reported to the user; the plugin stays active.
/// How a plugin's message is shown.
fn level_of(level: MessageLevel) -> NotificationLevel {
    match level {
        MessageLevel::Info => NotificationLevel::Info,
        MessageLevel::Warning => NotificationLevel::Warning,
        MessageLevel::Error => NotificationLevel::Error,
    }
}

fn register_commands(manifest: &Manifest, cx: &mut App) {
    let warn = |text: String, cx: &mut App| {
        eprintln!("xmide: [{}] {text}", manifest.id);
        let notification =
            Notification::new(NotificationLevel::Warning, manifest.name.clone(), text);
        xm_workspace::notify(notification, cx);
    };
    for command in &manifest.commands {
        let action_id = format!("{}.{}", manifest.id, command.id);
        let action = RunPluginCommand {
            plugin_id: manifest.id.clone(),
            command_id: command.id.clone(),
        };
        let registered = cx.update_global::<ActionRegistry, _>(|registry, _| {
            registry.register(action_id.clone(), command.title.clone(), action.clone())
        });
        if let Err(error) = registered {
            warn(
                format!("The command \"{}\" was not added: {error}.", command.title),
                cx,
            );
            continue;
        }
        let Some(key) = &command.key else { continue };
        let bound = cx.update_global::<Keymap, _>(|keymap, cx| {
            keymap.bind_unused(key.clone(), action_id, Box::new(action), cx)
        });
        if let Err(error) = bound {
            let title = &command.title;
            warn(format!("The key for \"{title}\" was not set: {error}."), cx);
        }
    }
    apply_keys(cx);
}

/// The user can have given keys to a command that was not there, or that is gone.
fn apply_keys(cx: &mut App) {
    if let Err(error) = xm_actions::apply_keymap(cx) {
        eprintln!("xmide: the keys were not set again: {error}");
    }
}

/// The panels of the dock a view location names.
fn panel_registry(location: ViewLocation, cx: &mut App) -> &mut SidePanelRegistry {
    match location {
        ViewLocation::SidePanel => cx.default_global::<SidePanelRegistry>(),
        ViewLocation::SecondarySidePanel => cx.default_global::<SecondarySidePanelRegistry>(),
        ViewLocation::BottomPanel => cx.default_global::<BottomPanelRegistry>(),
    }
}

/// The buttons a view declares for the header of its panel. Each runs its command as the
/// command palette does.
fn panel_buttons(plugin_id: &str, view: &ViewContribution) -> Vec<PanelButton> {
    let button = |button: &ViewButton| {
        let (plugin_id, command) = (plugin_id.to_owned(), button.command.clone());
        Some(PanelButton {
            id: format!("{plugin_id}.{}.{command}", view.id).into(),
            title: button.title.clone().into(),
            // A manifest with a name that is not in the set was refused.
            icon: Icon::named(&button.icon)?,
            on_click: Rc::new(move |_, _, cx| {
                Plugins::run_command(&plugin_id, &command, cx);
            }),
        })
    };
    view.buttons.iter().filter_map(button).collect()
}

/// Makes the views of a plugin that was just activated into panels named
/// `<plugin id>.<view id>`, in the dock their location says: the side dock, where they are
/// listed in the rail with the plugin's icon, the secondary side dock, or the bottom dock,
/// where each is a tab. One that is for some kinds of project is shown only in the windows
/// that have them. A view that cannot be registered is reported to the user; the plugin
/// stays active.
fn register_views(manifest: &Manifest, cx: &mut App) {
    for contributed in &manifest.views {
        let panel_id = format!("{}.{}", manifest.id, contributed.id);
        let icon = PanelIcon::Owner {
            id: manifest.id.clone().into(),
            name: manifest.name.clone().into(),
        };
        let (plugin_id, view_id) = (manifest.id.clone(), contributed.id.clone());
        let build = move |_, window: &mut Window, cx: &mut App| -> AnyView {
            let shown = Shown::View(view_id.clone());
            let panel = cx.new(|cx| PluginViewPanel::new(plugin_id.clone(), shown, cx));
            let window = window.window_handle();
            cx.update_global::<Plugins, _>(|plugins, _| {
                plugins.view_built(&plugin_id, &view_id, window, &panel);
            });
            panel.into()
        };
        let registry = panel_registry(contributed.location, cx);
        let buttons = panel_buttons(&manifest.id, contributed);
        let registered =
            registry.register(panel_id.clone(), contributed.title.clone(), icon, build);
        if registered.is_ok() {
            registry.set_buttons(&panel_id, buttons);
            if !contributed.projects.is_empty() {
                let kinds = contributed.projects.iter().cloned().map(Into::into);
                let projects = PanelProjects {
                    owner: manifest.id.clone().into(),
                    kinds: kinds.collect(),
                };
                registry.set_projects(&panel_id, projects);
            }
        }
        if let Err(error) = registered {
            let title = &contributed.title;
            let text = format!("The view \"{title}\" was not added: {error}.");
            eprintln!("xmide: [{}] {text}", manifest.id);
            let notification =
                Notification::new(NotificationLevel::Warning, manifest.name.clone(), text);
            xm_workspace::notify(notification, cx);
        }
    }
    // The rail is drawn from the registry, which windows do not observe.
    cx.refresh_windows();
}

/// What the workspace asks a plugin's editor or view tab through: its requests go to the
/// plugin thread, and the answer comes back when the plugin has given it.
fn editor_data(
    plugin_id: &str,
    instance: EditorInstanceId,
    cx: &mut App,
) -> Entity<CustomEditorData> {
    let plugin_id = plugin_id.to_owned();
    cx.new(|_| {
        CustomEditorData::new(move |request, cx| -> Task<Result<(), String>> {
            let answered = cx.update_global::<Plugins, _>(|plugins, _| {
                plugins.ask_editor(&plugin_id, instance, request)
            });
            cx.spawn(async move |_| {
                let stopped = |_| Err("the plugin is not running".to_owned());
                answered.recv().await.unwrap_or_else(stopped)
            })
        })
    })
}

/// Makes the editors of a plugin that was just activated into custom editors of the workspace,
/// named `<plugin id>.<editor id>`: a file one of them is the default for opens in a tab
/// that shows an instance of it. An editor of the file's text (`text = true`) is registered
/// as text-backed, so the workspace reads the file and gives each tab the document. An editor
/// that cannot be registered is reported to the user; the plugin stays active.
fn register_editors(manifest: &Manifest, cx: &mut App) {
    for contributed in &manifest.editors {
        let (plugin_id, editor_id) = (manifest.id.clone(), contributed.id.clone());
        let build = move |path: &Path,
                          document: Option<&Entity<Document>>,
                          window: &mut Window,
                          cx: &mut App| {
            let instance =
                cx.update_global::<Plugins, _>(|plugins, _| plugins.next_editor_instance());
            let shown = Shown::Editor(instance);
            let panel = cx.new(|cx| PluginViewPanel::new(plugin_id.clone(), shown, cx));
            let window = window.window_handle();
            // The text changed, whoever changed it: the plugin is sent the new one.
            let document = document.map(|document| {
                let plugin_id = plugin_id.clone();
                let changes = cx.subscribe(document, move |document, event, cx| {
                    if matches!(event, DocumentEvent::Changed(_)) {
                        let plugins = cx.global::<Plugins>();
                        plugins.send_text(&plugin_id, instance, document.read(cx));
                    }
                });
                (document.clone(), changes)
            });
            // An editor that keeps the file's data: the workspace's requests go to the plugin.
            let data = document
                .is_none()
                .then(|| editor_data(&plugin_id, instance, cx));
            let weak = data.as_ref().map(Entity::downgrade);
            cx.update_global::<Plugins, _>(|plugins, cx| {
                plugins.editor_built(
                    &plugin_id, &editor_id, instance, path, window, &panel, document, weak, cx,
                );
            });
            // Renamed or moved: the plugin is told, and reads and writes the file there.
            let moved_plugin = plugin_id.clone();
            let view = CustomEditorView::new(panel, cx).on_moved(move |path, cx| {
                if let Some(runtime) = &cx.global::<Plugins>().runtime {
                    runtime.move_editor(&moved_plugin, instance, path.to_path_buf());
                }
            });
            match data {
                Some(data) => view.with_data(data),
                None => view,
            }
        };
        let matcher = contributed.clone();
        let id = format!("{}.{}", manifest.id, contributed.id);
        let (title, is_default) = (
            contributed.title.clone(),
            contributed.priority == EditorPriority::Default,
        );
        let opens = move |path: &Path| matcher.opens(path);
        let registry = cx.default_global::<CustomEditorRegistry>();
        let registered = match contributed.text {
            true => registry.register_text_backed(id, title, is_default, opens, build),
            false => registry.register(id, title, is_default, opens, build),
        };
        if let Err(error) = registered {
            let title = &contributed.title;
            let text = format!("The editor \"{title}\" was not added: {error}.");
            eprintln!("xmide: [{}] {text}", manifest.id);
            let notification =
                Notification::new(NotificationLevel::Warning, manifest.name.clone(), text);
            xm_workspace::notify(notification, cx);
        }
    }
}

/// Makes the project kinds of a plugin that was just activated known to the workspaces, under
/// the plugin's id: the folders of an open folder that hold one of a kind's markers are then
/// found as roots of that kind. The plugin is told when one is not open any more.
fn register_projects(manifest: &Manifest, cx: &mut App) {
    for contributed in &manifest.projects {
        let kind = contributed.clone();
        let outer = kind.clone();
        let outer_marks = move |name: &str| outer.marks_outside(name);
        let marks = move |name: &str| kind.marks(name);
        let registry = cx.default_global::<ProjectKindRegistry>();
        let added = registry.register_with_outer(&manifest.id, &contributed.id, marks, outer_marks);
        if let Err(error) = added {
            eprintln!("xmide: [{}] project kind not added: {error}", manifest.id);
        }
    }
    // Told whatever the project was for: the plugin only hears of those it was asked about.
    let plugin_id = manifest.id.clone();
    if !manifest.projects.is_empty() {
        let closed = move |root: &Path, kind: &str, cx: &mut App| {
            let plugins = cx.try_global::<Plugins>();
            if let Some(runtime) = plugins.and_then(|plugins| plugins.runtime.as_ref()) {
                runtime.close_project(&plugin_id, root.to_path_buf(), kind.to_owned());
            }
        };
        cx.default_global::<OpenProjects>()
            .on_closed(&manifest.id, closed);
    }
}

/// Makes a plugin that was just activated and decorates files a decorator of the
/// workspaces, under its id (decision-33): what they say about its documents goes to the
/// plugin, on its thread.
fn register_decorator(manifest: &Manifest, cx: &mut App) {
    let Some(decorations) = manifest.decorations.clone() else {
        return;
    };
    let plugin_id = manifest.id.clone();
    let decorates =
        move |path: &Path, language: Option<&str>| decorations.decorates(path, language);
    let tell = move |document: u64, news: DocumentNews, cx: &mut App| {
        let plugins = cx.try_global::<Plugins>();
        let Some(runtime) = plugins.and_then(|plugins| plugins.runtime.as_ref()) else {
            return;
        };
        match news {
            DocumentNews::Opened { path, language } => {
                let language = language.map(|language| language.to_string());
                runtime.open_document(&plugin_id, document, path, language);
            }
            DocumentNews::Text { version, text } => {
                runtime.send_document_text(&plugin_id, document, version, text);
            }
            DocumentNews::Visible { first, last } => {
                let lines = (first as u32, last as u32);
                runtime.send_document_visible(&plugin_id, document, lines);
            }
            DocumentNews::Action(action) => {
                runtime.send_document_action(&plugin_id, document, action.to_string());
            }
            DocumentNews::Closed => runtime.close_document(&plugin_id, document),
        }
    };
    let registry = cx.default_global::<DecoratorRegistry>();
    registry.register(&manifest.id, decorates, tell);
}

/// A plugin said what to debug for a run it was asked to have a test debugged in
/// (decision-52): the session starts in a window that has the root of the run among its
/// tests, the one the user is in if it has. What it says for any other run is dropped.
fn debug_test(plugin_id: &str, run: RunId, how: xm_plugin_host::run::RunDebug, cx: &mut App) {
    let taken = cx.default_global::<Tests>().take_debugged(plugin_id, run);
    let Some((root, label)) = taken else {
        return;
    };
    let debug = match convert::run_debug(how) {
        Ok(debug) => debug,
        Err(wrong) => {
            eprintln!("xmide: [{plugin_id}] {label} is not debugged: its arguments: {wrong}");
            return;
        }
    };
    let has_root = |window: &WindowHandle<Workspace>, cx: &App| {
        let workspace = window.read(cx).ok();
        let has = |it: &Workspace| it.test_roots().any(|it| it == (plugin_id, root.as_path()));
        workspace.is_some_and(has)
    };
    let active = cx.active_window().and_then(|window| window.downcast());
    let active = active.filter(|window| has_root(window, cx));
    let workspace = active.or_else(|| {
        let mut windows = cx.windows().into_iter();
        let mut windows = windows.by_ref().filter_map(|window| window.downcast());
        windows.find(|window| has_root(window, cx))
    });
    if let Some(workspace) = workspace {
        let _ = workspace.update(cx, |workspace, window, cx| {
            workspace.debug_as(plugin_id, &root, label, debug, window, cx);
        });
    }
}

/// How the files of the project at `root` are reached, if it is on another machine: a plugin
/// is told nothing of it, and what it reads of that root is read there (decision-73).
fn elsewhere(root: &Path, cx: &App) -> Option<Arc<dyn xm_plugin_host::FolderElsewhere>> {
    cx.try_global::<xm_workspace::FoldersElsewhere>()?
        .of_root(root)
}

/// Makes a plugin that was just activated and finds tests the provider of the tests of its
/// project kinds, under its id (decision-35): what the IDE asks about them goes to the
/// plugin, on its thread.
fn register_tests(manifest: &Manifest, cx: &mut App) {
    let Some(tests) = &manifest.tests else {
        return;
    };
    let plugin_id = manifest.id.clone();
    let ask = move |request: TestRequest, cx: &mut App| {
        let plugins = cx.try_global::<Plugins>();
        let Some(runtime) = plugins.and_then(|plugins| plugins.runtime.as_ref()) else {
            return;
        };
        match request {
            TestRequest::Discover { root, kind } => {
                runtime.set_root_elsewhere(&plugin_id, root.clone(), elsewhere(&root, cx));
                runtime.discover_tests(&plugin_id, root, kind);
            }
            TestRequest::Run { run, root, tests } => {
                runtime.run_tests(&plugin_id, run.0, root, tests);
            }
            TestRequest::Cover { run, root, tests } => {
                runtime.cover_tests(&plugin_id, run.0, root, tests);
            }
            TestRequest::Debug { run, root, test } => {
                runtime.debug_test(&plugin_id, run.0, root, test);
            }
            TestRequest::Cancel(run) => runtime.cancel_test_run(&plugin_id, run.0),
        }
    };
    let registry = cx.default_global::<Tests>();
    if let Err(error) = registry.register(&manifest.id, tests.projects.clone(), ask) {
        eprintln!("xmide: [{}] not asked for tests: {error}", manifest.id);
    } else {
        if tests.debug {
            registry.set_debugs(&manifest.id);
        }
        if tests.coverage {
            registry.set_covers(&manifest.id);
        }
    }
}

/// How the programs of a plugin's kinds of project write problems (decision-76): what is run
/// in those projects is read with it, from its next start.
fn register_problems(manifest: &Manifest, cx: &mut App) {
    use xm_plugin_api::ProblemSeverity;
    use xm_workspace::{ProblemPattern, ProblemPatterns, Severity};

    for contributed in &manifest.problems {
        // A checked manifest has no wrong expression.
        let lines = contributed.lines.iter().map(|line| regex::Regex::new(line));
        let Ok(lines) = lines.collect() else {
            continue;
        };
        cx.default_global::<ProblemPatterns>()
            .register(ProblemPattern {
                owner: manifest.id.clone(),
                projects: contributed.projects.clone(),
                source: contributed.source.clone(),
                severity: match contributed.severity {
                    ProblemSeverity::Error => Severity::Error,
                    ProblemSeverity::Warning => Severity::Warning,
                    ProblemSeverity::Info => Severity::Information,
                    ProblemSeverity::Hint => Severity::Hint,
                },
                lines,
                repeats: contributed.repeat,
            });
    }
}

/// Makes a plugin that was just activated and finds run configurations the provider of
/// those of its project kinds, under its id (decision-36): what the IDE asks goes to the
/// plugin, on its thread.
fn register_run(manifest: &Manifest, cx: &mut App) {
    let Some(run) = &manifest.run else {
        return;
    };
    let plugin_id = manifest.id.clone();
    let ask = move |asked: RunDiscovery, cx: &mut App| {
        let plugins = cx.try_global::<Plugins>();
        if let Some(runtime) = plugins.and_then(|plugins| plugins.runtime.as_ref()) {
            let there = elsewhere(&asked.root, cx);
            runtime.set_root_elsewhere(&plugin_id, asked.root.clone(), there);
            runtime.discover_run_configurations(&plugin_id, asked.root, asked.kind);
        }
    };
    let registry = cx.default_global::<RunConfigurations>();
    if let Err(error) = registry.register(&manifest.id, run.projects.clone(), ask) {
        eprintln!(
            "xmide: [{}] not asked what can be run: {error}",
            manifest.id
        );
    }
}

/// Makes a plugin that was just activated and has profilers a provider of profiles, under its
/// id (decision-92): what the IDE asks goes to the plugin, on its thread.
fn register_profilers(manifest: &Manifest, cx: &mut App) {
    use xm_plugin_host::profiling::Measure;
    if manifest.profilers.is_empty() {
        return;
    }
    let profilers = manifest.profilers.iter().map(|it| Profiler {
        id: it.id.clone(),
        name: it.name.clone(),
        kinds: it.projects.clone(),
        measures: it.measures.iter().map(convert::measure).collect(),
    });
    let plugin_id = manifest.id.clone();
    let ask = move |request: ProfileRequest, cx: &mut App| {
        let plugins = cx.try_global::<Plugins>();
        let runtime = plugins.and_then(|plugins| plugins.runtime.as_ref());
        match (request, runtime) {
            (
                ProfileRequest::Start {
                    profile,
                    profiler,
                    measure,
                    root,
                    configuration,
                },
                Some(runtime),
            ) => {
                let measure = match measure {
                    ProfileMeasure::Cpu => Measure::Cpu,
                    ProfileMeasure::Memory => Measure::Memory,
                };
                let told = convert::run_configuration_told(*configuration);
                let id = &plugin_id;
                runtime.start_profile(id, profile.0, profiler, measure, root, told);
            }
            (ProfileRequest::Stop(profile), Some(runtime)) => {
                runtime.stop_profile(&plugin_id, profile.0);
            }
            (ProfileRequest::Start { profile, .. }, None) => {
                let error = "the plugins are not running".to_string();
                finish_profile(&plugin_id, profile, Err(error), cx);
            }
            (ProfileRequest::Stop(_), None) => {}
        }
    };
    let registry = cx.default_global::<Profilers>();
    if let Err(error) = registry.register(&manifest.id, profilers.collect(), ask) {
        eprintln!("xmide: [{}] not asked for profiles: {error}", manifest.id);
    }
}

/// Makes a plugin that was just activated and is a provider of source control look after the
/// repositories its manifest says the marks of, under its id (decision-82).
fn register_source_control(manifest: &Manifest, cx: &mut App) {
    let Some(scm) = manifest.scm.clone() else {
        return;
    };
    let plugin_id = manifest.id.clone();
    let ask = move |request: SourceControlRequest, cx: &mut App| {
        let plugins = cx.try_global::<Plugins>();
        let Some(runtime) = plugins.and_then(|plugins| plugins.runtime.as_ref()) else {
            let error = "no plugin is running".to_owned();
            match request {
                SourceControlRequest::Act { run, .. }
                | SourceControlRequest::ActOnHistory { run, .. } => {
                    xm_workspace::finish_repository_action(&plugin_id, run, Some(error), cx);
                }
                SourceControlRequest::ReadVersion { request, .. } => {
                    xm_workspace::give_file_version(&plugin_id, request, Err(error), cx);
                }
                SourceControlRequest::ReadHistory { request, .. } => {
                    xm_workspace::give_history(&plugin_id, request, Err(error), cx);
                }
                SourceControlRequest::ReadNames { request, .. } => {
                    xm_workspace::give_names(&plugin_id, request, Err(error), cx);
                }
                _ => {}
            }
            return;
        };
        match request {
            SourceControlRequest::Open {
                repository,
                root,
                marker,
                there,
            } => {
                runtime.set_root_elsewhere(&plugin_id, root.clone(), there);
                runtime.open_repository(&plugin_id, repository.0, root, marker);
            }
            SourceControlRequest::Changed {
                repository,
                files,
                kept,
            } => {
                let changes = xm_plugin_host::scm::RepositoryChanges { files, state: kept };
                runtime.repository_changed(&plugin_id, repository.0, changes);
            }
            SourceControlRequest::Act {
                run,
                repository,
                action,
                targets,
                message,
            } => {
                let targets = targets.into_iter().map(convert::action_target);
                let (run, repository) = (run.0, repository.0);
                runtime.run_repository_action(
                    &plugin_id,
                    run,
                    repository,
                    action,
                    targets.collect(),
                    message,
                );
            }
            SourceControlRequest::ActOnHistory {
                run,
                repository,
                action,
                target,
                file,
            } => {
                let target = convert::history_target(target);
                let (run, repository) = (run.0, repository.0);
                runtime.run_history_action(&plugin_id, run, repository, action, target, file);
            }
            SourceControlRequest::ReadVersion {
                request,
                repository,
                version,
                path,
            } => runtime.read_file_version(&plugin_id, request.0, repository.0, version, path),
            SourceControlRequest::ReadHistory {
                request,
                repository,
                query,
                after,
                count,
            } => {
                let (request, query) = (request.0, convert::history_query(query));
                runtime.read_history(&plugin_id, request, repository.0, query, after, count);
            }
            SourceControlRequest::ReadNames {
                request,
                repository,
            } => runtime.read_names(&plugin_id, request.0, repository.0),
            SourceControlRequest::ChangeSet {
                repository,
                set,
                event,
            } => {
                let event = convert::set_event(event);
                runtime.change_set_event(&plugin_id, repository.0, set, event);
            }
            SourceControlRequest::Close(repository) => {
                runtime.close_repository(&plugin_id, repository.0);
            }
        }
    };
    let registry = cx.default_global::<SourceControl>();
    let (name, patterns) = (scm.name.clone(), scm.markers.clone());
    let actions = scm.actions.iter().map(convert::provider_action).collect();
    let start = scm.start.iter().filter_map(|it| {
        let command = manifest.commands.iter().find(|of| of.id == it.command)?;
        let title = command.title.as_str();
        let title = title.strip_prefix(&format!("{name}: ")).unwrap_or(title);
        let (plugin_id, id) = (manifest.id.clone(), command.id.clone());
        Some(StartAction {
            // The palette has it with the name of the provider, which is known here.
            title: title.to_owned().into(),
            without_folder: it.without_folder,
            run: Rc::new(move |cx| Plugins::run_command(&plugin_id, &id, cx)),
        })
    });
    let start = start.collect();
    let scm = Arc::new(scm);
    let quiet = scm.clone();
    let marks = move |name: &str| scm.marks(name);
    if let Err(error) = registry.register(&manifest.id, &name, patterns, marks, ask) {
        eprintln!(
            "xmide: [{}] looks after no repositories: {error}",
            manifest.id
        );
        return;
    }
    registry.set_actions(&manifest.id, actions);
    registry.set_start(&manifest.id, start);
    registry.set_quiet(&manifest.id, move |path| quiet.is_quiet(path));
    xm_workspace::register_provider_commands(&manifest.id, cx);
    apply_keys(cx);
}

/// Makes the languages of a plugin that was just activated known to the IDE, under the
/// plugin's id: a file with one of a language's names is then a file of that language. Its
/// grammar, if the plugin brings one, is read when the first of them is opened.
fn register_languages(manifest: &Manifest, folder: &Path, cx: &mut App) {
    // Which files a picture is for may be other now: whoever draws them looks again.
    if !manifest.languages.is_empty() {
        cx.default_global::<LanguageIcons>();
    }
    for contributed in &manifest.languages {
        let language = contributed.clone();
        let matches = move |name: &str| language.matches(name);
        let registry = cx.default_global::<LanguageIdRegistry>();
        registry.register(&manifest.id, &contributed.id, matches);
        registry.indent_after(&manifest.id, &contributed.id, &contributed.indent_after);
        let markers = CommentMarkers {
            line: contributed.line_comment.clone(),
            block: contributed.block_comment.clone(),
        };
        registry.comments(&manifest.id, &contributed.id, markers);
        registry.not_closed(&manifest.id, &contributed.id, &contributed.not_closed);
        if let Some(grammar) = &contributed.grammar {
            let name = contributed.name.as_ref().unwrap_or(&contributed.id);
            let grammar = DeclaredGrammar {
                owner: manifest.id.as_str().into(),
                owner_name: manifest.name.clone().into(),
                language: contributed.id.as_str().into(),
                language_name: name.clone(),
                file: folder.join(&grammar.file),
                grammar_name: grammar.name.clone(),
                highlights: folder.join(&grammar.highlights),
                injections: grammar.injections.as_ref().map(|it| folder.join(it)),
            };
            cx.default_global::<GrammarRegistry>().register(grammar);
        }
    }
}

/// Declares the language servers of a plugin that was just activated, under the plugin's id:
/// the workspaces run them for the files of their languages (decision-29).
fn register_language_servers(manifest: &Manifest, folder: &Path, cx: &mut App) {
    for contributed in &manifest.language_servers {
        let program = contributed.program_path(folder);
        let server = DeclaredLanguageServer {
            owner: manifest.id.as_str().into(),
            owner_name: manifest.name.clone().into(),
            id: contributed.id.as_str().into(),
            languages: contributed.languages.clone(),
            projects: contributed.projects.clone(),
            program: program.to_string_lossy().into_owned(),
            args: contributed.args.clone(),
            install: contributed.install.clone(),
            // A checked manifest has nothing in them that JSON cannot say.
            settings: contributed
                .settings
                .as_ref()
                .map(|settings| serde_json::to_value(settings).unwrap_or_default()),
            check_again: contributed.check_again.clone(),
        };
        cx.default_global::<LanguageServerRegistry>()
            .register(server);
        if contributed.commands.is_empty() && contributed.experimental.is_none() {
            continue;
        }
        // What the plugin runs of it (decision-84): given to it on its thread.
        let plugin_id = manifest.id.clone();
        let run = move |given: GivenCommand, answer: CommandAnswer, cx: &mut App| {
            cx.update_global::<Plugins, _>(|plugins, _| {
                let Some(runtime) = &plugins.runtime else {
                    return;
                };
                plugins.requests_sent += 1;
                let (token, root) = (plugins.requests_sent, given.root.to_string_lossy());
                let (server, command) = (&given.server, &given.command);
                runtime.run_server_command(
                    &plugin_id,
                    token,
                    server,
                    &root,
                    command,
                    &given.arguments,
                );
                plugins.commands_given.push((token, answer));
            });
        };
        let client = ClientCommands {
            commands: contributed.commands.clone(),
            // A checked manifest has nothing in it that JSON cannot say.
            experimental: contributed
                .experimental
                .as_ref()
                .map(|it| serde_json::to_value(it).unwrap_or_default()),
            run: Rc::new(run),
        };
        cx.default_global::<LanguageServerRegistry>()
            .set_client_commands(&manifest.id, &contributed.id, client);
    }
}

/// Makes known where the debuggers of a plugin that was just activated can stop, under the
/// plugin's id: breakpoints can be set in the files of those languages (decision-30). Those
/// that have a debug adapter are declared too, so they can be started (decision-34).
fn register_debuggers(manifest: &Manifest, folder: &Path, cx: &mut App) {
    let languages = manifest
        .debuggers
        .iter()
        .flat_map(|debugger| &debugger.languages);
    for language in languages {
        cx.default_global::<BreakpointLanguages>()
            .register(&manifest.id, language);
    }
    for contributed in &manifest.debuggers {
        let Some(adapter) = &contributed.adapter else {
            continue;
        };
        let configuration = |configuration: &DebugConfiguration| {
            let filled = configuration.clone();
            let arguments: DebugArguments = std::rc::Rc::new(move |value_of| {
                let arguments = filled.arguments_with(|variable| value_of(variable));
                // A checked manifest has nothing in them that JSON cannot say.
                serde_json::to_value(arguments).unwrap_or_default()
            });
            DeclaredDebugConfiguration {
                name: configuration.name.clone().into(),
                start: match configuration.request {
                    DebugRequest::Launch => DebugStart::Launch,
                    DebugRequest::Attach => DebugStart::Attach,
                },
                arguments,
            }
        };
        let debugger = DeclaredDebugger {
            owner: manifest.id.as_str().into(),
            owner_name: manifest.name.clone().into(),
            id: contributed.id.as_str().into(),
            languages: contributed.languages.clone(),
            program: adapter.program_path(folder).to_string_lossy().into_owned(),
            args: adapter.args.clone(),
            install: adapter.install.clone(),
            configurations: adapter.configurations.iter().map(configuration).collect(),
            launch: DebugLaunchFields {
                program: adapter.launch.program.clone(),
                args: adapter.launch.args.clone(),
                cwd: adapter.launch.cwd.clone(),
                env: adapter.launch.env.clone(),
                env_as_list: adapter.launch.env_as_list,
            },
            attach: adapter.attach.clone().map(|told| -> DebugAttach {
                std::rc::Rc::new(move |process, value_of| {
                    let arguments = told.arguments_with(process, |variable| value_of(variable));
                    serde_json::to_value(arguments).unwrap_or_default()
                })
            }),
            // Checked when the manifest was read.
            ready: adapter
                .ready
                .as_deref()
                .and_then(|line| regex::Regex::new(line).ok()),
            apply_changes: adapter.apply_changes.clone(),
        };
        cx.default_global::<DebuggerRegistry>().register(debugger);
    }
}

/// Writes what plugins set, after what else they asked in the same moment: the last value of
/// each setting, and the file once.
fn write_settings_soon(cx: &mut App) {
    cx.spawn(async move |cx| {
        // An error is that the IDE is quitting.
        let _ = cx.update(|cx| {
            cx.update_global::<Plugins, _>(|plugins, cx| plugins.write_settings(cx));
        });
    })
    .detach();
}

/// Takes what a plugin contributed out of the IDE when it is unloaded: its commands are no
/// longer actions, their keys are free, its views are no longer side panels, its editors
/// no longer open files, its project kinds have no roots, its languages have no files,
/// its language servers are no longer declared, which stops them, and its debuggers no
/// longer allow breakpoints, and its agents are not offered. A
/// window showing one of its views goes back to its first panel, and the files open in its
/// editors are opened again as text.
/// The plugin's settings, in Preferences and in the settings files from now on.
fn register_settings(manifest: &Manifest, cx: &mut App) {
    let Some(settings) = xm_settings::Settings::global(cx) else {
        return;
    };
    let contributed = manifest.settings.iter();
    let all = contributed.map(|it| convert::setting(manifest.setting_key(it), it));
    let (id, name) = (manifest.id.as_str(), manifest.name.as_str());
    let added = settings.update(cx, |settings, cx| {
        settings.add_plugin(id, name, all.collect(), cx)
    });
    if let Err(error) = added {
        let text = format!("The settings of {name} cannot be used: {error:?}");
        let notification = Notification::new(NotificationLevel::Error, "Plugins", text);
        xm_workspace::notify(notification, cx);
    }
}

/// Gives the plugin the values of its settings: the user's and those of each open project.
fn give_settings(manifest: &Manifest, cx: &mut App) {
    let runtime = cx
        .try_global::<Plugins>()
        .and_then(|it| it.runtime.as_ref());
    let (Some(runtime), Some(settings)) = (runtime, xm_settings::Settings::global(cx)) else {
        return;
    };
    if manifest.settings.is_empty() {
        return;
    }
    let settings = settings.read(cx);
    let projects = settings.projects().map(Some);
    let places = std::iter::once(None).chain(projects);
    let in_place = |place: Option<std::sync::Arc<Path>>| {
        let values = manifest.settings.iter().filter_map(|it| {
            let value = settings.value(&manifest.setting_key(it), place.as_deref())?;
            Some((it.key.clone(), convert::setting_value(value)))
        });
        let values = values.collect();
        (place.map(|it| it.to_path_buf()), values)
    };
    runtime.set_settings(&manifest.id, places.map(in_place).collect());
}

/// Gives the running plugins the values of their settings again when one of them changes.
fn give_settings_when_changed(cx: &mut App) {
    let Some(settings) = xm_settings::Settings::global(cx) else {
        return;
    };
    cx.subscribe(&settings, |_, event, cx| {
        let xm_settings::SettingsEvent::Changed { keys, .. } = event else {
            return;
        };
        let active = cx.try_global::<Plugins>().map(|it| it.active.as_slice());
        let changed: Vec<Manifest> = active
            .unwrap_or_default()
            .iter()
            .map(|it| &it.manifest)
            .filter(|manifest| {
                let id = format!("{}.", manifest.id);
                keys.iter().any(|key| key.starts_with(&id))
            })
            .cloned()
            .collect();
        for manifest in &changed {
            give_settings(manifest, cx);
        }
    })
    .detach();
}

/// What the plugin leaves out of the project while it is active, as the user's settings do.
fn register_excludes(manifest: &Manifest, cx: &mut App) {
    let excludes = &manifest.excludes;
    if !excludes.files.is_empty() || !excludes.search.is_empty() {
        let (files, search) = (excludes.files.clone(), excludes.search.clone());
        xm_workspace::PluginExcludes::register(&manifest.id, files, search, cx);
    }
}

fn unregister_contributions(manifest: &Manifest, cx: &mut App) {
    xm_workspace::PluginExcludes::unregister(&manifest.id, cx);
    if let Some(settings) = xm_settings::Settings::global(cx) {
        settings.update(cx, |settings, cx| settings.remove_plugin(&manifest.id, cx));
    }
    let commands = manifest.commands.iter();
    let commands = commands.map(|it| format!("{}.{}", manifest.id, it.id));
    let of_provider = xm_workspace::provider_commands(&manifest.id, cx);
    let commands: Vec<String> = commands.chain(of_provider).collect();
    cx.update_global::<ActionRegistry, _>(|registry, cx| {
        for action_id in commands {
            let unbound =
                cx.update_global::<Keymap, _>(|keymap, cx| keymap.unbind(&action_id, registry, cx));
            if let Err(error) = unbound {
                eprintln!(
                    "xmide: [{}] {action_id} keeps its key: {error}",
                    manifest.id
                );
            }
            registry.unregister(&action_id);
        }
    });
    apply_keys(cx);
    for contributed in &manifest.views {
        let registry = panel_registry(contributed.location, cx);
        registry.unregister(&format!("{}.{}", manifest.id, contributed.id));
    }
    for contributed in &manifest.editors {
        let registry = cx.default_global::<CustomEditorRegistry>();
        registry.unregister(&format!("{}.{}", manifest.id, contributed.id));
    }
    cx.default_global::<OwnerIcons>()
        .unregister_owner(&manifest.id);
    if !manifest.projects.is_empty() {
        cx.default_global::<ProjectKindRegistry>()
            .unregister_owner(&manifest.id);
        cx.default_global::<OpenProjects>()
            .unregister_owner(&manifest.id);
    }
    if !manifest.languages.is_empty() {
        cx.default_global::<LanguageIcons>()
            .unregister_owner(&manifest.id);
        cx.default_global::<LanguageIdRegistry>()
            .unregister_owner(&manifest.id);
        cx.default_global::<GrammarRegistry>()
            .unregister_owner(&manifest.id);
    }
    if !manifest.language_servers.is_empty() {
        cx.default_global::<LanguageServerRegistry>()
            .unregister_owner(&manifest.id);
    }
    if !manifest.debuggers.is_empty() {
        cx.default_global::<BreakpointLanguages>()
            .unregister_owner(&manifest.id);
        cx.default_global::<DebuggerRegistry>()
            .unregister_owner(&manifest.id);
    }
    agents::unregister(manifest, cx);
    if manifest.decorations.is_some() {
        xm_workspace::unregister_decorator(&manifest.id, cx);
    }
    if manifest.suggestions.is_some() {
        xm_workspace::unregister_suggestions(&manifest.id, cx);
    }
    if manifest.tests.is_some() {
        cx.default_global::<Tests>().unregister_owner(&manifest.id);
    }
    if !manifest.problems.is_empty() {
        cx.default_global::<xm_workspace::ProblemPatterns>()
            .unregister_owner(&manifest.id);
    }
    if manifest.run.is_some() {
        let registry = cx.default_global::<RunConfigurations>();
        registry.unregister_owner(&manifest.id);
    }
    if !manifest.profilers.is_empty() {
        cx.default_global::<Profilers>()
            .unregister_owner(&manifest.id);
    }
    if manifest.scm.is_some() {
        let all = cx.default_global::<SourceControl>();
        all.unregister_owner(&manifest.id);
    }
    cx.refresh_windows();
}

/// Sets the [`Plugins`] global and starts loading the plugins of the user's plugins folder in
/// the background. The [`ActionRegistry`] and [`Keymap`] globals must be set before.
pub fn init(cx: &mut App) {
    init_in(xm_plugin_host::plugins_dir(), cx);
}

/// [`init`] with the plugins of another folder, or with none.
pub fn init_in(plugins_dir: Option<PathBuf>, cx: &mut App) {
    let (sender, events) = async_channel::unbounded();
    let runtime = plugins_dir.clone().and_then(|folder| {
        // The receiver lives as long as the application, so sending only fails at exit.
        let on_event = move |event| drop(sender.send_blocking(event));
        PluginRuntime::start(folder, on_event)
            .inspect_err(|error| eprintln!("xmide: cannot start the plugin thread: {error}"))
            .ok()
    });
    // A plugin command, from the palette or its key: handed to the plugin thread.
    cx.on_action(|action: &RunPluginCommand, cx| {
        xm_workspace::user_gave_command(cx);
        Plugins::run_command(&action.plugin_id, &action.command_id, cx);
    });
    manage::handle_actions(cx);
    give_settings_when_changed(cx);
    cx.set_global(xm_workspace::InstalledPlugins::new(manage::installed));
    cx.set_global(Plugins {
        // Without a runtime nothing will ever be reported: there is nothing to wait for.
        ready: runtime.is_none(),
        runtime,
        plugins_dir,
        ..Plugins::default()
    });
    cx.update_global::<Plugins, _>(|plugins, cx| plugins.tell_loading(cx));

    // Quitting does not drop globals: without this the sidecars would outlive the IDE.
    // Dropping the runtime waits for a plugin call in progress, so it is done off this
    // thread, within the short time an application is given to quit.
    cx.on_app_quit(|cx| {
        let runtime = cx.global_mut::<Plugins>().runtime.take();
        cx.background_spawn(async move { drop(runtime) })
    })
    .detach();

    cx.spawn(async move |cx| {
        while let Ok(event) = events.recv().await {
            let applied = cx.update(|cx| {
                cx.update_global::<Plugins, _>(|plugins, cx| plugins.apply(event, cx));
            });
            if applied.is_err() {
                return;
            }
        }
        let _ = cx.update(|cx| cx.update_global::<Plugins, _>(Plugins::stopped));
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui::{Render, TestAppContext, actions, div, prelude::*};
    use xm_workspace::NotificationCenter;

    use super::*;

    actions!(plugins_test, [Core]);

    const MANIFEST: &str = r#"
        id = "acme.hello"
        name = "Hello"
        version = "1.0.0"
        api_version = "0.1"
        entry = "hello.wasm"

        [[contributes.commands]]
        id = "greet"
        title = "Hello: Greet"
        key = "cmd-alt-g"

        [[contributes.commands]]
        id = "taken"
        title = "Hello: Taken"
        key = "cmd-b"

        [[contributes.commands]]
        id = "odd"
        title = "Hello: Odd"
        key = "cmd-nope-g"

        [contributes.scm]
        name = "Decks"
        markers = [".deck"]

        [[contributes.scm.actions]]
        id = "greet"
        title = "Shuffle"
        on = "repository"
    "#;

    fn apply(event: PluginEvent, cx: &mut TestAppContext) {
        cx.update(|cx| cx.update_global::<Plugins, _>(|plugins, cx| plugins.apply(event, cx)));
    }

    /// The notifications on screen, as `level source: text`.
    fn notifications(cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            let center = NotificationCenter::global(cx);
            let center = center.read(cx);
            let line = |(_, shown): (u64, &Notification)| {
                format!("{:?} {}: {}", shown.level, shown.source, shown.text)
            };
            center.shown().map(line).collect()
        })
    }

    #[gpui::test]
    fn debuggers_with_an_adapter_can_be_started_while_their_plugin_is_active(
        cx: &mut TestAppContext,
    ) {
        let manifest = r#"
            id = "acme.debug"
            name = "Debug"
            version = "1.0.0"
            api_version = "0.1"
            entry = "debug.wasm"
            capabilities = ["process"]

            [[contributes.languages]]
            id = "card"
            patterns = ["*.card"]

            [[contributes.debuggers]]
            id = "only-breakpoints"
            languages = ["card"]

            [[contributes.debuggers]]
            id = "cards"
            languages = ["card"]
            program = "bin/card-dap"
            args = ["--stdio"]
            apply-changes = "hotReload"

            [contributes.debuggers.attach]
            process = "processId"
            [contributes.debuggers.attach.arguments]
            cwd = "${root}"

            [[contributes.debuggers.configurations]]
            name = "Attach"
            request = "attach"
            [contributes.debuggers.configurations.arguments]
            program = "${file}"
            cwd = "${root}"
            port = 4711
        "#;
        let manifest = Manifest::parse(manifest).unwrap();
        cx.update(|cx| {
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            register_debuggers(&manifest, Path::new("/plugins/debug"), cx);
            assert!(cx.global::<BreakpointLanguages>().allows("card"));
            let [debugger] = cx.global::<DebuggerRegistry>().debuggers() else {
                panic!("not one debugger");
            };
            assert_eq!((&*debugger.owner, &*debugger.id), ("acme.debug", "cards"));
            assert_eq!(debugger.owner_name, "Debug");
            assert_eq!(debugger.languages, ["card"]);
            assert_eq!(debugger.program, "/plugins/debug/bin/card-dap");
            assert_eq!(debugger.args, ["--stdio"]);
            assert_eq!(debugger.apply_changes.as_deref(), Some("hotReload"));
            let [attach] = &debugger.configurations[..] else {
                panic!("not one configuration");
            };
            assert_eq!(
                (attach.name.as_ref(), attach.start),
                ("Attach", DebugStart::Attach)
            );
            let arguments = (attach.arguments)(&|variable| format!("<{variable}>"));
            let expected = serde_json::json!({"program": "<file>", "cwd": "<root>", "port": 4711});
            assert_eq!(arguments, expected);
            // What its adapter is told to attach to a process the user chose.
            let told = debugger.attach.as_ref().expect("it says how");
            let arguments = told(41, &|variable| format!("<{variable}>"));
            assert_eq!(
                arguments,
                serde_json::json!({"processId": 41, "cwd": "<root>"})
            );

            unregister_contributions(&manifest, cx);
            assert!(cx.global::<DebuggerRegistry>().debuggers().is_empty());
            assert!(!cx.global::<BreakpointLanguages>().allows("card"));
        });
    }

    #[gpui::test]
    fn how_a_plugin_says_problems_are_written_is_known_while_it_is_active(cx: &mut TestAppContext) {
        use xm_workspace::{ProblemPatterns, Severity};
        let manifest = r#"
            id = "acme.cards"
            name = "Cards"
            version = "1.0.0"
            api_version = "0.1"

            [[contributes.projects]]
            id = "deck"
            markers = ["cards.toml"]

            [[contributes.problems]]
            projects = ["deck"]
            source = "card-check"
            lines = ['^(?<file>.+)$', '^ (?<line>\d+) (?<message>.+)$']
            severity = "info"
            repeat = true
        "#;
        let manifest = Manifest::parse(manifest).unwrap();
        cx.update(|cx| {
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            register_problems(&manifest, cx);
            let known: Vec<_> = cx.global::<ProblemPatterns>().iter().cloned().collect();
            let [known] = &known[..] else {
                panic!("not one");
            };
            assert_eq!(
                (&*known.owner, &*known.source),
                ("acme.cards", "card-check")
            );
            assert_eq!(known.projects, ["deck"]);
            assert_eq!(
                (known.severity, known.repeats),
                (Severity::Information, true)
            );
            assert!(known.lines[1].is_match(" 3 torn"));
            unregister_contributions(&manifest, cx);
            assert_eq!(cx.global::<ProblemPatterns>().iter().count(), 0);
        });
    }

    #[gpui::test]
    fn a_plugins_question_is_answered_once_and_goes_with_the_plugin(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Plugins::default()));
        let ask = |id: NotificationId, cx: &mut TestAppContext| {
            let question = PluginEvent::Notification {
                plugin_id: "acme.hello".into(),
                id,
                level: MessageLevel::Info,
                message: format!("Question {id}"),
                actions: vec!["Yes".into(), "No".into()],
            };
            apply(question, cx);
        };
        let asking = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let shown = &cx.global::<Plugins>().notifications;
                shown.iter().map(|shown| shown.id).collect::<Vec<_>>()
            })
        };
        ask(10, cx);
        ask(11, cx);
        assert_eq!(
            notifications(cx),
            [
                "Info acme.hello: Question 10",
                "Info acme.hello: Question 11"
            ]
        );
        let buttons = cx.update(|cx| {
            let center = NotificationCenter::global(cx);
            let center = center.read(cx);
            center
                .shown()
                .map(|(_, shown)| shown.actions.len())
                .collect::<Vec<_>>()
        });
        assert_eq!(buttons, [2, 2]);

        // The answer to the first is taken (there is no plugin thread here to send it to).
        cx.update(|cx| {
            let center = NotificationCenter::global(cx);
            center.update(cx, |center, cx| center.answer(0, 1, cx));
        });
        cx.run_until_parked();
        assert_eq!(asking(cx), [11]);

        // Unloaded: the other question is taken off the screen, with nobody told.
        let unloaded = PluginEvent::Unloaded {
            plugin_id: "acme.hello".into(),
        };
        apply(unloaded, cx);
        cx.run_until_parked();
        assert!(notifications(cx).is_empty());
        assert!(asking(cx).is_empty());
    }

    #[gpui::test]
    fn what_a_plugin_asks_goes_with_its_answer_or_with_the_plugin(cx: &mut TestAppContext) {
        use xm_plugin_host::questions::{ChoiceQuestion, TextMessage, TextQuestion};
        cx.update(|cx| {
            xm_theme::init(cx);
            cx.set_global(Plugins::default());
        });
        let change = |id: QuestionId, change, cx: &mut TestAppContext| {
            let plugin_id = "acme.hello".into();
            apply(
                PluginEvent::Question {
                    plugin_id,
                    id,
                    change,
                },
                cx,
            );
            cx.run_until_parked();
        };
        let asking = |cx: &mut TestAppContext| {
            cx.read(|cx| {
                let asked = cx.global::<Plugins>().questions.iter();
                let is_shown = |it: &&PluginQuestion| it.popup.upgrade().is_some();
                asked.filter(is_shown).map(|it| it.id).collect::<Vec<_>>()
            })
        };
        let text = || {
            QuestionChange::AskText(TextQuestion {
                title: "The name".into(),
                value: "a".into(),
                placeholder: None,
            })
        };
        // With no window nobody is asked, and nothing stays.
        change(1, text(), cx);
        cx.read(|cx| assert!(cx.global::<Plugins>().questions.is_empty()));

        let (_workspace, cx) = cx.add_window_view(Workspace::new);
        change(2, text(), cx);
        assert_eq!(asking(cx), [2]);
        let message = TextMessage {
            level: MessageLevel::Error,
            text: "It is taken".into(),
        };
        change(2, QuestionChange::Message(Some(message)), cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(asking(cx), [2], "it cannot be answered with an error");
        change(2, QuestionChange::Message(None), cx);
        cx.simulate_keystrokes("enter");
        assert_eq!(asking(cx), [0; 0]);

        // A new one takes the place of the last.
        change(3, text(), cx);
        let list = ChoiceQuestion {
            title: "Which".into(),
            choices: Vec::new(),
            several: false,
        };
        change(4, QuestionChange::AskChoice(list), cx);
        assert_eq!(asking(cx), [4]);
        change(4, QuestionChange::Close, cx);
        assert_eq!(asking(cx), [0; 0]);
        change(5, text(), cx);
        let plugin_id = "acme.hello".into();
        apply(PluginEvent::Unloaded { plugin_id }, cx);
        cx.run_until_parked();
        cx.read(|cx| assert!(cx.global::<Plugins>().questions.is_empty()));
    }

    #[gpui::test]
    fn a_plugins_progress_is_shown_changed_and_closed_only_by_that_plugin(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Plugins::default()));
        let progress = |plugin_id: &str, id: NotificationId, change, cx: &mut TestAppContext| {
            let plugin_id = plugin_id.into();
            apply(
                PluginEvent::Progress {
                    plugin_id,
                    id,
                    change,
                },
                cx,
            );
            cx.run_until_parked();
        };
        let shown = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let center = NotificationCenter::global(cx);
                let center = center.read(cx);
                let line = |(_, shown): (u64, &Notification)| {
                    let progress = shown.progress.as_ref().unwrap();
                    let message = progress.message.as_ref().map(ToString::to_string);
                    format!("{}: {:?} {:?}", shown.text, message, progress.percentage)
                };
                center.shown().map(line).collect::<Vec<_>>()
            })
        };
        let show = |title: &str| ProgressChange::Show {
            title: title.into(),
            message: None,
            percentage: None,
            cancellable: true,
        };
        let update = ProgressChange::Update {
            message: Some("1 of 2".into()),
            percentage: Some(50),
        };

        progress("acme.hello", 20, show("Counting"), cx);
        assert_eq!(shown(cx), ["Counting: None None"]);
        // Another plugin cannot change or close it, even naming its id.
        progress("acme.other", 20, update.clone(), cx);
        progress("acme.other", 20, ProgressChange::Close, cx);
        assert_eq!(shown(cx), ["Counting: None None"]);
        progress("acme.hello", 20, update.clone(), cx);
        assert_eq!(shown(cx), ["Counting: Some(\"1 of 2\") Some(50)"]);
        progress("acme.hello", 20, ProgressChange::Close, cx);
        assert!(shown(cx).is_empty());
        // Changes after it is gone are ignored.
        progress("acme.hello", 20, update, cx);
        assert!(shown(cx).is_empty());

        // Work of a plugin that is unloaded goes with it.
        progress("acme.hello", 21, show("Sorting"), cx);
        assert_eq!(shown(cx).len(), 1);
        let unloaded = PluginEvent::Unloaded {
            plugin_id: "acme.hello".into(),
        };
        apply(unloaded, cx);
        cx.run_until_parked();
        assert!(shown(cx).is_empty());
        assert!(cx.read(|cx| cx.global::<Plugins>().notifications.is_empty()));
    }

    #[gpui::test]
    fn each_process_of_a_plugin_has_an_output_channel(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Plugins::default()));
        let started = |plugin: &str, process, program: &str, cx: &mut TestAppContext| {
            let event = PluginEvent::ProcessStarted {
                plugin_id: plugin.into(),
                process,
                program: program.into(),
                args: vec!["build".into(), "--release".into()],
            };
            apply(event, cx);
        };
        let printed = |process, stream, bytes: &[u8], cx: &mut TestAppContext| {
            let event = PluginEvent::ProcessOutput {
                plugin_id: "acme.hello".into(),
                process,
                stream,
                bytes: bytes.to_vec(),
            };
            apply(event, cx);
        };
        let exited = |process, code, cx: &mut TestAppContext| {
            let event = PluginEvent::ProcessExited {
                plugin_id: "acme.hello".into(),
                process,
                code,
            };
            apply(event, cx);
        };
        // (title, text) of each channel.
        let channels = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let channels = cx.default_global::<OutputChannels>();
                let shown = |(id, title): (&SharedString, &SharedString)| {
                    (title.to_string(), channels.text(id).unwrap())
                };
                channels.iter().map(shown).collect::<Vec<_>>()
            })
        };
        let channel = |title: &str, text: &str| (title.to_owned(), text.to_owned());

        // Named after the plugin and the program, without the program's folder. Both
        // streams go to it as they arrive, and a character cut in two is shown once it is whole.
        started("acme.hello", 1, "/usr/local/bin/cargo", cx);
        started("acme.hello", 2, "make", cx);
        started("acme.other", 1, "make", cx);
        printed(1, OutputStream::Stdout, b"caf\xc3", cx);
        printed(1, OutputStream::Stderr, b"warning\n", cx);
        printed(1, OutputStream::Stdout, b"\xa9\n", cx);
        // Of one started in the background, which was not announced.
        printed(7, OutputStream::Stdout, b"not shown", cx);
        exited(7, Some(0), cx);
        let first = "acme.hello: cargo build --release";
        let all = [
            channel(first, "cafwarning\n\u{e9}\n"),
            channel("acme.hello: make build --release", ""),
            channel("acme.other: make build --release", ""),
        ];
        assert_eq!(channels(cx), all);

        // Its end is said, after what it had not finished printing; the channel stays.
        printed(1, OutputStream::Stdout, b"half a line", cx);
        exited(1, Some(2), cx);
        exited(2, None, cx);
        let ended = "cafwarning\n\u{e9}\nhalf a line\n[The process exited with code 2.]\n";
        assert_eq!(channels(cx)[0], channel(first, ended));
        assert_eq!(channels(cx)[1].1, "\n[The process was killed.]\n");

        // Only the last ones that ended keep theirs; one that runs does, however old.
        started("acme.hello", 3, "sleep", cx);
        for process in 4..4 + MAX_ENDED_PROCESSES as u64 {
            started("acme.hello", process, "true", cx);
            exited(process, Some(0), cx);
        }
        let titles = |cx: &mut TestAppContext| {
            let titles = channels(cx).into_iter().map(|(title, _)| title);
            titles.collect::<Vec<_>>()
        };
        let mut left = vec!["acme.other: make build --release".to_owned()];
        left.push("acme.hello: sleep build --release".into());
        left.extend(vec![
            "acme.hello: true build --release".to_owned();
            MAX_ENDED_PROCESSES
        ]);
        assert_eq!(titles(cx), left);

        // A long command line is cut. Unloaded, a plugin's channels go with it.
        let long = "x".repeat(MAX_COMMAND_LENGTH);
        started("acme.other", 2, &long, cx);
        let cut = format!("acme.other: {}\u{2026}", &long[1..]);
        assert_eq!(titles(cx).last(), Some(&cut));
        let unloaded = PluginEvent::Unloaded {
            plugin_id: "acme.hello".into(),
        };
        apply(unloaded, cx);
        assert_eq!(titles(cx), [left[0].clone(), cut]);
    }

    #[gpui::test]
    fn a_plugin_writes_in_a_channel_of_its_own(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
        });
        let mut plugins = Plugins::default();
        let mut write = |plugin_id: &str, text: &str, cx: &mut TestAppContext| {
            let (plugin_id, text) = (plugin_id.to_owned(), text.to_owned());
            cx.update(|cx| plugins.apply(PluginEvent::Output { plugin_id, text }, cx));
        };
        for (plugin, text) in [
            ("acme.git", "/deck> git st"),
            ("acme.hello", "hello\n"),
            ("acme.git", "atus\n"),
        ] {
            write(plugin, text, cx);
        }
        let texts = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let channels = cx.default_global::<OutputChannels>();
                let text = |(id, title): (&SharedString, &SharedString)| {
                    (title.to_string(), channels.text(id).unwrap())
                };
                channels.iter().map(text).collect::<Vec<_>>()
            })
        };
        let git = ("acme.git".to_owned(), "/deck> git status\n".to_owned());
        let hello = ("acme.hello".to_owned(), "hello\n".to_owned());
        assert_eq!(texts(cx), [git, hello.clone()]);
        // It has the name of the plugin once that is known.
        let manifest = r#"
            id = "acme.git"
            name = "Git"
            version = "1.0.0"
            api_version = "0.1"
            entry = "git.wasm"
        "#;
        let activated = PluginEvent::Activated {
            manifest: Box::new(Manifest::parse(manifest).unwrap()),
            folder: PathBuf::from("/plugins/git"),
            icon: None,
        };
        cx.update(|cx| plugins.apply(activated, cx));
        let of_git = PluginEvent::Output {
            plugin_id: "acme.git".into(),
            text: "/deck> git log\n".into(),
        };
        cx.update(|cx| plugins.apply(of_git, cx));
        let text = "/deck> git status\n/deck> git log\n".to_owned();
        assert_eq!(texts(cx)[0], ("Git".to_owned(), text));
        // It goes with the plugin.
        let plugin_id = "acme.git".to_owned();
        cx.update(|cx| plugins.apply(PluginEvent::Unloaded { plugin_id }, cx));
        assert_eq!(texts(cx), [hello]);
    }

    #[gpui::test]
    fn a_plugins_settings_are_there_while_it_is_active(cx: &mut TestAppContext) {
        let folder =
            std::env::temp_dir().join(format!("xm_plugins-settings-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("settings.toml");
        std::fs::write(&file, "acme.lint.jobs = 8\n").unwrap();
        cx.update(|cx| {
            xm_settings::Settings::init(xm_settings::SettingsRegistry::default(), Some(file), cx);
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        let manifest = r#"
            id = "acme.lint"
            name = "Lint"
            version = "1.0.0"
            api_version = "0.1"
            entry = "lint.wasm"

            [contributes.excludes]
            files = [".lint-cache/"]
            search = ["*.lint.json"]

            [[contributes.settings]]
            key = "jobs"
            type = "integer"
            min = 1
            default = 4
            description = "How many at once."

            [[contributes.settings]]
            key = "ratio"
            type = "number"
            default = 0.5
            description = "A share."
        "#;
        let manifest = Box::new(Manifest::parse(manifest).unwrap());
        let activated = PluginEvent::Activated {
            manifest,
            folder: PathBuf::from("/plugins/lint"),
            icon: None,
        };
        apply(activated, cx);
        // Its setting, as the file says, and with the bounds it was given or none.
        let state = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let settings = xm_settings::Settings::global(cx).unwrap();
                let settings = settings.read(cx);
                let kind = settings
                    .registry()
                    .get("acme.lint.ratio")
                    .map(|it| it.kind.clone());
                let problems = settings.problems().count();
                (settings.get::<i64>("acme.lint.jobs", None), kind, problems)
            })
        };
        let any = xm_settings::Kind::Number {
            min: f64::MIN,
            max: f64::MAX,
        };
        assert_eq!(state(cx), (Some(8), Some(any), 0));
        // What it leaves out, too.
        let excludes = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let all = cx.try_global::<xm_workspace::PluginExcludes>()?;
                let (files, search) = all.of_owner("acme.lint")?;
                Some((files.to_vec(), search.to_vec()))
            })
        };
        let left_out = (
            vec![".lint-cache/".to_owned()],
            vec!["*.lint.json".to_owned()],
        );
        assert_eq!(excludes(cx), Some(left_out));
        let unloaded = PluginEvent::Unloaded {
            plugin_id: "acme.lint".into(),
        };
        apply(unloaded, cx);
        assert_eq!(state(cx), (None, None, 0), "kept in the file, and quiet");
        assert_eq!(excludes(cx), None);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn each_setting_that_was_not_written_is_told_however_they_come(cx: &mut TestAppContext) {
        let folder =
            std::env::temp_dir().join(format!("xm_plugins-not-written-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("settings.toml");
        cx.update(|cx| {
            let registry = xm_settings::SettingsRegistry::default();
            xm_settings::Settings::init(registry, Some(file.clone()), cx);
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        let settings = ["jobs", "ratio"].map(|key| {
            format!(
                "[[contributes.settings]]\nkey = \"{key}\"\ntype = \"integer\"\ndefault = 4\n\
                 description = \"A number.\"\n"
            )
        });
        let manifest = format!(
            "id = \"acme.lint\"\nname = \"Lint\"\nversion = \"1.0.0\"\napi_version = \"0.1\"\n\
             entry = \"lint.wasm\"\n{}",
            settings.concat()
        );
        let activated = PluginEvent::Activated {
            manifest: Box::new(Manifest::parse(&manifest).unwrap()),
            folder: PathBuf::from("/plugins/lint"),
            icon: None,
        };
        apply(activated, cx);
        // One call of the plugin sets both. What it sets is written when the event loop gets to
        // it: on a busy machine before the second is there.
        let set = |jobs: i64, ratio: i64, is_apart: bool, cx: &mut TestAppContext| {
            for (key, value) in [("jobs", jobs), ("ratio", ratio)] {
                let written = PluginEvent::SettingWritten {
                    plugin_id: "acme.lint".into(),
                    key: key.into(),
                    value: xm_plugin_api::SettingValue::Integer(value),
                };
                apply(written, cx);
                if is_apart {
                    cx.run_until_parked();
                }
            }
            cx.run_until_parked();
        };
        let mut told = Vec::new();
        for is_apart in [true, false] {
            // The second time it is known, and another reason is told again. The first one of the
            // second round is the last one of the first, with a write that went well between.
            let broken = match is_apart {
                true => ["not = = toml", "not = = toml", "[not"],
                false => ["[not", "[not", "not = = toml"],
            };
            for (at, broken) in broken.iter().enumerate() {
                std::fs::write(&file, broken).unwrap();
                set(1, 2, is_apart != (at == 1), cx);
                match is_apart {
                    _ if at == 1 => {}
                    true => told.extend(["jobs", "ratio"]),
                    false => told.push("jobs, acme.lint.ratio"),
                }
                let texts = notifications(cx);
                assert_eq!(texts.len(), told.len(), "{texts:?}");
                for (text, names) in texts.iter().zip(&told) {
                    let start = format!("Error Plugins: acme.lint.{names} could not be written");
                    assert!(text.starts_with(&start), "{text}");
                }
                assert_eq!(&std::fs::read_to_string(&file).unwrap(), broken);
            }

            // What is set last holds, and what fails after that is told again.
            std::fs::write(&file, "").unwrap();
            set(1, 2, is_apart, cx);
            set(3, 2, is_apart, cx);
            let text = std::fs::read_to_string(&file).unwrap();
            assert_eq!(text, "[acme.lint]\njobs = 3\nratio = 2\n");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn commands_become_actions_and_messages_become_notifications(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut registry = ActionRegistry::new();
            registry.register("core.thing", "Core Thing", Core).unwrap();
            let mut keymap = Keymap::new().bind("cmd-b", "core.thing");
            keymap.install(&registry, cx).unwrap();
            let user = xm_actions::UserKeys {
                bindings: [
                    ("cmd-y", "acme.hello.taken"),
                    ("cmd-u", "acme.hello.scm.repository.greet"),
                ]
                .map(|(keystrokes, action_id)| xm_actions::Binding {
                    keystrokes: keystrokes.into(),
                    action_id: action_id.into(),
                    context: None,
                })
                .into(),
                ..Default::default()
            };
            keymap.set_user_keys(user, &registry, cx).unwrap();
            cx.set_global(registry);
            cx.set_global(keymap);
            cx.set_global(Plugins::default());
        });

        let manifest = Manifest::parse(MANIFEST).unwrap();
        let folder = PathBuf::from("/plugins/hello");
        let manifest = Box::new(manifest);
        apply(
            PluginEvent::Activated {
                manifest,
                folder,
                icon: None,
            },
            cx,
        );

        // Every command is an action with its title; the free key is bound, the others are
        // reported and their commands kept.
        cx.update(|cx| {
            let registry = cx.global::<ActionRegistry>();
            let entry = registry
                .get("acme.hello.greet")
                .expect("the command is an action");
            assert_eq!(entry.title().as_ref(), "Hello: Greet");
            // And what it can do as a provider of source control.
            let deck = registry.get("acme.hello.scm.repository.greet").unwrap();
            assert_eq!(deck.title().as_ref(), "Decks: Shuffle");
            // The keys the user gave to them before they were there work.
            let typed = [gpui::Keystroke::parse("cmd-u").unwrap()];
            let bound = cx.key_bindings();
            let (bound, _) = bound.borrow().bindings_for_input(&typed, &[]);
            assert!(bound[0].action().partial_eq(&*deck.build()));
            let typed = [gpui::Keystroke::parse("cmd-y").unwrap()];
            let bound = cx.key_bindings();
            let (bound, _) = bound.borrow().bindings_for_input(&typed, &[]);
            assert_eq!(bound.len(), 1);
            let ran = bound[0]
                .action()
                .as_any()
                .downcast_ref::<RunPluginCommand>();
            assert_eq!(ran.unwrap().command_id, "taken");
            let action = entry.build();
            let action = action.as_any().downcast_ref::<RunPluginCommand>().unwrap();
            assert_eq!(
                (action.plugin_id.as_str(), action.command_id.as_str()),
                ("acme.hello", "greet")
            );
            assert!(registry.get("acme.hello.taken").is_some());
            assert!(registry.get("acme.hello.odd").is_some());

            let keymap = cx.global::<Keymap>();
            assert_eq!(
                keymap.keystrokes_for("acme.hello.greet"),
                Some(&"cmd-alt-g".into())
            );
            assert_eq!(
                keymap.keystrokes_for("acme.hello.taken"),
                Some(&"cmd-y".into())
            );
            assert_eq!(keymap.keystrokes_for("core.thing"), Some(&"cmd-b".into()));
            assert_eq!(cx.global::<Plugins>().active().len(), 1);
        });
        assert_eq!(
            notifications(cx),
            [
                "Warning Hello: The key for \"Hello: Taken\" was not set: `cmd-b` is already used by `core.thing`.",
                "Warning Hello: The key for \"Hello: Odd\" was not set: `cmd-nope-g` is not a valid keystroke.",
            ]
        );

        // What the plugin says, and a command that fails, are shown under the plugin's name.
        let plugin_id = || "acme.hello".to_owned();
        let message = PluginEvent::Message {
            plugin_id: plugin_id(),
            level: MessageLevel::Warning,
            message: "Careful".into(),
        };
        apply(message, cx);
        for result in [
            Ok(()),
            Err("plugin acme.hello crashed: unreachable".to_owned()),
        ] {
            let finished = PluginEvent::CommandFinished {
                plugin_id: plugin_id(),
                command_id: "greet".into(),
                result,
            };
            apply(finished, cx);
        }
        let open = PluginEvent::OpenFolder {
            plugin_id: plugin_id(),
            folder: "/not/there".into(),
            root: None,
            window: xm_plugin_host::FolderWindow::New,
        };
        apply(open, cx);
        assert_eq!(
            notifications(cx)[2..],
            [
                "Warning Hello: Careful",
                "Error Hello: plugin acme.hello crashed: unreachable",
                "Error Hello: /not/there cannot be opened: it does not exist",
            ]
        );

        // Unloaded: its commands and its key are gone, the core's are untouched.
        apply(
            PluginEvent::Unloaded {
                plugin_id: plugin_id(),
            },
            cx,
        );
        cx.update(|cx| {
            let registry = cx.global::<ActionRegistry>();
            let ids: Vec<&str> = registry.iter().map(|entry| entry.id().as_ref()).collect();
            assert_eq!(ids, ["core.thing"]);
            let keymap = cx.global::<Keymap>();
            assert_eq!(keymap.keystrokes_for("acme.hello.greet"), None);
            assert_eq!(keymap.keystrokes_for("core.thing"), Some(&"cmd-b".into()));
            assert!(cx.global::<Plugins>().active().is_empty());
        });

        // Loaded again, everything is added as the first time: the same two warnings about
        // keys, and none about commands or a key that is already there.
        let manifest = Manifest::parse(MANIFEST).unwrap();
        let folder = PathBuf::from("/plugins/hello");
        let manifest = Box::new(manifest);
        apply(
            PluginEvent::Activated {
                manifest,
                folder,
                icon: None,
            },
            cx,
        );
        cx.update(|cx| {
            assert_eq!(cx.global::<ActionRegistry>().len(), 5);
            let keymap = cx.global::<Keymap>();
            assert_eq!(
                keymap.keystrokes_for("acme.hello.greet"),
                Some(&"cmd-alt-g".into())
            );
        });
        let shown = notifications(cx);
        assert_eq!(shown.len(), 7, "{shown:?}");
        assert_eq!(shown[5..], shown[..2]);
    }

    const VIEW_MANIFEST: &str = r#"
        id = "acme.hello"
        name = "Hello"
        version = "1.0.0"
        api_version = "0.1"
        entry = "hello.wasm"

        [[contributes.views]]
        id = "greeter"
        title = "greeter view"
        location = "side-panel"

        [[contributes.views]]
        id = "chat"
        title = "Chat"
        location = "secondary-side-panel"

        [[contributes.views]]
        id = "log"
        title = "Log"
        location = "bottom-panel"
        projects = ["cards"]

        [[contributes.projects]]
        id = "cards"
        markers = ["cards.toml"]
    "#;

    /// A window's content: the panels built in the test.
    struct Host(Vec<AnyView>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().children(self.0.clone())
        }
    }

    fn text(id: view::NodeId, text: &str) -> view::Node {
        view::Node {
            id,
            kind: view::NodeKind::Text(text.into()),
            children: Vec::new(),
        }
    }

    /// A column (1) holding the given nodes.
    fn column(children: &[view::NodeId], nodes: Vec<view::Node>) -> view::Tree {
        let root = view::Node {
            id: 1,
            kind: view::NodeKind::Column,
            children: children.to_vec(),
        };
        view::Tree {
            root: 1,
            nodes: [vec![root], nodes].concat(),
        }
    }

    #[gpui::test]
    fn views_become_side_panels_that_refuse_malformed_trees_and_patches(cx: &mut TestAppContext) {
        cx.update(|cx| {
            xm_theme::init(cx);
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        let manifest = Manifest::parse(VIEW_MANIFEST).unwrap();
        let folder = PathBuf::from("/plugins/hello");
        let manifest = Box::new(manifest);
        apply(
            PluginEvent::Activated {
                manifest,
                folder,
                icon: None,
            },
            cx,
        );

        let build = cx.update(|cx| {
            let registry = cx.global::<SidePanelRegistry>();
            let panel = registry.get("acme.hello.greeter").expect("a side panel");
            let of_the_plugin = PanelIcon::Owner {
                id: "acme.hello".into(),
                name: "Hello".into(),
            };
            assert_eq!(panel.title.as_ref(), "greeter view");
            assert_eq!(panel.icon, of_the_plugin);
            // The other view is a panel of the secondary side dock, and only of that one.
            let secondary = cx.global::<SecondarySidePanelRegistry>();
            let titles: Vec<&str> = secondary.iter().map(|panel| panel.title.as_ref()).collect();
            assert_eq!(titles, ["Chat"]);
            assert!(secondary.get("acme.hello.chat").is_some());
            assert!(registry.get("acme.hello.chat").is_none());
            // And the third, of the bottom dock.
            let bottom = cx.global::<BottomPanelRegistry>();
            let titles: Vec<&str> = bottom.iter().map(|panel| panel.title.as_ref()).collect();
            assert_eq!(titles, ["Log"]);
            let log = bottom.get("acme.hello.log").expect("a bottom panel");
            assert_eq!(registry.len(), 1);
            // The one that names a kind of project is for that kind of this plugin.
            let cards = PanelProjects {
                owner: "acme.hello".into(),
                kinds: vec!["cards".into()],
            };
            assert_eq!(log.projects, Some(cards));
            assert_eq!(panel.projects, None);
            panel.build_view.clone()
        });
        let (host, cx) = cx.add_window_view(|_, _| Host(Vec::new()));
        let show = |cx: &mut gpui::VisualTestContext| {
            host.update_in(cx, |host, window, cx| {
                let view = build(WeakEntity::new_invalid(), window, cx);
                host.0.push(view.clone());
                cx.notify();
                view.downcast::<PluginViewPanel>().ok().unwrap()
            })
        };
        let rendered = |result| PluginEvent::ViewRendered {
            plugin_id: "acme.hello".into(),
            view_id: "greeter".into(),
            result,
        };
        let updated = |patches| PluginEvent::ViewUpdate {
            plugin_id: "acme.hello".into(),
            view_id: "greeter".into(),
            patches,
        };

        // Until the plugin answers, a message; then its tree, changed by its patches.
        let panel = show(cx);
        let message = |panel: &Entity<PluginViewPanel>, cx: &mut gpui::VisualTestContext| {
            panel.read_with(cx, |panel, _| panel.message())
        };
        assert_eq!(message(&panel, cx), Some("Loading…"));
        apply(updated(vec![view::Patch::RemoveNode(1)]), cx);
        apply(rendered(Ok(column(&[2], vec![text(2, "Hi")]))), cx);
        apply(updated(vec![view::Patch::SetNode(text(2, "Hello"))]), cx);
        let tree = |cx: &mut gpui::VisualTestContext| {
            panel.read_with(cx, |panel, cx| panel.tree(cx).cloned().unwrap())
        };
        let shown = tree(cx);
        assert_eq!(
            shown.node(2).unwrap().kind,
            xm_ui_tree::NodeKind::Text("Hello".into())
        );
        assert_eq!(message(&panel, cx), None);
        assert!(notifications(cx).is_empty());

        // A malformed batch is refused whole and reported; the panel stays as it was.
        let batch = vec![
            view::Patch::SetNode(text(2, "Bye")),
            view::Patch::RemoveNode(9),
        ];
        apply(updated(batch), cx);
        assert_eq!(tree(cx), shown);

        // A malformed tree, or a plugin that fails, leaves a message in the panel that was
        // waiting and nothing else changed.
        let waiting = show(cx);
        apply(rendered(Ok(column(&[7], Vec::new()))), cx);
        assert_eq!(
            message(&waiting, cx),
            Some("This view could not be loaded.")
        );
        let waiting = show(cx);
        apply(rendered(Err("plugin acme.hello crashed".into())), cx);
        assert_eq!(
            message(&waiting, cx),
            Some("This view could not be loaded.")
        );
        assert_eq!(tree(cx), shown);

        // Unloaded: the view is no longer a side panel, and the panels built for it are
        // forgotten, so what a plugin loaded in its place renders does not reach them.
        let unloaded = PluginEvent::Unloaded {
            plugin_id: "acme.hello".into(),
        };
        apply(unloaded, cx);
        cx.update(|_, cx| {
            assert!(cx.global::<SidePanelRegistry>().is_empty());
            assert!(cx.global::<SecondarySidePanelRegistry>().is_empty());
            assert!(cx.global::<BottomPanelRegistry>().is_empty());
            assert!(cx.global::<Plugins>().panels.is_empty());
        });
        let manifest = Manifest::parse(VIEW_MANIFEST).unwrap();
        let folder = PathBuf::from("/plugins/hello");
        let manifest = Box::new(manifest);
        apply(
            PluginEvent::Activated {
                manifest,
                folder,
                icon: None,
            },
            cx,
        );
        apply(rendered(Ok(column(&[2], vec![text(2, "New")]))), cx);
        assert_eq!(tree(cx), shown);
        // Shown again, the view is a new panel that takes the new plugin's tree.
        let build = cx.update(|_, cx| {
            let registry = cx.global::<SidePanelRegistry>();
            let panel = registry.get("acme.hello.greeter").expect("a side panel");
            assert_eq!(cx.global::<SecondarySidePanelRegistry>().len(), 1);
            assert_eq!(cx.global::<BottomPanelRegistry>().len(), 1);
            panel.build_view.clone()
        });
        let again = host.update_in(cx, |_, window, cx| {
            let view = build(WeakEntity::new_invalid(), window, cx);
            view.downcast::<PluginViewPanel>().ok().unwrap()
        });
        assert_eq!(message(&again, cx), Some("Loading…"));
        apply(rendered(Ok(column(&[2], vec![text(2, "New")]))), cx);
        let new = again.read_with(cx, |panel, cx| panel.tree(cx).cloned().unwrap());
        assert_eq!(
            new.node(2).unwrap().kind,
            xm_ui_tree::NodeKind::Text("New".into())
        );
        assert_eq!(tree(cx), shown);

        assert_eq!(
            notifications(cx),
            [
                "Error Hello: The view \"greeter\" was not changed: node 9 cannot be removed: it does not exist.",
                "Error Hello: The view \"greeter\" was not shown: node 1 has a child that does not exist, node 7.",
                "Error Hello: The view \"greeter\" was not shown: plugin acme.hello crashed.",
            ]
        );
    }

    #[test]
    fn plugins_can_name_every_icon_of_the_ide_and_no_other() {
        let mut names: Vec<&str> = Icon::ALL.iter().map(|icon| icon.name()).collect();
        names.sort_unstable();
        assert_eq!(xm_plugin_api::ICONS, names);
        assert!(names.iter().all(|name| Icon::named(name).is_some()));
    }

    #[gpui::test]
    fn the_files_of_a_language_have_the_icon_a_plugin_gives_it(cx: &mut TestAppContext) {
        use xm_plugin_host::{IconImage, PluginIcon};

        cx.update(|cx| {
            xm_theme::init(cx);
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        // A plugin with the language `card`, by these names, and an icon for it.
        let load = |id: &str, patterns: &str, cx: &mut TestAppContext| {
            let manifest = format!(
                "id = \"{id}\"\nname = \"Cards\"\nversion = \"0.1.0\"\napi_version = \"0.1\"\n\
                 [[contributes.languages]]\nid = \"card\"\npatterns = [{patterns}]\n\
                 icon = \"card.svg\"\nline_comment = \"#\"\nblock_comment = [\"(\", \")\"]\n\
                 not_closed = [\"'\"]\n"
            );
            let image = IconImage {
                size: 1,
                rgba: vec![255, 0, 0, 255],
            };
            let icon = PluginIcon {
                light: image.clone(),
                dark: image,
            };
            let icons = PluginEvent::LanguageIcons {
                plugin_id: id.into(),
                icons: vec![("card".into(), icon)],
            };
            apply(icons, cx);
            let activated = PluginEvent::Activated {
                manifest: Box::new(Manifest::parse(&manifest).unwrap()),
                folder: PathBuf::from("/plugins").join(id),
                icon: None,
            };
            apply(activated, cx);
        };
        let unload = |id: &str, cx: &mut TestAppContext| {
            let plugin_id = id.to_owned();
            apply(PluginEvent::Unloaded { plugin_id }, cx);
        };
        let of = |name: &str, cx: &mut TestAppContext| {
            let icon = cx.update(|cx| xm_workspace::language_icon(name, cx));
            icon.map(|icon| icon.name.to_string())
        };

        assert_eq!(of("a.card", cx), None);
        load("acme.cards", "\"*.card\"", cx);
        assert_eq!(of("a.card", cx).as_deref(), Some("acme.cards/card"));
        assert_eq!(of("a.txt", cx), None);
        // How its comments are written is known with it.
        let markers = cx.update(|cx| {
            let registry = cx.global::<LanguageIdRegistry>();
            registry.markers("card").cloned()
        });
        let expected = CommentMarkers {
            line: Some("#".into()),
            block: Some(("(".into(), ")".into())),
        };
        assert_eq!(markers, Some(expected));
        // And which quotes are not closed.
        let left_open = cx.update(|cx| cx.global::<LanguageIdRegistry>().left_open("card"));
        assert_eq!(left_open, ['\'']);
        // Another plugin with the same language: the files it knows by other names have
        // the picture of the first that gave the language one, and its own when that goes.
        load("acme.decks", "\"*.deck\"", cx);
        assert_eq!(of("a.deck", cx).as_deref(), Some("acme.cards/card"));
        unload("acme.cards", cx);
        assert_eq!(of("a.card", cx), None);
        assert_eq!(of("a.deck", cx).as_deref(), Some("acme.decks/card"));
        unload("acme.decks", cx);
        assert_eq!(of("a.deck", cx), None);
    }

    #[gpui::test]
    fn a_plugin_sets_the_badges_of_its_views_also_while_it_starts(cx: &mut TestAppContext) {
        cx.update(|cx| {
            xm_theme::init(cx);
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        let set = |view: &str, count| PluginEvent::ViewBadgeSet {
            plugin_id: "acme.hello".into(),
            view_id: view.into(),
            count,
        };
        let activated = || PluginEvent::Activated {
            manifest: Box::new(Manifest::parse(VIEW_MANIFEST).unwrap()),
            folder: PathBuf::from("/plugins/hello"),
            icon: None,
        };
        // Of the side panel, the secondary one and the bottom one.
        let badges = |cx: &mut TestAppContext| {
            let places = [
                (ViewLocation::SidePanel, "acme.hello.greeter"),
                (ViewLocation::SecondarySidePanel, "acme.hello.chat"),
                (ViewLocation::BottomPanel, "acme.hello.log"),
            ];
            let badge = |(location, id)| {
                cx.update(|cx| panel_registry(location, cx).get(id).unwrap().badge)
            };
            places.map(badge)
        };

        // What a plugin whose `activate` fails had set is forgotten; the one that starts
        // has its badges, the last of each view, once it is active.
        apply(set("log", 9), cx);
        let problem = PluginEvent::Problem {
            folder: PathBuf::from("/plugins/hello"),
            error: "it crashed".into(),
        };
        apply(problem, cx);
        apply(set("greeter", 1), cx);
        apply(set("greeter", 2), cx);
        apply(activated(), cx);
        assert_eq!(badges(cx), [Some(2), None, None]);

        // Any view at any time; 0 takes the badge away. A view it does not have is ignored.
        apply(set("chat", 3), cx);
        apply(set("log", 120), cx);
        apply(set("nowhere", 4), cx);
        assert_eq!(badges(cx), [Some(2), Some(3), Some(120)]);
        apply(set("greeter", 0), cx);
        assert_eq!(badges(cx), [None, Some(3), Some(120)]);

        // They go with the plugin.
        let unloaded = PluginEvent::Unloaded {
            plugin_id: "acme.hello".into(),
        };
        apply(unloaded, cx);
        apply(activated(), cx);
        assert_eq!(badges(cx), [None; 3]);
    }

    #[gpui::test]
    fn the_edits_of_a_text_editor_change_the_document_unless_they_are_stale(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            xm_theme::init(cx);
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        let manifest = format!(
            "{MANIFEST}\n[[contributes.editors]]\nid = \"table\"\ntitle = \"Table\"\n\
             patterns = [\"*.csv\"]\ntext = true\n"
        );
        let manifest = Manifest::parse(&manifest).unwrap();
        let folder = PathBuf::from("/plugins/hello");
        let manifest = Box::new(manifest);
        apply(
            PluginEvent::Activated {
                manifest,
                folder,
                icon: None,
            },
            cx,
        );
        let build = cx.update(|cx| {
            let registry = cx.global::<CustomEditorRegistry>();
            let editor = registry.get("acme.hello.table").expect("an editor");
            assert!(editor.text_backed);
            editor.build_view.clone()
        });
        let document = cx.new(|_| Document::new("a,b".into()));
        let (host, cx) = cx.add_window_view(|_, _| Host(Vec::new()));
        // The first editor instance: 1.
        host.update_in(cx, |host, window, cx| {
            let built = build(Path::new("/work/x.csv"), Some(&document), window, cx);
            host.0.push(built.view);
        });
        let mut ask = |version: u64, edits: &[(u32, u32, &str)]| {
            let edit = |&(start, end, text): &(u32, u32, &str)| TextEdit {
                start,
                end,
                text: text.into(),
            };
            let event = PluginEvent::EditorTextEdit {
                plugin_id: "acme.hello".into(),
                instance: 1,
                version,
                edits: edits.iter().map(edit).collect(),
            };
            cx.update(|_, cx| {
                cx.update_global::<Plugins, _>(|plugins, cx| plugins.apply(event, cx))
            });
            document.read_with(cx, |document, _| {
                (document.buffer().text(), document.version())
            })
        };

        // For the text as it is, in any order: made, as one step.
        assert_eq!(ask(0, &[(3, 3, ",c"), (0, 1, "A")]), ("A,b,c".into(), 1));
        // For a text that is gone, overlapping, or past the end: dropped.
        assert_eq!(ask(0, &[(0, 1, "x")]).0, "A,b,c");
        assert_eq!(ask(1, &[(0, 2, "x"), (1, 3, "y")]).0, "A,b,c");
        assert_eq!(ask(1, &[(4, 9, "x")]), ("A,b,c".into(), 1));
        document.update(cx, |document, cx| {
            assert!(document.is_modified());
            document.undo(cx);
            assert_eq!(document.buffer().text(), "a,b");
        });
    }
    #[gpui::test]
    fn a_plugin_that_decorates_is_a_decorator_and_its_sets_are_taken_as_the_editor_draws_them(
        cx: &mut TestAppContext,
    ) {
        use xm_plugin_host::decorations as wit;
        use xm_ui_tree::Color;

        cx.update(|cx| {
            xm_theme::init(cx);
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        let owners = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let registry = cx.default_global::<DecoratorRegistry>();
                registry.owners().map(str::to_owned).collect::<Vec<_>>()
            })
        };
        // Only a plugin whose manifest says so; unloaded, it is one no more.
        let activate = |manifest: &str, cx: &mut TestAppContext| {
            let manifest = Box::new(Manifest::parse(manifest).unwrap());
            let folder = PathBuf::from("/plugins/hello");
            apply(
                PluginEvent::Activated {
                    manifest,
                    folder,
                    icon: None,
                },
                cx,
            );
        };
        activate(MANIFEST, cx);
        assert!(owners(cx).is_empty());
        let plugin_id = || "acme.hello".to_owned();
        apply(
            PluginEvent::Unloaded {
                plugin_id: plugin_id(),
            },
            cx,
        );
        activate(
            &format!("{MANIFEST}\n[contributes.decorations]\npatterns = [\"*.txt\"]\n"),
            cx,
        );
        assert_eq!(owners(cx), ["acme.hello"]);
        // What comes for a document nobody opened is dropped, quietly.
        let cleared = PluginEvent::DecorationsCleared {
            plugin_id: plugin_id(),
            document: 4,
            name: "blame".into(),
        };
        apply(cleared, cx);
        apply(
            PluginEvent::Unloaded {
                plugin_id: plugin_id(),
            },
            cx,
        );
        assert!(owners(cx).is_empty());

        // A set of the plugin API, as the workspace is given it.
        let theme = |color| Some(wit::Color::Theme(color));
        let set = wit::DecorationSet {
            ranges: vec![wit::RangeDecoration {
                start: 2,
                end: 5,
                style: wit::RangeStyle {
                    foreground: theme(wit::ThemeColor::Keyword),
                    background: Some(wit::Color::Rgba(0xff00_00ff)),
                    underline: theme(wit::ThemeColor::Error),
                },
                hover: Some("a word".into()),
            }],
            line_texts: vec![wit::LineText {
                line: 3,
                text: "Ana".into(),
                color: None,
                hover: None,
                action: Some("who".into()),
                only_at_cursor: true,
            }],
            inline_texts: vec![wit::InlineText {
                offset: 7,
                text: ": i32".into(),
                color: theme(wit::ThemeColor::Muted),
                hover: Some("its type".into()),
                action: None,
            }],
            gutter_markers: vec![wit::GutterMarker {
                line: 4,
                icon: wit::MarkerIcon::Glyph("ab".into()),
                color: wit::Color::Theme(wit::ThemeColor::Keyword),
                hover: Some("covered".into()),
                action: Some("open".into()),
            }],
        };
        let taken = convert::decorations(set);
        let range = &taken.ranges[0];
        assert_eq!(
            (range.range.clone(), range.hover.clone()),
            (2..5, Some("a word".into()))
        );
        let keyword = Color::Syntax(xm_text::SyntaxKind::Keyword);
        assert_eq!(range.style.foreground, Some(keyword));
        let red = Color::Rgba(0xff00_00ff);
        assert_eq!(range.style.background, Some(red));
        // By their role, so they are those of whichever theme is in use.
        assert_eq!(range.style.underline, Some(Color::Error));
        let after = &taken.line_texts[0];
        assert_eq!(
            (after.line, after.text.as_ref(), after.color),
            (3, "Ana", None)
        );
        assert_eq!(after.action, Some("who".into()));
        assert_eq!(after.shown, xm_editor::ShownAt::BareCursor);
        let inline = &taken.inline_texts[0];
        assert_eq!((inline.offset, inline.text.as_ref()), (7, ": i32"));
        assert_eq!(inline.color, Some(Color::Muted));
        assert_eq!(inline.hover, Some("its type".into()));
        let (marker, action) = &taken.markers[0];
        assert_eq!((marker.line, action.clone()), (4, Some("open".into())));
        assert_eq!(marker.look.icon, xm_editor::MarkerIcon::Glyph("a".into()));
        assert_eq!(marker.look.color, keyword);
        assert_eq!(marker.look.tooltip, Some("covered".into()));
    }

    #[gpui::test]
    fn what_a_plugin_says_of_tests_changes_the_model(cx: &mut TestAppContext) {
        use xm_plugin_host::tests as host;
        use xm_workspace::TestState;
        const TESTS_MANIFEST: &str = r#"
            id = "acme.hello"
            name = "Hello"
            version = "1.0.0"
            api_version = "0.1"
            entry = "hello.wasm"

            [[contributes.projects]]
            id = "cards"
            markers = ["cards.toml"]

            [contributes.tests]
            projects = ["cards"]
        "#;
        cx.update(|cx| {
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        let manifest = Box::new(Manifest::parse(TESTS_MANIFEST).unwrap());
        let folder = PathBuf::from("/plugins/hello");
        apply(
            PluginEvent::Activated {
                manifest,
                folder,
                icon: None,
            },
            cx,
        );
        let plugin_id = || "acme.hello".to_string();
        let cards = Path::new("/cards");

        // The plugin is the provider of its tests: a workspace with such a root adds it.
        cx.update(|cx| {
            let tests = cx.global_mut::<Tests>();
            assert!(tests.register("acme.hello", Vec::new(), |_, _| {}).is_err());
            tests.explorer_mut().add_root("acme.hello", cards);
            tests.explorer_mut().add_root("acme.other", cards);
        });
        let item = |id: &str, parent: Option<&str>| host::TestItem {
            id: id.into(),
            parent: parent.map(Into::into),
            label: id.to_uppercase(),
            file: Some("/cards/cards.toml".into()),
            line: Some(2),
        };
        let event = PluginEvent::TestItemsSet {
            plugin_id: plugin_id(),
            root: cards.into(),
            items: vec![item("deck", None), item("deck::king", Some("deck"))],
        };
        apply(event, cx);
        let run = cx.update(|cx| {
            let tests = cx.global_mut::<Tests>();
            let root = tests.explorer().root("acme.hello", cards).unwrap();
            let king = root.item("deck::king").unwrap();
            assert_eq!((king.label.as_str(), king.line), ("DECK::KING", Some(2)));
            assert_eq!(king.file.as_deref(), Some(Path::new("/cards/cards.toml")));
            // Only its own root.
            assert!(
                tests
                    .explorer()
                    .root("acme.other", cards)
                    .unwrap()
                    .is_empty()
            );
            tests.explorer_mut().start_run("acme.hello", cards, &[])
        });
        let run = run.expect("a run");

        // How a run goes, what it prints, and its end.
        let result = host::TestResult {
            state: host::TestState::Failed,
            message: Some("The king is missing".into()),
            file: None,
            line: None,
            duration_ms: Some(4),
        };
        let reported = PluginEvent::TestReported {
            plugin_id: plugin_id(),
            run: run.0,
            test: "deck::king".into(),
            result,
        };
        apply(reported, cx);
        let printed = PluginEvent::TestOutput {
            plugin_id: plugin_id(),
            run: run.0,
            text: "dealing\n".into(),
        };
        apply(printed, cx);
        let failed = PluginEvent::TestCallFailed {
            plugin_id: plugin_id(),
            run: Some(run.0),
            error: "is not running".into(),
        };
        apply(failed, cx);
        cx.update(|cx| {
            let tests = cx.global::<Tests>().explorer();
            let root = tests.root("acme.hello", cards).unwrap();
            assert_eq!(root.state("deck::king"), Some(TestState::Failed));
            let king = root.result("deck::king").unwrap();
            assert_eq!(king.message.as_deref(), Some("The king is missing"));
            assert_eq!(king.duration_ms, Some(4));
            let going = tests.run(run).unwrap();
            assert_eq!((going.output(), going.is_finished()), ("dealing\n", false));
        });
        let finished = PluginEvent::TestRunFinished {
            plugin_id: plugin_id(),
            run: run.0,
        };
        apply(finished, cx);
        cx.update(|cx| {
            assert!(
                cx.global::<Tests>()
                    .explorer()
                    .run(run)
                    .unwrap()
                    .is_finished()
            )
        });

        // What it says of the lines its tests ran is kept for a run with coverage.
        let run = cx.update(|cx| {
            let tests = cx.global_mut::<Tests>().explorer_mut();
            tests.start_coverage_run("acme.hello", cards, &[]).unwrap()
        });
        let line = |line, hits| host::LineCoverage { line, hits };
        let covered = PluginEvent::TestCoverage {
            plugin_id: plugin_id(),
            run: run.0,
            files: vec![host::FileCoverage {
                file: "/cards/deck.card".into(),
                lines: vec![line(0, 2), line(2, 0)],
            }],
        };
        apply(covered, cx);
        cx.update(|cx| {
            let tests = cx.global::<Tests>().explorer();
            let deck = tests.coverage_of(Path::new("/cards/deck.card")).unwrap();
            assert_eq!(deck.lines().collect::<Vec<_>>(), [(0, 2), (2, 0)]);
        });

        // Unloaded, it provides nothing, and its tests are gone.
        let unloaded = PluginEvent::Unloaded {
            plugin_id: plugin_id(),
        };
        apply(unloaded, cx);
        cx.update(|cx| {
            let tests = cx.global_mut::<Tests>();
            assert!(tests.explorer().root("acme.hello", cards).is_none());
            assert!(tests.explorer().root("acme.other", cards).is_some());
            assert!(tests.register("acme.hello", Vec::new(), |_, _| {}).is_ok());
        });
    }

    #[gpui::test]
    fn what_a_plugin_says_can_be_run_is_kept_for_its_root(cx: &mut TestAppContext) {
        use xm_plugin_host::run as host;
        const RUN_MANIFEST: &str = r#"
            id = "acme.hello"
            name = "Hello"
            version = "1.0.0"
            api_version = "0.1"
            entry = "hello.wasm"

            [[contributes.projects]]
            id = "cards"
            markers = ["cards.toml"]

            [contributes.run]
            projects = ["cards"]
        "#;
        cx.update(|cx| {
            cx.set_global(ActionRegistry::new());
            cx.set_global(Keymap::new());
            cx.set_global(Plugins::default());
        });
        let manifest = Box::new(Manifest::parse(RUN_MANIFEST).unwrap());
        let folder = PathBuf::from("/plugins/hello");
        apply(
            PluginEvent::Activated {
                manifest,
                folder,
                icon: None,
            },
            cx,
        );
        let cards = Path::new("/cards");

        // The plugin is the provider: a workspace with such a root adds it.
        cx.update(|cx| {
            let all = cx.global_mut::<RunConfigurations>();
            assert!(all.register("acme.hello", Vec::new(), |_, _| {}).is_err());
            all.add_root("acme.hello", cards);
        });
        let deal = host::RunConfiguration {
            id: "deal".into(),
            label: "Deal the cards".into(),
            program: "deal".into(),
            args: vec!["--from".into(), "cards.toml".into()],
            cwd: Some("/cards/tools".into()),
            env: vec![("DECK".into(), "full".into())],
            debug: Some(host::RunDebug {
                debugger: "cards-debug".into(),
                request: host::DebugRequest::Attach,
                arguments: r#"{"deck": "cards.toml"}"#.into(),
                build: Some(host::BuildStep {
                    program: "print".into(),
                    args: vec!["cards.toml".into()],
                    cwd: Some("/cards/press".into()),
                    env: Vec::new(),
                }),
            }),
        };
        // Debugged with arguments that are no JSON object, they can only be run.
        let debugged_with = |id: &str, arguments: &str| {
            let mut it = deal.clone();
            it.id = id.into();
            it.debug.as_mut().unwrap().arguments = arguments.into();
            it
        };
        let all = vec![
            deal.clone(),
            debugged_with("none", " "),
            debugged_with("list", "[1]"),
            debugged_with("text", "{deck}"),
        ];
        let said = |plugin_id: &str, root: &str| PluginEvent::RunConfigurationsSet {
            plugin_id: plugin_id.into(),
            root: root.into(),
            configurations: all.clone(),
        };
        apply(said("acme.hello", "/cards"), cx);
        apply(said("acme.hello", "/elsewhere"), cx);
        apply(said("acme.other", "/cards"), cx);
        let failed = PluginEvent::RunDiscoveryFailed {
            plugin_id: "acme.hello".into(),
            root: cards.into(),
            error: "is not running".into(),
        };
        apply(failed, cx);
        cx.update(|cx| {
            let all = cx.global::<RunConfigurations>();
            let [kept, none, list, text] = all.of("acme.hello", cards).unwrap() else {
                panic!("not four configurations");
            };
            let debug = |start, arguments| {
                let debugger = "cards-debug".into();
                Some(xm_workspace::RunDebug {
                    debugger,
                    start,
                    arguments,
                    build: Some(xm_workspace::BuildStep {
                        program: "print".into(),
                        args: vec!["cards.toml".into()],
                        cwd: Some("/cards/press".into()),
                        env: Vec::new(),
                    }),
                })
            };
            let attach = xm_workspace::DebugStart::Attach;
            let deck = serde_json::json!({"deck": "cards.toml"});
            assert_eq!(kept.debug, debug(attach, deck));
            assert_eq!(none.debug, debug(attach, serde_json::json!({})));
            assert_eq!((&list.debug, &text.debug), (&None, &None));
            assert_eq!(
                (kept.id.as_str(), kept.label.as_str()),
                ("deal", "Deal the cards")
            );
            assert_eq!(
                (kept.program.as_str(), &kept.args[..]),
                (
                    "deal",
                    &["--from".to_string(), "cards.toml".to_string()][..]
                )
            );
            assert_eq!(kept.cwd.as_deref(), Some(Path::new("/cards/tools")));
            assert_eq!(kept.env, [("DECK".to_string(), "full".to_string())]);
            assert!(all.of("acme.hello", Path::new("/elsewhere")).is_none());
            assert!(all.of("acme.other", cards).is_none());
        });

        // Unloaded, it provides nothing, and what it said is gone.
        let unloaded = PluginEvent::Unloaded {
            plugin_id: "acme.hello".into(),
        };
        apply(unloaded, cx);
        cx.update(|cx| {
            let all = cx.global_mut::<RunConfigurations>();
            assert!(all.of("acme.hello", cards).is_none());
            assert!(all.register("acme.hello", Vec::new(), |_, _| {}).is_ok());
        });
    }
}
