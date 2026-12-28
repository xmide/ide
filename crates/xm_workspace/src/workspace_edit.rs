//! Making the changes a language server asks for across files: a workspace edit.
//!
//! A file open in an editor is changed through its document, as one undo step, and stays
//! unsaved like any edit. A file that is not open is read, changed and written back. Before
//! anything is changed every file is checked: the version of an open document against the one
//! the edit was computed for, and every edit against the text. If one does not fit, nothing
//! is changed in any file and the user is told.
//!
//! An edit can also create files and rename them, among its changes to texts: what it says
//! of a file after that is said by the name the file then has. The files are created and
//! renamed first, in the order given, and then the texts are changed. Open tabs follow a
//! renamed file.
//!
//! It can delete files and folders too, and create or rename over what is there. Nothing is
//! destroyed for that: what goes is moved to where it is held (`kept.rs`), which is one more
//! rename among the operations, and undo moves it back. Tabs of deleted files close as for
//! Delete in the Explorer. A file with unsaved changes is not written over.
//!
//! What was made is remembered as one operation. Undo in the editor of a file it changed,
//! while that is the last thing done to that file, takes it back in every file: the open
//! documents by their own undo, the files written on disk by writing back what they had,
//! the files renamed by their old names, and the files created by removing them.
//! Redo makes it again the same way. If one of its files was changed since, nothing is
//! taken back, the user is told, and undo is again each document's own.
//!
//! A Replace in Files is remembered the same way. As it may have changed only files that were
//! not open, Undo and Redo also work from a file opened since: one that has no undo steps of
//! its own.
//!
//! With the keyboard in the Explorer, Undo takes back the last operation that created, renamed,
//! moved or deleted a file, a plain move among them, and Redo makes it again.
//!
//! The workspace hears Undo and Redo before the focused editor does. Each undo step of a
//! document has a number of its own, so an operation knows whether it is the next thing to
//! undo or redo in a document by asking the document which step that is.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::channel::oneshot;

use gpui::{App, Context, Entity, EntityId, Focusable, Task, WeakEntity, Window};
use xm_editor::Document;
use xm_lsp::{FileOperation, PositionEncoding, WorkspaceEdit, file_path, text_edit_ranges};
use xm_project::{EntryId, FileFormat, FileTask, Files, Listed};

use crate::edit_work::{OwnedStep, Write, carry};
use crate::file_moves::only_case_differs;
use crate::kept::{folder_of, give_up, is_kept, place_for, where_held};
use crate::notifications::{Notification, NotificationLevel, notify};
use crate::seen::{Seen, ToSee};
use crate::{Explorer, LanguageServerState, Workspace};

/// In the place of the serial of a language server: what the user asked for, which only moves
/// files. The servers are counted from 1.
pub(crate) const NO_SERVER: u64 = 0;

/// Why changes that were shown are not made.
pub(crate) const CHANGED_SINCE: &str = "a file changed since they were shown";

/// What an edit does, checked and ready to be made.
pub(crate) struct Plan {
    resources: Vec<Resource>,
    files: Vec<Planned>,
    /// The renames the tabs are to follow once it is made: see [`Workspace::tab_moves`].
    moves: Vec<(PathBuf, PathBuf)>,
}

/// The changes to one text: ranges of it, each with what takes its place.
type TextChanges = [(Range<usize>, String)];

impl Plan {
    /// The files it creates (from nowhere), renames and deletes (to where they are held), in
    /// order.
    pub(crate) fn operations(&self) -> impl Iterator<Item = (Option<&Path>, &Path)> {
        let resources = self.resources.iter();
        resources.map(|it| (it.from.as_deref(), it.to.as_path()))
    }

    /// The texts it changes: where each is after it, what it is now, and the changes.
    pub(crate) fn texts(&self, cx: &App) -> Vec<(&Path, String, &TextChanges)> {
        let text = |file: &Planned| match &file.target {
            Target::Document(document) => document.read(cx).buffer().text(),
            Target::Disk(text, _) => text.clone(),
        };
        let files = self.files.iter();
        files
            .map(|file| (file.path.as_path(), text(file), file.edits.as_slice()))
            .collect()
    }

    /// Where each of the files of [`Plan::texts`] is before it; `None` for one it creates.
    pub(crate) fn origins(&self) -> impl Iterator<Item = Option<&Path>> {
        self.files.iter().map(|file| file.origin.as_deref())
    }

    /// Leaves out the changes to texts that are not ticked: `ticks` has one for each, in the
    /// order of [`Plan::texts`].
    pub(crate) fn keep(&mut self, ticks: &[Vec<bool>]) {
        for (file, ticks) in self.files.iter_mut().zip(ticks) {
            let mut ticks = ticks.iter();
            file.edits.retain(|_| ticks.next() == Some(&true));
        }
        // A file that is created is there whatever is written in it.
        self.files
            .retain(|file| file.origin.is_none() || !file.edits.is_empty());
    }
}

/// A file an operation creates (it comes from nowhere), renames, or deletes: then it goes to
/// where it is held.
#[derive(Clone)]
struct Resource {
    from: Option<PathBuf>,
    to: PathBuf,
    /// Whether it is a directory that is renamed: the language servers are told which.
    directory: bool,
}

impl Resource {
    /// Where it was and where it is held, if it is one that is deleted.
    fn held(&self) -> Option<(&Path, &Path)> {
        let from = self.from.as_deref()?;
        is_kept(&self.to).then_some((from, &self.to))
    }
}

/// Where what is at a path really is, links followed, if anything is there.
type Real<'a> = &'a dyn Fn(&Path) -> Option<PathBuf>;

/// Taking something from a place, if it is anywhere, to a place, if it is to be anywhere:
/// creating, renaming, or removing what was created.
type Step<'a> = (Option<&'a Path>, Option<&'a Path>);

/// What making the `resources` takes, in order; or, with `undo`, taking them back.
fn steps(resources: &[Resource], undo: bool) -> Vec<Step<'_>> {
    let mut steps: Vec<Step> = Vec::new();
    for resource in resources {
        steps.push((resource.from.as_deref(), Some(&resource.to)));
    }
    if undo {
        steps.reverse();
        steps
            .iter_mut()
            .for_each(|(from, to)| std::mem::swap(from, to));
    }
    steps
}

/// What making the `resources` renames, or with `undo` what taking them back does, each
/// with whether it is a directory. What they delete, or put back, is not that.
fn renames(resources: &[Resource], undo: bool) -> Vec<(PathBuf, PathBuf, bool)> {
    let renamed = |resource: &Resource| {
        let (from, to) = (resource.from.clone()?, resource.to.clone());
        let places = match undo {
            true => (to, from, resource.directory),
            false => (from, to, resource.directory),
        };
        (!is_kept(&places.0) && !is_kept(&places.1)).then_some(places)
    };
    let mut renames: Vec<_> = resources.iter().filter_map(renamed).collect();
    if undo {
        renames.reverse();
    }
    renames
}

