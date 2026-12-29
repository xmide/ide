//! All the changes of a group of the Source Control view on one page (see `changes_page.rs`),
//! which shows what the group has for as long as it is open; and those of a set that a provider
//! shows, as what a commit changed, which are what the provider says (decision-104).

use std::cell::Cell;
use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext, Context, Entity, SharedString, Task, WeakEntity, Window};
use xm_project::OpenError;
use xm_scm::{ChangeGroup, ChangeSet, FileState, Repository, RepositoryId, SetEvent};

use crate::Workspace;
use crate::change_tabs::{ChangeOfFile, versions};
use crate::changes_files::in_tree_order;
use crate::changes_page::{ActInPage, ChangesPage, PageFile, ReadChange, TurnSwitch, Viewed};
use crate::file_versions::{FileContent, Read};
use crate::files::in_open_window;
use crate::line_actions::ActOnLines;
use crate::nowhere::is_keyboard_kept;
use crate::repositories::{SourceControl, SourceControlRequest};

/// Says which group, or which set. Not by the id of the repository, as for one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupOf {
    owner: Arc<str>,
    root: PathBuf,
    group: String,
}

pub(crate) struct GroupPage {
    of: GroupOf,
    page: WeakEntity<ChangesPage>,
    /// The repository when its files were taken, and its revision.
    seen: (RepositoryId, u64),
    /// What a provider shows, if it is not a group.
    set: Option<SetShown>,
}

struct SetShown {
    set: ChangeSet,
    /// The repository when its provider said it. For another, though it is of the same folder,
    /// it says nothing. `None`: the page is not the one of the set any more.
    said_of: Rc<Cell<Option<RepositoryId>>>,
}

/// What the user marked as read in the groups and the sets, of which it says whether it is one:
/// it is there for as long as the window is.
#[derive(Default)]
pub(crate) struct ViewedFiles(Vec<(GroupOf, bool, Viewed)>);

impl ViewedFiles {
    fn of(&mut self, of: &GroupOf, is_set: bool) -> Viewed {
        let mut all = self.0.iter();
        if let Some((.., its)) = all.find(|(other, is, _)| other == of && *is == is_set) {
            return its.clone();
        }
        let its = Viewed::default();
        self.0.push((of.clone(), is_set, its.clone()));
        its
    }
}

impl GroupPage {
    fn is_of(&self, of: &GroupOf, is_set: bool) -> bool {
        self.of == *of && self.set.is_some() == is_set
    }
}

/// The provider `owner` says what is in a set of changes of its repository `repository`: the page
/// that shows it has that now. If `shows` it is gone to, or else opened in the window the user is
/// in, or another that has the repository.
pub fn say_change_set(
    owner: &str,
    repository: RepositoryId,
    mut set: ChangeSet,
    shows: bool,
    cx: &mut App,
) {
    let all = cx.try_global::<SourceControl>();
    let its = all.and_then(|all| all.repositories().get(repository));
    let Some(its) = its.filter(|it| &*it.owner == owner) else {
        return;
    };
    set.sanitize();
    let of = GroupOf::new(its, &set.changes);
    let active = cx.active_window();
    let windows = cx.windows().into_iter().filter_map(|window| {
        // A window detached from one, or that of a dock, is not one itself.
        let workspace = window.downcast::<Workspace>()?.entity(cx).ok()?;
        let its = workspace.read(cx);
        let used = its.area.window;
        let docks = its.dock_windows.iter().map(|(_, window)| *window);
        let mut all = its.areas().map(|area| area.window).chain(docks);
        let is_in_use = active.is_some_and(|active| all.any(|it| it == active));
        Some((workspace, used, is_in_use))
    });
    // The one the user is in comes first.
    let mut windows: Vec<_> = windows.collect();
    windows.sort_by_key(|(_, _, is_in_use)| !is_in_use);
    let has_page = |workspace: &Entity<Workspace>, cx: &mut App| {
        workspace.update(cx, |it, cx| it.page_of_set(&of, cx).is_some())
    };
    let with_page = windows.iter().find(|it| has_page(&it.0, cx)).cloned();
    let has_repository = |workspace: &Entity<Workspace>, cx: &App| {
        let mut its = workspace.read(cx).repositories(cx);
        its.any(|it| it.id == repository)
    };
    let in_window = with_page.or_else(|| {
        let mut windows = windows.into_iter().filter(|_| shows);
        windows.find(|it| has_repository(&it.0, cx))
    });
    let Some((workspace, window, is_in_use)) = in_window else {
        return;
    };
    // What its files are in a version may be something else now, as after `set-changes`.
    let all = cx.global_mut::<SourceControl>().repositories_mut();
    all.revise(repository);
    let is_kept = is_keyboard_kept(cx);
    let _ = window.update(cx, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.take_change_set(of, set, shows, window, cx);
        });
        if shows && !is_in_use && !is_kept {
            window.activate_window();
        }
    });
}

