//! A tab with a file as it was in a version that its provider of source control names, as the
//! last commit (decision-114): to read, in the colours of its language. It is read again when
//! the version holds something else.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, SharedString, Subscription, Task,
    WeakEntity, Window, div, prelude::*,
};
use xm_editor::Editor;
use xm_scm::{ChangeGroup, ChangedFile, Repository};
use xm_text::Buffer;

use crate::custom_editors::CustomEditorView;
use crate::file_tab::tab_title;
use crate::file_versions::{FileContent, FileInVersion, Read};
use crate::{GrammarRegistry, SourceControl, Workspace};

/// No revision that a repository has.
const NEVER: u64 = u64::MAX;

/// A file in a version. Not by the id of the repository, which may be closed and opened again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VersionOfFile {
    owner: Arc<str>,
    /// Where the repository is, if not on this one: it may have another at the same path.
    machine: Option<String>,
    root: PathBuf,
    version: String,
    /// Where the file is in that version, from the folder of the repository.
    path: String,
}

impl VersionOfFile {
    /// One that changed, in one of the versions of its repository, which is on another machine
    /// if that is named.
    pub(crate) fn new(
        (repository, machine): (&Repository, Option<&str>),
        group: &ChangeGroup,
        file: &ChangedFile,
        version: &str,
    ) -> Self {
        let new = group.compare.as_ref().and_then(|it| it.new.as_ref());
        let is_new = new.is_some_and(|it| it.id == version);
        let mut path = file.path.as_str();
        if !is_new {
            path = repository.path_in(version, path);
            // It was renamed since a later version, and maybe also before that.
            if let Some(original) = file.original_path.as_ref().filter(|_| path == file.path) {
                path = repository.path_in(version, original);
            }
        }
        Self {
            owner: repository.owner.clone(),
            machine: machine.map(ToOwned::to_owned),
            root: repository.root.clone(),
            version: version.to_owned(),
            path: path.to_owned(),
        }
    }

    /// What is to be read, how the user knows the version, and the revision of the repository.
    /// `None` while that is not open or has no such version.
    fn now(&self, cx: &App) -> Option<(FileInVersion, String, u64)> {
        let all = cx.try_global::<SourceControl>()?;
        let mut its = all.repositories().iter();
        let its = its.find(|it| {
            let is_there = all.machine_of(it.id) == self.machine.as_deref();
            is_there && it.owner == self.owner && it.root == self.root
        })?;
        let mut versions = its.info.as_ref()?.versions.iter();
        let version = versions.find(|it| it.id == self.version)?;
        let file = FileInVersion::new(its, version, &self.path);
        Some((file, version.title.clone(), its.revision))
    }
}

pub(crate) struct VersionTab {
    of: VersionOfFile,
    title: String,
    pub(crate) editor: Entity<Editor>,
    /// What there is to say in place of the text.
    pub(crate) message: Option<SharedString>,
    /// What it shows, or is to show once that is read.
    read: Option<FileInVersion>,
    /// That could not be read, when the repository had this revision: it is read again once
    /// that is another, or when the user asks for the tab again.
    failed: Option<u64>,
    reading: Option<Task<()>>,
    _colouring: Task<()>,
    _subscriptions: [Subscription; 2],
}