/// Whether there is something at `path`, once the steps noted in `moved` are taken;
/// `before` says what was there before any of them.
fn is_there(moved: &HashMap<PathBuf, bool>, path: &Path, before: impl Fn(&Path) -> bool) -> bool {
    let on_disk = || before(path);
    let gone = |folder: &Path| moved.get(folder) == Some(&false);
    let inside_gone = || path.ancestors().skip(1).any(gone);
    let known = moved.get(path).copied();
    known.unwrap_or_else(|| !inside_gone() && on_disk())
}

/// Where what is at `path` after the `resources` is before them: one of them may have renamed
/// it, or a directory it is in.
fn origin_of(resources: &[Resource], path: &Path) -> PathBuf {
    let mut origin = path.to_path_buf();
    for resource in resources.iter().rev() {
        let inside = origin.strip_prefix(&resource.to).ok();
        if let (Some(from), Some(inside)) = (&resource.from, inside) {
            origin = match inside.as_os_str().is_empty() {
                true => from.clone(),
                false => from.join(inside),
            };
        }
    }
    origin
}

/// Whether the steps can be taken, one after the other: each finds what it takes, and
/// nothing where it puts it. `seen` is what the files said is there.
fn steps_fit(steps: &[Step], seen: &Seen) -> Result<(), String> {
    let mut moved = HashMap::new();
    let before = |path: &Path| seen.is_there(path);
    for (from, to) in steps {
        if let Some(from) = from.filter(|from| !is_there(&moved, from, before)) {
            return Err(format!("{} is not there", from.display()));
        }
        // A change of case finds the file itself where case is ignored.
        let free = |to: &Path| from.is_some_and(|from| only_case_differs(from, to) || !before(to));
        if let Some(to) = to.filter(|to| is_there(&moved, to, before) && !free(to)) {
            return Err(format!("{} is there already", to.display()));
        }
        moved.extend(from.map(|from| (from.to_path_buf(), false)));
        moved.extend(to.map(|to| (to.to_path_buf(), true)));
    }
    Ok(())
}

/// The steps as a request to the files takes them.
fn owned(steps: &[Step]) -> Vec<OwnedStep> {
    let owned = |(from, to): &Step| (from.map(Path::to_path_buf), to.map(Path::to_path_buf));
    steps.iter().map(owned).collect()
}

/// The changes to one file, checked and ready to be made.
struct Planned {
    /// Where the file is before the edit; `None` for one the edit creates.
    origin: Option<PathBuf>,
    /// Where it is after it.
    path: PathBuf,
    target: Target,
    /// In the order of the text, without overlapping.
    edits: Vec<(Range<usize>, String)>,
}

enum Target {
    /// Open in an editor.
    Document(Entity<Document>),
    /// Not open: the text it has on disk, and how it is written there.
    Disk(String, FileFormat),
}

/// A text to compare with another, however the lines of each end.
fn lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Changes to a file that no server asked for: the user chose them from what a search found.
pub(crate) struct ChosenChanges {
    /// Where the file really is, before anything is made.
    pub(crate) path: PathBuf,
    /// The text they are to.
    pub(crate) text: String,
    /// In the order of the text, none over one of the plan they are added to.
    pub(crate) edits: Vec<(Range<usize>, String)>,
}

/// Where what is at `path` before the `resources` is after them.
fn place_after(resources: &[Resource], path: &Path) -> PathBuf {
    let mut place = path.to_path_buf();
    for resource in resources {
        let inside = resource.from.as_ref();
        let inside = inside.and_then(|from| place.strip_prefix(from).ok());
        if let Some(inside) = inside {
            place = match inside.as_os_str().is_empty() {
                true => resource.to.clone(),
                false => resource.to.join(inside),
            };
        }
    }
    place
}

/// How many operations are remembered: the oldest is forgotten first.
const REMEMBERED: usize = 32;

/// A workspace edit that was made, kept to take it back and make it again as one.
pub(crate) struct MadeEdit {
    /// Whether it is taken back now.
    undone: bool,
    /// Whether it is a replacement of the Search panel, whose results follow it.
    is_replacement: bool,
    /// For the move of one file or directory with nothing else: whether it is a directory.
    /// Such a move is taken back through the files of the window (`travel_plain_move`).
    plain_move: Option<bool>,
    resources: Vec<Resource>,
    documents: Vec<DocumentPart>,
    files: Vec<FilePart>,
    /// The files of the machine it was made on, if it holds something there.
    machine: Option<Arc<dyn Files>>,
    /// Whether an Undo or a Redo of it began and did not succeed, or not yet. The user wants
    /// what it holds back: where there is no Trash it is not deleted any more.
    is_wanted: bool,
}

impl Drop for MadeEdit {
    fn drop(&mut self) {
        self.give_up_kept();
    }
}

impl MadeEdit {
    /// It will not be undone: what it deleted is given up.
    fn give_up_kept(&self) {
        let machine = self.machine.as_ref();
        if let Some(machine) = machine.filter(|it| it.has_trash() || !self.is_wanted) {
            self.held().for_each(|(_, place)| give_up(machine, place));
        }
    }

    /// Where each thing it holds was, and where it is held.
    fn held(&self) -> impl Iterator<Item = (&Path, &Path)> {
        self.resources.iter().filter_map(Resource::held)
    }

    /// Leaves of it only that what is still held is put back. All that it was.
    fn only_put_back(&mut self, seen: &Seen) -> (Vec<Resource>, Vec<DocumentPart>, Vec<FilePart>) {
        let held = self.resources.iter();
        let held = held.filter(|it| seen.is_held(&it.to) == Some(true));
        let held = held.cloned().collect();
        (
            std::mem::replace(&mut self.resources, held),
            std::mem::take(&mut self.documents),
            std::mem::take(&mut self.files),
        )
    }

    /// Before it is made again: the folders where it held things went with Undo, and by now
    /// others may know their names.
    fn hold_elsewhere(&mut self) {
        for it in &mut self.resources {
            if let (Some(machine), Some(from), true) = (&self.machine, &it.from, is_kept(&it.to)) {
                it.to = place_for(&**machine, from);
            }
        }
    }

    /// The move of a file, with no change to a text.
    pub(crate) fn of_move(from: &Path, to: &Path, directory: bool) -> Self {
        let (from, to) = (Some(from.to_path_buf()), to.to_path_buf());
        let resource = Resource {
            from,
            to,
            directory,
        };
        Self {
            undone: false,
            is_replacement: false,
            plain_move: Some(directory),
            resources: vec![resource],
            documents: Vec::new(),
            files: Vec::new(),
            machine: None,
            is_wanted: false,
        }
    }