/// Tells the provider what the user did with one of its sets. Nothing if the repository that it
/// was of is not open any more.
fn tell_of_set(repository: Option<RepositoryId>, set: String, event: SetEvent, cx: &mut App) {
    let Some(repository) = repository else {
        return;
    };
    let all = cx.try_global::<SourceControl>();
    if let Some(ask) = all.and_then(|it| it.asker_of(repository)) {
        let request = SourceControlRequest::ChangeSet {
            repository,
            set,
            event,
        };
        ask(request, cx);
    }
}

impl GroupOf {
    pub(crate) fn new(repository: &Repository, group: &ChangeGroup) -> Self {
        Self {
            owner: repository.owner.clone(),
            root: repository.root.clone(),
            group: group.id.clone(),
        }
    }

    fn repository<'a>(&self, workspace: &'a Workspace, cx: &'a App) -> Option<&'a Repository> {
        let mut all = workspace.repositories(cx);
        all.find(|it| it.owner == self.owner && it.root == self.root)
    }

    /// What there is to show of it now, if it is there and its files are compared; or of
    /// `set`.
    fn shown(
        &self,
        repository: &Repository,
        set: Option<&ChangeSet>,
    ) -> Option<([SharedString; 2], Vec<PageFile>)> {
        let mut groups = repository.groups.iter();
        let group = match set {
            Some(set) => &set.changes,
            None => groups.find(|it| it.id == self.group)?,
        };
        let compare = group.compare.as_ref()?;
        let new = compare.new.as_ref().map_or("Current", |new| &new.title);
        let files = group.files.iter().map(|file| {
            let is_there = file.state != FileState::Deleted;
            let about = set.and_then(|set| set.about.get(&file.path));
            let about = about.copied().unwrap_or_default();
            PageFile {
                path: file.path.clone(),
                old_path: file.original_path.clone(),
                on_disk: is_there.then(|| repository.root.join(&file.path)),
                state: file.state,
                counts: about.counts,
                is_generated: about.is_generated,
                versions: versions(repository, group, file),
            }
        });
        let titles = [compare.old.title.clone().into(), new.to_owned().into()];
        Some((titles, in_tree_order(files.collect())))
    }
}

impl Workspace {
    /// Goes to the page with all the changes of a group, opened first if there is none.
    pub(crate) fn show_group(&mut self, of: GroupOf, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_closed_pages(cx);
        let mut pages = self.group_pages.iter();
        if let Some(open) = pages.find_map(|it| it.page.upgrade().filter(|_| it.is_of(&of, false)))
        {
            open.update(cx, |page, cx| page.try_again(cx));
            return self.show_tab(open.entity_id(), window, cx);
        }
        let Some(repository) = of.repository(self, cx) else {
            return;
        };
        let seen = (repository.id, repository.revision);
        let mut groups = repository.groups.iter();
        let label = groups.find(|it| it.id == of.group);
        let mut label = label.map(|it| it.label.clone()).unwrap_or_default();
        // Another may have a group with the same name.
        if self.repositories(cx).count() > 1
            && let Some(name) = of.root.file_name()
        {
            label = format!("{label} ({})", name.display());
        }
        let Some((titles, files)) = of.shown(repository, None) else {
            return;
        };
        let read = Self::read_for_page(cx);
        let page = self.open_changes_page(label, titles, files, read, window, cx);
        let viewed = self.viewed_files.of(&of, false);
        page.update(cx, |page, cx| page.keep_viewed(viewed, cx));
        self.group_pages.push(GroupPage {
            of,
            page: page.downgrade(),
            seen,
            set: None,
        });
        self.offer_in_page(self.group_pages.len() - 1, cx);
    }

    /// Which page has the set `of`, if one does. One whose repository is not open here any more
    /// is not its page: what the user does with that is not told either.
    fn page_of_set(&mut self, of: &GroupOf, cx: &App) -> Option<usize> {
        self.forget_closed_pages(cx);
        let mut pages = self.group_pages.iter();
        let at = pages.position(|it| it.is_of(of, true))?;
        if of.repository(self, cx).is_none() {
            let its = self.group_pages[at].set.as_ref()?;
            its.said_of.set(None);
            return None;
        }
        Some(at)
    }

