//! Language servers: which ones are declared, and the ones running for this window.
//!
//! Whoever knows a language server (a plugin, from its manifest) declares it in the
//! [`LanguageServerRegistry`]: the languages it serves, the kinds of project it works on and
//! the program to run. A workspace runs a declared server once for each project root that
//! has a file of the server's languages open: the nearest root of the server's kinds that
//! holds the file, which is the folder the server runs in. A file in no such root has no
//! server.
//!
//! A server stays while its declaration and its root do, also after its files are closed;
//! it is stopped when either goes, when another folder is opened, and when the window
//! closes. One that cannot be started, or ends by itself, is reported once and not tried
//! again while its declaration and root stay. The user can also stop one, which then stays
//! stopped, and start it again (see `language_servers_popup.rs`).
//!
//! A server is told its settings when it is ready, and again when they change: those of its
//! declaration, with what its owner gave for the root ([`LanguageServerRegistry::set_settings`])
//! laid over them.
//!
//! Each server has an output channel ([`OutputChannels`]) for what it prints on its standard
//! error, where servers log, and for how it ended. The channel goes when the workspace
//! stops the server; that of a server that failed stays to be read, as long as the server
//! would have.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Context, Global, SharedString, Task};
use serde_json::{Value, json};
use xm_lsp::lsp_types::FileChangeType;
use xm_lsp::{
    FileWatchers, LanguageServer, ResponseError, ServerEvent, ServerSpec, client_capabilities,
    configuration_answer, settings_over,
};
use xm_project::{FileChange, ProjectRoot, is_in_folder};

use crate::asked_project::AskedProject;
use crate::checks_again::CheckAgain;
use crate::document_sync::{OpenDocument, RoutedFile};
use crate::missing_program::{
    NeverReady, how_to_get, how_to_get_if_missing, never_ready, not_installed,
};
use crate::untold_files::UntoldFile;
use crate::{Notification, NotificationLevel, OutputChannels, Workspace, language_id, notify};

/// A language server, as someone declared it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredLanguageServer {
    /// Who declared it: a plugin's id. Its project kinds are this owner's.
    pub owner: Arc<str>,
    /// The owner's name for the user, which problems with the server are reported under.
    pub owner_name: SharedString,
    /// Unique among the owner's servers.
    pub id: Arc<str>,
    /// The ids of the languages it serves.
    pub languages: Vec<String>,
    /// The ids of the owner's project kinds in whose roots it runs.
    pub projects: Vec<String>,
    /// A path, or a name looked up in `PATH`.
    pub program: String,
    pub args: Vec<String>,
    /// How to get the program, a line for the user when it is not there.
    pub install: Option<String>,
    /// The settings it is given, an object of sections. `None` if it is given none, and then
    /// it is not told that it can ask for them.
    pub settings: Option<Value>,
    /// The notification that makes it run its checks again. See `checks_again.rs`.
    pub check_again: Option<String>,
}

/// The settings an owner gave one of its servers in one root.
struct GivenSettings {
    owner: Arc<str>,
    server: Arc<str>,
    root: PathBuf,
    settings: Value,
}

impl DeclaredLanguageServer {
    /// The root this server runs in for the file at `file`: the nearest folder holding the
    /// file that is a root of one of the server's kinds. The file is named as those of the
    /// project are ([`FileNames`](xm_project::FileNames)), like the roots.
    pub(crate) fn root_for<'a>(&self, file: &str, roots: &'a [ProjectRoot]) -> Option<&'a str> {
        let mine = |root: &&ProjectRoot| self.runs_in(root) && is_in_folder(&root.path, file);
        let nearest = roots.iter().filter(mine).max_by_key(|root| root.path.len());
        nearest.map(|root| root.path.as_str())
    }

    /// Whether this server is for files written in `language`.
    pub(crate) fn serves(&self, language: &str) -> bool {
        self.languages.iter().any(|id| id == language)
    }

    /// Whether `root` is a root of one of this server's kinds.
    fn runs_in(&self, root: &ProjectRoot) -> bool {
        root.owner == self.owner && self.projects.iter().any(|kind| **kind == *root.kind)
    }
}

/// The language servers that are declared, in declaration order.
#[derive(Default)]
pub struct LanguageServerRegistry {
    servers: Vec<DeclaredLanguageServer>,
    given: Vec<GivenSettings>,
    /// What owners run of their servers: the owner, the id of the server, and what.
    client: Vec<(Arc<str>, Arc<str>, crate::ClientCommands)>,
}

