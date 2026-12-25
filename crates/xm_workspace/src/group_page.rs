//! All the changes of a group of the Source Control view on one page (see `changes_page.rs`),
//! which shows what the group has for as long as it is open.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext, Context, SharedString, Task, WeakEntity, Window};
use xm_project::OpenError;
use xm_scm::{ChangeGroup, FileState, Repository, RepositoryId};

use crate::Workspace;
use crate::change_tabs::{ChangeOfFile, versions};
use crate::changes_page::{ActInPage, ChangesPage, PageFile, ReadChange};
use crate::file_versions::{FileContent, Read};
use crate::files::in_open_window;
use crate::line_actions::ActOnLines;

/// Says which group. Not by the id of the repository, as for one file.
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

    /// What there is to show of it now, if it is there and its files are compared.
    fn shown(&self, repository: &Repository) -> Option<([SharedString; 2], Vec<PageFile>)> {
        let mut groups = repository.groups.iter();
        let group = groups.find(|it| it.id == self.group)?;
        let compare = group.compare.as_ref()?;
        let new = compare.new.as_ref().map_or("Current", |new| &new.title);
        let files = group.files.iter().map(|file| {
            let is_there = file.state != FileState::Deleted;
            PageFile {
                path: file.path.clone(),
                old_path: file.original_path.clone(),
                on_disk: is_there.then(|| repository.root.join(&file.path)),
                state: file.state,
                counts: None,
                is_generated: false,
                versions: versions(repository, group, file),
            }
        });
        let titles = [compare.old.title.clone().into(), new.to_owned().into()];
        Some((titles, files.collect()))
    }
}

impl Workspace {
    /// Goes to the page with all the changes of a group, opened first if there is none.
    pub(crate) fn show_group(&mut self, of: GroupOf, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_closed_pages(cx);
        let mut pages = self.group_pages.iter();
        if let Some(open) = pages.find_map(|it| it.page.upgrade().filter(|_| it.of == of)) {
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
        let Some((titles, files)) = of.shown(repository) else {
            return;
        };
        let read = Self::read_for_page(cx);
        let page = self.open_changes_page(label, titles, files, read, window, cx);
        self.group_pages.push(GroupPage {
            of,
            page: page.downgrade(),
            seen,
        });
        self.offer_in_page(self.group_pages.len() - 1, cx);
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
            let now = (repository.id, repository.revision);
            // One that was just opened again: its provider has not said what is in it.
            if page.seen == now || !repository.has_told_changes {
                continue;
            }
            let shown = page.of.shown(repository);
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
            self.offer_in_page(at, cx);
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
    use xm_scm::FileState;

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
                when_offered: false,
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
        workspace.update_in(cx, |it, window, cx| it.open_file(&on_disk, window, cx));
        wait_until(&workspace, "the file", cx, &|cx| {
            workspace.read_with(cx, |it, cx| it.document_at(&on_disk, cx).is_some())
        });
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
}