    /// `set` is what the set `of` has now: its page shows that, opened if there is none.
    fn take_change_set(
        &mut self,
        of: GroupOf,
        set: ChangeSet,
        shows: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repository) = of.repository(self, cx) else {
            return;
        };
        let seen = (repository.id, repository.revision);
        let label = set.changes.label.clone();
        if let Some(at) = self.page_of_set(&of, cx) {
            let page = &mut self.group_pages[at];
            let view = page.page.entity_id();
            if let Some(its) = &mut page.set {
                its.said_of.set(Some(seen.0));
                its.set = set;
            }
            self.set_tab_title(view, label, cx);
            self.show_again(at, window, cx);
            self.say_about_set(at, cx);
            if shows {
                self.show_tab(view, window, cx);
            }
            return;
        }
        let shown = of.repository(self, cx);
        let shown = shown.and_then(|it| of.shown(it, Some(&set)));
        let Some((titles, files)) = shown else {
            return;
        };
        let read = Self::read_for_page(cx);
        let page = self.open_changes_page(label, titles, files, read, window, cx);
        let viewed = self.viewed_files.of(&of, true);
        page.update(cx, |page, cx| page.keep_viewed(viewed, cx));
        let said_of = Rc::new(Cell::new(Some(seen.0)));
        let (name, its) = (of.group.clone(), said_of.clone());
        // The page goes with its tab, or with its window.
        let closed = move |_: &mut ChangesPage, cx: &mut App| {
            tell_of_set(its.get(), name, SetEvent::Closed, cx);
        };
        App::observe_release(cx, &page, closed).detach();
        self.group_pages.push(GroupPage {
            of,
            page: page.downgrade(),
            seen,
            set: Some(SetShown { set, said_of }),
        });
        self.say_about_set(self.group_pages.len() - 1, cx);
    }

    /// Says to a page what is at its top besides the names of the versions.
    fn say_about_set(&self, at: usize, cx: &mut Context<Self>) {
        let page = &self.group_pages[at];
        let (Some(its), Some(open)) = (&page.set, page.page.upgrade()) else {
            return;
        };
        let (name, said_of) = (page.of.group.clone(), its.said_of.clone());
        let turned: TurnSwitch = Rc::new(move |switch, cx| {
            tell_of_set(said_of.get(), name.clone(), SetEvent::Switched(switch), cx);
        });
        let (note, switches) = (its.set.note.clone(), its.set.switches.clone());
        open.update(cx, |page, cx| {
            page.set_about(note.map(Into::into), switches, turned, cx);
        });
    }

    fn forget_closed_pages(&mut self, cx: &App) {
        let mut pages = std::mem::take(&mut self.group_pages);
        pages.retain(|it| self.pane_of(it.page.entity_id(), cx).is_some());
        self.group_pages = pages;
    }

    /// Something may have changed in the repositories: the pages show what is in their groups
    /// now. Those of one that is closed stay as they were.
    pub(crate) fn sync_group_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.group_pages.is_empty() {
            return;
        }
        self.forget_closed_pages(cx);
        for at in 0..self.group_pages.len() {
            let page = &self.group_pages[at];
            let Some(repository) = page.of.repository(self, cx) else {
                continue;
            };
            let is_said = match &page.set {
                Some(set) => set.said_of.get() == Some(repository.id),
                // One that was just opened again: its provider has not said what is in it.
                None => repository.has_told_changes,
            };
            if is_said && page.seen != (repository.id, repository.revision) {
                self.show_again(at, window, cx);
            }
        }
    }

    /// A page shows what there is now.
    fn show_again(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        {
            let page = &self.group_pages[at];
            let Some(repository) = page.of.repository(self, cx) else {
                return;
            };
            let now = (repository.id, repository.revision);
            let set = page.set.as_ref().map(|it| &it.set);
            let shown = page.of.shown(repository, set);
            if let Some(open) = page.page.upgrade() {
                let set = |window: &mut Window, cx: &mut App| {
                    open.update(cx, |page, cx| {
                        let (titles, files) = shown.unwrap_or_else(|| (page.titles(), Vec::new()));
                        page.set_files(titles, files, window, cx);
                    });
                };
                // The keyboard is that of the window that it is in.
                let pane = self.pane_of(open.entity_id(), cx);
                let its = pane.and_then(|pane| self.window_of_pane(&pane));
                match its.filter(|its| *its != window.window_handle()) {
                    None => set(window, cx),
                    Some(its) => {
                        let _ = its.update(cx, |_, window, cx| set(window, cx));
                    }
                }
            }
            self.group_pages[at].seen = now;
            if self.group_pages[at].set.is_none() {
                self.offer_in_page(at, cx);
            }
        }
    }

    /// Reads the versions of a file of a page. That on disk is as its editor has it, if it
    /// has one.
    fn read_for_page(cx: &mut Context<Self>) -> ReadChange {
        let this = cx.weak_entity();
        Rc::new(move |file, sides, cx| {
            let Some(versions) = &file.versions else {
                return Task::ready([None, None]);
            };
            let on_disk = |cx: &mut App| {
                let read = file
                    .on_disk
                    .as_ref()
                    .zip(this.upgrade())
                    .map(|(path, this)| {
                        let this = this.read(cx);
                        match this.document_at(path, cx) {
                            Some(document) => Err(document.read(cx).buffer().text()),
                            None => Ok((this.files(), path.clone())),
                        }
                    });
                match read {
                    None => Task::ready(Ok(FileContent::Missing)),
                    Some(Err(text)) => Task::ready(Ok(FileContent::Text(text))),
                    Some(Ok((files, path))) => {
                        cx.background_spawn(async move { on_disk(files.read_text(&path).await) })
                    }
                }
            };
            versions.read(sides, on_disk, cx)
        })
    }

    /// Says to a page what can be done to the lines of its files.
    fn offer_in_page(&self, at: usize, cx: &mut Context<Self>) {
        let GroupPage { of, page, .. } = &self.group_pages[at];
        let repository = of.repository(self, cx);
        let actions = repository.map_or_else(Vec::new, |repository| {
            self.line_actions_in(repository, &of.group, cx)
        });
        let (this, of) = (cx.weak_entity(), of.clone());
        let act: ActInPage = Rc::new(move |file, text, wanted, window, cx| {
            let of = ChangeOfFile {
                owner: of.owner.clone(),
                root: of.root.clone(),
                group: of.group.clone(),
                path: file.path.clone(),
            };
            let _ = this.update(cx, |this, cx| {
                this.act_on_lines_of_page((of, file, text), wanted, window, cx);
            });
        });
        if let Some(page) = page.upgrade() {
            page.update(cx, |page, cx| page.offer_line_actions(actions, act, cx));
        }
    }

    /// As for the tab of one file, but that a file on disk may have no editor: it is looked at
    /// again, and nothing is done if it does not have the text that the user saw.
    fn act_on_lines_of_page(
        &mut self,
        (of, file, seen): (ChangeOfFile, &PageFile, String),
        mut wanted: ActOnLines,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(compared) = file.versions.clone() else {
            return;
        };
        let path = file.on_disk.clone().filter(|_| compared.is_on_disk());
        let Some(path) = path else {
            return self.act_on_lines((of, compared), wanted, window, cx);
        };
        if let Some(document) = self.document_at(&path, cx) {
            let its = document.read(cx);
            if its.buffer().text() != seen {
                return self.read_again_on_pages(std::iter::once(&*path), cx);
            }
            wanted.document = Some((document.clone(), its.version()));
            return self.act_on_lines((of, compared), wanted, window, cx);
        }
        let files = self.files();
        cx.spawn_in(window, async move |this, cx| {
            let read = files.read_text(&path).await;
            in_open_window(&this, cx, |this, _, cx| match read {
                Ok(file) if file.text == seen && this.document_at(&path, cx).is_none() => {
                    this.begin_on_lines(&of, &compared, wanted, cx);
                }
                _ => this.read_again_on_pages(std::iter::once(&*path), cx),
            });
        })
        .detach();
    }

    /// The files at `paths` may be others on the disk.
    pub(crate) fn read_again_on_pages<'a>(
        &self,
        paths: impl Iterator<Item = &'a Path>,
        cx: &mut Context<Self>,
    ) {
        if self.group_pages.is_empty() {
            return;
        }
        let paths: HashSet<&Path> = paths.collect();
        for page in self.group_pages.iter().filter_map(|it| it.page.upgrade()) {
            page.update(cx, |page, cx| page.read_again(&paths, cx));
        }
    }

    /// What is typed in the editor of a file, and that it is opened or closed, is seen on the
    /// pages a moment later.
    pub(crate) fn sync_documents_of_pages(&self, cx: &mut Context<Self>) {
        for page in self.group_pages.iter().filter_map(|it| it.page.upgrade()) {
            let paths = page.read(cx).shown_from_disk();
            let texts = paths.into_iter().map(|path| {
                let document = self.document_at(&path, cx);
                let its = document.map(|it| (it.entity_id(), it.read(cx).version()));
                (path, its)
            });
            let texts: Vec<_> = texts.collect();
            page.update(cx, |page, cx| page.set_documents(texts, cx));
        }
    }
}