impl Global for LanguageServerRegistry {}

impl LanguageServerRegistry {
    pub fn register(&mut self, server: DeclaredLanguageServer) {
        self.servers.push(server);
    }

    /// Removes every server of `owner`, as when a plugin is unloaded.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.servers.retain(|server| &*server.owner != owner);
        self.given.retain(|given| &*given.owner != owner);
        self.client.retain(|(of, ..)| &**of != owner);
    }

    /// `owner` runs commands of its server `server` itself (decision-84), in place of what
    /// it said before. The server is told what it is to be told when it is next started.
    pub fn set_client_commands(
        &mut self,
        owner: &str,
        server: &str,
        client: crate::ClientCommands,
    ) {
        self.client
            .retain(|(of, id, _)| !(&**of == owner && &**id == server));
        self.client.push((owner.into(), server.into(), client));
    }

    /// What `owner` runs of its server `server`, if anything.
    pub(crate) fn client_commands(
        &self,
        owner: &str,
        server: &str,
    ) -> Option<&crate::ClientCommands> {
        let mut all = self.client.iter();
        let found = all.find(|(of, id, _)| &**of == owner && &**id == server);
        found.map(|(.., client)| client)
    }

    /// `owner` gives its server `server` settings in the project at the folder `root`, laid
    /// over those of the declaration, in place of what it gave before; `None` takes them
    /// away. The workspaces that run it there tell it the next time they look.
    pub fn set_settings(
        &mut self,
        owner: &str,
        server: &str,
        root: &Path,
        settings: Option<Value>,
    ) {
        self.given.retain(|given| {
            !(&*given.owner == owner && &*given.server == server && given.root == root)
        });
        self.given.extend(settings.map(|settings| GivenSettings {
            owner: owner.into(),
            server: server.into(),
            root: root.into(),
            settings,
        }));
    }

    /// The settings `server` has in `root` now. `None` for one declared without any.
    fn settings_of(&self, server: &DeclaredLanguageServer, root: &Path) -> Option<Value> {
        let settings = server.settings.clone()?;
        let is_it = |given: &&GivenSettings| {
            given.owner == server.owner && given.server == server.id && given.root == root
        };
        Some(match self.given.iter().find(is_it) {
            Some(given) => settings_over(settings, &given.settings),
            None => settings,
        })
    }
}

/// How far a language server of a workspace has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanguageServerState {
    /// Its process runs and is being greeted.
    Starting,
    /// It can be asked things.
    Ready,
    /// The user stopped it. It stays so until they start it again.
    Stopped,
    /// It could not be started, or ended by itself. The user was told.
    Failed,
}

/// A language server of a workspace, for whoever wants to show or check them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningLanguageServer {
    pub owner: Arc<str>,
    pub id: Arc<str>,
    /// The project root it runs in, from the open folder; empty for that folder itself.
    pub root: String,
    pub state: LanguageServerState,
    /// The id of its process, while it has one.
    pub process: Option<u32>,
}

/// After so long, a server that says that it is at work is not waited for: some never say that they
/// are done, as gopls while it cannot read the project.
pub(crate) const LONGEST_WORK: Duration = Duration::from_secs(5 * 60);

/// A server that is done with one thing often begins the next a moment later: rust-analyzer reads
/// the project, and runs a check then.
pub(crate) const BETWEEN_WORKS: Duration = Duration::from_secs(1);

/// What a server says that it is doing (`$/progress`), as reading the project or running a check.
#[derive(Default)]
pub(crate) struct Work {
    /// Since when, by the name it gave it.
    begun: HashMap<String, Instant>,
    /// When it was done with one last.
    ended: Option<Instant>,
}

impl Work {
    fn hear(&mut self, params: &Value, now: Instant) {
        let name = params["token"].to_string();
        match params["value"]["kind"].as_str() {
            Some("begin") => drop(self.begun.insert(name, now)),
            Some("end") => {
                self.begun.remove(&name);
                self.ended = Some(now);
            }
            _ => {}
        }
    }

    /// Whether there is something that it did not say it is done with, however long ago.
    pub(crate) fn is_begun(&self) -> bool {
        !self.begun.is_empty()
    }

