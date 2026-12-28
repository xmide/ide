//! Open files whose file was changed by another program.
//!
//! Every open file remembers how its file looked on disk when it was read or last saved (a
//! [`FileStamp`]). When the file no longer looks like that, someone else wrote it. If
//! nothing was changed here, the new text is taken, in every tab of the file. If there are
//! unsaved changes here, nothing is touched and the user is asked which of the two to keep.
//!
//! Until they say, nothing writes the file. Saving looks at the file too, right before it is
//! written ([`Workspace::write_in_order`]): the change may be of this moment, as those of a
//! coding agent are.
//!
//! A file that is gone from disk keeps its tab and its text, and the tab says so if the text
//! has unsaved changes: saving puts it back, but it is not saved by itself.
//!
//! A custom editor that keeps the file's data is asked to read the file again, on the same
//! terms: at once without unsaved changes, after asking the user with them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Context, Entity, EntityId, PromptLevel, Task, Window};
use xm_editor::Document;
use xm_project::{FileStamp, VersionKind};

use crate::file_tab::tab_title;
use crate::files::{has_text, in_open_window};
use crate::local_history::Text;
use crate::save::SavedBy;
use crate::{EditorRequest, Workspace};

/// How long the alert of a save is there before an answer to it counts.
const NOT_YET: Duration = Duration::from_millis(500);

/// Why the text of an open file is not of what is on disk, which another program wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Differs {
    /// It is being read.
    Reading,
    /// The user is asked which to keep.
    Asking,
    /// The user did not say, or it could not be read: they are asked when they save.
    Undecided,
    /// The user keeps what is here: their next save replaces what is on disk.
    Kept,
}