impl Focusable for VersionTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl VersionTab {
    fn new(of: VersionOfFile, title: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(Buffer::new(), window, cx);
            editor.set_read_only(true);
            editor
        });
        let mut this = Self {
            of,
            title,
            editor,
            message: Some("Reading…".into()),
            read: None,
            failed: None,
            reading: None,
            _colouring: Task::ready(()),
            _subscriptions: [
                cx.observe_global::<SourceControl>(Self::sync),
                // The colours of its language may be there now.
                cx.observe_global::<GrammarRegistry>(Self::colour),
            ],
        };
        this.sync(cx);
        this
    }

    /// Reads the file, if the version is another than what was read. What it shows stays where
    /// nobody can say what it is now.
    fn sync(&mut self, cx: &mut Context<Self>) {
        // Another is not begun before that ends: there may be many in a row.
        if self.reading.is_some() {
            return;
        }
        let Some((now, _, revision)) = self.of.now(cx) else {
            return;
        };
        let is_known = match self.failed {
            Some(failed) => failed == revision,
            None => self.read.as_ref() == Some(&now),
        };
        if is_known {
            return;
        }
        let read = now.read(cx);
        self.read = Some(now);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                this.failed = read.is_err().then_some(revision);
                this.show(read, cx);
                // It may be another by now.
                this.sync(cx);
            });
        }));
    }

    fn show(&mut self, read: Read, cx: &mut Context<Self>) {
        let document = self.editor.read(cx).document().clone();
        let shown = document.read(cx).buffer().text();
        let (text, message) = match read {
            // What it was is better than nothing.
            Err(_) if !shown.is_empty() => return,
            Ok(FileContent::Text(text)) => (text, None),
            Ok(FileContent::Missing) => {
                let why = format!("{} is not in {}.", self.of.path, self.title);
                (String::new(), Some(why))
            }
            Ok(FileContent::NotShown(why)) | Err(why) => (String::new(), Some(why)),
        };
        self.message = message.map(Into::into);
        if shown != text {
            document.update(cx, |it, cx| it.reload(&text, cx));
            self.colour(cx);
        }
        cx.notify();
    }

    fn colour(&mut self, cx: &mut Context<Self>) {
        let path = self.of.root.join(&self.of.path);
        let Some(language) = crate::grammars::wanted_language(&path, cx) else {
            return;
        };
        let text = self.editor.read(cx).buffer().text();
        let work = cx.background_spawn(async move { xm_syntax::highlight(&language, &text) });
        self._colouring = cx.spawn(async move |this, cx| {
            let spans = work.await;
            let _ = this.update(cx, |this, cx| {
                this.editor
                    .update(cx, |editor, cx| editor.set_highlights(spans, cx));
            });
        });
    }
}

impl Render for VersionTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let message = self.message.clone().map(|message| {
            let its = div().debug_selector(|| "version-message".into());
            its.p_4().text_color(colors.text_muted).child(message)
        });
        let text = message.is_none().then(|| self.editor.clone());
        // The keyboard is in the tab also without a text.
        let focus = self.message.is_some().then(|| self.focus_handle(cx));
        div()
            .size_full()
            .when_some(focus, |it, focus| it.track_focus(&focus))
            .children(message)
            .children(text)
    }
}