    /// Whether it is at work, as far as can be known.
    fn goes_on(&self, now: Instant) -> bool {
        let is_new = |since: &Instant, time| now.duration_since(*since) < time;
        self.begun.values().any(|it| is_new(it, LONGEST_WORK))
            || self.ended.iter().any(|it| is_new(it, BETWEEN_WORKS))
    }
}

/// A server this workspace started, or tried to.
pub(crate) struct Running {
    /// What the user sees of `root`.
    place: String,
    pub(crate) declared: DeclaredLanguageServer,
    pub(crate) root: String,
    /// The same as a whole path.
    pub(crate) folder: PathBuf,
    /// The settings it was last told.
    settings: Option<Value>,
    /// The id of its output channel.
    channel: SharedString,
    /// What it finds wrong in the files that are not among its `documents`, for each that
    /// has any. See `untold_files.rs`.
    pub(crate) problems: HashMap<PathBuf, UntoldFile>,
    /// Which start of this workspace it was, to tell its events from those of an earlier
    /// server for the same root.
    pub(crate) serial: u64,
    pub(crate) state: LanguageServerState,
    /// `None` once it failed or was stopped. Dropping it ends the process.
    pub(crate) server: Option<LanguageServer>,
    /// The documents it was told are open. See `document_sync.rs`.
    pub(crate) documents: Vec<OpenDocument>,
    /// How many times it was asked for diagnostics, and the wait before the next. See
    /// `asked_diagnostics.rs`.
    pub(crate) questions: u64,
    pub(crate) asking: Option<Task<()>>,
    /// What it was asked, and answered, about files that are not open. See
    /// `asked_project.rs`.
    pub(crate) project: AskedProject,
    /// What it says that it is doing.
    pub(crate) work: Work,
    /// When its checks are to run again.
    pub(crate) check_again: CheckAgain,
    /// The files it asked to be told of when they change on disk.
    watchers: FileWatchers,
    /// Brings the server's events to this thread.
    _events: Option<Task<()>>,
}

impl Workspace {
    /// The language servers of this window, in the order they were started.
    pub fn language_servers(&self) -> Vec<RunningLanguageServer> {
        let shown = |running: &Running| RunningLanguageServer {
            owner: running.declared.owner.clone(),
            id: running.declared.id.clone(),
            root: running.root.clone(),
            state: running.state,
            process: running.server.as_ref().map(LanguageServer::process_id),
        };
        self.language_servers.iter().map(shown).collect()
    }

    /// Another folder is opened, or the window closes: the servers are told to stop.
    pub(crate) fn stop_language_servers(&mut self, cx: &mut Context<Self>) {
        for running in std::mem::take(&mut self.language_servers) {
            running.stop(cx);
        }
    }

    /// The connection to the machine of the folder was made again: the servers that ran
    /// through the one before are gone with it, and are started on this one.
    pub(crate) fn restart_language_servers(&mut self, cx: &mut Context<Self>) {
        self.stop_language_servers(cx);
        self.refresh_language_servers(cx);
        self.underline_diagnostics(cx);
    }

    /// The application quits, which drops nothing: the servers are ended now, or they would
    /// outlive it.
    pub(crate) fn end_language_servers(&mut self) {
        self.language_servers.clear();
    }

    /// Stops the servers whose declaration or root is gone, and starts the ones the open
    /// files need and do not have.
    pub(crate) fn refresh_language_servers(&mut self, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            return;
        };
        // A folder of another machine with no connection to it: nowhere to start them.
        if self.machine.is_some() && !self.runs_there() {
            return;
        }
        let folder = project.entry(project.root()).path().to_path_buf();
        let roots = self.project_roots();
        let registry = cx.try_global::<LanguageServerRegistry>();
        let declared = registry.map_or_else(Vec::new, |registry| registry.servers.clone());

        let stays = |running: &Running| {
            let has_root =
                |root: &ProjectRoot| root.path == running.root && running.declared.runs_in(root);
            declared.contains(&running.declared) && roots.iter().any(has_root)
        };
        let all = std::mem::take(&mut self.language_servers);
        let (staying, gone): (Vec<_>, Vec<_>) = all.into_iter().partition(stays);
        let mut changed = !gone.is_empty();
        self.language_servers = staying;
        for running in gone {
            running.stop(cx);
        }