    /// What a Replace in Files changed. `None` if it changed nothing.
    pub(crate) fn of_replacement(
        documents: Vec<DocumentPart>,
        files: Vec<FilePart>,
    ) -> Option<Self> {
        (!files.is_empty() || !documents.is_empty()).then_some(Self {
            undone: false,
            is_replacement: true,
            plain_move: None,
            resources: Vec::new(),
            documents,
            files,
            machine: None,
            is_wanted: false,
        })
    }

    /// Whether it changed the file now at `path`, which has this text, when the file was not
    /// open or in a document closed since. A file it wrote counts for undo whatever it has
    /// now: if that is something else, the user is told. Otherwise the text must be the one
    /// it had: a closed document may never have been saved, and what was undone may be older
    /// than what the file has now.
    ///
    /// A replacement in a single open document is that document's own to undo, and goes with
    /// it.
    fn changed_closed_file(&self, path: &Path, text: &str) -> bool {
        if self.is_replacement && self.files.is_empty() && self.documents.len() == 1 {
            return false;
        }
        let is_text = |had: &str| lines(had) == lines(text);
        let written = |file: &FilePart| match self.undone {
            true => file.origin.as_deref() == Some(path) && is_text(&file.before),
            false => file.path == path,
        };
        let closed = |part: &DocumentPart| {
            let (place, had) = match self.undone {
                true => (&part.origin, &part.before),
                false => (&part.path, &part.after),
            };
            part.document.upgrade().is_none() && place == path && is_text(had)
        };
        self.files.iter().any(written) || self.documents.iter().any(closed)
    }

    /// Where the files it changed that are not open, and the documents closed since, are to
    /// be found before it is undone, or with `undo` false before it is redone. A file it
    /// created is not there to redo.
    fn places(&self, undo: bool) -> Vec<PathBuf> {
        let closed = |part: &&DocumentPart| part.document.upgrade().is_none();
        let closed = self.documents.iter().filter(closed).map(|part| match undo {
            true => Some(&part.path),
            false => Some(&part.origin),
        });
        let files = self.files.iter().map(|file| match undo {
            true => Some(&file.path),
            false => file.origin.as_ref(),
        });
        closed.chain(files).flatten().cloned().collect()
    }

    /// The documents that were closed since are, from now on, files on disk: `seen` has how
    /// each is written there.
    fn forget_closed_documents(&mut self, seen: &Seen) {
        let closed = |part: &mut DocumentPart| part.document.upgrade().is_none();
        for part in self.documents.extract_if(.., closed) {
            let place = match self.undone {
                true => &part.origin,
                false => &part.path,
            };
            let format = seen.text(place).map(|now| now.format);
            self.files.push(FilePart {
                origin: Some(part.origin),
                path: part.path,
                before: part.before,
                after: part.after,
                format: format.unwrap_or_default(),
            });
        }
    }
}

/// What an operation did to a document that was open.
pub(crate) struct DocumentPart {
    /// Where its file is before the operation, and after it.
    origin: PathBuf,
    path: PathBuf,
    /// The text on each side of the operation, for when the document is closed.
    before: String,
    after: String,
    document: WeakEntity<Document>,
    /// Which undo step of the document it is.
    step: u64,
}

impl DocumentPart {
    /// Makes changes to the text of a document, whose file goes from `origin` to `path`:
    /// ranges in the order of the text, without overlapping. `None` if they change nothing,
    /// which is no step to undo.
    pub(crate) fn make(
        document: &Entity<Document>,
        (origin, path): (PathBuf, PathBuf),
        edits: &[(Range<usize>, &str)],
        cx: &mut App,
    ) -> Option<Self> {
        let last = document.read(cx).next_undo();
        let before = document.read(cx).buffer().text();
        document.update(cx, |document, cx| document.replace(edits, cx));
        let step = document.read(cx).next_undo();
        Some(Self {
            origin,
            path,
            before,
            after: document.read(cx).buffer().text(),
            document: document.downgrade(),
            step: step.filter(|step| Some(*step) != last)?,
        })
    }

    /// Whether the operation is the next thing to undo in its document, or to redo.
    fn is_next(&self, undo: bool, cx: &App) -> bool {
        let next = self.document.upgrade().and_then(|document| match undo {
            true => document.read(cx).next_undo(),
            false => document.read(cx).next_redo(),
        });
        next == Some(self.step)
    }
}

/// What an operation did to a file that was not open.
pub(crate) struct FilePart {
    /// Where the file is before the operation; `None` for one it creates.
    origin: Option<PathBuf>,
    /// Where it is after it.
    path: PathBuf,
    before: String,
    after: String,
    format: FileFormat,
}

impl FilePart {
    /// A file at `path` that was written with another text.
    pub(crate) fn written(path: &Path, before: String, after: String, format: FileFormat) -> Self {
        Self {
            origin: Some(path.to_path_buf()),
            path: path.to_path_buf(),
            before,
            after,
            format,
        }
    }

    /// The text the file has on one side of the operation.
    fn text(&self, before: bool) -> &str {
        match before {
            true => &self.before,
            false => &self.after,
        }
    }
}

impl Workspace {
    /// Makes the changes of `edit`, which the language server started as `server` (its
    /// serial) asked for: all of them, or none. If none, the user is told why, which is also
    /// what is returned.
    pub fn apply_workspace_edit(
        &mut self,
        server: u64,
        edit: &WorkspaceEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<Result<(), String>> {
        let edits = vec![(server, edit.clone())];
        let (tell, told) = oneshot::channel();
        let make = move |this: &mut Self,
                         plan: Result<Plan, String>,
                         _: &Seen,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            let made = this.carry_out(server, plan, window, cx, move |_, done, _, _| {
                let _ = tell.send(done);
            });
            made.detach();
        };
        self.with_plan(edits, Vec::new(), window, cx, make).detach();
        told
    }

