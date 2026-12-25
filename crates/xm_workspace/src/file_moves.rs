//! Renaming and moving a file or folder of the project, with what refers to it.
//!
//! The language servers that say they want to know, and whose project root the file is in,
//! are asked first which changes keep the references to it right. If there are any, they are
//! shown with the move in the preview (`edit_preview.rs`), and applying it does both as one
//! workspace edit; cancelling does neither. If there are none the file is just moved. So it
//! is when a server refuses, or does not answer in a few seconds, but then the user is told
//! that the references were not updated.
//!
//! What no server knows of, as the documentation, may name a file too: what the move makes
//! old is looked for in the file's project (`text_matches.rs`), and offered in the preview,
//! which is shown also if only that is found. Of a file with another name that is its name;
//! of one that goes to another folder, its path from the folder of its project. The names
//! of folders are not looked for: most are words like any other.
//!
//! The setting `explorer.update_references_on_move` says how much of this is done: all of it
//! (`preview`), the changes of the servers made with the move and nothing shown (`apply`),
//! or the move alone (`never`). What is found only as text is a guess, so it is changed only
//! from the preview: with the other two it is not looked for.
//!
//! Once files moved, by this or by any workspace edit, made, undone or redone, the servers
//! that want to know are told.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_channel::{Receiver, Sender};
use gpui::{App, Context, Window, prelude::*};
use serde_json::Value;
use xm_lsp::lsp_types::ServerCapabilities;
use xm_lsp::{
    FileOperation, LanguageServer, RequestError, WorkspaceEdit, asks_before_rename,
    hears_of_rename, rename_files_params, workspace_edit,
};
use xm_project::{EntryId, FileTask, Folder};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry};

use crate::seen::Seen;
use crate::text_matches::{Found, TextMatches};
use crate::workspace_edit::{MadeEdit, NO_SERVER, Plan};
use crate::{LanguageServerState, Notification, NotificationLevel, Workspace, notify};

/// How long the servers are waited for.
pub(crate) const PATIENCE: Duration = Duration::from_secs(5);

/// How long a move without a preview waits for the first text that names the file.
const LOOKING: Duration = Duration::from_secs(2);

pub(crate) const REFERENCES_KEY: &str = "explorer.update_references_on_move";

/// What that setting can be: the first is its default.
const ON_MOVE: [&str; 3] = ["preview", "apply", "never"];

/// Registers the setting of what a move does with what refers to the file.
///
/// # Errors
/// If its key is taken.
pub fn register_file_move_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: REFERENCES_KEY.into(),
        kind: Kind::Choice(ON_MOVE.map(Into::into).to_vec()),
        default: xm_settings::Value::Text(ON_MOVE[0].into()),
        description: "What renaming or moving a file or folder does with what refers to it: \
                      preview shows the changes first, with what names the file as text; \
                      apply makes the changes of the language servers at once, which Undo \
                      takes back; never moves the file and changes nothing else."
            .into(),
        per_language: false,
    })
}

/// What became of a rename or a move that was asked for.
pub(crate) enum Moved {
    /// It is done: the entry at its new place, once the project has read it. `None` if there
    /// was nothing to do.
    Done(Option<EntryId>),
    /// Servers, and maybe the user, are being asked. The entry at its new place comes when it
    /// is done; nothing does if it is not going to be.
    Waiting(Receiver<EntryId>),
}

/// A move that waits to be made.
pub(crate) struct PendingMove {
    from: PathBuf,
    to: PathBuf,
    /// Whether it is a directory that moves.
    directory: bool,
    moved: Sender<EntryId>,
    /// Whether what would change is shown first, with what names the file as text.
    preview: bool,
}