impl Workspace {
    /// Goes to the tab with a file as it was in a version, opened first if there is none.
    pub(crate) fn show_version(
        &mut self,
        of: VersionOfFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.version_tabs.retain(|tab| tab.upgrade().is_some());
        let mut open = self.version_tabs.iter().filter_map(WeakEntity::upgrade);
        let open =
            open.find(|tab| tab.read(cx).of == of && self.pane_of(tab.entity_id(), cx).is_some());
        if let Some(tab) = open {
            self.show_tab(tab.entity_id(), window, cx);
            return tab.update(cx, |tab, cx| {
                tab.failed = tab.failed.map(|_| NEVER);
                tab.sync(cx);
            });
        }
        let Some((_, version, _)) = of.now(cx) else {
            return;
        };
        let name = tab_title(std::path::Path::new(&of.path));
        let title = format!("{name} ({version})");
        let tab = cx.new(|cx| VersionTab::new(of, version, window, cx));
        self.version_tabs.push(tab.downgrade());
        self.open_view_tab(title, CustomEditorView::new(tab, cx), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext};
    use xm_scm::{FileState, FileVersion, RepositoryId};

    use super::*;
    use crate::SourceControlPanel;
    use crate::change_tabs::tests::{answer_with, open, row, say};

    #[gpui::test]
    fn a_changed_file_is_opened_as_it_was_in_a_version(cx: &mut TestAppContext) {
        let (_folder, workspace, asked, cx) = open("version-tab", cx);
        let staged = [("new", FileState::Renamed)];
        let changed = [("a", FileState::Modified), ("gone", FileState::Deleted)];
        let head = |stamp: &str, cx: &mut VisualTestContext| {
            // 0 w, 1 staged, 2 new, 3 changes, 4 a, 5 gone
            say(&staged, &changed, cx);
            cx.update(|_, cx| {
                let all = cx.global_mut::<SourceControl>().repositories_mut();
                let its = all.iter().next().unwrap();
                let mut info = its.info.clone().unwrap();
                info.versions = vec![FileVersion {
                    id: "head".into(),
                    title: "HEAD".into(),
                    stamp: Some(stamp.into()),
                }];
                assert!(all.set_info("acme", RepositoryId(1), info));
            });
            cx.run_until_parked();
        };
        head("1", cx);
        let panel = workspace.read_with(cx, |workspace, _| {
            let view = workspace.panel_view(SourceControlPanel::ID).unwrap();
            view.clone().downcast::<SourceControlPanel>().unwrap()
        });
        let menu = |index: usize, cx: &mut VisualTestContext| {
            let at = cx.debug_bounds(row(index).leak()).unwrap().center();
            cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
            cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
            cx.run_until_parked();
            panel.read_with(cx, |panel, cx| panel.menu_labels(cx))
        };
        let choose = |label: &str, cx: &mut VisualTestContext| {
            let labels = panel.read_with(cx, |panel, cx| panel.menu_labels(cx).unwrap());
            let index = labels.iter().position(|it| it == label).unwrap();
            cx.simulate_keystrokes(&format!("{}enter", "down ".repeat(index + 1)));
            cx.run_until_parked();
        };
        let shown = |cx: &mut VisualTestContext| {
            workspace.read_with(cx, |workspace, cx| {
                let pane = workspace.area.pane.read(cx);
                let at = pane.active_index().unwrap();
                let tab = pane.view(at).unwrap().clone().downcast::<VersionTab>();
                let tab = tab.unwrap().read(cx);
                let text = tab.editor.read(cx).buffer().text();
                let message = tab.message.clone().unwrap_or_default().to_string();
                (pane.title(at).unwrap().to_string(), text, message)
            })
        };
        let tab = |title: &str, text: &str, message: &str| {
            (title.to_owned(), text.to_owned(), message.to_owned())
        };

        let all = ["Open File", "Open Changes", "Open File in HEAD"];
        assert_eq!(menu(5, cx).unwrap(), all[1..], "nothing is on disk");
        assert_eq!(menu(4, cx).unwrap(), all);
        choose("Open File in HEAD", cx);
        assert_eq!(shown(cx), tab("a (HEAD)", "", "Reading…"));
        answer_with(Some(""), &["head:a"], &asked, cx);
        assert_eq!(shown(cx), tab("a (HEAD)", "head:a\n", ""));

        // One that was renamed, by the path it had. What it is not in says so.
        menu(2, cx);
        choose("Open File in HEAD", cx);
        let line = asked.borrow_mut().pop().unwrap();
        let request = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        assert!(line.ends_with("head:was in 1"), "{line}");
        let missing = Ok(FileContent::Missing);
        cx.update(|_, cx| {
            crate::give_file_version("acme", crate::VersionRequest(request), missing, cx);
        });
        cx.run_until_parked();
        assert_eq!(shown(cx), tab("was (HEAD)", "", "was is not in HEAD."));

        // The same again is the same tab, and nothing is read; another commit is.
        menu(4, cx);
        choose("Open File in HEAD", cx);
        answer_with(Some(""), &[], &asked, cx);
        assert_eq!(shown(cx), tab("a (HEAD)", "head:a\n", ""));
        head("2", cx);
        answer_with(Some(" again"), &["head:a", "head:was"], &asked, cx);
        assert_eq!(shown(cx), tab("a (HEAD)", "head:a again\n", ""));
        let count = workspace.read_with(cx, |it, cx| it.area.pane.read(cx).tab_count());
        assert_eq!(count, 3, "with the one every window has");
        // What cannot be read stays as it was.
        head("3", cx);
        answer_with(None, &["head:a", "head:was"], &asked, cx);
        assert_eq!(shown(cx), tab("a (HEAD)", "head:a again\n", ""));
        // Nor is it asked for again before the provider says something, or the user asks.
        cx.update(|_, cx| {
            cx.global_mut::<SourceControl>();
        });
        answer_with(None, &[], &asked, cx);
        menu(4, cx);
        choose("Open File in HEAD", cx);
        // A commit comes while it is read, and that fails: the next is read.
        cx.run_until_parked();
        let before = asked.take();
        assert_eq!(before.len(), 1);
        head("4", cx);
        let others = asked.take();
        asked.borrow_mut().extend(before);
        answer_with(None, &["head:a"], &asked, cx);
        asked.borrow_mut().extend(others);
        answer_with(Some(" at last"), &["head:a", "head:was"], &asked, cx);
        assert_eq!(shown(cx), tab("a (HEAD)", "head:a at last\n", ""));

        menu(4, cx);
        choose("Open File", cx);
        let title = workspace.read_with(cx, |workspace, cx| {
            let pane = workspace.area.pane.read(cx);
            pane.title(pane.active_index().unwrap())
                .unwrap()
                .to_string()
        });
        assert_eq!(title, "a");
    }
}
