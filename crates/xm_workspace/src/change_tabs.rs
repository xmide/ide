//! The diffs of the Source Control view: a click on a file there shows what changed in it, in
//! a tab with the two versions that its group compares (decision-98).
//!
//! There is one such tab for having a look, whose title is slanted: the next file takes its
//! place. A double click on it, or on the file, keeps it, and so does typing in it. The side
//! that is on disk is one more editor of the file, which is loaded if it has no tab.
//!
//! When the provider says something of the repository the versions are read again. If the
//! file is not in its group any more, for being staged or committed, there is nothing left to
//! see: the tab for having a look closes, and one that was kept stays as it was.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, AppContext, Context, EntityId, Task, Window};
use xm_project::{FileStamp, OpenError, TextFile};
use xm_scm::{ChangeGroup, ChangedFile, FileState, Repository};

use crate::Workspace;
use crate::diff_tab::{DiffContent, DiffSide};
use crate::file_tab::{LoadedText, OpenFile, loaded_text};
use crate::file_versions::{FileContent, FileInVersion, Read};
use crate::files::in_open_window;

/// Says of a file one of the things that changed in it. Not by the id of the repository,
/// which may be closed and opened again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangeOfFile {
    pub(crate) owner: Arc<str>,
    pub(crate) root: PathBuf,
    pub(crate) group: String,
    /// Where the file is now, from the folder of the repository.
    pub(crate) path: String,
}

/// What is to be seen on the new side.
#[derive(Clone, Debug, PartialEq, Eq)]
enum New {
    Version(FileInVersion),
    OnDisk,
    /// The file is deleted.
    Nothing,
}

/// What is compared for a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Versions {
    old: FileInVersion,
    new: New,
}

/// The tab of a change.
pub(crate) struct ChangeTab {
    /// What the tab is known by.
    pub(crate) view: EntityId,
    pub(crate) of: ChangeOfFile,
    /// What it shows, or is to show once that is read.
    pub(crate) versions: Versions,
    /// Not all of it could be read, when the repository had this revision: it is read again
    /// once that is another, or when the user asks for the tab again.
    failed: Option<u64>,
    reading: Option<Task<()>>,
}

/// The change that is being read, to be shown. Another takes its place.
pub(crate) struct OpeningChange {
    of: ChangeOfFile,
    how: ShowChange,
    _reading: Task<()>,
}

/// How a change is to be shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShowChange {
    /// The keyboard goes to it.
    pub(crate) focus: bool,
    /// Its tab is not only there until the next.
    pub(crate) keep: bool,
}

/// A file as it was read from the disk, and how it looked just before.
type OnDisk = (Option<FileStamp>, Result<TextFile, OpenError>);

impl ChangeOfFile {
    pub(crate) fn new(repository: &Repository, group: &ChangeGroup, file: &ChangedFile) -> Self {
        Self {
            owner: repository.owner.clone(),
            root: repository.root.clone(),
            group: group.id.clone(),
            path: file.path.clone(),
        }
    }

    /// Where it is among the changes of `repositories`, if it is one still.
    pub(crate) fn find<'a>(
        &self,
        repositories: impl Iterator<Item = &'a Repository>,
    ) -> Option<(&'a Repository, &'a ChangeGroup, &'a ChangedFile)> {
        let mut its = repositories.filter(|it| it.owner == self.owner && it.root == self.root);
        let repository = its.next()?;
        let group = repository.groups.iter().find(|it| it.id == self.group)?;
        let file = group.files.iter().find(|it| it.path == self.path)?;
        Some((repository, group, file))
    }
}

impl ChangeTab {
    /// Whether its texts are those of its versions: not while they are read, nor if they
    /// could not be, which leaves those there were.
    pub(crate) fn is_as_it_says(&self) -> bool {
        self.reading.is_none() && !self.has_failed()
    }

    pub(crate) fn has_failed(&self) -> bool {
        self.failed.is_some()
    }
}

impl Versions {
    /// Those of a file whose marks are of what changed since it was `old`.
    pub(crate) fn on_disk(old: FileInVersion) -> Self {
        let new = New::OnDisk;
        Self { old, new }
    }

    /// Which of the two are to be read again where `before` was: a file on disk always is.
    pub(crate) fn others_than(&self, before: &Self) -> [bool; 2] {
        let is_new = self.new != before.new || self.is_on_disk();
        [self.old != before.old, is_new]
    }

    pub(crate) fn is_on_disk(&self) -> bool {
        self.new == New::OnDisk
    }