fn on_disk(read: Result<xm_project::TextFile, OpenError>) -> Read {
    match read {
        Ok(file) => Ok(FileContent::Text(file.text)),
        Err(OpenError::Io(error)) if error.kind() == ErrorKind::NotFound => {
            Ok(FileContent::Missing)
        }
        Err(error) => Ok(FileContent::NotShown(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use xm_scm::{AboutFile, ChangedFile, Comparison, FileState, FileVersion, SetSwitch};

    use super::*;
    use crate::change_tabs::tests::{Asked, answer_with, open, press, row, say};
    use crate::tests::wait_until;
    use crate::{ActionOn, ActionRun, ProviderAction, SourceControl, finish_repository_action};

    const CHANGED: FileState = FileState::Modified;

    fn page(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<ChangesPage> {
        cx.run_until_parked();
        let page = workspace.read_with(cx, |it, cx| it.active_changes_page(cx));
        page.expect("a page is shown")
    }

    /// The files of the page, each with its texts.
    fn texts(page: &Entity<ChangesPage>, cx: &mut VisualTestContext) -> Vec<String> {
        cx.run_until_parked();
        let texts = page.read_with(cx, |page, cx| page.texts(cx));
        let texts = texts
            .iter()
            .map(|(path, [old, new])| format!("{path}: {} | {}", old.trim(), new.trim()));
        texts.collect()
    }

    /// Presses the button of the group whose row is `index`.
    fn open_page(index: usize, cx: &mut VisualTestContext) {
        cx.run_until_parked();
        let group = cx.debug_bounds(row(index).leak()).unwrap().center();
        cx.simulate_mouse_move(group, None, Default::default());
        press(format!("source-control-page-{index}"), 1, cx);
    }

    fn offer_to_take(cx: &mut VisualTestContext) {
        cx.update(|_, cx| {
            let action = ProviderAction {
                id: "take".into(),
                title: "Take".into(),
                on: ActionOn::Lines,
                groups: vec!["changes".into()],
                button: None,
                names: Vec::new(),
                opens: false,
                when_offered: false,
                of_file: false,
            };
            let all = cx.global_mut::<SourceControl>();
            all.set_actions("acme", vec![action]);
        });
    }

    /// Presses the button of the first change of the page; what the provider was asked.
    fn take(cx: &mut VisualTestContext, asked: &Asked) -> Vec<String> {
        cx.run_until_parked();
        let block = cx.debug_bounds("diff-block-0").unwrap().center();
        cx.simulate_mouse_move(block, None, Default::default());
        press("diff-lines-take-0", 1, cx);
        asked.take()
    }

    #[gpui::test]
    fn a_group_is_on_one_page_that_follows_it(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("group-page", cx);
        let is_deleted = ("new", FileState::Deleted);
        say(&[("b", CHANGED)], &[("a", CHANGED), is_deleted], cx);
        open_page(3, cx);
        let page = page(&workspace, cx);
        answer_with(Some(""), &["index:a", "index:new"], &asked, cx);
        assert_eq!(
            texts(&page, cx),
            ["a: index:a | a on disk", "new: index:new | "]
        );
        let titles = page.read_with(cx, |it, _| it.titles());
        assert_eq!(titles, ["index", "Current"]);

        // Again it is the same page.
        let tabs = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |it, cx| it.area.pane.read(cx).tab_count())
        };
        let before = tabs(cx);
        open_page(3, cx);
        assert_eq!(tabs(cx), before);
        assert!(asked.borrow().is_empty());

        // Something is said of the repository: what is there is read again, and is shown until
        // then. The file that came is read too.
        std::fs::write(folder.0.join("w/a"), "a again\n").unwrap();
        say(&[], &[("a", CHANGED), ("b", CHANGED)], cx);
        assert_eq!(texts(&page, cx)[0], "a: index:a | a on disk");
        answer_with(Some(" 2"), &["index:a", "index:b"], &asked, cx);
        assert_eq!(
            texts(&page, cx),
            ["a: index:a 2 | a again", "b: index:b 2 | b on disk"]
        );
        // What cannot be read leaves what was read, and is tried the next time.
        say(&[], &[("a", CHANGED)], cx);
        answer_with(None, &["index:a"], &asked, cx);
        assert_eq!(texts(&page, cx), ["a: index:a 2 | a again"]);
        say(&[], &[("a", CHANGED)], cx);
        answer_with(Some(" 3"), &["index:a"], &asked, cx);
        assert_eq!(texts(&page, cx), ["a: index:a 3 | a again"]);

        // Nothing is left in it, and then something is.
        say(&[], &[], cx);
        assert!(texts(&page, cx).is_empty());
        say(&[], &[("b", CHANGED)], cx);
        answer_with(Some(""), &["index:b"], &asked, cx);
        assert_eq!(texts(&page, cx), ["b: index:b | b on disk"]);
    }

    #[gpui::test]
    fn what_was_viewed_of_a_group_is_known_when_its_page_is_opened_again(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("group-viewed", cx);
        let files = [("a", CHANGED), ("b", CHANGED)];
        say(&[], &files, cx);
        open_page(2, cx);
        answer_with(Some(""), &["index:a", "index:b"], &asked, cx);
        for index in [0, 1] {
            press(format!("changes-page-viewed-{index}"), 1, cx);
        }
        let left = |cx: &mut VisualTestContext| {
            let page = page(&workspace, cx);
            page.read_with(cx, |page, _| page.left_to_view())
        };
        assert_eq!(left(cx), Some(0));
        cx.dispatch_action(crate::CloseActiveTab);
        cx.run_until_parked();
        // Both are read again, though they are folded, and one is something else.
        std::fs::write(folder.0.join("w/a"), "a again\n").unwrap();
        open_page(2, cx);
        assert_eq!(left(cx), Some(0));
        answer_with(Some(""), &["index:a", "index:b"], &asked, cx);
        assert_eq!(left(cx), Some(1));
    }

    #[gpui::test]
    fn lines_are_acted_on_in_the_page_as_they_were_seen(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("group-page-lines", cx);
        let on_disk = folder.0.canonicalize().unwrap().join("w/a");
        offer_to_take(cx);
        say(&[], &[("a", CHANGED)], cx);
        open_page(2, cx);
        let page = page(&workspace, cx);
        answer_with(Some(""), &["index:a"], &asked, cx);
        let take = |cx: &mut VisualTestContext| take(cx, &asked);
        let run = |run: u64| [format!("run {run} take in 1 changes[\"a\"] 0..1 as 0..1")];
        let ended = |run: u64, cx: &mut VisualTestContext| {
            cx.update(|_, cx| finish_repository_action("acme", ActionRun(run), None, cx));
            cx.run_until_parked();
        };
        assert_eq!(take(cx), run(1));
        ended(1, cx);

        // The file is another, which nobody said: nothing is done, and it is shown.
        std::fs::write(&on_disk, "a again\n").unwrap();
        assert_eq!(take(cx), [""; 0]);
        assert_eq!(texts(&page, cx), ["a: index:a | a again"]);
        assert_eq!(take(cx), run(2));
        ended(2, cx);

        // As with what was typed in its editor. Then that is saved first.
        // Not with `wait_until`, which asks what changed on the disk: if the system tells of `a` by
        // then, the page reads it again when it is shown, with what was typed.
        workspace.update_in(cx, |it, window, cx| it.open_file(&on_disk, window, cx));
        cx.run_until_parked();
        cx.simulate_input("typed ");
        let view = page.entity_id();
        workspace.update_in(cx, |it, window, cx| it.show_tab(view, window, cx));
        assert_eq!(take(cx), [""; 0]);
        assert_eq!(texts(&page, cx), ["a: index:a | typed a again"]);
        assert_eq!(std::fs::read_to_string(&on_disk).unwrap(), "a again\n");
        assert_eq!(take(cx), run(3));
        assert_eq!(
            std::fs::read_to_string(&on_disk).unwrap(),
            "typed a again\n"
        );
        ended(3, cx);

        // What is typed is seen there, though nobody says anything of the repository.
        let sync = |cx: &mut VisualTestContext| {
            workspace.update(cx, |it, cx| it.sync_documents_of_pages(cx));
            texts(&page, cx)
        };
        sync(cx);
        let document = workspace.read_with(cx, |it, cx| it.document_at(&on_disk, cx));
        let document = document.unwrap();
        document.update(cx, |it, cx| it.replace(&[(0..5, "more")], cx));
        assert_eq!(sync(cx), ["a: index:a | more a again"]);
        // And what another program writes, where there is no editor.
        say(&[], &[("a", CHANGED), ("b", CHANGED)], cx);
        answer_with(Some(""), &["index:a", "index:b"], &asked, cx);
        let b = on_disk.with_file_name("b");
        std::fs::write(&b, "b again\n").unwrap();
        assert_eq!(texts(&page, cx)[1], "b: index:b | b on disk");
        workspace.update(cx, |it, cx| {
            it.read_again_on_pages([&*b].into_iter(), cx);
        });
        assert_eq!(texts(&page, cx)[1], "b: index:b | b again");
    }

    #[gpui::test]
    fn lines_of_a_version_that_could_not_be_read_are_not_acted_on(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("group-page-failed", cx);
        offer_to_take(cx);
        say(&[], &[("a", CHANGED)], cx);
        open_page(2, cx);
        let page = page(&workspace, cx);
        answer_with(Some(""), &["index:a"], &asked, cx);
        // The staged one is another, but is not known; then the one on disk is read again.
        say(&[], &[("a", CHANGED)], cx);
        answer_with(None, &["index:a"], &asked, cx);
        let on_disk = folder.0.canonicalize().unwrap().join("w/a");
        workspace.update(cx, |it, cx| {
            it.read_again_on_pages([&*on_disk].into_iter(), cx);
        });
        assert_eq!(take(cx, &asked), [""; 0]);
        // The button of the group asks for it again.
        open_page(2, cx);
        answer_with(Some(" 2"), &["index:a"], &asked, cx);
        assert_eq!(texts(&page, cx), ["a: index:a 2 | a on disk"]);
        assert_eq!(take(cx, &asked).len(), 1);
    }

    #[gpui::test]
    fn a_repository_that_is_opened_again_empties_no_page(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("group-page-again", cx);
        say(&[], &[("a", CHANGED)], cx);
        open_page(2, cx);
        let page = page(&workspace, cx);
        answer_with(Some(""), &["index:a"], &asked, cx);
        let base = folder.0.canonicalize().unwrap();
        let info = workspace.read_with(cx, |it, cx| {
            let its = it.repositories(cx).next();
            its.and_then(|it| it.info.clone()).unwrap()
        });
        // Its provider starts again, and says what it is before what changed in it.
        cx.update(|_, cx| cx.global_mut::<SourceControl>().unregister_owner("acme"));
        cx.run_until_parked();
        cx.update(|_, cx| crate::tests::deck_provider("acme", &base, cx));
        let id = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |it, cx| it.repositories(cx).next().map(|it| it.id))
        };
        wait_until(&workspace, "the repository", cx, &|cx| id(cx).is_some());
        let id = id(cx).unwrap();
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            assert!(all.set_info("acme", id, info));
        });
        assert_eq!(texts(&page, cx), ["a: index:a | a on disk"]);
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            assert!(all.set_changes("acme", id, Vec::new()));
        });
        assert!(texts(&page, cx).is_empty());
    }

    fn set(id: &str, new: Option<&str>, files: &[&str]) -> ChangeSet {
        let version = |id: &str| FileVersion {
            id: id.into(),
            title: id.into(),
            stamp: Some("it stays".into()),
        };
        let file = |path: &&str| ChangedFile {
            path: (*path).into(),
            state: CHANGED,
            original_path: None,
        };
        let lock = AboutFile {
            counts: Some([1, 2]),
            is_generated: true,
        };
        ChangeSet {
            changes: ChangeGroup {
                id: id.into(),
                label: format!("The set {id}"),
                files: files.iter().map(file).collect(),
                compare: Some(Comparison {
                    old: version("before"),
                    new: new.map(version),
                }),
            },
            note: Some("a note".into()),
            about: [("lock".to_owned(), lock)].into(),
            switches: vec![SetSwitch {
                id: "all".into(),
                label: "All".into(),
                is_on: false,
            }],
        }
    }

    #[gpui::test]
    fn a_set_of_a_provider_has_a_page_until_it_is_closed(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("set-page", cx);
        say(&[], &[("a", CHANGED)], cx);
        let id = RepositoryId(1);
        let tell = |set: ChangeSet, shows: bool, cx: &mut VisualTestContext| {
            // Not from inside of a window, as from the thread of a plugin.
            cx.cx
                .update(|cx| say_change_set("acme", id, set, shows, cx));
            cx.run_until_parked();
        };
        let shown = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |it, cx| it.active_changes_page(cx))
        };
        // One that is not shown is not updated, nor is one of another provider.
        tell(set("x", None, &["a"]), false, cx);
        let its = set("x", None, &["a"]);
        cx.cx
            .update(|cx| say_change_set("other", id, its, true, cx));
        cx.run_until_parked();
        assert!(shown(cx).is_none() && asked.take().is_empty());

        // A file outside of the folder is left out, and one that a tool wrote is not shown.
        let files = ["a", "../b", "lock"];
        tell(set("x", Some("after"), &files), true, cx);
        let page = page(&workspace, cx);
        answer_with(
            Some(""),
            &["after:a", "after:lock", "before:a", "before:lock"],
            &asked,
            cx,
        );
        let both = ["a: before:a | after:a", "lock:  | "];
        assert_eq!(texts(&page, cx), both);
        // Both versions stay what they were, whatever is said of the repository.
        say(&[], &[], cx);
        assert_eq!(texts(&page, cx), both);
        assert!(asked.take().is_empty());

        // It is another now: against the disk, whose text is read again.
        tell(set("x", None, &["a", "b"]), false, cx);
        answer_with(Some(""), &["before:b"], &asked, cx);
        let both = ["a: before:a | a on disk", "b: before:b | b on disk"];
        assert_eq!(texts(&page, cx), both);
        std::fs::write(folder.0.join("w/a"), "a again\n").unwrap();
        say(&[], &[], cx);
        assert_eq!(texts(&page, cx)[0], "a: before:a | a again");

        // Its provider is told of its switch.
        press("changes-switch-0", 1, cx);
        let told = asked.take();
        assert_eq!(told.len(), 1);
        assert!(told[0].starts_with("set x in 1 Switched("), "{told:?}");
        assert!(told[0].contains("is_on: true"), "{told:?}");
        // It stays so while the provider works on that, whatever else it says.
        say(&[], &[("a", CHANGED)], cx);
        press("changes-switch-0", 1, cx);
        let told = asked.take();
        assert!(told[0].contains("is_on: false"), "{told:?}");
        // A version that has no stamp may hold something else each time.
        let mut other = set("x", None, &["a"]);
        other.changes.compare.as_mut().unwrap().old.stamp = None;
        for more in ["", " 2"] {
            tell(other.clone(), false, cx);
            answer_with(Some(more), &["before:a"], &asked, cx);
        }
        assert_eq!(texts(&page, cx), ["a: before:a 2 | a again"]);

        // Another set has a page of its own; and shown again it is the same one.
        tell(set("y", None, &[]), true, cx);
        assert_ne!(shown(cx), Some(page.clone()));
        tell(set("x", None, &["b"]), true, cx);
        assert_eq!(shown(cx), Some(page.clone()));
        answer_with(Some(""), &["before:b"], &asked, cx);
        assert_eq!(texts(&page, cx), ["b: before:b | b on disk"]);

        // Closed, once: what is said of it then opens nothing.
        drop(page);
        cx.dispatch_action(crate::CloseActiveTab);
        cx.run_until_parked();
        assert_eq!(asked.take(), ["set x in 1 Closed"]);
        tell(set("x", None, &["a"]), false, cx);
        assert!(asked.take().is_empty());
    }

    #[gpui::test]
    fn a_set_is_on_one_page_of_all_the_windows(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("set-windows", cx);
        say(&[], &[], cx);
        let tell = |shows: bool, cx: &mut VisualTestContext| {
            let set = set("x", None, &["a"]);
            cx.cx
                .update(|cx| say_change_set("acme", RepositoryId(1), set, shows, cx));
            cx.run_until_parked();
        };
        let pages = |of: &Entity<Workspace>, cx: &mut VisualTestContext| {
            let view = of.read_with(cx, |it, cx| it.active_changes_page(cx));
            view.is_some()
        };
        let other = cx.cx.add_window(Workspace::new);
        let theirs = other.root(&mut cx.cx).unwrap();
        let open_there = |name: &str, cx: &mut VisualTestContext| {
            let path = folder.0.join(name);
            let opened = other.update(&mut cx.cx, |it, window, cx| {
                it.open_folder(path, window, cx)
            });
            opened.unwrap().unwrap();
        };
        open_there("w", cx);
        let has_it = |cx: &mut VisualTestContext| {
            theirs.read_with(cx, |it, cx| it.repositories(cx).count()) == 1
        };
        wait_until(&theirs, "the repository there", cx, &|cx| has_it(cx));
        // The user is in the other window, and then in the first: it is where it was.
        let go = |to: gpui::AnyWindowHandle, cx: &mut VisualTestContext| {
            let _ = to.update(&mut cx.cx, |_, window, _| window.activate_window());
            cx.run_until_parked();
        };
        go(other.into(), cx);
        tell(true, cx);
        assert_eq!((pages(&workspace, cx), pages(&theirs, cx)), (false, true));
        let first = workspace.read_with(cx, |it, _| it.area.window);
        go(first, cx);
        // Not while they may type on what was asked for in this one.
        let question = crate::ProcessQuestion {
            id: 1,
            process: 1,
            title: "Cards: sh asks".into(),
            text: "Password".into(),
            kind: xm_ssh::QuestionKind::Secret,
        };
        let _answered = cx.cx.update(|cx| crate::ask_for_process(question, cx));
        cx.run_until_parked();
        tell(true, cx);
        assert!(cx.cx.update(|cx| cx.active_window()) == Some(first));
        cx.simulate_keystrokes("escape");
        tell(true, cx);
        assert_eq!((pages(&workspace, cx), pages(&theirs, cx)), (false, true));
        assert!(cx.cx.update(|cx| cx.active_window()) == Some(other.into()));

        // That one has another folder now: what is left there is not the page of the set.
        std::fs::create_dir_all(folder.0.join("empty")).unwrap();
        open_there("empty", cx);
        cx.run_until_parked();
        go(first, cx);
        tell(true, cx);
        assert!(pages(&workspace, cx));
        asked.take();
        let _ = other.update(&mut cx.cx, |_, window, _| window.remove_window());
        drop(theirs);
        cx.run_until_parked();
        assert_eq!(asked.take(), [""; 0]);
        cx.dispatch_action(crate::CloseActiveTab);
        cx.run_until_parked();
        assert_eq!(asked.take(), ["set x in 1 Closed"]);
    }
}