/// Tells the user that the file or folder `name` stays where it was.
fn could_not_move(name: &str, error: &io::Error, cx: &mut App) {
    let text = format!("'{name}' could not be moved: {error}");
    notify(
        Notification::new(NotificationLevel::Error, "Explorer", text),
        cx,
    );
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// Whether two paths are of the same directory and their names differ in case at most.
pub(crate) fn only_case_differs(from: &Path, to: &Path) -> bool {
    from.parent() == to.parent() && name_of(from).eq_ignore_ascii_case(&name_of(to))
}

impl Workspace {
    /// The servers that are ready and for which `wants` a file at one of `paths`, inside
    /// their project root.
    fn servers_wanting(
        &self,
        paths: &[&Path],
        directory: bool,
        wants: fn(&ServerCapabilities, &Path, bool) -> bool,
    ) -> Vec<(u64, &LanguageServer)> {
        let Some(project) = &self.project else {
            return Vec::new();
        };
        let folder = project.entry(project.root()).path();
        let roots = self.project_roots();
        let mut wanting = Vec::new();
        for running in &self.language_servers {
            let Some(server) = &running.server else {
                continue;
            };
            let Some(capabilities) = server.capabilities() else {
                continue;
            };
            let is_its = |path: &&Path| {
                let inside = path.strip_prefix(folder).ok();
                let names = inside
                    .into_iter()
                    .flatten()
                    .map(|name| name.to_string_lossy());
                let inside = names.collect::<Vec<_>>().join("/");
                running.declared.root_for(&inside, &roots) == Some(running.root.as_str())
            };
            // The filters are about where it was, wherever it goes.
            let wants = wants(capabilities, paths[0], directory) && paths.iter().any(is_its);
            let ready = running.state == LanguageServerState::Ready;
            if ready && wants {
                wanting.push((running.serial, server));
            }
        }
        wanting
    }

    /// Takes what is at `from` to `to`, where there is nothing, with what refers to it. An
    /// error is why it cannot be moved, when that is known at once.
    pub(crate) fn move_path(
        &mut self,
        from: PathBuf,
        to: PathBuf,
        directory: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<Moved> {
        let project = self.settings_project.as_deref();
        let settings = Settings::global(cx);
        let on_move = settings.and_then(|all| all.read(cx).get::<String>(REFERENCES_KEY, project));
        let on_move = on_move.unwrap_or_else(|| ON_MOVE[0].into());
        // Never: no server is asked, and they hear of the move as of any other.
        if on_move == "never" {
            return self.move_now(&from, &to, directory, window, cx);
        }
        let preview = on_move != "apply";
        // The servers answer about the texts as they are now.
        self.sync_documents(cx);
        let asked = self.servers_wanting(&[&from], directory, asks_before_rename);
        let params = rename_files_params(&[(from.clone(), to.clone())]);
        let (Some(params), false) = (params, asked.is_empty()) else {
            let matches = preview.then(|| self.old_mentions(&from, &to, directory, cx));
            let Some(matches) = matches.flatten() else {
                return self.move_now(&from, &to, directory, window, cx);
            };
            let (moved, receiver) = async_channel::bounded(1);
            let pending = PendingMove {
                from,
                to,
                directory,
                moved,
                preview,
            };
            self.look_and_move(pending, matches, None, window, cx);
            return Ok(Moved::Waiting(receiver));
        };
        // The answers come on threads of the servers'; nothing comes when the time is up.
        let (sender, answers) = async_channel::unbounded();
        let mut texts = Vec::new();
        for (serial, server) in &asked {
            let (serial, sender) = (*serial, sender.clone());
            let send = move |answer| drop(sender.send_blocking(Some((serial, answer))));
            server.request("workspace/willRenameFiles", params.clone(), send);
            texts.push((serial, self.texts_of_server(serial)));
        }
        let (moved, receiver) = async_channel::bounded(1);
        let pending = PendingMove {
            from,
            to,
            directory,
            moved,
            preview,
        };
        cx.spawn_in(window, async move |this, cx| {
            let timer = cx.background_executor().timer(PATIENCE);
            let _timeout = cx.background_spawn(async move {
                timer.await;
                drop(sender.send_blocking(None));
            });
            let (mut edits, mut problem) = (Vec::new(), None);
            for _ in &texts {
                match answers.recv().await {
                    Ok(Some((_, Ok(Value::Null)))) => {}
                    Ok(Some((serial, Ok(answer)))) => match workspace_edit(answer) {
                        Some(edit) => edits.push((serial, edit)),
                        None => problem = Some("the answer cannot be understood".into()),
                    },
                    Ok(Some((_, Err(RequestError::Response(error))))) => {
                        problem = Some(error.message);
                    }
                    Ok(Some((_, Err(RequestError::Closed)))) => {
                        problem = Some("the language server ended".into());
                    }
                    Ok(None) | Err(_) => {
                        problem = Some("the language server did not answer in time".into());
                        break;
                    }
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.sync_documents(cx);
                let same = |(serial, asked): &(u64, Vec<_>)| {
                    let now = this.texts_of_server(*serial);
                    asked.iter().all(|text| now.contains(text))
                };
                if !edits.is_empty() && !texts.iter().all(same) {
                    edits.clear();
                    problem = Some("a file changed meanwhile".into());
                }
                this.make_move(pending, edits, problem, window, cx);
            });
        })
        .detach();
        Ok(Moved::Waiting(receiver))
    }

    /// What is said of the file at `from` that is old once it is at `to`, being looked for.
    /// `None` if there is nothing to look for.
    fn old_mentions(
        &self,
        from: &Path,
        to: &Path,
        directory: bool,
        cx: &App,
    ) -> Option<TextMatches> {
        if directory {
            return None;
        }
        let (from, project) = self.debug_place(from);
        let named = |path: &Path| {
            let inside = path.strip_prefix(&project).ok()?;
            let names = inside.iter().map(|name| name.to_str());
            Some(names.collect::<Option<Vec<_>>>()?.join("/"))
        };
        let (old, new) = match from.file_name() == to.file_name() {
            true => (named(&from)?, named(to)?),
            false => (name_of(&from), name_of(to)),
        };
        self.text_matches(project, old, new, cx)
    }

    /// Makes a move that no server has changes for: at once if nothing names the file, and
    /// else in the preview, with what does. `problem` is what to tell the user then.
    fn look_and_move(
        &mut self,
        pending: PendingMove,
        matches: TextMatches,
        problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let first = matches.first(LOOKING, cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.finish_move(pending, Vec::new(), first, problem, window, cx);
            });
        })
        .detach();
    }

    /// The servers answered: shows their edits with the move, or moves the file if there are
    /// none. `problem` is why some are missing, for the user.
    fn make_move(
        &mut self,
        pending: PendingMove,
        mut edits: Vec<(u64, WorkspaceEdit)>,
        problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changes = |operation: &FileOperation| match operation {
            FileOperation::Edit { edits, .. } => !edits.is_empty(),
            _ => true,
        };
        edits.retain(|(_, edit)| edit.operations.iter().any(changes));
        if edits.is_empty()
            && pending.preview
            && let Some(matches) =
                self.old_mentions(&pending.from, &pending.to, pending.directory, cx)
        {
            return self.look_and_move(pending, matches, problem, window, cx);
        }
        self.finish_move(pending, edits, None, problem, window, cx);
    }

    /// Shows the move with the servers' `edits`, or with what was `found` of the file if
    /// there are none, or makes it if there is nothing to show.
    fn finish_move(
        &mut self,
        pending: PendingMove,
        mut edits: Vec<(u64, WorkspaceEdit)>,
        found: Option<(Found, TextMatches)>,
        problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if edits.is_empty() && found.is_some() {
            edits.push((NO_SERVER, WorkspaceEdit::default()));
        }
        let (from, to) = (pending.from.clone(), pending.to.clone());
        let directory = pending.directory;
        let name = name_of(&from);
        let verb = match from.parent() == to.parent() {
            true => format!("Rename '{name}' to '{}'", name_of(&to)),
            false => format!("Move '{name}'"),
        };
        let Some((_, last)) = edits.last_mut() else {
            return self.end_move(Some(pending), &name, problem, window, cx);
        };
        // After the changes: they call the file by the name it has before.
        last.operations.push(FileOperation::Rename {
            from: from.clone(),
            to: to.clone(),
            overwrite: false,
            ignore_if_exists: false,
        });
        // With no preview: the changes and the move, made as one that Undo takes back.
        if !pending.preview {
            let made = move |this: &mut Self,
                             plan: Result<Plan, String>,
                             _: &Seen,
                             window: &mut Window,
                             cx: &mut Context<Self>| {
                let plan = match plan {
                    Ok(plan) => plan,
                    Err(why) => {
                        return this.end_move(Some(pending), &name, Some(why), window, cx);
                    }
                };
                let made =
                    this.make_workspace_edit(plan, window, cx, move |this, made, window, cx| {
                        match made {
                            Ok(made) => {
                                this.remember(made);
                                this.tell_moved(pending, cx);
                                this.end_move(None, &name, problem, window, cx);
                            }
                            Err(why) => this.end_move(Some(pending), &name, Some(why), window, cx),
                        }
                    });
                made.detach();
            };
            return self.with_plan(edits, Vec::new(), window, cx, made).detach();
        }
        let shown = move |this: &mut Self,
                          shown: Result<(), (String, Option<PendingMove>)>,
                          window: &mut Window,
                          cx: &mut Context<Self>| {
            match shown {
                Ok(()) => {
                    let (first, matches) = match found {
                        Some((found, matches)) => (Some(found), Some(matches)),
                        None => (None, this.old_mentions(&from, &to, directory, cx)),
                    };
                    if let Some(matches) = matches {
                        this.offer_matches(matches, first, cx);
                    }
                    this.end_move(None, &name, problem, window, cx);
                }
                Err((why, pending)) => this.end_move(pending, &name, Some(why), window, cx),
            }
        };
        self.preview_edits(edits, verb, Some(pending), window, cx, shown)
            .detach();
    }

    /// The end of a move asked for: `pending` is it if nothing was shown or made of it, and
    /// then the file is just moved. `problem` is what to tell the user of its references.
    fn end_move(
        &mut self,
        pending: Option<PendingMove>,
        name: &str,
        problem: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pending) = pending {
            let (from, to, directory) =
                (pending.from.clone(), pending.to.clone(), pending.directory);
            match self.move_now(&from, &to, directory, window, cx) {
                Ok(Moved::Done(_)) => self.tell_moved(pending, cx),
                // The files take their time: whoever asked hears when it is made.
                Ok(Moved::Waiting(made)) => cx
                    .background_spawn(async move {
                        if let Ok(entry) = made.recv().await {
                            let _ = pending.moved.send(entry).await;
                        }
                    })
                    .detach(),
                Err(error) => return could_not_move(name, &error, cx),
            }
        }
        if let Some(why) = problem {
            let text = format!("The references to '{name}' may not all be updated: {why}.");
            let level = NotificationLevel::Warning;
            notify(Notification::new(level, "Explorer", text), cx);
        }
    }

    /// Moves a file with nothing else, through the files of the window, which never put it
    /// over another; its open tabs follow. With files that answer at once, what comes back
    /// is its entry at its new place, or why it could not be moved. With others the answer
    /// is waited for in the background, and a failure is told to the user.
    fn move_now(
        &mut self,
        from: &Path,
        to: &Path,
        directory: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<Moved> {
        let files = self.files();
        let (old, new) = (from.to_path_buf(), to.to_path_buf());
        let into = to.parent().map(Path::to_path_buf);
        let request: FileTask<io::Result<_>> = Box::pin(async move {
            files.rename(&old, &new).await?;
            // The directory it is in now, for the tree to have its entry.
            Ok(match &into {
                Some(into) => Some((into.clone(), files.folder(into).await)),
                None => None,
            })
        });
        let (from, to) = (from.to_path_buf(), to.to_path_buf());
        let answer = match self.ask_files(request, cx) {
            Ok(answer) => answer,
            Err(rest) => {
                let (moved, receiver) = async_channel::bounded(1);
                cx.spawn_in(window, async move |this, cx| {
                    let answer = rest.await;
                    let _ = this.update(cx, |this, cx| match answer {
                        Ok(listed) => {
                            let entry = this.moved_now(&from, &to, directory, listed, cx);
                            let _ = entry.map(|entry| moved.try_send(entry));
                        }
                        Err(error) => could_not_move(&name_of(&from), &error, cx),
                    });
                })
                .detach();
                return Ok(Moved::Waiting(receiver));
            }
        };
        let entry = self.moved_now(&from, &to, directory, answer?, cx);
        Ok(Moved::Done(entry))
    }

    /// The files moved `from` to `to`: the tree, the open tabs and the servers follow.
    /// `listed` is the directory it is in now, as it was read after the move. Returns its
    /// entry there, if the tree has that directory.
    fn moved_now(
        &mut self,
        from: &Path,
        to: &Path,
        directory: bool,
        listed: Option<(PathBuf, io::Result<Folder>)>,
        cx: &mut Context<Self>,
    ) -> Option<EntryId> {
        self.remember(MadeEdit::of_move(from, to, directory));
        if let Some((into, listed)) = listed
            && let Some(parent) = self.known_entry(&into)
            && let Some(project) = &mut self.project
            && project.listed(parent, &into, listed)
        {
            self.watch_loaded_directories();
        }
        self.refresh_project(cx);
        self.move_open_files(from, to, cx);
        self.tell_renamed_one(from, to, directory);
        cx.notify();
        self.known_entry(to)
    }

    /// The project's entry at `path`, if the directories on the way to it were read.
    fn known_entry(&self, path: &Path) -> Option<EntryId> {
        let project = self.project.as_ref()?;
        let mut entry = project.folder_of(path)?;
        for name in path.strip_prefix(project.entry(entry).path()).ok()? {
            let named = |id: &&EntryId| name == project.entry(**id).name();
            entry = *project.children(entry).iter().find(named)?;
        }
        Some(entry)
    }

    /// Whoever asked for the move hears that it was made, once the tree has it there.
    pub(crate) fn tell_moved(&mut self, pending: PendingMove, cx: &mut Context<Self>) {
        let moved = pending.moved;
        self.when_entry(&pending.to, cx, move |_, entry, _| {
            let _ = moved.try_send(entry);
        });
    }

    /// What became of a move that is made, for whoever follows it: the entry at `to`
    /// comes when the tree has it.
    pub(crate) fn moved_to(&mut self, to: &Path, cx: &mut Context<Self>) -> Moved {
        let (moved, receiver) = async_channel::bounded(1);
        self.when_entry(to, cx, move |_, entry, _| {
            let _ = moved.try_send(entry);
        });
        Moved::Waiting(receiver)
    }

    /// Tells the servers that want to know that files went from one path to another.
    pub(crate) fn tell_renamed(&self, renames: &[(PathBuf, PathBuf, bool)]) {
        for (from, to, directory) in renames {
            self.tell_renamed_one(from, to, *directory);
        }
    }

    /// The same for one file, or one directory.
    pub(crate) fn tell_renamed_one(&self, from: &Path, to: &Path, directory: bool) {
        let params = rename_files_params(&[(from.to_path_buf(), to.to_path_buf())]);
        for (_, server) in self.servers_wanting(&[from, to], directory, hears_of_rename) {
            if let Some(params) = params.clone() {
                server.notify("workspace/didRenameFiles", params);
            }
        }
    }

    /// The project's entry at `path`, its directories read on the way to it.
    ///
    /// `None` also while one of them is still being read: with files that take long, the
    /// first time this only starts reading. [`Self::when_entry`] waits for them.
    pub(crate) fn entry_at(&mut self, path: &Path, cx: &mut Context<Self>) -> Option<EntryId> {
        self.look_for_entry(path, cx).ok()
    }

    /// [`Self::entry_at`], or whether the tree may still come to have it: a directory on
    /// the way is being read, or the tree is being read again after a change.
    fn look_for_entry(&mut self, path: &Path, cx: &mut Context<Self>) -> Result<EntryId, bool> {
        let project = self.project.as_ref().ok_or(false)?;
        let mut entry = project.folder_of(path).ok_or(false)?;
        let inside = path.strip_prefix(project.entry(entry).path());
        for name in inside.map_err(|_| false)? {
            self.load_project_directory(entry, cx);
            let project = self.project.as_ref().ok_or(false)?;
            let named = |id: &&EntryId| name == project.entry(**id).name();
            let Some(inside) = project.children(entry).iter().find(named) else {
                let reading =
                    matches!(project.entry(entry).listing(), xm_project::Listing::Loading);
                return Err(reading || self.tree_is_refreshing());
            };
            entry = *inside;
        }
        Ok(entry)
    }

    /// Does `then` with the project's entry at `path`: now if the tree has it, or once
    /// the directories on the way to it have been read, with files that take long. Never
    /// if nothing is there, or another folder is opened first.
    pub(crate) fn when_entry(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, EntryId, &mut Context<Self>) + 'static,
    ) {
        match self.look_for_entry(path, cx) {
            Ok(entry) => then(self, entry, cx),
            Err(true) => self
                .wanted_entries
                .push((path.to_path_buf(), Box::new(then))),
            Err(false) => {}
        }
    }

    /// The tree has more than it had: the entries that were waited for are looked for
    /// again, each a directory further on its way.
    pub(crate) fn give_wanted_entries(&mut self, cx: &mut Context<Self>) {
        for (path, then) in std::mem::take(&mut self.wanted_entries) {
            self.when_entry(&path, cx, then);
        }
    }
}

/// What is done with an entry that was waited for.
pub(crate) type WithEntry = Box<dyn FnOnce(&mut Workspace, EntryId, &mut Context<Workspace>)>;