        self.forget_closed_tabs(cx);
        let mut wanted: Vec<(DeclaredLanguageServer, String)> = Vec::new();
        for file in self.routed_files(cx) {
            for server in declared
                .iter()
                .filter(|server| server.serves(&file.language))
            {
                let Some(root) = server.root_for(&file.inside, &roots) else {
                    continue;
                };
                let same = |running: &Running| running.declared == *server && running.root == root;
                let is_wanted = wanted
                    .iter()
                    .any(|(wanted, at)| wanted == server && at == root);
                if !is_wanted && !self.language_servers.iter().any(same) {
                    wanted.push((server.clone(), root.to_owned()));
                }
            }
        }
        for (declared, root) in wanted {
            let running = self.start_language_server(declared, root, &folder, cx);
            self.language_servers.push(running);
            changed = true;
        }
        self.tell_settings(cx);
        if changed {
            self.underline_diagnostics(cx);
            cx.notify();
        }
    }

    /// Tells each ready server its settings, if they are not those it was last told.
    fn tell_settings(&mut self, cx: &mut Context<Self>) {
        let Some(registry) = cx.try_global::<LanguageServerRegistry>() else {
            return;
        };
        for running in &mut self.language_servers {
            let (LanguageServerState::Ready, Some(server)) = (running.state, &running.server)
            else {
                continue;
            };
            let settings = registry.settings_of(&running.declared, &running.folder);
            if settings != running.settings {
                // Some servers take them from here, others only learn that they have to ask.
                let params = json!({"settings": settings});
                running.settings = settings;
                server.notify("workspace/didChangeConfiguration", params);
            }
        }
    }

    /// Stops a server because the user wants to. It keeps its place among the servers, so
    /// that it is not started again for the files that need it.
    pub(crate) fn stop_language_server(&mut self, serial: u64, cx: &mut Context<Self>) {
        let is_it = |running: &&mut Running| running.serial == serial;
        let Some(running) = self.language_servers.iter_mut().find(is_it) else {
            return;
        };
        let Some(server) = running.server.take() else {
            return;
        };
        server.stop();
        running.state = LanguageServerState::Stopped;
        running.documents.clear();
        running.problems.clear();
        running.project = AskedProject::default();
        // Of what it still says only that it could not be ended is of interest, also if another
        // takes its place meanwhile.
        if let Some(events) = running._events.take() {
            events.detach();
        }
        cx.default_global::<OutputChannels>()
            .append(&running.channel, "\n[The language server was stopped.]\n");
        self.sync_documents(cx);
        self.underline_diagnostics(cx);
        cx.notify();
    }

    /// Starts a server again in its place, after stopping it if it runs. It is told of the
    /// open documents when it is ready, like any other.
    pub(crate) fn restart_language_server(&mut self, serial: u64, cx: &mut Context<Self>) {
        self.stop_language_server(serial, cx);
        let Some(project) = &self.project else {
            return;
        };
        let folder = project.entry(project.root()).path().to_path_buf();
        let mut servers = self.language_servers.iter();
        let Some(index) = servers.position(|running| running.serial == serial) else {
            return;
        };
        let old = &self.language_servers[index];
        let (declared, root) = (old.declared.clone(), old.root.clone());
        self.language_servers[index] = self.start_language_server(declared, root, &folder, cx);
        cx.notify();
    }

    /// The id of the output channel of a server.
    pub(crate) fn server_channel(&self, serial: u64) -> Option<SharedString> {
        let mut servers = self.language_servers.iter();
        let running = servers.find(|running| running.serial == serial)?;
        Some(running.channel.clone())
    }

    /// Starts a server in `root`, a path from the open `folder`.
    fn start_language_server(
        &mut self,
        declared: DeclaredLanguageServer,
        root: String,
        folder: &Path,
        cx: &mut Context<Self>,
    ) -> Running {
        let folder = match root.is_empty() {
            true => folder.to_path_buf(),
            false => folder.join(&root),
        };
        self.language_servers_started += 1;
        let serial = self.language_servers_started;
        // The same again for a server started again in the same place: its output goes on.
        let channel = format!(
            "language-server:{}/{}:{}",
            declared.owner,
            declared.id,
            folder.display()
        );
        let place = self.file_names().shown(&root).to_owned();
        let title = match root.is_empty() {
            true => format!("{}: {}", declared.owner_name, declared.id),
            false => format!("{}: {} in {place}", declared.owner_name, declared.id),
        };
        cx.default_global::<OutputChannels>()
            .open(channel.clone(), title);
        let mut capabilities = client_capabilities();
        // What its owner says the client can do beyond the protocol (decision-84).
        let registry = cx.try_global::<LanguageServerRegistry>();
        let client = registry.and_then(|it| it.client_commands(&declared.owner, &declared.id));
        capabilities.experimental = client.and_then(|client| client.experimental.clone());
        if declared.settings.is_some() {
            let workspace = capabilities.workspace.get_or_insert_default();
            workspace.configuration = Some(true);
        }
        let spec = ServerSpec {
            program: declared.program.clone(),
            args: declared.args.clone(),
            root: folder.clone(),
            elsewhere: self.machine.is_some(),
            capabilities,
            ..ServerSpec::default()
        };
        // Where the folder is: this machine, or the one the window is connected to.
        let programs = self.programs();
        // The server's events come on threads of its own.
        let (sender, events) = async_channel::unbounded();
        let started = LanguageServer::start_through(&*programs, spec, move |event| {
            let _ = sender.send_blocking(event);
        });
        let mut running = Running {
            place,
            declared,
            root,
            folder: folder.clone(),
            settings: None,
            channel: channel.into(),
            serial,
            state: LanguageServerState::Starting,
            server: None,
            documents: Vec::new(),
            questions: 0,
            asking: None,
            project: AskedProject::default(),
            problems: HashMap::new(),
            work: Work::default(),
            check_again: CheckAgain::default(),
            watchers: FileWatchers::new(folder),
            _events: None,
        };
        match started {
            Ok(server) => {
                running.server = Some(server);
                let channel = running.channel.clone();
                running._events = Some(cx.spawn(async move |workspace, cx| {
                    while let Ok(event) = events.recv().await {
                        // Its end is no news when the machine it ran on cannot be reached. That
                        // is asked away from this thread; nothing follows its end.
                        let mut lost = false;
                        if matches!(event, ServerEvent::Exited(_)) {
                            let remote =
                                workspace.read_with(cx, |it, _| it.remote_connection.clone());
                            if let Ok(Some(remote)) = remote {
                                let asked = cx.background_spawn(async move { !remote.is_open() });
                                lost = asked.await;
                            }
                        }
                        let handled = workspace.update(cx, |workspace, cx| {
                            if let ServerEvent::Exited(exit) = &event
                                && let Some(left) = exit.left.as_ref().filter(|_| exit.requested)
                                && !lost
                            {
                                let channels = cx.default_global::<OutputChannels>();
                                let text = format!("\n[Of the one that was stopped: {left}]\n");
                                channels.append(&channel, &text);
                            }
                            workspace.language_server_event(serial, event, lost, cx);
                        });
                        if handled.is_err() {
                            break;
                        }
                    }
                }));
            }
            Err(error) => {
                running.state = LanguageServerState::Failed;
                let (why, install) = match error.not_found {
                    true => (
                        not_installed(&error.program, None),
                        how_to_get(running.declared.install.as_deref()),
                    ),
                    false => (error.reason, String::new()),
                };
                report(&running, &format!("was not started: {why}"), &install, cx);
            }
        }
        running
    }

    /// Tells each ready server of the files that changed on disk since this was last called,
    /// whoever changed them: those it asked to hear of.
    pub(crate) fn tell_changed_files(&mut self, cx: &mut Context<Self>) {
        let Some(index) = &self.file_index else {
            return;
        };
        let changes = index.take_changes();
        if changes.is_empty() {
            return;
        }
        self.keep_changed_files(&changes, cx);
        let paths = || changes.iter().map(|(path, _)| path.as_path());
        self.note_changed_files(paths(), cx);
        self.read_again_on_pages(paths(), cx);
        let mut told = Vec::new();
        let now = cx.background_executor().now();
        for running in &mut self.language_servers {
            let (LanguageServerState::Ready, Some(server)) = (running.state, &running.server)
            else {
                continue;
            };
            let changes = changes.iter().map(|(path, change)| {
                let change = match change {
                    FileChange::Created => FileChangeType::CREATED,
                    FileChange::Changed => FileChangeType::CHANGED,
                    FileChange::Deleted => FileChangeType::DELETED,
                };
                (path.as_path(), change)
            });
            let matters = |(path, change): &(&Path, FileChangeType)| {
                // It may be the user who wrote one that is open: `check_open_file` knows.
                let is_open = running.documents.iter().any(|it| it.real_path == *path);
                let is_its = |language: Arc<str>| {
                    running.declared.serves(&language) && path.starts_with(&running.folder)
                };
                (!is_open || *change == FileChangeType::DELETED)
                    && (running.watchers.wants(path, *change)
                        || language_id(path, cx).is_some_and(is_its))
            };
            let is_to_note =
                running.declared.check_again.is_some() && changes.clone().any(|it| matters(&it));
            if let Some(params) = running.watchers.params(changes) {
                server.notify("workspace/didChangeWatchedFiles", params);
            }
            if is_to_note {
                running.note_change(now);
            }
            told.push(running.serial);
        }
        for serial in told {
            self.ask_project_later(serial, cx);
        }
    }

    /// What the server started as number `serial` did. Nothing, if it is no longer one of
    /// this workspace's: it was stopped. `lost`: the machine it ran on cannot be reached, which
    /// is said once, and it is started again when the connection is.
    fn language_server_event(
        &mut self,
        serial: u64,
        event: ServerEvent,
        lost: bool,
        cx: &mut Context<Self>,
    ) {
        let machine = self.machine.clone();
        let lost = machine.is_some() && (lost || self.not_connected().is_some());
        let is_it = |running: &&mut Running| running.serial == serial;
        let running = self.language_servers.iter_mut().find(is_it);
        let Some(running) = running.filter(|it| it.state != LanguageServerState::Stopped) else {
            return;
        };
        match event {
            ServerEvent::Ready => {
                running.state = LanguageServerState::Ready;
                // Before any document.
                self.tell_settings(cx);
                self.sync_documents(cx);
                self.ask_project(serial, cx);
            }
            // Nothing else a server asks for is done yet.
            ServerEvent::Request { id, method, params } => {
                if method == "workspace/applyEdit" {
                    return self.server_asks_edit(serial, id, &params, cx);
                }
                let refresh = method == "workspace/diagnostic/refresh";
                let new_hints = method == "workspace/inlayHint/refresh";
                let new_tokens = method == "workspace/semanticTokens/refresh";
                let new_lenses = method == "workspace/codeLens/refresh";
                let new_work = method == "window/workDoneProgress/create";
                let answer = if method == "workspace/configuration" {
                    Ok(configuration_answer(running.settings.as_ref(), &params))
                } else if refresh || new_hints || new_tokens || new_lenses || new_work {
                    Ok(Value::Null)
                } else {
                    let answer = running.watchers.answer(&method, &params);
                    answer.unwrap_or(Err(ResponseError::method_not_found(&method)))
                };
                if let Some(server) = &running.server {
                    server.respond(&id, answer);
                }
                if new_hints {
                    self.look_again_for_inlay_hints(false, cx);
                }
                if new_tokens {
                    self.look_again_for_semantic_tokens(false, cx);
                }
                if new_lenses {
                    self.look_again_for_code_lenses(false, cx);
                }
                if refresh {
                    self.refresh_asked_diagnostics(serial, cx);
                    self.ask_project_later(serial, cx);
                }
                return;
            }
            ServerEvent::Notification { method, params } => {
                if method == "textDocument/publishDiagnostics" {
                    self.diagnostics_published(serial, params, cx);
                } else if method == "$/progress" {
                    let now = cx.background_executor().now();
                    running.work.hear(&params, now);
                }
                return;
            }
            ServerEvent::Stderr(text) => {
                let channel = running.channel.clone();
                cx.default_global::<OutputChannels>()
                    .append(&channel, &text);
                return;
            }
            ServerEvent::Exited(exit) => {
                let declared = &running.declared;
                // One that was ready is there, whatever it ends with.
                let ended = match running.state {
                    LanguageServerState::Starting => {
                        let machine = machine.as_ref().map(|it| it.as_ref());
                        never_ready(&exit, &declared.program, machine)
                    }
                    _ => NeverReady::Installed,
                };
                let install = declared.install.as_deref();
                let (why, install) = match ended {
                    NeverReady::NotInstalled(why) => {
                        (format!("was not started: {why}"), how_to_get(install))
                    }
                    NeverReady::Unknown => (
                        format!("{exit} before it was ready"),
                        how_to_get_if_missing(install),
                    ),
                    NeverReady::Installed => (exit.to_string(), String::new()),
                };
                running.server = None;
                running.state = LanguageServerState::Failed;
                running.documents.clear();
                running.problems.clear();
                running.project = AskedProject::default();
                running._events = None;
                match lost {
                    true => {
                        let line = format!("\n[The language server {why}.]\n");
                        let channels = cx.default_global::<OutputChannels>();
                        channels.append(&running.channel, &line);
                    }
                    false => report(running, &why, &install, cx),
                }
                self.underline_diagnostics(cx);
            }
        }
        cx.notify();
    }
}