    /// Reads those of the two that are asked for; `on_disk` reads the file on disk.
    pub(crate) fn read(
        &self,
        sides: [bool; 2],
        on_disk: impl FnOnce(&mut App) -> Task<Read>,
        cx: &mut App,
    ) -> Task<[Option<Read>; 2]> {
        let old = sides[0].then(|| self.old.read(cx));
        let new = sides[1].then(|| match &self.new {
            New::Version(new) => new.read(cx),
            New::OnDisk => on_disk(cx),
            New::Nothing => Task::ready(Ok(FileContent::Missing)),
        });
        cx.background_spawn(async move {
            let mut read = [None, None];
            for (read, side) in read.iter_mut().zip([old, new]) {
                if let Some(side) = side {
                    *read = Some(side.await);
                }
            }
            read
        })
    }

    /// With the file deleted, or there again, what there is to see is another thing.
    fn is_like(&self, other: &Self) -> bool {
        std::mem::discriminant(&self.new) == std::mem::discriminant(&other.new)
    }
}

/// No revision that a repository has.
const NEVER: u64 = u64::MAX;

pub(crate) fn versions(
    repository: &Repository,
    group: &ChangeGroup,
    file: &ChangedFile,
) -> Option<Versions> {
    let compare = group.compare.as_ref()?;
    let old = file.original_path.as_ref().unwrap_or(&file.path);
    Some(Versions {
        old: FileInVersion::new(repository, &compare.old, old),
        new: match &compare.new {
            _ if file.state == FileState::Deleted => New::Nothing,
            Some(new) => New::Version(FileInVersion::new(repository, new, &file.path)),
            None => New::OnDisk,
        },
    })
}

pub(crate) fn content(read: Read) -> DiffContent {
    match read {
        Ok(FileContent::Missing) => DiffContent::Nothing,
        Ok(FileContent::Text(text)) => DiffContent::Text(text),
        Ok(FileContent::NotShown(why)) | Err(why) => DiffContent::NotShown(why.into()),
    }
}

impl Workspace {
    /// Shows what changed in a file, in the tab there is for it if it has one. Returns
    /// whether that can be shown: its group may not say what to compare.
    pub(crate) fn show_change(
        &mut self,
        of: ChangeOfFile,
        how: ShowChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.forget_closed_tabs(cx);
        self.forget_closed_changes(cx);
        let found = of.find(self.repositories(cx));
        let Some(versions) = found.and_then(|(at, group, file)| versions(at, group, file)) else {
            return false;
        };
        let mut tabs = self.change_tabs.iter_mut();
        if let Some(tab) = tabs.find(|tab| tab.of == of && tab.versions.is_like(&versions)) {
            let view = tab.view;
            tab.failed = tab.failed.map(|_| NEVER);
            self.opening_change = None;
            // One in another window is not seen until that comes to the front.
            let its = self.pane_of(view, cx);
            let its = its.and_then(|pane| self.window_of_pane(&pane));
            let stays = !how.focus && its == Some(window.window_handle());
            self.keep_keyboard(stays, |this| this.show_tab(view, window, cx));
            if how.keep {
                self.set_passing(view, false, cx);
            }
            self.sync_change_tabs(window, cx);
            return true;
        }
        // The second press of a double click.
        if let Some(opening) = self.opening_change.as_mut().filter(|it| it.of == of) {
            opening.how.focus |= how.focus;
            opening.how.keep |= how.keep;
            return true;
        }
        let old = versions.old.read(cx);
        let new = match &versions.new {
            New::Version(new) => Some(new.read(cx)),
            _ => None,
        };
        let path = of.root.join(&of.path);
        if versions.new == New::OnDisk {
            self.learn_opened_path(&path, window, cx);
        }
        // Not if it is open: what is in its editors is the file.
        let is_read = versions.new == New::OnDisk && !self.is_open(&path);
        let on_disk = is_read.then(|| {
            let files = self.files();
            cx.background_spawn(
                async move { (files.stamp(&path).await, files.read_text(&path).await) },
            )
        });
        let shown = of.clone();
        let reading = cx.spawn_in(window, async move |this, cx| {
            let old = old.await;
            let new = match new {
                Some(new) => Some(new.await),
                None => None,
            };
            let on_disk = match on_disk {
                Some(on_disk) => Some(on_disk.await),
                None => None,
            };
            in_open_window(&this, cx, |this, window, cx| {
                let how = this.opening_change.take().map(|it| it.how);
                let how = how.unwrap_or_default();
                // The user went on to write somewhere, and is not to be taken from there.
                let mut panes = this.area.panes.iter();
                if panes.any(|pane| pane.read(cx).has_focus_in_view(window, cx)) {
                    return;
                }
                this.open_change(shown, versions, (old, new, on_disk), how, window, cx);
            });
        });
        self.opening_change = Some(OpeningChange {
            of,
            how,
            _reading: reading,
        });
        true
    }