    /// Plans `edits`, each asked for by the language server with that serial, as one edit,
    /// and gives the plan to `then`: at once with files that answer at once, when they have
    /// answered with others, and never if the workspace is gone before. The files are asked
    /// about every path the edits name, and about `more`, whose texts are read too.
    pub(crate) fn with_plan<R: 'static>(
        &mut self,
        edits: Vec<(u64, WorkspaceEdit)>,
        more: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<Plan, String>, &Seen, &mut Window, &mut Context<Self>) -> R
        + 'static,
    ) -> Task<Option<R>> {
        let request = Seen::ask(&self.files(), self.to_see(&edits, more));
        self.after_files(request, window, cx, move |this, seen, window, cx| {
            let plan = this.plan_workspace_edits(&edits, &seen, cx);
            then(this, plan, &seen, window, cx)
        })
    }

    /// What the files are to be asked for `edits` to be planned.
    fn to_see(&self, edits: &[(u64, WorkspaceEdit)], more: Vec<PathBuf>) -> ToSee {
        let mut to_see = ToSee {
            paths: more.clone(),
            folders: Vec::new(),
            texts: more,
        };
        // An edit names a file as the renames before it left it: where it is now is asked too.
        let mut renames: Vec<Resource> = Vec::new();
        for operation in edits.iter().flat_map(|(_, edit)| &edit.operations) {
            match operation {
                FileOperation::Edit { path, .. } => {
                    let origin = origin_of(&renames, path);
                    to_see.texts.extend([path.clone(), origin.clone()]);
                    to_see.paths.extend([path.clone(), origin]);
                }
                FileOperation::Create { path, .. } => to_see.paths.push(path.clone()),
                FileOperation::Rename { from, to, .. } => {
                    to_see.paths.extend([from.clone(), to.clone()]);
                    // Whether it is a directory: one can be listed.
                    to_see.folders.push(origin_of(&renames, from));
                    let (from, to) = (Some(from.clone()), to.clone());
                    renames.push(Resource {
                        from,
                        to,
                        directory: false,
                    });
                }
                FileOperation::Delete {
                    path, recursive, ..
                } => {
                    let origin = origin_of(&renames, path);
                    if !recursive {
                        to_see.folders.push(origin.clone());
                    }
                    to_see.paths.extend([path.clone(), origin]);
                }
            }
        }
        // To tell which open files, and whether the project, are inside what moves or goes.
        let project = self.project.iter();
        let folders = project.flat_map(|project| {
            let folders = project.folders().iter();
            folders.map(|id| project.entry(*id).path().to_path_buf())
        });
        let open = self.open_files.iter().map(|file| file.path.clone());
        to_see.paths.extend(open.chain(folders));
        to_see
    }

    /// Makes what was planned, if it could be, and remembers it to undo it as one. If it was
    /// not made the user is told why, which is also what `then` hears, once the files have
    /// done their part.
    pub(crate) fn carry_out<R: 'static>(
        &mut self,
        server: u64,
        plan: Result<Plan, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<(), String>, &mut Window, &mut Context<Self>) -> R + 'static,
    ) -> Task<Option<R>> {
        let plan = match plan {
            Ok(plan) => plan,
            Err(why) => {
                self.tell_not_made(server, &why, cx);
                return Task::ready(Some(then(self, Err(why), window, cx)));
            }
        };
        self.make_workspace_edit(plan, window, cx, move |this, made, window, cx| {
            let done = made.map(|made| this.remember(made));
            if let Err(why) = &done {
                this.tell_not_made(server, why, cx);
            }
            then(this, done, window, cx)
        })
    }

    /// Keeps what was made, to undo it.
    pub(crate) fn remember(&mut self, made: MadeEdit) {
        if self.made_edits.len() == REMEMBERED {
            self.made_edits.remove(0);
        }
        self.made_edits.push(made);
    }

    /// The window is closing, or the app quits: nothing will be undone any more, so what the
    /// edits deleted goes to the Trash.
    pub(crate) fn forget_made_edits(&mut self) {
        self.made_edits.clear();
    }

    /// Tells the user why an edit the server asked for was not made.
    pub(crate) fn tell_not_made(&self, server: u64, why: &str, cx: &mut App) {
        let text = format!("The changes were not made: {why}.");
        let source = self.language_servers.iter().find(|it| it.serial == server);
        let other = match server {
            NO_SERVER => "Explorer",
            _ => "Language Server",
        };
        let source = source.map_or(other.into(), |running| running.declared.owner_name.clone());
        notify(
            Notification::new(NotificationLevel::Error, source, text),
            cx,
        );
    }

    /// Checks every file of `edits`, each asked for by the language server with that serial,
    /// and says what to do to each, as one edit. What is on the machine is what the files
    /// said (`seen`): see [`Self::with_plan`].
    fn plan_workspace_edits(
        &mut self,
        edits: &[(u64, WorkspaceEdit)],
        seen: &Seen,
        cx: &mut Context<Self>,
    ) -> Result<Plan, String> {
        let before = |path: &Path| seen.is_there(path);
        // The server's versions must be of the texts as they are now.
        self.forget_closed_tabs(cx);
        self.sync_documents(cx);
        let mut resources: Vec<Resource> = Vec::new();
        let mut planned: Vec<Planned> = Vec::new();
        // What the operations so far put somewhere, or took from somewhere.
        let mut moved: HashMap<PathBuf, bool> = HashMap::new();
        let operations = edits.iter().flat_map(|(server, edit)| {
            let operations = edit.operations.iter();
            operations.map(move |operation| (*server, operation))
        });
        for (server, operation) in operations {
            let ready = |running: &&crate::language_servers::Running| {
                running.serial == server && running.state == LanguageServerState::Ready
            };
            let running = self.language_servers.iter().find(ready);
            let capabilities = running.and_then(|running| running.server.as_ref()?.capabilities());
            if capabilities.is_none() && server != NO_SERVER {
                return Err("the language server that asked for them is gone".into());
            }
            let encoding = capabilities
                .map(PositionEncoding::chosen)
                .unwrap_or_default();
            let documents = running.map_or(&[][..], |running| &running.documents);
            let (path, version, edits) = match operation {
                FileOperation::Edit {
                    path,
                    version,
                    edits,
                } => (path, version, edits),
                FileOperation::Create {
                    path: to,
                    overwrite,
                    ignore_if_exists,
                }
                | FileOperation::Rename {
                    to,
                    overwrite,
                    ignore_if_exists,
                    ..
                } => {
                    let from = match operation {
                        FileOperation::Rename { from, .. } => Some(from),
                        _ => None,
                    };
                    if let Some(from) = from.filter(|from| !is_there(&moved, from, before)) {
                        return Err(format!("{} is not there", from.display()));
                    }
                    // A change of case finds the file itself where case is ignored.
                    let taken = |from: &PathBuf| !only_case_differs(from, to) && before(to);
                    if is_there(&moved, to, before) && from.is_none_or(taken) {
                        match (overwrite, ignore_if_exists) {
                            (true, _) => {
                                self.can_delete(to, seen)?;
                                planned.retain(|file| !file.path.starts_with(to));
                                moved.insert(to.clone(), false);
                                let (from, to) = (Some(to.clone()), place_for(&*self.files, to));
                                resources.push(Resource {
                                    from,
                                    to,
                                    directory: false,
                                });
                            }
                            (false, true) => continue,
                            (false, false) => {
                                return Err(format!("{} is there already", to.display()));
                            }
                        }
                    }
                    match from {
                        Some(from) => {
                            // It may have been in what it goes over.
                            if !is_there(&moved, from, before) {
                                return Err(format!("{} is not there", from.display()));
                            }
                            moved.insert(from.clone(), false);
                            // What was said of the file, or of a file inside it, goes with it.
                            for file in &mut planned {
                                if let Ok(inside) = file.path.strip_prefix(from) {
                                    file.path = match inside.as_os_str().is_empty() {
                                        true => to.clone(),
                                        false => to.join(inside),
                                    };
                                }
                            }
                        }
                        // A new file is an empty one, whose text the edit may then change.
                        None => planned.push(Planned {
                            origin: None,
                            path: to.clone(),
                            target: Target::Disk(String::new(), FileFormat::default()),
                            edits: Vec::new(),
                        }),
                    }
                    moved.insert(to.clone(), true);
                    let is_directory = |from: &PathBuf| {
                        let origin = origin_of(&resources, from);
                        seen.inside(&origin).is_some()
                    };
                    let directory = from.is_some_and(is_directory);
                    let (from, to) = (from.cloned(), to.clone());
                    resources.push(Resource {
                        from,
                        to,
                        directory,
                    });
                    continue;
                }
                FileOperation::Delete {
                    path,
                    recursive,
                    ignore_if_not_exists,
                } => {
                    let name = path.display();
                    if !is_there(&moved, path, before) {
                        match ignore_if_not_exists {
                            true => continue,
                            false => return Err(format!("{name} is not there")),
                        }
                    }
                    self.can_delete(path, seen)?;
                    let origin = origin_of(&resources, path);
                    // Asked only of what is not deleted with all that is in it.
                    if let (Some(inside), false) = (seen.inside(&origin), recursive) {
                        let stays = |it: &Listed| moved.get(&path.join(&it.name)) != Some(&false);
                        if inside.iter().any(stays) {
                            return Err(format!("{name} has files in it"));
                        }
                    }
                    planned.retain(|file| !file.path.starts_with(path));
                    moved.insert(path.clone(), false);
                    let (from, to) = (Some(path.clone()), place_for(&*self.files, path));
                    resources.push(Resource {
                        from,
                        to,
                        directory: false,
                    });
                    continue;
                }
            };
            let name = path.display();
            let known = planned.iter().position(|planned| &planned.path == path);
            if known.is_some_and(|known| !planned[known].edits.is_empty()) {
                return Err(format!("{name} is changed more than once"));
            }
            let gone = |folder: &Path| moved.get(folder) == Some(&false);
            if moved.get(path) != Some(&true) && path.ancestors().any(gone) {
                return Err(format!("{name} is not there"));
            }
            // Where the file is now: the edit may name it as an earlier operation renamed
            // it, or a directory it is in.
            let origin = origin_of(&resources, path);
            // The server names the file as it was told of it, which may not be how its tab
            // does.
            let told = documents
                .iter()
                .find(|open| file_path(open.synced.uri()).as_deref() == Some(origin.as_path()));
            let tab = told.map_or(origin.as_path(), |open| open.path.as_path());
            let target = match (known, self.document_of(tab, cx)) {
                // A file the edit creates, still empty.
                (Some(known), _) => {
                    planned.remove(known);
                    Target::Disk(String::new(), FileFormat::default())
                }
                (None, Some(document)) => {
                    let known = told.map(|open| open.synced.version());
                    if version.is_some() && *version != known {
                        return Err(format!("{name} changed since they were worked out"));
                    }
                    Target::Document(document)
                }
                (None, None) => {
                    let file = seen.text(&origin);
                    let file = file.map_err(|error| format!("{name}: {error}"))?;
                    Target::Disk(file.text.clone(), file.format)
                }
            };
            let ranges = match &target {
                Target::Document(document) => {
                    text_edit_ranges(edits, &document.read(cx).buffer().text(), encoding)
                }
                Target::Disk(text, _) => text_edit_ranges(edits, text, encoding),
            };
            let edits = ranges.ok_or_else(|| format!("they do not fit the text of {name}"))?;
            let created = known.is_some();
            if created || !edits.is_empty() {
                planned.push(Planned {
                    origin: (!created).then_some(origin),
                    path: path.clone(),
                    target,
                    edits,
                });
            }
        }
        let real = |path: &Path| seen.real(path);
        self.check_written_over(&steps(&resources, false), &real, cx)?;
        let moves = self.tab_moves(&steps(&resources, false), &real);
        let files = planned;
        Ok(Plan {
            resources,
            files,
            moves,
        })
    }

    /// Adds to `plan` what the user chose besides what the servers asked for. An error if a
    /// text is no longer the one it was chosen in.
    pub(crate) fn add_chosen(
        &self,
        plan: &mut Plan,
        chosen: Vec<ChosenChanges>,
        seen: &Seen,
        cx: &App,
    ) -> Result<(), String> {
        for ChosenChanges { path, text, edits } in chosen {
            let is_it = |other: &Path| seen.same_file(other, &path);
            let planned = plan.files.iter().position(|file| {
                let origin = file.origin.as_deref();
                origin.is_some_and(is_it)
            });
            let index = match planned {
                Some(index) => index,
                None => {
                    let place = place_after(&plan.resources, &path);
                    // The servers delete the file: there is nothing to change.
                    if is_kept(&place) {
                        continue;
                    }
                    let mut open = self.open_files.iter();
                    let open = open.find(|file| is_it(&file.path));
                    let target = match open.and_then(|file| self.document_of(&file.path, cx)) {
                        Some(document) => Target::Document(document),
                        None => {
                            let name = path.display();
                            let file = seen.text(&path).map_err(|it| format!("{name}: {it}"))?;
                            Target::Disk(file.text.clone(), file.format)
                        }
                    };
                    plan.files.push(Planned {
                        origin: Some(path),
                        path: place,
                        target,
                        edits: Vec::new(),
                    });
                    plan.files.len() - 1
                }
            };
            let file = &mut plan.files[index];
            let now = match &file.target {
                Target::Document(document) => &document.read(cx).buffer().text(),
                Target::Disk(text, _) => text,
            };
            if *now != text {
                return Err(CHANGED_SINCE.into());
            }
            file.edits.extend(edits);
            file.edits.sort_by_key(|(range, _)| range.start);
        }
        Ok(())
    }

    /// Whether what is at `path` may go: not a folder of the project, or one it is in.
    fn can_delete(&self, path: &Path, seen: &Seen) -> Result<(), String> {
        let real = |path: &Path| seen.real(path).unwrap_or_else(|| path.to_path_buf());
        let mut project = self.project.iter();
        let has_one = project.any(|project| {
            let mut folders = project.folders().iter();
            folders.any(|id| real(project.entry(*id).path()).starts_with(real(path)))
        });
        match has_one {
            true => Err(format!("{} has the project in it", path.display())),
            false => Ok(()),
        }
    }

    /// An error if the `steps` write over a file that is open with unsaved changes: they
    /// would be nowhere. `real` says where what is at a path really is.
    fn check_written_over(&self, steps: &[Step], real: Real, cx: &App) -> Result<(), String> {
        let real_of = real;
        for (gone, to) in steps {
            let Some(gone) = gone.filter(|_| to.is_some_and(is_kept)) else {
                continue;
            };
            if !steps.iter().any(|(_, to)| *to == Some(gone)) {
                continue;
            }
            let real = real_of(gone);
            let unsaved = self.open_files.iter().find(|file| {
                let is_modified = |view: &EntityId| {
                    let document = self.view_document(*view, cx);
                    let data = self.editor_data.get(view);
                    document.is_some_and(|it| it.read(cx).is_modified())
                        || data.is_some_and(|it| it.read(cx).is_modified())
                };
                let inside = real_of(&file.path).zip(real.as_ref());
                inside.is_some_and(|(path, real)| path.starts_with(real))
                    && file.views.iter().any(is_modified)
            });
            if let Some(file) = unsaved {
                return Err(format!("{} has unsaved changes", file.path.display()));
            }
        }
        Ok(())
    }

    /// Makes the planned changes: the files are created and renamed, then the files that are
    /// not open are written, by the files of the window in the background, and all of that
    /// is taken back if some of it cannot be done; then the tabs follow their files and the
    /// open documents are changed. `then` hears what was made, or why nothing was: at once
    /// with files that answer at once, and never if the workspace is gone before.
    pub(crate) fn make_workspace_edit<R: 'static>(
        &mut self,
        plan: Plan,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<MadeEdit, String>, &mut Window, &mut Context<Self>) -> R
        + 'static,
    ) -> Task<Option<R>> {
        let mut parts = Vec::new();
        for file in &plan.files {
            let Target::Disk(before, format) = &file.target else {
                continue;
            };
            let mut after = before.clone();
            // From the last: each leaves the ones before it where they were.
            for (range, new) in file.edits.iter().rev() {
                after.replace_range(range.clone(), new);
            }
            parts.push(FilePart {
                origin: file.origin.clone(),
                path: file.path.clone(),
                before: before.clone(),
                after,
                format: *format,
            });
        }
        let steps = owned(&steps(&plan.resources, false));
        let write = |part: &FilePart| Write {
            path: part.path.clone(),
            text: part.after.clone(),
            back: part.before.clone(),
            format: part.format,
        };
        let writes: Vec<Write> = parts.iter().map(write).collect();
        // The documents as they are planned for: one that is typed in meanwhile is left.
        let text = |file: &Planned| match &file.target {
            Target::Document(document) => Some(document.read(cx).buffer().text()),
            Target::Disk(..) => None,
        };
        let texts: Vec<Option<String>> = plan.files.iter().map(text).collect();
        let made = move |this: &mut Self,
                         done: Result<(), String>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            let made = done.map(|()| this.edit_made(plan, parts, &texts, window, cx));
            then(this, made, window, cx)
        };
        // Nothing for the files to do: the documents change now, whatever the files are.
        if steps.is_empty() && writes.is_empty() {
            return Task::ready(Some(made(self, Ok(()), window, cx)));
        }
        let request = carry(self.files(), self.keeper(cx), steps, writes, false);
        self.after_files(request, window, cx, made)
    }

    /// The files did their part of what was planned: the tabs follow their files and the
    /// open documents are changed. `texts` has what each document had when that was asked.
    fn edit_made(
        &mut self,
        plan: Plan,
        parts: Vec<FilePart>,
        texts: &[Option<String>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MadeEdit {
        let Plan {
            resources,
            files,
            moves,
        } = plan;
        let mut documents = Vec::new();
        if !resources.is_empty() {
            self.follow_resources(moves, window, cx);
            // The tab of a file that was created over shows the new one.
            self.check_open_files(window, cx);
        }
        let mut left = Vec::new();
        for (file, text) in files.into_iter().zip(texts) {
            let Target::Document(document) = &file.target else {
                continue;
            };
            // The ranges were made from the text it had: they fit no other.
            if text.as_ref() != Some(&document.read(cx).buffer().text()) {
                left.push(file.path.display().to_string());
                continue;
            }
            let mut edits: Vec<(Range<usize>, &str)> = Vec::new();
            for (range, text) in &file.edits {
                edits.push((range.clone(), text));
            }
            let origin = file.origin.unwrap_or_else(|| file.path.clone());
            let places = (origin, file.path);
            documents.extend(DocumentPart::make(document, places, &edits, cx));
        }
        if !left.is_empty() {
            let text = format!(
                "The changes to {} were not made: it changed meanwhile.",
                left.join(", ")
            );
            let level = NotificationLevel::Warning;
            notify(Notification::new(level, "Workspace Edit", text), cx);
        }
        self.tell_renamed(&renames(&resources, false));
        MadeEdit {
            undone: false,
            is_replacement: false,
            plain_move: None,
            resources,
            documents,
            files: parts,
            machine: Some(self.files()),
            is_wanted: false,
        }
    }

    /// The renames the tabs are to follow once the `steps` are taken, to be asked before
    /// they are: a tab may spell the path of its file another way than the steps do (through
    /// a symbolic link), which can only be found out while the file is still there. `real`
    /// says where what is at a path really is.
    fn tab_moves(&self, steps: &[Step], real_of: Real) -> Vec<(PathBuf, PathBuf)> {
        let mut moves = Vec::new();
        for step in steps {
            let (Some(from), Some(to)) = *step else {
                continue;
            };
            // One with a new file created in its place keeps its tabs.
            if is_kept(to) && steps.contains(&(None, Some(from))) {
                continue;
            }
            let real = real_of(from);
            for file in &self.open_files {
                let path = real_of(&file.path);
                let inside = path.as_ref().zip(real.as_ref());
                let inside = inside.and_then(|(path, real)| path.strip_prefix(real).ok());
                if let Some(inside) = inside.filter(|_| !file.path.starts_with(from)) {
                    let to = match inside.as_os_str().is_empty() {
                        true => to.to_path_buf(),
                        false => to.join(inside),
                    };
                    moves.push((file.path.clone(), to));
                }
            }
            moves.push((from.to_path_buf(), to.to_path_buf()));
        }
        moves
    }

    /// After files were created, renamed, deleted or put back: the tree shows them where they
    /// are, and the tabs follow the renamed ones (see [`Workspace::tab_moves`]) and close with
    /// the deleted ones.
    fn follow_resources(
        &mut self,
        moves: Vec<(PathBuf, PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_project(cx);
        for (from, to) in moves {
            if is_kept(&to) {
                self.close_deleted(&from, window, cx);
            } else if is_kept(&from) {
                self.unmark_deleted(&to, cx);
            } else {
                self.move_open_files(&from, &to, cx);
            }
        }
    }
}

/// What an Undo or a Redo that is on its way goes on with.
struct Travel {
    /// Where the operation is among those remembered.
    index: usize,
    undo: bool,
    /// Whether an Undo of it failed before.
    again: bool,
    /// The Explorer, if the keyboard was in its tree.
    explorer: Option<Entity<Explorer>>,
    /// The document of the editor that had the keyboard, and that editor.
    active: Option<(Entity<Document>, Entity<xm_editor::Editor>)>,
    /// The renames the tabs are to follow.
    moves: Vec<(PathBuf, PathBuf)>,
}

impl Workspace {
    /// Undo or Redo, before the focused editor takes it. If the last thing done to the
    /// document of that editor is a workspace edit (or, for Redo, the last taken back), the
    /// whole of it is taken back (or made again) and `true` is returned: the editor is not
    /// to do anything more. The same if the file of that editor was not open when the edit
    /// changed it, and nothing was done to it since. If a file of the edit changed since, nothing is done to any, the
    /// user is told and the edit is forgotten.
    ///
    /// One whose Undo failed, and that holds what it deleted, is only tried again from there: in
    /// an editor the changes are each file's own to undo.
    ///
    /// With the keyboard in the Explorer's tree it is the last operation on files instead,
    /// and nothing more is ever to be done: not to the active tab, which is elsewhere.
    pub(crate) fn travel_workspace_edit(
        &mut self,
        undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // One at a time: the files have not answered for the last yet.
        if self.edit_travels {
            return true;
        }
        // A document is gone with its last tab: its file is then changed on disk.
        self.forget_closed_tabs(cx);
        let explorer = self.panel_view(Explorer::ID).cloned();
        let explorer = explorer.and_then(|view| view.downcast::<Explorer>().ok());
        let explorer = explorer.filter(|explorer| explorer.read(cx).is_tree_focused(window));
        let view = self.area.pane.read(cx).active_id();
        let editor = view.and_then(|view| self.editor_of(view, cx));
        let editor = editor.filter(|it| it.focus_handle(cx).contains_focused(window, cx));
        let active = editor.map(|editor| (editor.read(cx).document().clone(), editor));
        let index = match &active {
            Some((active, _)) => {
                let changed = self.made_edits.iter().rposition(|made| {
                    let here =
                        |part: &&DocumentPart| part.document.entity_id() == active.entity_id();
                    let part = made.documents.iter().find(here);
                    !made.is_wanted && part.is_some_and(|part| part.is_next(undo, cx))
                });
                changed.or_else(|| self.next_in_opened_file(active, undo, cx))
            }
            None if explorer.is_some() => {
                self.next_operation(undo, |made| !made.resources.is_empty())
            }
            None => None,
        };
        let Some(index) = index else {
            return explorer.is_some();
        };
        let mut made = self.made_edits.remove(index);
        if !undo {
            made.hold_elsewhere();
        }
        if let Some(directory) = made.plain_move {
            self.travel_plain_move((index, made), directory, undo, explorer, window, cx);
            return true;
        }
        let travel = Travel {
            index,
            undo,
            again: std::mem::replace(&mut made.is_wanted, true),
            explorer,
            active,
            moves: Vec::new(),
        };
        // What the files are asked: the texts it is checked against, and what is at the
        // places of its steps and of the open files.
        let texts = made.places(undo);
        if texts.is_empty() && made.resources.is_empty() {
            // Only open documents: nothing of it is the files'.
            self.travel_seen(made, travel, &Seen::default(), window, cx);
            return true;
        }
        let places = made.resources.iter();
        let places = places.flat_map(|it| it.from.iter().chain([&it.to]).cloned());
        let open = self.open_files.iter().map(|file| file.path.clone());
        let to_see = ToSee {
            paths: places.chain(open).chain(texts.clone()).collect(),
            folders: made
                .held()
                .filter_map(|it| folder_of(it.1))
                .map(Path::to_path_buf)
                .collect(),
            texts,
        };
        self.edit_travels = true;
        let request = Seen::ask(&self.files(), to_see);
        let seen = self.after_files(request, window, cx, move |this, seen, window, cx| {
            this.travel_seen(made, travel, &seen, window, cx);
        });
        seen.detach();
        true
    }

    /// Undo or Redo of `made`, once the files said what is there (`seen`): nothing is done
    /// unless every file is as the operation left it. Then the files write and move in the
    /// background, and [`Self::travel_ended`] follows. An Undo that failed before, and that
    /// cannot be done as a whole, only puts back what is held.
    fn travel_seen(
        &mut self,
        mut made: MadeEdit,
        mut travel: Travel,
        seen: &Seen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let undo = travel.undo;
        made.forget_closed_documents(seen);
        let mut fit = self.can_travel(&made, undo, seen, cx);
        if let Some(why) = seen.silence() {
            fit = Err(why);
        } else if undo && travel.again && fit.is_err() {
            let whole = made.only_put_back(seen);
            fit = match made.resources.is_empty() {
                // As when the answer came after it was looked for.
                true => Err("nothing that it deleted is held any more".into()),
                false => self.can_travel(&made, undo, seen, cx),
            };
            if fit.is_err() && !made.resources.is_empty() {
                // The whole of it may be possible the next time.
                (made.resources, made.documents, made.files) = whole;
            }
        }
        let steps = steps(&made.resources, undo);
        travel.moves = self.tab_moves(&steps, &|path| seen.real(path));
        let steps = owned(&steps);
        if let Err(mut why) = fit {
            let held = made
                .held()
                .map(|(from, place)| (from, place, seen.is_held(place)));
            why += &where_held(&held.collect::<Vec<_>>());
            return self.travel_ended(made, travel, Err(why), window, cx);
        }
        // Each file gets the text it has on the other side of the operation.
        let write = |file: &FilePart| Write {
            path: file.path.clone(),
            text: file.text(undo).to_owned(),
            back: file.text(!undo).to_owned(),
            format: file.format,
        };
        let writes: Vec<Write> = made.files.iter().map(write).collect();
        if steps.is_empty() && writes.is_empty() {
            return self.travel_ended(made, travel, Ok(()), window, cx);
        }
        // The texts are changed where the edit leaves the files: before they go back to
        // where they were, or after they are there again.
        self.edit_travels = true;
        let request = carry(self.files(), self.keeper(cx), steps, writes, undo);
        let ended = self.after_files(request, window, cx, move |this, done, window, cx| {
            this.travel_ended(made, travel, done, window, cx);
        });
        ended.detach();
    }

    /// Whether every file is as an Undo or a Redo of `made` is to find it, or why not.
    fn can_travel(&self, made: &MadeEdit, undo: bool, seen: &Seen, cx: &App) -> Result<(), String> {
        let other = |part: &&DocumentPart| !part.is_next(undo, cx);
        let mut changed = made.documents.iter().find(other).map(|part| &part.path);
        let differs = |file: &&FilePart| {
            // Where it is to be found now. One the edit created is not there to redo.
            let place = match undo {
                true => Some(&file.path),
                false => file.origin.as_ref(),
            };
            place.is_some_and(|place| {
                let expected = lines(file.text(!undo));
                let now = seen.text(place).map(|now| lines(&now.text));
                // It may be open since, with changes that are not saved.
                let open = self.document_of(place, cx);
                let shown = open.map(|open| lines(&open.read(cx).buffer().text()));
                now.ok().as_ref() != Some(&expected) || shown.is_some_and(|it| it != expected)
            })
        };
        changed = changed.or(made.files.iter().find(differs).map(|file| &file.path));
        if let Some(path) = changed {
            return Err(format!("{} changed since", path.display()));
        }
        let steps = steps(&made.resources, undo);
        steps_fit(&steps, seen)?;
        self.check_written_over(&steps, &|path| seen.real(path), cx)
    }

    /// The files did their part of an Undo or a Redo, or `done` is why nothing was done:
    /// the tabs, the open documents, the servers and the Explorer follow, and the operation
    /// is again among those remembered. If nothing was done the user is told, and it is
    /// forgotten, unless it is an Undo that is to put back what is held.
    fn travel_ended(
        &mut self,
        mut made: MadeEdit,
        travel: Travel,
        done: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_travels = false;
        let Travel {
            index,
            undo,
            explorer,
            active,
            moves,
            ..
        } = travel;
        if let Err(why) = done {
            let (source, nothing) = match undo {
                true => ("Undo", "Nothing was undone"),
                false => ("Redo", "Nothing was redone"),
            };
            let mut text = format!("{nothing}: {why}.");
            if !made.documents.is_empty() || !made.files.is_empty() {
                text.push_str(" The changes are now each file's own to undo.");
            }
            if undo && made.held().next().is_some() {
                text.push_str(" Undo in the Explorer tries again.");
                if made.machine.as_ref().is_some_and(|it| it.has_trash()) {
                    text.push_str(" What is not put back goes to the Trash with this window.");
                }
                let index = index.min(self.made_edits.len());
                self.made_edits.insert(index, made);
                cx.notify();
            } else {
                // Should a Redo have left something held, it was said to be there.
                made.machine = None;
            }
            let told = Notification::new(NotificationLevel::Warning, source, text);
            return notify(told, cx);
        }
        let renames = renames(&made.resources, undo);
        if !made.resources.is_empty() {
            // The tree still has them where they were.
            let mut entries: Vec<Option<EntryId>> = Vec::new();
            for (from, _, _) in &renames {
                entries.push(self.entry_at(from, cx));
            }
            self.follow_resources(moves, window, cx);
            self.tell_renamed(&renames);
            for ((_, to, _), old) in renames.iter().zip(entries) {
                if let (Some(explorer), Some(old)) = (&explorer, old) {
                    let moved = self.moved_to(to, cx);
                    explorer.update(cx, |explorer, cx| explorer.follow(old, moved, cx));
                }
            }
        }

        for part in &made.documents {
            let Some(document) = part.document.upgrade() else {
                continue;
            };
            // Typed in while the files worked: its own steps come first now.
            if !part.is_next(undo, cx) {
                continue;
            }
            // The editor puts its cursors where the step says.
            let editor = active.as_ref().filter(|(active, _)| *active == document);
            match (editor, undo) {
                (Some((_, editor)), true) => editor.update(cx, |editor, cx| editor.undo(cx)),
                (Some((_, editor)), false) => editor.update(cx, |editor, cx| editor.redo(cx)),
                (None, true) => drop(document.update(cx, |document, cx| document.undo(cx))),
                (None, false) => drop(document.update(cx, |document, cx| document.redo(cx))),
            }
        }
        // The files written that are open since show what they have now.
        self.check_open_files(window, cx);
        if made.is_replacement {
            self.refresh_search(cx);
        }
        (made.undone, made.is_wanted) = (undo, false);
        let index = index.min(self.made_edits.len());
        self.made_edits.insert(index, made);
        cx.notify();
    }

    /// Takes back the move of a file or directory that was made with nothing else, or makes
    /// it again, through the files of the window: they never put it over another. Nothing
    /// waits for them: when they answer, the tree, the tabs, the servers and the Explorer
    /// follow, and the operation is again among those remembered, at `index`. If they
    /// refuse, the user is told and the operation is forgotten.
    fn travel_plain_move(
        &mut self,
        (index, mut made): (usize, MadeEdit),
        directory: bool,
        undo: bool,
        explorer: Option<Entity<Explorer>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Resource {
            from: Some(from),
            to,
            ..
        }) = made.resources.first()
        else {
            return;
        };
        let (from, to) = match undo {
            true => (to.clone(), from.clone()),
            false => (from.clone(), to.clone()),
        };
        let files = self.files();
        let (old, new) = (from.clone(), to.clone());
        let request: FileTask<_> = Box::pin(async move { files.rename(&old, &new).await });
        let moved = move |this: &mut Self,
                          done: std::io::Result<()>,
                          _: &mut Window,
                          cx: &mut Context<Self>| {
            if let Err(error) = done {
                let (source, nothing) = match undo {
                    true => ("Undo", "Nothing was undone"),
                    false => ("Redo", "Nothing was redone"),
                };
                let text = format!("{nothing}: {error}.");
                let told = Notification::new(NotificationLevel::Warning, source, text);
                return notify(told, cx);
            }
            // The tree still has it where it was.
            let old = this.entry_at(&from, cx);
            this.refresh_project(cx);
            if let Some(keeper) = this.keeper(cx) {
                keeper.renamed([(&*from, &*to)].into_iter());
            }
            this.move_open_files(&from, &to, cx);
            this.tell_renamed_one(&from, &to, directory);
            if let (Some(explorer), Some(old)) = (explorer, old) {
                let moved = this.moved_to(&to, cx);
                explorer.update(cx, |explorer, cx| explorer.follow(old, moved, cx));
            }
            made.undone = undo;
            let index = index.min(this.made_edits.len());
            this.made_edits.insert(index, made);
            cx.notify();
        };
        self.after_files(request, window, cx, moved).detach();
    }

    /// Which operation is the next to undo or redo from a document that has no steps of its
    /// own: one that changed its file before it was opened.
    fn next_in_opened_file(
        &self,
        document: &Entity<Document>,
        undo: bool,
        cx: &App,
    ) -> Option<usize> {
        let path = self.open_files.iter().map(|file| &file.path);
        let path = path
            .into_iter()
            .find(|path| self.document_of(path, cx).as_ref() == Some(document))?;
        let document = document.read(cx);
        if document.next_undo().is_some() || document.next_redo().is_some() {
            return None;
        }
        let text = document.buffer().text();
        self.next_operation(undo, |made| {
            !made.is_wanted && made.changed_closed_file(path, &text)
        })
    }

    /// Which of the operations that `concern` something is the next to undo: the last that is
    /// not undone. Or to redo: the first undone after that one, as a new operation ends what
    /// there was to redo.
    fn next_operation(&self, undo: bool, concern: impl Fn(&MadeEdit) -> bool) -> Option<usize> {
        let done = |made: &MadeEdit| concern(made) && !made.undone;
        let last = self.made_edits.iter().rposition(done);
        if undo {
            return last;
        }
        let after = last.map_or(0, |last| last + 1);
        let next = self.made_edits[after..].iter().position(concern);
        next.map(|next| after + next)
    }
}