impl Running {
    /// Whether `file` is one this server works on: in its language, in its root.
    pub(crate) fn is_for(&self, file: &RoutedFile, roots: &[ProjectRoot]) -> bool {
        let root = self.declared.root_for(&file.inside, roots);
        self.declared.serves(&file.language) && root == Some(self.root.as_str())
    }

    /// Whether it says that it is not done, or has to answer what is wrong in an open file.
    pub(crate) fn is_at_work(&self, cx: &App) -> bool {
        self.work.goes_on(cx.background_executor().now()) || self.is_asked_about_open()
    }

    /// Whether it asked to be told of files that change on disk, for tests.
    #[cfg(test)]
    pub(crate) fn watches(&self) -> bool {
        !self.watchers.is_empty()
    }

    /// Tells the server to stop, if it runs, and removes its output channel.
    fn stop(self, cx: &mut Context<Workspace>) {
        self.server.iter().for_each(LanguageServer::stop);
        cx.default_global::<OutputChannels>().remove(&self.channel);
    }
}

/// Tells the user, under the name of who declared it, what went wrong with a server: in a
/// notification, and at the end of the server's output. `install` is added to
/// it as it is: how to get its program, if that may be what is wrong.
fn report(running: &Running, problem: &str, install: &str, cx: &mut Context<Workspace>) {
    let (owner, id) = (&running.declared.owner, &running.declared.id);
    let place = match running.place.is_empty() {
        true => String::new(),
        false => format!(" in {}", running.place),
    };
    eprintln!("xmide: [{owner}] language server {id}{place} {problem}");
    let line = format!("\n[The language server {problem}.{install}]\n");
    cx.default_global::<OutputChannels>()
        .append(&running.channel, &line);
    let text = format!("The language server {id}{place} {problem}.{install}");
    let source = running.declared.owner_name.clone();
    notify(
        Notification::new(NotificationLevel::Error, source, text),
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_the_nearest_root_of_its_servers_kinds() {
        let root = |path: &str, owner: &str, kind: &str| ProjectRoot {
            path: path.into(),
            owner: owner.into(),
            kind: kind.into(),
        };
        let roots = [
            root("", "web", "npm"),
            root("app", "rust", "cargo"),
            root("app", "web", "npm"),
            root("app/crates/core", "rust", "cargo"),
            root("apple", "rust", "cargo"),
            root("tools", "rust", "bazel"),
        ];
        let server = |owner: &str, projects: &[&str]| DeclaredLanguageServer {
            owner: owner.into(),
            owner_name: owner.to_owned().into(),
            id: "ls".into(),
            languages: vec!["any".into()],
            projects: projects.iter().map(ToString::to_string).collect(),
            program: "ls".into(),
            args: Vec::new(),
            install: None,
            settings: None,
            check_again: None,
        };
        let rust = server("rust", &["cargo"]);
        assert_eq!(rust.root_for("app/src/main.rs", &roots), Some("app"));
        let deep = "app/crates/core/src/lib.rs";
        assert_eq!(rust.root_for(deep, &roots), Some("app/crates/core"));
        // A folder whose name only starts like a root's is not in it; neither is the root.
        assert_eq!(rust.root_for("apple/x.rs", &roots), Some("apple"));
        assert_eq!(rust.root_for("apples/x.rs", &roots), None);
        assert_eq!(rust.root_for("app", &roots), None);
        // Roots of other kinds and of other owners are not this server's.
        assert_eq!(rust.root_for("tools/x.rs", &roots), None);
        assert_eq!(rust.root_for("readme.rs", &roots), None);
        let web = server("web", &["npm", "deno"]);
        assert_eq!(web.root_for("readme.js", &roots), Some(""));
        assert_eq!(web.root_for("tools/x.js", &roots), Some(""));
        assert_eq!(web.root_for("app/x.js", &roots), Some("app"));
    }
}