    /// Opens the tab of a change whose versions were read, in the place of the one that is
    /// there to have a look.
    fn open_change(
        &mut self,
        of: ChangeOfFile,
        versions: Versions,
        (old, new, on_disk): (Read, Option<Read>, Option<OnDisk>),
        how: ShowChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_closed_tabs(cx);
        let path = of.root.join(&of.path);
        if versions.new == New::OnDisk && on_disk.is_none() && !self.is_open(&path) {
            // It was open when that was asked, and is to be read now.
            self.show_change(of, how, window, cx);
            return;
        }
        let found = of.find(self.repositories(cx));
        // Staged meanwhile, or the like.
        let Some((repository, group, file)) = found else {
            return;
        };
        let has_failed = old.is_err() || matches!(new, Some(Err(_)));
        let failed = has_failed.then_some(repository.revision);
        let Some(compare) = &group.compare else {
            return;
        };
        let was_at = file.original_path.as_ref().unwrap_or(&file.path);
        let old = DiffSide {
            title: compare.old.title.clone().into(),
            path: of.root.join(was_at),
            content: content(old),
        };
        let title = compare.new.as_ref().map(|new| new.title.clone().into());
        let title = title.unwrap_or("Current".into());
        // It may have been opened or closed while it was read.
        let mut loaded = None;
        let mut document = None;
        if versions.new == New::OnDisk && new.is_none() {
            let mut files = self.open_files.iter();
            let open = files.find(|it| self.same_file(&it.path, &path));
            document = open.and_then(|file| self.document_of(&file.path, cx));
            if document.is_none() && open.is_none() {
                loaded = on_disk.as_ref().and_then(|(disk, read)| {
                    let read = read.as_ref().ok()?;
                    Some(loaded_text(read.clone(), *disk, cx))
                });
                document = loaded.as_ref().map(|it| it.document.clone());
            }
        }
        let new = match (new, document, on_disk) {
            (Some(new), ..) => content(new),
            (_, Some(document), _) => DiffContent::Edited(document),
            (.., Some((_, Ok(read)))) => DiffContent::Text(read.text),
            (.., Some((_, Err(error)))) => DiffContent::NotShown(error.to_string().into()),
            _ if versions.new == New::Nothing => DiffContent::Nothing,
            _ => {
                let why = "The file is still being opened, or its editor is not one of text";
                DiffContent::NotShown(why.into())
            }
        };
        let new = DiffSide {
            title,
            path: path.clone(),
            content: new,
        };
        // The one there is to have a look, if it is in this window.
        let mut tabs = self.change_tabs.iter().map(|tab| tab.view);
        let before = tabs.find_map(|view| {
            let mut panes = self.area.panes.iter();
            let pane = panes.find(|pane| pane.read(cx).is_passing(view))?;
            Some((view, pane.clone()))
        });
        self.keep_keyboard(!how.focus, |this| {
            let place = before.as_ref().and_then(|(view, pane)| {
                this.activate_pane(pane, cx);
                pane.read(cx).index_of(*view)
            });
            let view = match loaded {
                Some(loaded) => this.open_diff_of_loaded([old, new], path, loaded, window, cx),
                None => this.open_diff([old, new], window, cx),
            };
            this.set_passing(view, !how.keep, cx);
            // After the other is there, so that the pane is never empty.
            if let Some((before, pane)) = before {
                pane.update(cx, |pane, _| {
                    if let Some((from, place)) = pane.index_of(view).zip(place) {
                        pane.move_tab(from, place);
                    }
                });
                this.close_view(before, window, cx);
                pane.update(cx, |pane, cx| {
                    pane.activate_view(view);
                    cx.notify();
                });
                this.focus_active_tab(window, cx);
            }
            this.change_tabs.push(ChangeTab {
                view,
                of,
                versions,
                failed,
                reading: None,
            });
        });
        self.close_unused_untitled_tabs(&self.area.pane.clone(), cx);
        self.forget_closed_changes(cx);
        // It may be another by now.
        self.sync_change_tabs(window, cx);
    }

    /// A tab that compares a version of a file with the file itself, which has no other tab.
    fn open_diff_of_loaded(
        &mut self,
        sides: [DiffSide; 2],
        path: PathBuf,
        loaded: LoadedText,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let view = self.open_diff_of_file(sides, window, cx).entity_id();
        let file = OpenFile {
            views: vec![view],
            format: Some(loaded.format),
            disk: loaded.disk,
            ..OpenFile::new(path)
        };
        self.add_text_file(file, cx);
        // It was read before the versions were, which may have taken a while.
        self.check_open_files(window, cx);
        view
    }

    fn is_open(&self, path: &std::path::Path) -> bool {
        let mut files = self.open_files.iter();
        files.any(|file| self.same_file(&file.path, path))
    }

    /// Does `change` without moving the keyboard, if `stays`.
    fn keep_keyboard<T>(&mut self, stays: bool, change: impl FnOnce(&mut Self) -> T) -> T {
        let before = std::mem::replace(&mut self.keyboard_stays, stays);
        let done = change(self);
        self.keyboard_stays = before;
        done
    }