impl Workspace {
    /// Looks at the file of every open tab and deals with those another program changed.
    /// Called when the user comes back to the window and when the watcher of the project's
    /// folder reports a change. The files are all asked about at once.
    pub(crate) fn check_open_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths: Vec<_> = self.open_files.iter().map(|it| it.path.clone()).collect();
        // What is being saved here changes on disk, and not by another program.
        let checked = paths.into_iter().filter(|it| !self.is_being_written(it));
        for path in checked.collect::<Vec<_>>() {
            let stamp = self.files.stamp(&path);
            let then =
                move |this: &mut Self, stamp, window: &mut Window, cx: &mut Context<Self>| {
                    match stamp {
                        Some(stamp) => this.check_open_file(&path, stamp, window, cx),
                        None => this.file_is_gone(&path, cx),
                    }
                };
            self.after_files(stamp, window, cx, then).detach();
        }
    }

    /// There is no file at `path` now: its tabs say so if they have unsaved changes, as when it
    /// is deleted here. Not of another machine, which may only not be reached.
    pub(crate) fn file_is_gone(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(document) = self.document_of(path, cx).filter(|_| self.files.is_local()) else {
            return;
        };
        let file = self.open_files.iter().find(|file| file.path == path);
        if let Some(file) = file.filter(|_| document.read(cx).is_modified()) {
            self.mark_deleted(&file.views, true, cx);
        }
    }

    /// The file at `path` looks like `stamp` now: deals with it if that is not how it
    /// looked when it was read or last saved here.
    pub(crate) fn check_open_file(
        &mut self,
        path: &Path,
        stamp: FileStamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.open_files.iter().position(|file| file.path == path);
        let Some(index) = found.filter(|_| !self.is_being_written(path)) else {
            return;
        };
        // It is there, also if it was deleted before.
        self.mark_deleted(&self.open_files[index].views, false, cx);
        let file = &self.open_files[index];
        if file.disk == Some(stamp) {
            return;
        }
        self.note_written_by_others(path, cx);
        let file = &self.open_files[index];
        let document = |view| self.view_document(view, cx);
        let document = file.views.iter().copied().find_map(document);
        let path = file.path.clone();
        let Some(document) = document else {
            // No text of ours: the tabs of editors that keep the data, if any.
            let keeps_data = |view: &&EntityId| self.editor_data.contains_key(view);
            let views: Vec<_> = file.views.iter().filter(keeps_data).copied().collect();
            if !views.is_empty() {
                self.open_files[index].disk = Some(stamp);
                self.reload_editors(path, views, window, cx);
            }
            return;
        };
        // Whatever is decided about this version of the file, it is decided once. What is
        // answered to the question that is open, if it is, is said of this one too; and one
        // that was left for later comes when the user saves.
        let is_asking = match file.differs {
            Some(Differs::Asking) => true,
            Some(Differs::Undecided) => document.read(cx).is_modified(),
            _ => false,
        };
        self.open_files[index].disk = Some(stamp);
        if let Some(keeper) = self.keeper(cx) {
            let before = Text::InBuffer(document.read(cx).saved().clone());
            keeper.keep(&path, before, VersionKind::Before);
        }
        match is_asking {
            true => self.keep_changed_text(&path, cx),
            false => self.reload_file(document, false, window, cx).detach(),
        }
    }

    /// Keeps in the local history what another program wrote in the file at `path`, which
    /// is not taken here: it is read now, before it can be written over.
    fn keep_changed_text(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(keeper) = self.keeper(cx) else {
            return;
        };
        let (read, path) = (self.files.read_text(path), path.to_path_buf());
        self.when_files(read, cx, move |_, read, _| {
            if let Ok(read) = read {
                keeper.keep(&path, Text::Here(read.text), VersionKind::Changed);
            }
        });
    }

    /// Replaces the text of an open file with what is on disk now, in all its tabs. If the
    /// file cannot be read any more, the text stays. If the user did not ask for this
    /// (`asked`) and has unsaved changes, it stays too, and they are asked, but not if the
    /// file has the text it had. The answer is whether it was replaced.
    fn reload_file(
        &mut self,
        document: Entity<Document>,
        asked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(file) = self.file_of_document(&document, cx) else {
            return Task::ready(false);
        };
        file.differs = Some(Differs::Reading);
        let (path, disk) = (file.path.clone(), file.disk);
        let read = self.files.read_text(&path);
        let then = move |this: &mut Self, read, window: &mut Window, cx: &mut Context<Self>| {
            // Changed again meanwhile, or deleted: this is of before that, however late it
            // comes, and whoever saw that deals with it.
            let file = this.file_of_document(&document, cx);
            let Some(file) = file.filter(|it| it.disk == disk) else {
                return false;
            };
            let format = file.format.unwrap_or_default();
            let is_kept = !asked && document.read(cx).is_modified();
            // They go on after this: one that finds the file undecided asks by itself.
            let is_saving = !std::mem::take(&mut file.waiting).is_empty();
            let Ok(read): Result<xm_project::TextFile, _> = read else {
                match is_kept && !is_saving {
                    true => this
                        .ask_about_changed_file(&document, false, window, cx)
                        .detach(),
                    false => file.differs = Some(Differs::Undecided),
                }
                return false;
            };
            if is_kept && has_text(&read, document.read(cx).saved(), format) {
                file.differs = None;
                this.auto_save_later(&document, window, cx);
                return false;
            }
            if let Some(keeper) = this.keeper(cx) {
                keeper.keep(&path, Text::Here(read.text.clone()), VersionKind::Changed);
            }
            if is_kept && is_saving {
                if let Some(file) = this.file_of_document(&document, cx) {
                    file.differs = Some(Differs::Undecided);
                }
                return false;
            }
            if is_kept {
                this.ask_about_changed_file(&document, false, window, cx)
                    .detach();
                return false;
            }
            if let Some(file) = this.file_of_document(&document, cx) {
                (file.format, file.differs) = (Some(read.format), None);
            }
            document.update(cx, |document, cx| document.reload(&read.text, cx));
            this.auto_saved(document.entity_id());
            true
        };
        let reloaded = self.after_files(read, window, cx, then);
        cx.spawn(async move |_, _| reloaded.await.unwrap_or(false))
    }

    /// The user saves `document` while its file is read again: it is saved, with what it has
    /// then, once that is read. If it has another text by then, they are asked.
    pub(crate) fn save_once_read(
        &mut self,
        document: &Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<Option<FileStamp>>> {
        let Some(file) = self.file_of_document(document, cx) else {
            return Task::ready(None);
        };
        let (waiting, read) = async_channel::bounded(1);
        file.waiting.push(waiting);
        let document = document.clone();
        cx.spawn_in(window, async move |workspace, cx| {
            let _ = read.recv().await;
            let saving = in_open_window(&workspace, cx, |workspace, window, cx| {
                // Its tabs may be closed by now, or the file deleted: not put back then.
                let file = workspace.file_of_document(&document, cx);
                let Some(file) = file.filter(|file| file.disk.is_some()) else {
                    return Task::ready(None);
                };
                if !document.read(cx).is_modified() {
                    return Task::ready(Some(file.disk));
                }
                let (path, format) = (file.path.clone(), file.format.unwrap_or_default());
                workspace.write_document(&document, &path, format, SavedBy::User, window, cx)
            });
            saving?.await
        })
    }

    /// The file of custom editors that keep its data changed on disk: they are asked to read
    /// it again, once the user agreed if any of them has unsaved changes.
    fn reload_editors(
        &mut self,
        path: PathBuf,
        views: Vec<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_modified = |view: &EntityId| self.editor_data[view].read(cx).is_modified();
        let answer = views
            .iter()
            .any(is_modified)
            .then(|| changed_file_prompt(&path, false, window, cx));
        cx.spawn(async move |workspace, cx| {
            if let Some(answer) = answer
                && answer.await != Some(1)
            {
                return;
            }
            let _ = workspace.update(cx, |workspace, cx| {
                for view in views {
                    workspace.ask_editor(view, EditorRequest::Reload, cx);
                }
            });
        })
        .detach();
    }

    /// The file of `document` changed on disk and has unsaved changes here: only the user knows
    /// which version they want. `saving` is whether they were saving it. The answer is whether
    /// it was read again, and nothing is left unsaved.
    fn ask_about_changed_file(
        &mut self,
        document: &Entity<Document>,
        saving: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(file) = self.file_of_document(document, cx) else {
            return Task::ready(false);
        };
        file.differs = Some(Differs::Asking);
        let path = file.path.clone();
        let mut asking = changed_file_prompt(&path, saving, window, cx);
        let document = document.clone();
        cx.spawn_in(window, async move |workspace, cx| {
            // Right after a save, what answers at once is a key typed for the text.
            let answer = loop {
                let since = cx.background_executor().now();
                let answer = asking.await;
                let took = cx.background_executor().now().duration_since(since);
                if !saving || answer.is_none() || took >= NOT_YET {
                    break answer;
                }
                let again = in_open_window(&workspace, cx, |_, window, cx| {
                    changed_file_prompt(&path, saving, window, cx)
                });
                match again {
                    Some(again) => asking = again,
                    None => break None,
                }
            };
            let reloading = in_open_window(&workspace, cx, |workspace, window, cx| {
                // The index of the button, in the order given below.
                if answer == Some(1) {
                    return workspace.reload_file(document, true, window, cx);
                }
                if let Some(file) = workspace.file_of_document(&document, cx) {
                    file.differs = Some(match answer {
                        Some(0) => Differs::Kept,
                        _ => Differs::Undecided,
                    });
                }
                Task::ready(false)
            });
            match reloading {
                Some(reloading) => reloading.await,
                None => false,
            }
        })
    }

    /// The user saves `document` to its file at `path`, which another program changed: it
    /// looks like `now`. It is not saved, and they are asked which to keep. The answer is as
    /// that of [`Self::write_document`].
    pub(crate) fn changed_under_save(
        &mut self,
        path: &Path,
        document: &Entity<Document>,
        now: FileStamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Option<Option<FileStamp>>> {
        // Seen already since the file was looked at, and asked about.
        let is_seen = |it: &Differs| matches!(it, Differs::Reading | Differs::Asking);
        let file = self.open_files.iter_mut().find(|file| file.path == path);
        let Some(file) = file.filter(|file| !file.differs.as_ref().is_some_and(is_seen)) else {
            return Task::ready(None);
        };
        file.disk = Some(now);
        let asking = self.ask_about_changed_file(document, true, window, cx);
        cx.spawn(async move |_, _| asking.await.then_some(Some(now)))
    }
}

/// Asks the user which version of a file to keep: the answer is the index of the button.
/// `saving` is whether they were saving it.
fn changed_file_prompt(
    path: &Path,
    saving: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl Future<Output = Option<usize>> + use<> {
    let (what, again) = match saving {
        true => ("It changed on disk, so it was not saved.", " again"),
        false => ("It has unsaved changes here, so it was not reloaded.", ""),
    };
    let detail = format!(
        "{what} If you keep your changes, saving{again} will replace the version on disk. If you \
         reload it, your unsaved changes are lost."
    );
    let answer = window.prompt(
        PromptLevel::Warning,
        &format!("{} was changed by another program", tab_title(path)),
        Some(&detail),
        // It comes while the user types, and on macOS Enter is for the first and a space for
        // the last: neither loses anything.
        &["Keep My Changes", "Reload from Disk", "Decide Later"],
        cx,
    );
    async move { answer.await.ok() }
}

#[cfg(test)]
mod tests {

    use gpui::{TestAppContext, VisualTestContext};
    use xm_settings::SettingsRegistry;

    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::{Arc, Mutex};

    use xm_project::{Delete, FileTask, Files, Listed, LocalFiles, OpenError};

    use super::*;
    use crate::tests::{TestFolder, open_workspace, pass_time, wait_until};

    /// A window with this file open, which says "one\n", and has the keyboard. The settings are
    /// `settings`.
    struct Desk<'a> {
        workspace: Entity<Workspace>,
        path: PathBuf,
        cx: &'a mut VisualTestContext,
        _folder: TestFolder,
    }

    fn open<'a>(name: &str, settings: &str, cx: &'a mut TestAppContext) -> Desk<'a> {
        let folder = TestFolder::new(name, &["w/a.txt", "settings.toml"]);
        let home = folder.0.canonicalize().unwrap();
        let (path, file) = (home.join("w/a.txt"), home.join("settings.toml"));
        std::fs::write(&path, "one\n").unwrap();
        std::fs::write(&file, settings).unwrap();
        let mut registry = SettingsRegistry::default();
        crate::register_auto_save_settings(&mut registry).unwrap();
        cx.update(|cx| crate::init_settings(registry, Some(file), cx));
        let (workspace, cx) = open_workspace(cx);
        workspace.update_in(cx, |it, window, cx| it.open_file(&path, window, cx));
        cx.run_until_parked();
        Desk {
            workspace,
            path,
            cx,
            _folder: folder,
        }
    }

    impl Desk<'_> {
        fn save(&mut self) -> Task<bool> {
            let saving = self.workspace.update_in(self.cx, |it, window, cx| {
                let view = it.area.pane.read(cx).active_id().unwrap();
                it.save_view(view, window, cx)
            });
            self.cx.run_until_parked();
            saving
        }

        /// What the save answers, once the user answered the question with `button`.
        fn answer(&mut self, saving: Task<bool>, button: &str) -> bool {
            let (message, _) = self.cx.pending_prompt().unwrap();
            assert_eq!(message, "a.txt was changed by another program");
            self.cx.executor().advance_clock(NOT_YET);
            self.cx.simulate_prompt_answer(button);
            self.cx.run_until_parked();
            self.cx.executor().block_test(saving)
        }

        /// As the watcher does when something changed.
        fn look(&mut self) {
            self.workspace
                .update_in(self.cx, |it, window, cx| it.check_open_files(window, cx));
            self.cx.run_until_parked();
        }

        fn on_disk(&self) -> String {
            std::fs::read_to_string(&self.path).unwrap()
        }

        fn change(&self, text: &str) {
            std::fs::write(&self.path, text).unwrap();
        }

        /// The text, and whether the tab says that it is not saved, and that the file is gone.
        fn text(&mut self) -> (String, bool, bool) {
            self.workspace.read_with(self.cx, |it, cx| {
                let pane = it.area.pane.read(cx);
                let at = pane.active_index().unwrap();
                let text = pane.editor(at).unwrap().read(cx).buffer().text();
                (text, pane.is_tab_modified(at), pane.is_tab_deleted(at))
            })
        }
    }

    #[gpui::test]
    fn saving_over_what_another_program_wrote_asks_first(cx: &mut TestAppContext) {
        let mut desk = open("disk-save-over", "", cx);
        // Two at once, and one right after: what is written here is not of another program.
        desk.cx.simulate_input("a");
        let first = desk.save();
        desk.cx.simulate_input("b");
        let (second, third) = (desk.save(), desk.save());
        for saving in [first, second, third] {
            assert!(desk.cx.executor().block_test(saving));
        }
        assert!(!desk.cx.has_pending_prompt());
        assert_eq!(desk.on_disk(), "abone\n");

        // Nobody has seen the change yet.
        desk.change("theirs\n");
        desk.cx.simulate_input("c");
        let saving = desk.save();
        assert_eq!(desk.on_disk(), "theirs\n");
        // The watcher sees it now, and does not ask about it again.
        desk.look();
        assert!(!desk.answer(saving, "Decide Later"));
        assert!(!desk.cx.has_pending_prompt());
        assert_eq!(desk.text(), ("abcone\n".into(), true, false));
        // Nothing was decided, so it is asked again.
        let saving = desk.save();
        assert!(!desk.answer(saving, "Keep My Changes"));
        assert_eq!(desk.on_disk(), "theirs\n");
        // Now it was: the next save is over what is there.
        let saving = desk.save();
        assert!(desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "abcone\n");
        assert_eq!(desk.text(), ("abcone\n".into(), false, false));

        desk.change("theirs again\n");
        desk.cx.simulate_input("d");
        let saving = desk.save();
        assert!(desk.answer(saving, "Reload from Disk"));
        assert_eq!(desk.on_disk(), "theirs again\n");
        assert_eq!(desk.text(), ("theirs again\n".into(), false, false));
        desk.cx.simulate_input("e");
        let saving = desk.save();
        assert!(desk.cx.executor().block_test(saving));
        assert!(!desk.cx.has_pending_prompt() && desk.on_disk().contains('e'));
    }

    #[gpui::test]
    fn saves_that_wait_for_each_other_are_not_changes_of_another_program(cx: &mut TestAppContext) {
        let mut desk = open("disk-in-order", "", cx);
        crate::tests::use_slow_files(&desk.workspace, &[], desk.cx);
        let mut saves = Vec::new();
        for text in ["a", "b", "c"] {
            desk.cx.simulate_input(text);
            saves.push(desk.save());
        }
        pass_time(3000, desk.cx);
        assert!(!desk.cx.has_pending_prompt());
        for saving in saves {
            assert!(desk.cx.executor().block_test(saving));
        }
        assert_eq!(desk.on_disk(), "abcone\n");
        assert_eq!(desk.text(), ("abcone\n".into(), false, false));
    }

    /// The files of the disk, with what can go wrong with those of another machine.
    #[derive(Clone)]
    struct OddFiles {
        executor: gpui::BackgroundExecutor,
        /// How long the next reads take to answer, each with what there was when it was asked.
        reads: Arc<Mutex<Vec<u64>>>,
        /// Nothing is found when it is looked at.
        is_blind: Arc<AtomicBool>,
        /// A write ends after half of it, with an error.
        breaks: Arc<AtomicBool>,
        is_local: bool,
    }

    impl OddFiles {
        fn of(desk: &mut Desk, is_local: bool) -> Self {
            let files = Self {
                executor: desk.cx.executor(),
                reads: Arc::default(),
                is_blind: Arc::default(),
                breaks: Arc::default(),
                is_local,
            };
            let its = Arc::new(files.clone());
            desk.workspace.update(desk.cx, |it, _| it.set_files(its));
            files
        }
    }

    impl Files for OddFiles {
        fn list(&self, path: &Path) -> FileTask<std::io::Result<Vec<Listed>>> {
            LocalFiles.list(path)
        }
        fn real_path(&self, path: &Path) -> FileTask<std::io::Result<PathBuf>> {
            LocalFiles.real_path(path)
        }
        fn read(&self, path: &Path, _: u64) -> FileTask<Result<Vec<u8>, OpenError>> {
            let read = std::fs::read(path).map_err(OpenError::Io);
            let mut reads = self.reads.lock().unwrap();
            let wait = (!reads.is_empty()).then(|| reads.remove(0));
            let timer = self
                .executor
                .timer(Duration::from_millis(wait.unwrap_or(0)));
            Box::pin(async move {
                timer.await;
                read
            })
        }
        fn write(&self, path: &Path, mut bytes: Vec<u8>) -> FileTask<std::io::Result<()>> {
            if !self.breaks.load(Relaxed) {
                return LocalFiles.write(path, bytes);
            }
            bytes.truncate(bytes.len() / 2);
            let half = LocalFiles.write(path, bytes);
            Box::pin(async move {
                half.await
                    .and(Err(std::io::Error::other("the disk is full")))
            })
        }
        fn stamp(&self, path: &Path) -> FileTask<Option<FileStamp>> {
            match self.is_blind.load(Relaxed) {
                true => Box::pin(async { None }),
                false => LocalFiles.stamp(path),
            }
        }
        fn create(&self, path: &Path, directory: bool) -> FileTask<std::io::Result<()>> {
            LocalFiles.create(path, directory)
        }
        fn create_private(&self, path: &Path) -> FileTask<std::io::Result<()>> {
            LocalFiles.create_private(path)
        }
        fn rename(&self, from: &Path, to: &Path) -> FileTask<std::io::Result<()>> {
            LocalFiles.rename(from, to)
        }
        fn delete(&self, path: &Path, how: Delete) -> FileTask<std::io::Result<()>> {
            LocalFiles.delete(path, how)
        }
        fn delete_empty(&self, path: &Path) -> FileTask<std::io::Result<()>> {
            LocalFiles.delete_empty(path)
        }
        fn holding_folder(&self) -> PathBuf {
            LocalFiles.holding_folder()
        }
        fn is_local(&self) -> bool {
            self.is_local
        }
    }

    #[gpui::test]
    fn a_read_that_ends_after_a_later_one_is_nothing(cx: &mut TestAppContext) {
        let mut desk = open("disk-late-read", "", cx);
        let files = OddFiles::of(&mut desk, true);
        *files.reads.lock().unwrap() = vec![2000, 100];
        desk.change("1\n");
        desk.look();
        desk.change("22\n");
        desk.look();
        pass_time(300, desk.cx);
        assert_eq!(desk.text(), ("22\n".into(), false, false));
        pass_time(3000, desk.cx);
        assert_eq!(desk.text(), ("22\n".into(), false, false));

        // Typed in while both are read: one question.
        *files.reads.lock().unwrap() = vec![2000, 100];
        desk.change("333\n");
        desk.look();
        desk.change("4444\n");
        desk.look();
        desk.cx.simulate_input("mine ");
        // It is not written before they end: nobody was asked yet.
        let saving = desk.save();
        assert_eq!(desk.on_disk(), "4444\n");
        pass_time(300, desk.cx);
        assert_eq!(desk.on_disk(), "4444\n");
        assert!(!desk.answer(saving, "Keep My Changes"));
        pass_time(3000, desk.cx);
        assert!(!desk.cx.has_pending_prompt());
        assert!(desk.text().1);
        let saving = desk.save();
        assert!(desk.cx.executor().block_test(saving));
        assert!(desk.on_disk().contains("mine "));
    }

    #[gpui::test]
    fn a_file_that_goes_while_it_is_read_can_be_saved(cx: &mut TestAppContext) {
        let mut desk = open("disk-goes", "", cx);
        let files = OddFiles::of(&mut desk, true);
        // Deleted here, with changes that are not saved.
        *files.reads.lock().unwrap() = vec![1000];
        desk.change("theirs\n");
        desk.look();
        desk.cx.simulate_input("a");
        let waits = desk.save();
        std::fs::remove_file(&desk.path).unwrap();
        let path = desk.path.clone();
        desk.workspace.update_in(desk.cx, |it, window, cx| {
            it.close_deleted(&path, window, cx)
        });
        assert!(!desk.cx.executor().block_test(waits));
        assert!(!path.exists());
        pass_time(2000, desk.cx);
        assert!(!desk.cx.has_pending_prompt());
        let saving = desk.save();
        assert!(desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "aone\n");

        // Opened again in another tab while it is read: the read is of that one too.
        *files.reads.lock().unwrap() = vec![1000];
        desk.change("theirs\n");
        desk.look();
        desk.cx.simulate_input("b");
        let before = desk.save();
        desk.workspace.update_in(desk.cx, |it, window, cx| {
            let views = it.open_files[0].views.clone();
            let with = crate::custom_editors::OpenWith::Text;
            it.replace_file_tabs(&path, views, with, None, window, cx);
        });
        desk.cx.run_until_parked();
        let saving = desk.save();
        assert_eq!(desk.on_disk(), "theirs\n");
        pass_time(2000, desk.cx);
        assert!(!desk.answer(saving, "Keep My Changes"));
        assert!(!desk.cx.executor().block_test(before));
        assert!(!desk.cx.has_pending_prompt());
        let saving = desk.save();
        assert!(desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "abone\n");
    }

    #[gpui::test]
    fn a_file_with_the_same_text_is_not_a_change(cx: &mut TestAppContext) {
        let settings = "[files]\nauto_save = 'after_delay'\nauto_save_delay = 500\n";
        let mut desk = open("disk-same", settings, cx);
        let files = OddFiles::of(&mut desk, true);
        // As when a branch is taken and left: another time, and the same text.
        let touch = |desk: &Desk| {
            let before = std::fs::metadata(&desk.path).unwrap().modified().unwrap();
            let file = std::fs::File::options().write(true).open(&desk.path);
            let later = before + Duration::from_secs(5);
            file.unwrap().set_modified(later).unwrap();
        };
        desk.cx.simulate_input("a");
        touch(&desk);
        let saving = desk.save();
        assert!(!desk.cx.has_pending_prompt());
        assert!(desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "aone\n");

        // Seen by the watcher, while auto save would write it: it does after.
        desk.cx.simulate_input("b");
        touch(&desk);
        *files.reads.lock().unwrap() = vec![1000];
        desk.look();
        pass_time(800, desk.cx);
        assert_eq!(desk.on_disk(), "aone\n");
        pass_time(1000, desk.cx);
        assert!(!desk.cx.has_pending_prompt());
        assert_eq!(desk.on_disk(), "abone\n");
    }

    #[gpui::test]
    fn a_save_while_the_file_is_read_again_is_done_after(cx: &mut TestAppContext) {
        let mut desk = open("disk-save-waits", "", cx);
        let files = OddFiles::of(&mut desk, true);
        let touch = |desk: &Desk| {
            let file = std::fs::File::options().write(true).open(&desk.path);
            let later = std::time::SystemTime::now() + Duration::from_secs(5);
            file.unwrap().set_modified(later).unwrap();
        };
        // The same text, with another time.
        desk.cx.simulate_input("a");
        touch(&desk);
        *files.reads.lock().unwrap() = vec![1000];
        desk.look();
        let saving = desk.save();
        desk.cx.simulate_input("b");
        assert_eq!(desk.on_disk(), "one\n");
        pass_time(1200, desk.cx);
        assert!(!desk.cx.has_pending_prompt());
        assert!(desk.cx.executor().block_test(saving));
        // With what was typed after it too.
        assert_eq!(desk.on_disk(), "abone\n");
        assert_eq!(desk.text(), ("abone\n".into(), false, false));

        // Another text: the question is that of a save, and there is one.
        desk.cx.simulate_input("c");
        desk.change("theirs\n");
        *files.reads.lock().unwrap() = vec![1000];
        desk.look();
        let saving = desk.save();
        pass_time(1200, desk.cx);
        let (_, detail) = desk.cx.pending_prompt().unwrap();
        assert!(detail.contains("it was not saved"), "{detail}");
        assert!(desk.answer(saving, "Reload from Disk"));
        assert!(!desk.cx.has_pending_prompt());
        assert_eq!(desk.text(), ("theirs\n".into(), false, false));
    }

    #[gpui::test]
    fn a_key_typed_right_after_a_save_does_not_answer_it(cx: &mut TestAppContext) {
        let mut desk = open("disk-at-once", "", cx);
        desk.change("theirs\n");
        desk.cx.simulate_input("a");
        let saving = desk.save();
        for button in ["Keep My Changes", "Reload from Disk"] {
            desk.cx.simulate_prompt_answer(button);
            desk.cx.run_until_parked();
            assert!(desk.cx.has_pending_prompt());
        }
        assert!(!desk.answer(saving, "Decide Later"));
        assert!(!desk.cx.has_pending_prompt());
        assert_eq!(desk.text(), ("aone\n".into(), true, false));
        assert_eq!(desk.on_disk(), "theirs\n");
    }

    #[gpui::test]
    fn what_is_decided_later_is_asked_at_the_save(cx: &mut TestAppContext) {
        let mut desk = open("disk-later", "", cx);
        desk.cx.simulate_input("mine ");
        desk.change("0\n");
        desk.look();
        desk.cx.simulate_prompt_answer("Decide Later");
        desk.cx.run_until_parked();
        for at in 1..5 {
            desk.change(&"x".repeat(at + 5));
            desk.look();
            assert!(!desk.cx.has_pending_prompt());
        }
        let saving = desk.save();
        assert!(!desk.answer(saving, "Decide Later"));
        let saving = desk.save();
        assert!(!desk.answer(saving, "Keep My Changes"));
        // Kept over that version, and not over the next.
        desk.change("another\n");
        desk.look();
        assert!(desk.cx.has_pending_prompt());
        desk.cx.simulate_prompt_answer("Reload from Disk");
        desk.cx.run_until_parked();
        assert_eq!(desk.text(), ("another\n".into(), false, false));
    }

    #[gpui::test]
    fn auto_save_goes_on_after_a_file_was_not_found(cx: &mut TestAppContext) {
        let settings = "[files]\nauto_save = 'after_delay'\nauto_save_delay = 500\n";
        let mut desk = open("disk-not-found", settings, cx);
        for is_local in [false, true] {
            let files = OddFiles::of(&mut desk, is_local);
            files.is_blind.store(true, Relaxed);
            let before = desk.on_disk();
            desk.cx.simulate_input("a");
            pass_time(600, desk.cx);
            // Told once where the tab does not say it.
            assert_eq!(desk.cx.has_pending_prompt(), !is_local);
            if !is_local {
                let (message, _) = desk.cx.pending_prompt().unwrap();
                assert_eq!(message, "Could not save a.txt");
                desk.cx.simulate_prompt_answer("Ok");
            }
            assert_eq!(desk.text().2, is_local);
            desk.cx.simulate_input("b");
            pass_time(600, desk.cx);
            assert!(!desk.cx.has_pending_prompt());
            assert_eq!(desk.on_disk(), before);

            files.is_blind.store(false, Relaxed);
            desk.look();
            desk.cx.simulate_input("c");
            pass_time(600, desk.cx);
            assert!(!desk.text().1);
            assert_eq!(desk.on_disk(), desk.text().0);
        }
    }

    #[gpui::test]
    fn half_a_write_of_ours_is_not_of_another_program(cx: &mut TestAppContext) {
        let mut desk = open("disk-half", "", cx);
        let files = OddFiles::of(&mut desk, true);
        files.breaks.store(true, Relaxed);
        desk.cx.simulate_input("abc");
        let saving = desk.save();
        let (message, _) = desk.cx.pending_prompt().unwrap();
        assert_eq!(message, "Could not save a.txt");
        desk.cx.simulate_prompt_answer("Ok");
        assert!(!desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "abc");
        files.breaks.store(false, Relaxed);
        desk.look();
        assert!(!desk.cx.has_pending_prompt());
        let saving = desk.save();
        assert!(desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "abcone\n");
    }

    #[gpui::test]
    fn many_changes_while_the_user_is_asked_are_one_question(cx: &mut TestAppContext) {
        let mut desk = open("disk-one-question", "", cx);
        desk.cx.simulate_input("mine ");
        for text in ["1\n", "22\n", "333\n"] {
            desk.change(text);
            desk.look();
        }
        // Nor is it saved before they answer.
        let saving = desk.save();
        assert!(!desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "333\n");
        desk.cx.simulate_prompt_answer("Reload from Disk");
        desk.cx.run_until_parked();
        assert!(!desk.cx.has_pending_prompt());
        assert_eq!(desk.text(), ("333\n".into(), false, false));

        // One that cannot be shown leaves the text as it is, and is not lost either.
        std::fs::write(&desk.path, [0xff, 0xfe, 0x00]).unwrap();
        desk.look();
        assert_eq!(desk.text(), ("333\n".into(), false, false));
        desk.cx.simulate_input("x");
        let saving = desk.save();
        assert!(!desk.answer(saving, "Reload from Disk"));
        assert_eq!(std::fs::read(&desk.path).unwrap(), [0xff, 0xfe, 0x00]);
        assert!(desk.text().1);
    }

    #[gpui::test]
    fn auto_save_never_replaces_what_another_program_wrote(cx: &mut TestAppContext) {
        let settings = "[files]\nauto_save = 'after_delay'\nauto_save_delay = 500\n";
        let mut desk = open("disk-auto-save", settings, cx);
        // The watcher sees it first, and the user keeps what they have.
        desk.change("theirs\n");
        desk.cx.simulate_input("x");
        desk.look();
        desk.cx.simulate_prompt_answer("Keep My Changes");
        desk.cx.simulate_input("y");
        pass_time(600, desk.cx);
        assert_eq!(desk.on_disk(), "theirs\n");
        let saving = desk.save();
        assert!(desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "xyone\n");

        let asks = |cx: &mut VisualTestContext| cx.has_pending_prompt();
        // Nobody has seen the change when it is to be saved.
        desk.cx.simulate_input("a");
        desk.change("theirs\n");
        pass_time(600, desk.cx);
        wait_until(&desk.workspace, "the question", desk.cx, &asks);
        // Not while they are asked, and not when they keep what they have.
        desk.cx.simulate_input("b");
        pass_time(600, desk.cx);
        desk.cx.simulate_prompt_answer("Keep My Changes");
        desk.cx.simulate_input("c");
        pass_time(600, desk.cx);
        assert_eq!(desk.on_disk(), "theirs\n");
        assert!(!desk.cx.has_pending_prompt());
        // They save it: from now on it is saved by itself again.
        let saving = desk.save();
        assert!(desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "xyabcone\n");
        desk.cx.simulate_input("d");
        pass_time(600, desk.cx);
        let path = desk.path.clone();
        let is_saved = |_: &mut VisualTestContext| {
            std::fs::read_to_string(&path).is_ok_and(|it| it == "xyabcdone\n")
        };
        wait_until(&desk.workspace, "the save", desk.cx, &is_saved);
        desk.cx.run_until_parked();

        // One that is gone is not put back but by the user, and its tab says it is.
        desk.cx.simulate_input("e");
        std::fs::remove_file(&desk.path).unwrap();
        pass_time(600, desk.cx);
        std::thread::sleep(Duration::from_millis(50));
        pass_time(600, desk.cx);
        assert!(!desk.path.exists() && !desk.cx.has_pending_prompt());
        assert_eq!(desk.text(), ("xyabcdeone\n".into(), true, true));
        // It is there again, as when a branch is taken and left.
        desk.change("theirs, back\n");
        desk.look();
        assert_eq!(desk.text(), ("xyabcdeone\n".into(), true, false));
        // Not decided yet: they are asked when they save.
        desk.cx.simulate_prompt_answer("Decide Later");
        desk.cx.run_until_parked();
        let saving = desk.save();
        assert!(!desk.answer(saving, "Decide Later"));
        assert_eq!(desk.on_disk(), "theirs, back\n");
        std::fs::remove_file(&desk.path).unwrap();
        desk.look();
        assert!(desk.text().2);
        let saving = desk.save();
        assert!(desk.cx.executor().block_test(saving));
        assert_eq!(desk.on_disk(), "xyabcdeone\n");
        assert_eq!(desk.text(), ("xyabcdeone\n".into(), false, false));
    }
}