    fn set_passing(&self, view: EntityId, passing: bool, cx: &mut Context<Self>) {
        if let Some(pane) = self.pane_of(view, cx) {
            pane.update(cx, |pane, cx| {
                pane.set_passing(view, passing);
                cx.notify();
            });
        }
    }

    fn forget_closed_changes(&mut self, cx: &mut Context<Self>) {
        let mut tabs = std::mem::take(&mut self.change_tabs);
        tabs.retain(|tab| self.pane_of(tab.view, cx).is_some());
        self.change_tabs = tabs;
    }

    /// Something may have changed in the repositories: each tab shows what its versions
    /// hold now, or is not there any more.
    pub(crate) fn sync_change_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.change_tabs.is_empty() {
            return;
        }
        self.forget_closed_changes(cx);
        let mut gone = Vec::new();
        for at in 0..self.change_tabs.len() {
            let tab = &self.change_tabs[at];
            self.offer_line_actions(tab, cx);
            let found = tab.of.find(self.repositories(cx));
            let revision = found.map_or(NEVER, |(repository, ..)| repository.revision);
            let now = found.and_then(|(at, group, file)| versions(at, group, file));
            let Some(now) = now.filter(|now| now.is_like(&tab.versions)) else {
                gone.push(tab.view);
                continue;
            };
            // Another is not begun before that ends: there may be many in a row.
            let is_known = match tab.failed {
                Some(failed) => failed == revision,
                None => now == tab.versions,
            };
            if is_known || tab.reading.is_some() {
                continue;
            }
            let all = tab.failed.is_some();
            let old = (all || now.old != tab.versions.old).then(|| now.old.clone());
            let new = match &now.new {
                New::Version(new) if all || now.new != tab.versions.new => Some(new.clone()),
                _ => None,
            };
            let read = [old, new].map(|it| it.map(|it| it.read(cx)));
            let view = tab.view;
            let reading = cx.spawn_in(window, async move |this, cx| {
                let mut contents = [None, None];
                for (content, read) in contents.iter_mut().zip(read) {
                    if let Some(read) = read {
                        *content = Some(read.await);
                    }
                }
                in_open_window(&this, cx, |this, window, cx| {
                    let mut tabs = this.change_tabs.iter_mut();
                    if let Some(tab) = tabs.find(|tab| tab.view == view) {
                        tab.reading = None;
                        let has_failed = contents.iter().any(|it| matches!(it, Some(Err(_))));
                        tab.failed = has_failed.then_some(revision);
                    }
                    if let Some(diff) = this.diff_of(view, cx) {
                        for (side, read) in contents.into_iter().enumerate() {
                            let Some(read) = read else { continue };
                            // What it was is better than nothing.
                            if read.is_err() && diff.read(cx).has_text(side) {
                                continue;
                            }
                            diff.update(cx, |it, cx| it.set_content(side, content(read), cx));
                        }
                    }
                    this.sync_change_tabs(window, cx);
                });
            });
            let tab = &mut self.change_tabs[at];
            (tab.versions, tab.reading) = (now, Some(reading));
        }
        for view in gone {
            self.close_passing(view, window, cx);
        }
    }

    /// Closes the tab of a change that is gone, if it was only there to have a look. The
    /// keyboard stays where it is, unless it was in the tab.
    fn close_passing(&mut self, view: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.pane_of(view, cx) else {
            return;
        };
        if !pane.read(cx).is_passing(view) {
            return;
        }
        let used = self.area.pane.clone();
        let its = self.window_of_pane(&pane);
        let shown = pane.read(cx);
        let is_shown = shown.active_id() == Some(view);
        let is_in = is_shown && shown.has_focus_in_view(window, cx);
        self.keep_keyboard(!is_in, |this| {
            this.close_view(view, window, cx);
            if this.all_panes().contains(&used) {
                this.activate_pane(&used, cx);
            }
        });
        let other = its.filter(|its| is_shown && *its != window.window_handle());
        if let Some(area) = self.areas().find(|area| Some(area.window) == other) {
            self.give_keyboard(&area.pane, area.window, window, cx);
        }
        self.forget_closed_changes(cx);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use gpui::{Entity, Modifiers, MouseDownEvent, TestAppContext, VisualTestContext};
    use xm_scm::{Comparison, FileVersion, RepositoryId, RepositoryInfo, RepositoryKind};

    use super::*;
    use crate::tests::{
        TestFolder, deck_provider, open_workspace, register_card_editor, register_sheets,
        wait_until,
    };
    use crate::{CloseActiveTab, Save, SourceControl, SourceControlPanel, VersionRequest};

    /// What changed, each with its state: staged, and not.
    pub(crate) type Files<'a> = &'a [(&'a str, FileState)];

    /// What `acme` says of its repository 1: the staged files against `head`, and the others
    /// on disk against `index`.
    pub(crate) fn say(staged: Files, changed: Files, cx: &mut VisualTestContext) {
        let version = |id: &str| FileVersion {
            id: id.into(),
            title: id.into(),
            stamp: None,
        };
        let group = |id: &str, files: Files, old: &str, new: Option<&str>| ChangeGroup {
            id: id.into(),
            label: id.into(),
            files: files
                .iter()
                .map(|(path, state)| ChangedFile {
                    path: (*path).into(),
                    state: *state,
                    original_path: matches!(state, FileState::Renamed | FileState::Copied)
                        .then(|| "was".into()),
                })
                .collect(),
            compare: Some(Comparison {
                old: version(old),
                new: new.map(version),
            }),
        };
        let groups = vec![
            group("staged", staged, "head", Some("index")),
            group("changes", changed, "index", None),
        ];
        let info = RepositoryInfo {
            name: "w".into(),
            kind: RepositoryKind::Main,
            parent: None,
            head: None,
            watched: Vec::new(),
            offers: Vec::new(),
            base: None,
            versions: Vec::new(),
            history: None,
        };
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            assert!(all.set_info("acme", RepositoryId(1), info));
            assert!(all.set_changes("acme", RepositoryId(1), groups));
        });
        cx.run_until_parked();
    }

    /// The titles of the tabs, those only there to have a look between lines, and which one
    /// is shown.
    fn tabs(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (Vec<String>, usize) {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.area.pane.read(cx);
            let title = |at: usize| {
                let title = pane.title(at).unwrap();
                match pane.is_passing(pane.id(at).unwrap()) {
                    true => format!("|{title}|"),
                    false => title.to_string(),
                }
            };
            // The first is the one every window of the tests has.
            let titles = (1..pane.tab_count()).map(title).collect();
            (titles, pane.active_index().unwrap_or(99).wrapping_sub(1))
        })
    }

    /// What a provider was asked, a line for each.
    pub(crate) type Asked = std::rc::Rc<std::cell::RefCell<Vec<String>>>;

    /// A window with a repository where `a`, `b` and `new` are on disk, and what its provider
    /// is asked.
    pub(crate) fn open<'a>(
        name: &str,
        cx: &'a mut TestAppContext,
    ) -> (
        TestFolder,
        Entity<Workspace>,
        Asked,
        &'a mut VisualTestContext,
    ) {
        let folder = TestFolder::new(name, &["w/.deck", "w/a", "w/b", "w/new"]);
        let home = folder.0.canonicalize().unwrap();
        for name in ["a", "b", "new"] {
            std::fs::write(home.join("w").join(name), format!("{name} on disk\n")).unwrap();
        }
        let (workspace, cx) = open_workspace(cx);
        let asked = cx.update(|_, cx| {
            let panels = cx.global_mut::<crate::SidePanelRegistry>();
            let (id, build) = (SourceControlPanel::ID, SourceControlPanel::build());
            let icon = xm_icons::Icon::GitBranch;
            panels.register(id, "Changes", icon, build).unwrap();
            deck_provider("acme", &home, cx)
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.select_panel(&SourceControlPanel::ID.into(), cx);
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        cx.simulate_resize(gpui::size(gpui::px(1200.0), gpui::px(700.0)));
        wait_until(&workspace, "the repository", cx, &|_| {
            !asked.borrow().is_empty()
        });
        asked.borrow_mut().clear();
        (folder, workspace, asked, cx)
    }

    /// Presses what has this name, so many times in a row.
    pub(crate) fn press(name: impl Into<String>, count: usize, cx: &mut VisualTestContext) {
        cx.run_until_parked();
        let name: &'static str = name.into().leak();
        let at = cx.debug_bounds(name);
        let at = at.unwrap_or_else(|| panic!("no {name}")).center();
        cx.simulate_mouse_move(at, None, Modifiers::default());
        for click_count in 1..=count {
            cx.simulate_event(MouseDownEvent {
                position: at,
                click_count,
                ..Default::default()
            });
            cx.simulate_event(gpui::MouseUpEvent {
                position: at,
                click_count,
                ..Default::default()
            });
        }
        cx.run_until_parked();
    }

    pub(crate) fn row(index: usize) -> String {
        format!("source-control-row-{index}")
    }

    /// Answers the last that was asked, which are `reads` in any order: each with its own words and `more`,
    /// or that it is not known.
    #[track_caller]
    pub(crate) fn answer_with(
        more: Option<&str>,
        reads: &[&str],
        asked: &Asked,
        cx: &mut VisualTestContext,
    ) {
        cx.run_until_parked();
        let mut told = Vec::new();
        for line in asked.take() {
            let (request, what) = line.strip_prefix("read ").unwrap().split_once(' ').unwrap();
            let what = what.strip_suffix(" in 1").unwrap();
            told.push(what.to_owned());
            let text = more.map(|more| FileContent::Text(format!("{what}{more}\n")));
            let text = text.ok_or("too late".to_owned());
            let request = VersionRequest(request.parse().unwrap());
            cx.update(|_, cx| crate::give_file_version("acme", request, text, cx));
        }
        cx.run_until_parked();
        told.sort();
        assert_eq!(told, reads);
    }

    /// What the two sides of the diff that is shown have.
    pub(crate) fn texts(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> [String; 2] {
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            let diff = workspace.active_diff(cx).unwrap();
            let editors = diff.read(cx).editors.each_ref();
            editors.map(|it| it.read(cx).buffer().text())
        })
    }

    /// Whether the keyboard is not in a tab.
    fn in_panel(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
        workspace.update_in(cx, |workspace, window, cx| {
            let pane = workspace.area.pane.read(cx);
            !pane.has_focus_in_view(window, cx)
        })
    }

    #[gpui::test]
    fn what_changed_in_a_file_is_shown_in_a_tab_that_is_reused(cx: &mut TestAppContext) {
        use FileState::{Added, Deleted, Modified, Renamed};
        let (folder, workspace, asked, cx) = open("change-tabs", cx);
        let home = folder.0.canonicalize().unwrap();
        let changed = [("a", Modified), ("b", Modified), ("gone", Deleted)];
        say(&[("new", Renamed)], &changed, cx);
        // 0 w, 1 staged, 2 new, 3 changes, 4 a, 5 b, 6 gone
        let answer = |reads: &[&str], cx: &mut _| answer_with(Some(""), reads, &asked, cx);
        let texts = |cx: &mut _| texts(&workspace, cx);
        let in_panel = |cx: &mut _| in_panel(&workspace, cx);

        // Nothing opens until it is known; then the next takes its place.
        let untitled = tabs(&workspace, cx);
        press(row(4), 1, cx);
        assert_eq!(tabs(&workspace, cx), untitled);
        answer(&["index:a"], cx);
        assert_eq!(
            tabs(&workspace, cx),
            (vec!["|a (index ↔ Current)|".into()], 0)
        );
        assert_eq!(texts(cx), ["index:a\n", "a on disk\n"]);
        assert!(in_panel(cx));
        press(row(2), 1, cx);
        // Where it was before it was renamed, and where it is.
        answer(&["head:was", "index:new"], cx);
        assert_eq!(tabs(&workspace, cx), (vec!["|was ↔ new|".into()], 0));
        assert_eq!(texts(cx), ["head:was\n", "index:new\n"]);
        press(row(6), 1, cx);
        answer(&["index:gone"], cx);
        assert_eq!(texts(cx), ["index:gone\n", ""]);
        let opened = workspace.update(cx, |workspace, cx| {
            workspace.forget_closed_tabs(cx);
            workspace.open_files.len()
        });
        assert_eq!(opened, 0);

        // Of two in a row, the last; and two clicks keep it, while it is read or after.
        press(row(4), 1, cx);
        press(row(5), 2, cx);
        answer(&["index:a", "index:b"], cx);
        let b = "b (index ↔ Current)";
        assert_eq!(tabs(&workspace, cx), (vec![b.into()], 0));
        press(row(4), 1, cx);
        answer(&["index:a"], cx);
        let both = |a: &str| vec![b.to_owned(), a.to_owned()];
        assert_eq!(tabs(&workspace, cx), (both("|a (index ↔ Current)|"), 1));
        press(row(5), 1, cx);
        assert_eq!(tabs(&workspace, cx).1, 0);
        press("tab-a (index ↔ Current)", 2, cx);
        assert_eq!(tabs(&workspace, cx), (both("a (index ↔ Current)"), 1));
        answer(&[], cx);
        cx.dispatch_action(CloseActiveTab);

        // The file is that of its editors: typed in, the tab is kept, and it is saved.
        press(row(4), 1, cx);
        answer(&["index:a"], cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.focus_active_tab(window, cx);
        });
        cx.run_until_parked();
        cx.simulate_input("typed ");
        assert_eq!(tabs(&workspace, cx), (both("a (index ↔ Current)"), 1));
        cx.dispatch_action(Save);
        cx.run_until_parked();
        let saved = std::fs::read_to_string(home.join("w/a")).unwrap();
        assert_eq!(saved, "typed a on disk\n");
        // Its button opens the file itself, in a tab of its own with the same text.
        press(row(4), 1, cx);
        press("source-control-file-4", 1, cx);
        let (titles, active) = tabs(&workspace, cx);
        assert_eq!((titles[2].as_str(), active), ("a", 2));
        assert!(!in_panel(cx));
        cx.simulate_input("more ");
        let (_, document) =
            workspace.read_with(cx, |workspace, cx| workspace.active_text_file(cx).unwrap());
        let views = workspace.read_with(cx, |it, _| it.open_files.last().unwrap().views.len());
        assert_eq!(views, 2);
        assert!(document.read_with(cx, |it, _| it.is_modified()));
        cx.dispatch_action(Save);
        cx.dispatch_action(CloseActiveTab);

        // The provider says something: what is shown is read again, once for all it says.
        for _ in 0..2 {
            say(&[("new", Renamed)], &changed, cx);
        }
        answer(&["index:a", "index:b"], cx);
        answer_with(Some(" now"), &["index:a", "index:b"], &asked, cx);
        answer(&[], cx);
        press(row(4), 1, cx);
        assert_eq!(texts(cx), ["index:a now\n", "typed more a on disk\n"]);
        // One that is staged is gone from what is not: only the tab to have a look closes.
        press(row(2), 1, cx);
        answer(&["head:was", "index:new"], cx);
        assert_eq!(tabs(&workspace, cx).0.len(), 3);
        say(&[("new", Added), ("a", Modified)], &[("b", Modified)], cx);
        let lines = asked.take().len();
        assert_eq!((lines, tabs(&workspace, cx).0.len()), (3, 3));
        say(&[("a", Modified)], &[("b", Modified)], cx);
        assert_eq!(tabs(&workspace, cx).0, both("a (index ↔ Current)"));
        assert!(in_panel(cx));
    }

    #[gpui::test]
    fn a_tab_to_have_a_look_never_takes_what_is_not_saved_with_it(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("change-tabs-unsaved", cx);
        let home = folder.0.canonicalize().unwrap();
        say(
            &[],
            &[("a", FileState::Modified), ("b", FileState::Modified)],
            cx,
        );
        // 0 w, 1 staged, 2 changes, 3 a, 4 b
        let answer = |reads: &[&str], cx: &mut _| answer_with(Some(""), reads, &asked, cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(home.join("w/a"), window, cx);
        });
        cx.run_until_parked();
        cx.simulate_input("typed ");
        press(row(3), 1, cx);
        answer(&["index:a"], cx);
        let diff = "a (index ↔ Current)".to_owned();
        assert_eq!(tabs(&workspace, cx).0, ["a".to_owned(), diff.clone()]);
        // Its own tab closes with no question, for the text is in the other.
        press("tab-a", 1, cx);
        cx.dispatch_action(CloseActiveTab);
        press(row(4), 1, cx);
        answer(&["index:b"], cx);
        let look = "|b (index ↔ Current)|".to_owned();
        assert_eq!(tabs(&workspace, cx).0, [diff.clone(), look]);
        // Also when it is gone from what changed.
        say(&[], &[("b", FileState::Modified)], cx);
        assert_eq!(tabs(&workspace, cx).0[0], diff);
        press(format!("tab-{diff}"), 1, cx);
        assert_eq!(texts(&workspace, cx), ["index:a\n", "typed a on disk\n"]);
    }

    #[gpui::test]
    fn a_file_that_is_compared_opens_in_its_own_editor_with_the_same_text(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("change-tabs-custom", cx);
        let path = folder.0.canonicalize().unwrap().join("w/a");
        say(&[], &[("a", FileState::Modified)], cx);
        // 0 w, 1 staged, 2 changes, 3 a
        press(row(3), 2, cx);
        answer_with(Some(""), &["index:a"], &asked, cx);
        let diff = "a (index ↔ Current)".to_owned();
        let is_in_sheet = |cx: &mut VisualTestContext| {
            let editor = |it: &Workspace, _: &App| it.custom_editor_showing(&path).is_some();
            workspace.read_with(cx, editor)
        };
        let open_file = |cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_file(&path, window, cx);
            });
            cx.run_until_parked();
        };
        // Only its comparison is there when the editor comes: that is what it stays.
        register_sheets(|path| path.ends_with("a"), cx);
        assert_eq!(tabs(&workspace, cx), (vec![diff.clone()], 0));
        assert_eq!(texts(&workspace, cx)[1], "a on disk\n");
        assert!(!is_in_sheet(cx));
        let type_in = |text: &str, cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.focus_active_tab(window, cx);
            });
            cx.run_until_parked();
            cx.simulate_input(text);
        };
        type_in("typed ", cx);
        open_file(cx);
        let both = vec![diff.clone(), "a".to_owned()];
        assert_eq!(tabs(&workspace, cx), (both.clone(), 1));
        assert!(is_in_sheet(cx));
        // One text, which is written by either.
        let modified = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |workspace, cx| {
                let pane = workspace.area.pane.read(cx);
                [1, 2].map(|at| pane.is_tab_modified(at))
            })
        };
        assert_eq!(modified(cx), [true, true]);
        cx.dispatch_action(Save);
        cx.run_until_parked();
        let on_disk = || std::fs::read_to_string(&path).unwrap();
        assert_eq!(on_disk(), "typed a on disk\n");
        assert_eq!(modified(cx), [false, false]);
        // It is gone to when it is opened again, and closes with no question while its text is
        // in the other.
        press(format!("tab-{diff}"), 1, cx);
        type_in("more ", cx);
        open_file(cx);
        assert_eq!(tabs(&workspace, cx), (both.clone(), 1));
        cx.dispatch_action(CloseActiveTab);
        assert_eq!(tabs(&workspace, cx), (vec![diff.clone()], 0));
        assert!(modified(cx)[0]);
        // A split of the comparison is the file, in its editor too.
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.split_active_tab(crate::Direction::Right, window, cx);
        });
        assert!(is_in_sheet(cx));
        assert_eq!(tabs(&workspace, cx).0, [""; 0]);
        cx.dispatch_action(CloseActiveTab);
        cx.dispatch_action(Save);
        cx.run_until_parked();
        assert_eq!(on_disk(), "typed more a on disk\n");

        // Its editor goes and comes: only the tab of its own is another each time.
        open_file(cx);
        for is_there in [false, true] {
            if is_there {
                register_sheets(|path| path.ends_with("a"), cx);
            } else {
                cx.update(|_, cx| {
                    cx.global_mut::<crate::CustomEditorRegistry>()
                        .unregister("sheets")
                });
                cx.run_until_parked();
            }
            assert_eq!(tabs(&workspace, cx).0, both);
            assert_eq!(is_in_sheet(cx), is_there);
            let shown = workspace.read_with(cx, |workspace, cx| {
                let file = &workspace.open_files[0];
                let documents = file.views.iter().map(|it| workspace.view_document(*it, cx));
                documents.collect::<Vec<_>>()
            });
            assert!(shown.len() == 2 && shown[0].is_some() && shown[0] == shown[1]);
        }

        // Asked for as text it stays that, also when its comparison is split.
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.reopen_active_file(None, window, cx);
        });
        assert!(!is_in_sheet(cx));
        press(format!("tab-{diff}"), 1, cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.split_active_tab(crate::Direction::Right, window, cx);
        });
        assert!(!is_in_sheet(cx));
        assert!(workspace.read_with(cx, |it, _| it.open_files[0].as_text));
        cx.dispatch_action(CloseActiveTab);

        // One that reads the file itself would not show what is edited in the comparison.
        register_card_editor("cards", false, "", cx);
        let views = |it: &Workspace, _: &App| it.open_files[0].views.clone();
        let before = workspace.read_with(cx, views);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.reopen_active_file(Some("cards".into()), window, cx);
        });
        assert_eq!(workspace.read_with(cx, views), before);
        assert_eq!(tabs(&workspace, cx).0, both);
    }

    #[gpui::test]
    fn a_change_that_cannot_be_read_is_read_again(cx: &mut TestAppContext) {
        let (_folder, workspace, asked, cx) = open("change-tabs-failed", cx);
        let both = [("a", FileState::Modified), ("b", FileState::Modified)];
        say(&[], &both, cx);
        press(row(3), 1, cx);
        answer_with(None, &["index:a"], &asked, cx);
        assert_eq!(texts(&workspace, cx), ["", "a on disk\n"]);
        // Not by itself, but when it is asked for again.
        answer_with(None, &[], &asked, cx);
        press(row(3), 1, cx);
        answer_with(Some(""), &["index:a"], &asked, cx);
        assert_eq!(texts(&workspace, cx), ["index:a\n", "a on disk\n"]);
        // What it was stays, until it can be read.
        say(&[], &both, cx);
        answer_with(None, &["index:a"], &asked, cx);
        assert_eq!(texts(&workspace, cx)[0], "index:a\n");
        say(&[], &both, cx);
        answer_with(Some(" now"), &["index:a"], &asked, cx);
        assert_eq!(texts(&workspace, cx)[0], "index:a now\n");
    }

    #[gpui::test]
    fn a_change_that_is_known_late_does_not_cover_what_is_written(cx: &mut TestAppContext) {
        let (_folder, workspace, asked, cx) = open("change-tabs-late", cx);
        let both = [("a", FileState::Modified), ("b", FileState::Modified)];
        say(&[], &both, cx);
        press(row(3), 1, cx);
        press("source-control-file-3", 1, cx);
        answer_with(Some(""), &["index:a"], &asked, cx);
        assert_eq!(tabs(&workspace, cx), (vec!["a".into()], 0));
        press(row(4), 1, cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.focus_active_tab(window, cx);
        });
        answer_with(Some(""), &["index:b"], &asked, cx);
        assert_eq!(tabs(&workspace, cx), (vec!["a".into()], 0));
        // With Enter the keyboard goes to it.
        press(row(4), 1, cx);
        cx.simulate_keystrokes("enter");
        assert!(in_panel(&workspace, cx));
        answer_with(Some(""), &["index:b"], &asked, cx);
        assert_eq!(tabs(&workspace, cx).1, 1);
        assert!(!in_panel(&workspace, cx));
    }
}
