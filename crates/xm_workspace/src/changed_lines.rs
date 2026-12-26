//! The lines of each open file that are not as in the last version, marked in the gutter: that
//! version is the one the provider of the file's repository gives as its base (decision-98).
//!
//! It is read when the file is opened, and again when the provider says something of the
//! repository, as after a commit or a change of branch, unless it says that the version holds
//! the same. The text is compared with it away
//! from this thread after each change, saved or not, one time after another; the marks follow
//! what is typed until then. A file that is in no repository has none, nor has one that is
//! not in that version, for being new or ignored.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, AppContext, Context, Entity, Subscription, Task};
use xm_diff::{Block, BlockKind, WhiteSpace, compare};
use xm_editor::{ChangedLines, Document, DocumentEvent, LineChange};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};

use crate::Workspace;
use crate::change_tabs::{ChangeOfFile, Versions, versions};
use crate::file_tab::OpenFile;
use crate::file_versions::{FileContent, FileInVersion};

const ENABLED_KEY: &str = "scm.changed_lines";

/// Registers the setting of the marks.
///
/// # Errors
/// If its key is taken.
pub(crate) fn register_setting(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: ENABLED_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(true),
        description: "Whether the lines of a file that were added, changed or removed since its \
                      last version are marked beside their numbers."
            .into(),
        per_language: false,
    })
}

/// The marks of an open file.
#[derive(Default)]
pub(crate) struct ChangeMarks {
    /// What it is compared with, or is to be once that is read.
    base: Option<FileInVersion>,
    /// What the file is in it, if it is there and is text.
    text: Option<Arc<str>>,
    /// What differs, and what was compared: the version of the document, and the text of the
    /// other, which may be read again since.
    blocks: Option<(u64, Arc<str>, Arc<[Block]>)>,
    /// Another is not begun before it ends: a provider may say several things in a row.
    reading: Option<Task<()>>,
    /// It could not be read, when the repository had this revision.
    failed: Option<u64>,
    comparing: Option<Task<()>>,
    /// The text changed since the comparison in progress began.
    is_stale: bool,
    edits: Option<Subscription>,
}

/// How a document is not as in the last version, as it is now.
pub(crate) struct KnownChanges {
    pub(crate) path: PathBuf,
    pub(crate) old: Arc<str>,
    pub(crate) blocks: Arc<[Block]>,
}

/// What the file at `path` is called in its repository: from its folder, with `/`.
pub(crate) fn path_inside(repository: &xm_scm::Repository, path: &Path) -> Option<String> {
    let inside = path.strip_prefix(&repository.root).ok()?;
    let parts = inside.iter().map(|part| part.to_str());
    Some(parts.collect::<Option<Vec<_>>>()?.join("/"))
}

impl Workspace {
    /// How `document` is not as in the last version of its file. `None` if there is nothing
    /// to compare it with, or it is not known yet since it was edited.
    pub(crate) fn known_changes(
        &self,
        document: &Entity<Document>,
        cx: &App,
    ) -> Option<KnownChanges> {
        let mut files = self.open_files.iter();
        let file = files.find(|it| self.document_of(&it.path, cx).as_ref() == Some(document))?;
        let (version, old, blocks) = file.changes.blocks.clone()?;
        let is_of_now = version == document.read(cx).version() && !blocks.is_empty();
        let path = file.path.clone();
        is_of_now.then_some(KnownChanges { path, old, blocks })
    }

    /// Which lines of the version that the file at `path` is compared with are in the place of these
    /// of `document`, or are these. `None` if none are: they are all new. The version is read again:
    /// the one the marks are of may not be there, or not be the last.
    pub(crate) fn lines_in_base(
        &self,
        path: &Path,
        document: &Entity<Document>,
        lines: Range<usize>,
        cx: &mut App,
    ) -> Task<Result<Option<Range<u32>>, String>> {
        let text = document.read(cx).buffer().text();
        // Without one they are taken to be the same.
        let base = self.base_of(path, cx).map(|(base, _)| base.read(cx));
        cx.background_spawn(async move {
            let base = match base {
                None => text.clone(),
                Some(base) => match base.await? {
                    FileContent::Text(base) => base,
                    FileContent::Missing => return Ok(None),
                    FileContent::NotShown(why) => return Err(why),
                },
            };
            let blocks = compare(&base, &text, WhiteSpace::Counts);
            // The empty one after the last is none.
            let count = base.lines().count();
            let found = old_lines(&blocks, &lines);
            let found = found.map(|it| it.start as u32..it.end.min(count) as u32);
            Ok(found.filter(|it| !it.is_empty()))
        })
    }

    /// Reads the version that each open file is compared with, where it is another than the
    /// last time, or could not be read then and its provider said something since.
    pub(crate) fn sync_changed_lines(&mut self, cx: &mut Context<Self>) {
        self.offer_peeked_actions(cx);
        let settings = Settings::global(cx);
        let project = self.settings_project.as_deref();
        let enabled = settings.and_then(|it| it.read(cx).get(ENABLED_KEY, project));
        let enabled = enabled.unwrap_or(true);
        let files = self.open_files.iter();
        let files = files.map(|file| (file.path.clone(), self.base_of(&file.path, cx)));
        let files: Vec<_> = files.collect();
        for (at, (path, base)) in files.into_iter().enumerate() {
            let base = base.filter(|_| enabled);
            let changes = &self.open_files[at].changes;
            let revision = base.as_ref().map(|(_, revision)| *revision);
            let base = base.map(|(base, _)| base);
            let is_known = changes.base == base;
            let is_known = is_known && (changes.failed.is_none() || changes.failed == revision);
            if is_known || base.is_some() && changes.reading.is_some() {
                continue;
            }
            let Some(document) = self.document_of(&path, cx) else {
                continue;
            };
            let Some(base) = base else {
                self.open_files[at].changes = ChangeMarks::default();
                self.close_peek_of(&document, cx);
                document.update(cx, |it, cx| it.set_line_changes(Vec::new(), cx));
                continue;
            };
            let read = base.read(cx);
            let its = document.clone();
            let reading = cx.spawn(async move |this, cx| {
                let read = read.await;
                let _ = this.update(cx, |this, cx| {
                    let Some(file) = this.file_of_document(&its, cx) else {
                        return;
                    };
                    file.changes.reading = None;
                    file.changes.failed = revision.filter(|_| read.is_err());
                    file.changes.text = match read {
                        Ok(FileContent::Text(text)) => Some(text.into()),
                        _ => None,
                    };
                    this.compare_with_base(&its, cx);
                    // It may be another by now, and what can be done was not known.
                    this.sync_changed_lines(cx);
                });
            });
            let edits = cx.subscribe(&document, |this, document, event: &DocumentEvent, cx| {
                if matches!(event, DocumentEvent::Changed(_)) {
                    this.compare_with_base(&document, cx);
                }
            });
            let changes = &mut self.open_files[at].changes;
            changes.edits = Some(edits);
            changes.base = Some(base);
            changes.reading = Some(reading);
        }
    }

    /// The change of the Source Control view whose lines the marks of `document` are of: that
    /// of the group that compares the same version with the file on disk. `None` also while
    /// that version is read again.
    pub(crate) fn change_of_marks(
        &self,
        document: &Entity<Document>,
        cx: &App,
    ) -> Option<(ChangeOfFile, Versions)> {
        let mut files = self.open_files.iter();
        let file = files.find(|it| self.document_of(&it.path, cx).as_ref() == Some(document))?;
        let (base, _) = self.base_of(&file.path, cx)?;
        let changes = &file.changes;
        // The marks may be of the text that it was until now.
        let of = changes.blocks.as_ref().map(|(_, text, _)| text);
        let is_known = of.zip(changes.text.as_ref());
        let is_known = is_known.is_some_and(|(of, text)| Arc::ptr_eq(of, text));
        if !is_known || changes.reading.is_some() || changes.base.as_ref() != Some(&base) {
            return None;
        }
        let repository = self.repository_of(&file.path, cx)?;
        let compared = Versions::on_disk(base);
        let changes = repository.groups.iter().flat_map(|group| {
            let files = group.files.iter();
            files.map(move |file| (group, file))
        });
        let mut its = changes.filter(|(group, changed)| {
            let is_it = repository.root.join(&changed.path) == file.path;
            is_it && versions(repository, group, changed).as_ref() == Some(&compared)
        });
        let (group, changed) = its.next()?;
        Some((ChangeOfFile::new(repository, group, changed), compared))
    }

    /// What the file at `path` is compared with, if its repository says so, and the revision
    /// that is at.
    fn base_of(&self, path: &Path, cx: &App) -> Option<(FileInVersion, u64)> {
        let repository = self.repository_of(path, cx)?;
        let base = repository.info.as_ref()?.base.as_ref()?;
        let inside = path_inside(repository, path)?;
        let its = FileInVersion::new(repository, base, repository.path_in(&base.id, &inside));
        Some((its, repository.revision))
    }

    pub(crate) fn file_of_document(
        &mut self,
        document: &Entity<Document>,
        cx: &App,
    ) -> Option<&mut OpenFile> {
        let mut files = self.open_files.iter();
        let at = files.position(|it| self.document_of(&it.path, cx).as_ref() == Some(document))?;
        self.open_files.get_mut(at)
    }

    /// Finds what is not as in the version that was read, and marks it. One time after
    /// another: a text that changes meanwhile is compared again after.
    fn compare_with_base(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        let Some(file) = self.file_of_document(document, cx) else {
            return;
        };
        let changes = &mut file.changes;
        let Some(base) = changes.text.clone() else {
            (changes.comparing, changes.blocks) = (None, None);
            self.close_peek_of(document, cx);
            document.update(cx, |it, cx| it.set_line_changes(Vec::new(), cx));
            return;
        };
        if changes.comparing.is_some() {
            changes.is_stale = true;
            return;
        }
        changes.is_stale = false;
        let version = document.read(cx).version();
        let buffer = document.read(cx).buffer().clone();
        let old = base.clone();
        let finding =
            cx.background_spawn(async move { compare(&base, &buffer.text(), WhiteSpace::Counts) });
        let its = document.clone();
        changes.comparing = Some(cx.spawn(async move |this, cx| {
            let found = finding.await;
            let _ = this.update(cx, |this, cx| {
                let Some(file) = this.file_of_document(&its, cx) else {
                    return;
                };
                file.changes.comparing = None;
                if file.changes.is_stale {
                    this.compare_with_base(&its, cx);
                } else if its.read(cx).version() == version {
                    let marks = found.iter().map(changed_lines).collect();
                    file.changes.blocks = Some((version, old, found.into()));
                    let peeked = this.peeked_lines(&its, cx);
                    its.update(cx, |it, cx| it.set_line_changes(marks, cx));
                    if let Some(lines) = peeked {
                        this.follow_change_peek(lines, cx);
                    }
                    this.offer_peeked_actions(cx);
                }
            });
        }));
    }
}

/// The lines of the old version that are in the place of `lines` of the new, which are some. Lines
/// of a block that changed go with all of the block: it is not known which is which.
fn old_lines(blocks: &[Block], lines: &Range<usize>) -> Option<Range<usize>> {
    let old = |line: usize| match blocks.iter().rfind(|it| it.after.start <= line) {
        Some(it) if line < it.after.end => it.before.clone(),
        Some(it) => {
            let line = line - it.after.end + it.before.end;
            line..line + 1
        }
        None => line..line + 1,
    };
    let lines = old(lines.start).start..old(lines.end - 1).end;
    (!lines.is_empty()).then_some(lines)
}

fn changed_lines(block: &Block) -> ChangedLines {
    ChangedLines {
        change: match block.kind() {
            BlockKind::Added => LineChange::Added,
            BlockKind::Removed => LineChange::Removed,
            BlockKind::Changed => LineChange::Changed,
        },
        lines: block.after.clone(),
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext, px};
    use xm_scm::{
        ChangeGroup, ChangedFile, Comparison, FileState, FileVersion, RepositoryId, RepositoryInfo,
        RepositoryKind,
    };

    use super::*;
    use crate::tests::{TestFolder, deck_provider, open_workspace, wait_until};
    use crate::{SourceControl, VersionRequest, give_file_version};

    /// What `acme` says of its repository 1: its base, and that `new` was `old` in it.
    fn say(base: Option<&str>, stamp: Option<&str>, cx: &mut VisualTestContext) {
        let version = |id: &str| FileVersion {
            id: id.into(),
            title: id.into(),
            stamp: stamp.map(Into::into),
        };
        let info = RepositoryInfo {
            name: "w".into(),
            kind: RepositoryKind::Main,
            parent: None,
            head: None,
            watched: Vec::new(),
            offers: Vec::new(),
            base: base.map(version),
            versions: Vec::new(),
            history: None,
        };
        let renamed = ChangeGroup {
            id: "changes".into(),
            label: "Changes".into(),
            files: vec![ChangedFile {
                path: "src/new".into(),
                state: FileState::Renamed,
                original_path: Some("src/old".into()),
            }],
            compare: base.map(|base| Comparison {
                old: version(base),
                new: None,
            }),
        };
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            assert!(all.set_info("acme", RepositoryId(1), info));
            assert!(all.set_changes("acme", RepositoryId(1), vec![renamed]));
        });
        cx.run_until_parked();
    }

    #[test]
    fn lines_are_told_as_they_are_in_the_old_version() {
        let old = "a\nb\nc\nd\ne\nf\ng\n";
        // Two are new, one is another, two are gone.
        let new = "x\ny\na\nB\nc\nf\ng\n";
        let blocks = compare(old, new, WhiteSpace::Counts);
        let old = |lines: Range<usize>| old_lines(&blocks, &lines);
        assert_eq!(old(0..2), None);
        assert_eq!(old(1..3), Some(0..1));
        assert_eq!(old(3..4), Some(1..2));
        assert_eq!(old(4..6), Some(2..6));
        assert_eq!(old(6..7), Some(6..7));
        assert_eq!(old_lines(&[], &(4..9)), Some(4..9));
    }

    #[gpui::test]
    fn the_lines_of_a_file_that_changed_since_its_last_version_are_marked(cx: &mut TestAppContext) {
        let folder = TestFolder::new("changed-lines", &["w/.deck", "w/src/new", "w/b", "c"]);
        let home = folder.0.canonicalize().unwrap();
        std::fs::write(home.join("w/src/new"), "one\ntwo\nthree\n").unwrap();
        let (workspace, cx) = open_workspace(cx);
        let asked = cx.update(|_, cx| deck_provider("acme", &home, cx));
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(home.join("w"), window, cx).unwrap();
        });
        wait_until(&workspace, "the repository", cx, &|_| {
            !asked.borrow().is_empty()
        });
        asked.borrow_mut().clear();
        let open = |name: &str, cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_file(home.join(name), window, cx);
            });
            cx.run_until_parked();
            workspace.read_with(cx, |it, cx| it.active_text_file(cx).unwrap().1)
        };
        let give =
            |request: u64, answer: Result<FileContent, String>, cx: &mut VisualTestContext| {
                cx.update(|_, cx| give_file_version("acme", VersionRequest(request), answer, cx));
                cx.run_until_parked();
            };
        let text = |text: &str| Ok(FileContent::Text(text.into()));
        let marks = |document: &Entity<Document>, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            document.read_with(cx, |it, _| {
                let marks = it.line_changes().iter();
                let marks = marks.map(|it| (it.change, it.lines.clone()));
                marks.collect::<Vec<_>>()
            })
        };
        use LineChange::{Added, Changed, Removed};

        // Its provider has said nothing yet; then it is asked for it where it was.
        let document = open("w/src/new", cx);
        assert_eq!(asked.take(), [""; 0]);
        say(Some("head"), None, cx);
        assert_eq!(asked.take(), ["read 1 head:src/old in 1"]);
        give(1, text("one\n2\nthree\n"), cx);
        assert_eq!(marks(&document, cx), [(Changed, 1..2)]);

        // As it is typed, not saved.
        document.update(cx, |it, cx| {
            it.replace(&[(0..0, "zero\n"), (8..14, "")], cx)
        });
        assert_eq!(marks(&document, cx), [(Added, 0..1), (Changed, 2..3)]);
        document.update(cx, |it, cx| {
            let end = it.buffer().len();
            it.replace(&[(0..end, "one\nthree\n")], cx);
        });
        assert_eq!(marks(&document, cx), [(Removed, 1..1)]);

        // A commit: what was there stays marked until the new version is known.
        say(Some("head"), None, cx);
        assert_eq!(asked.take(), ["read 2 head:src/old in 1"]);
        assert_eq!(marks(&document, cx), [(Removed, 1..1)]);
        give(2, text("one\nthree\n"), cx);
        assert_eq!(marks(&document, cx), []);
        // Where the version has a name for what it holds, it is read when that is another.
        say(Some("head"), Some("abc"), cx);
        assert_eq!(asked.take(), ["read 3 head:src/old in 1"]);
        give(3, text("three\n"), cx);
        assert_eq!(marks(&document, cx), [(Added, 0..1)]);
        say(Some("head"), Some("abc"), cx);
        assert_eq!(asked.take(), [""; 0]);
        say(Some("head"), Some("def"), cx);
        // It cannot be read: nothing is marked, and nothing is said.
        give(4, Err("broken".into()), cx);
        assert_eq!(marks(&document, cx), []);
        assert_eq!(asked.take(), ["read 4 head:src/old in 1"]);
        // It is tried again when the provider says something, also if the version is the same;
        // and only once more, however much it says before it answers.
        workspace.update(cx, |it, cx| it.sync_changed_lines(cx));
        assert_eq!(asked.take(), [""; 0]);
        for _ in 0..3 {
            say(Some("head"), Some("def"), cx);
        }
        assert_eq!(asked.take(), ["read 5 head:src/old in 1"]);

        // In two tabs, of which the first is closed while the answer is awaited.
        cx.dispatch_action(crate::SplitRight);
        let first = workspace.read_with(cx, |it, _| it.open_files[0].views[0]);
        workspace.update_in(cx, |it, window, cx| it.close_view(first, window, cx));
        give(5, text("three\n"), cx);
        assert_eq!(marks(&document, cx), [(Added, 0..1)]);

        // One that is new, or ignored, is not in it; and one of no repository is not asked for.
        let new = open("w/b", cx);
        assert_eq!(asked.take(), ["read 6 head:b in 1"]);
        give(6, Ok(FileContent::Missing), cx);
        assert_eq!(marks(&new, cx), []);
        let outside = open("c", cx);
        assert_eq!(asked.take(), [""; 0]);
        assert_eq!(marks(&outside, cx), []);

        // The lines of a history are told as in the last version, which is read for it.
        let lines = |name: &str, lines: Range<usize>, answer, cx: &mut VisualTestContext| {
            let document = open(name, cx);
            let path = home.join(name);
            let found =
                workspace.update(cx, |it, cx| it.lines_in_base(&path, &document, lines, cx));
            let read = asked.take().pop().unwrap();
            let request = read.split(' ').nth(1).unwrap().parse().unwrap();
            give(request, answer, cx);
            cx.executor().block(found)
        };
        // It has `one` and `three`.
        let base = || text("zero\none\nthree\n");
        assert_eq!(lines("w/src/new", 0..1, base(), cx), Ok(Some(1..2)));
        assert_eq!(lines("w/src/new", 1..3, base(), cx), Ok(Some(2..3)));
        assert_eq!(lines("w/src/new", 2..3, base(), cx), Ok(None));
        let missing = Ok(FileContent::Missing);
        assert_eq!(lines("w/b", 0..1, missing, cx), Ok(None));
        let broken = Err("broken".into());
        assert_eq!(lines("w/b", 0..1, broken, cx), Err("broken".to_owned()));

        // The provider has no version to compare with any more.
        say(Some("head"), Some("ghi"), cx);
        assert_eq!(asked.take().len(), 2);
        give(12, text(""), cx);
        assert_eq!(marks(&document, cx).len(), 1);
        say(None, None, cx);
        assert_eq!(marks(&document, cx), []);
    }

    #[gpui::test]
    fn a_setting_turns_the_marks_off(cx: &mut TestAppContext) {
        let folder = TestFolder::new("changed-lines-off", &["w/.deck", "w/a", "s/x"]);
        let home = folder.0.canonicalize().unwrap();
        let settings = home.join("s/settings.toml");
        cx.update(|cx| {
            let mut registry = SettingsRegistry::default();
            crate::register_source_control_settings(&mut registry).unwrap();
            crate::init_settings(registry, Some(settings.clone()), cx);
        });
        let (workspace, cx) = open_workspace(cx);
        let asked = cx.update(|_, cx| deck_provider("acme", &home, cx));
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(home.join("w"), window, cx).unwrap();
            workspace.open_file(home.join("w/a"), window, cx);
        });
        wait_until(&workspace, "the repository", cx, &|_| {
            !asked.borrow().is_empty()
        });
        say(Some("head"), None, cx);
        cx.update(|_, cx| {
            let content = Ok(FileContent::Text("another".into()));
            give_file_version("acme", VersionRequest(1), content, cx);
        });
        cx.run_until_parked();
        let document = workspace.read_with(cx, |it, cx| it.active_text_file(cx).unwrap().1);
        let marks = |cx: &mut VisualTestContext| {
            // It is looked at with the rest that may have changed.
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(1));
            cx.run_until_parked();
            document.read_with(cx, |it, _| it.line_changes().len())
        };
        assert_eq!(marks(cx), 1);
        std::fs::write(&settings, "scm.changed_lines = false\n").unwrap();
        cx.executor().advance_clock(xm_settings::READ_INTERVAL);
        cx.run_until_parked();
        assert_eq!(marks(cx), 0);
    }

    #[gpui::test]
    fn what_changed_is_shown_under_the_lines_and_put_back(cx: &mut TestAppContext) {
        let folder = TestFolder::new("change-peek", &["w/.deck", "w/a", "w/b"]);
        let home = folder.0.canonicalize().unwrap();
        let old: Vec<_> = (0..200).map(|line| format!("line {line}")).collect();
        let mut new = old.clone();
        new[2] = "two".into();
        new.remove(100);
        new.push("more".into());
        std::fs::write(home.join("w/a"), new.join("\n")).unwrap();
        let (workspace, cx) = open_workspace(cx);
        cx.simulate_resize(gpui::size(px(1200.0), px(800.0)));
        let asked = cx.update(|_, cx| deck_provider("acme", &home, cx));
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_folder(home.join("w"), window, cx).unwrap();
            workspace.open_file(home.join("w/a"), window, cx);
        });
        wait_until(&workspace, "the repository", cx, &|_| {
            !asked.borrow().is_empty()
        });
        say(Some("head"), None, cx);
        cx.update(|_, cx| {
            let content = Ok(FileContent::Text(old.join("\n")));
            give_file_version("acme", VersionRequest(1), content, cx);
        });
        cx.run_until_parked();
        let editor = workspace.read_with(cx, |it, cx| it.active_editor(cx).unwrap());
        let document = editor.read_with(cx, |it, _| it.document().clone());
        // What is shown, and under which line.
        let shown = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let text = workspace.read_with(cx, |it, cx| it.peeked_change(cx));
            Some((text?, editor.read_with(cx, |it, _| it.line_with_view())?))
        };
        let cursor = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |it, _| {
                let at = it.buffer().offset_to_point(it.selection().head());
                at.unwrap().line
            })
        };
        let click = |name: &'static str, cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let at = cx.debug_bounds(name).unwrap_or_else(|| panic!("no {name}"));
            cx.simulate_click(at.center(), gpui::Modifiers::default());
        };

        // With nothing open the cursor goes from one to another, around.
        for (forward, line) in [(true, 2), (true, 100), (true, 199), (true, 2), (false, 199)] {
            match forward {
                true => cx.dispatch_action(crate::NextChange),
                false => cx.dispatch_action(crate::PreviousChange),
            }
            cx.run_until_parked();
            assert_eq!((cursor(cx), shown(cx)), (line, None));
        }
        cx.dispatch_action(crate::NextChange);

        // A click on a mark opens it, and another click takes it away.
        let first = "Change 1 of 3\nline 0\nline 1\nline 2\ntwo\nline 3\nline 4\nline 5";
        click("line-change-2", cx);
        assert_eq!(shown(cx), Some((first.into(), 2)));
        click("line-change-2", cx);
        assert_eq!(shown(cx), None);
        cx.dispatch_action(crate::ShowLineChange);
        assert_eq!(shown(cx), Some((first.into(), 2)));
        // The next one, with the button and with the key. Lines that were removed are under the
        // one before them.
        click("change-peek-next", cx);
        let (text, line) = shown(cx).unwrap();
        assert!(text.starts_with("Change 2 of 3\nline 97\nline 98\nline 99\nline 100\nline 101"));
        assert_eq!((line, cursor(cx)), (99, 100));
        cx.dispatch_action(crate::NextChange);
        let (text, line) = shown(cx).unwrap();
        assert_eq!(text, "Change 3 of 3\nline 197\nline 198\nline 199\nmore");
        assert_eq!((line, cursor(cx)), (199, 199));
        cx.dispatch_action(crate::NextChange);

        // It stays with its lines while the file is edited.
        document.update(cx, |it, cx| it.replace(&[(0..0, "zero\n")], cx));
        let (text, line) = shown(cx).unwrap();
        assert!(text.starts_with("Change 2 of 4"), "{text}");
        assert_eq!(line, 3);

        // Put back, in one step of undo.
        let before = document.read_with(cx, |it, _| it.buffer().text());
        click("change-peek-revert", cx);
        assert_eq!(shown(cx), None);
        let text = |cx: &mut VisualTestContext| document.read_with(cx, |it, _| it.buffer().text());
        assert!(text(cx).starts_with("zero\nline 0\nline 1\nline 2\nline 3\n"));
        cx.dispatch_action(xm_editor::Undo);
        assert_eq!(text(cx), before);

        // Text put over it, in one go: it is of the same lines, and the view does not move.
        let end = "zero\nline 0\n".len();
        cx.dispatch_action(crate::NextChange);
        cx.dispatch_action(crate::ShowLineChange);
        let (peeked, line) = shown(cx).unwrap();
        assert!(peeked.contains("line 100"), "{peeked}");
        let scrolled = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |it, _| it.scrolled().y)
        };
        editor.update(cx, |it, cx| it.scroll_to(gpui::point(px(0.0), px(0.0)), cx));
        assert_eq!(scrolled(cx), px(0.0));
        let many = "more\n".repeat(150);
        document.update(cx, |it, cx| it.replace(&[(end..end, &many)], cx));
        let (peeked, now) = shown(cx).unwrap();
        assert!(peeked.contains("line 100"), "{peeked}");
        assert_eq!((now, scrolled(cx)), (line + 150, px(0.0)));
        document.update(cx, |it, cx| it.replace(&[(end..end + many.len(), "")], cx));
        // In another tab the commands are about what is there.
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(home.join("w/b"), window, cx);
        });
        cx.run_until_parked();
        let before = cursor(cx);
        cx.dispatch_action(crate::NextChange);
        cx.run_until_parked();
        assert_eq!(cursor(cx), before);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(home.join("w/a"), window, cx);
        });
        cx.run_until_parked();

        // A new last version: until it is compared, what is known is of the one before.
        say(Some("head"), None, cx);
        cx.update(|_, cx| {
            let request = VersionRequest(
                asked
                    .borrow()
                    .iter()
                    .filter(|it| it.starts_with("read"))
                    .count() as u64,
            );
            give_file_version("acme", request, Ok(FileContent::Text("short".into())), cx);
        });
        let known = workspace.read_with(cx, |it, cx| it.known_changes(&document, cx).unwrap());
        assert!(
            known
                .blocks
                .iter()
                .all(|it| it.before.end <= known.old.split('\n').count())
        );
        cx.run_until_parked();
        say(Some("head"), None, cx);
        cx.update(|_, cx| {
            let request = VersionRequest(
                asked
                    .borrow()
                    .iter()
                    .filter(|it| it.starts_with("read"))
                    .count() as u64,
            );
            give_file_version("acme", request, Ok(FileContent::Text(old.join("\n"))), cx);
        });
        cx.run_until_parked();
        cx.dispatch_action(crate::ShowLineChange);

        // Escape closes it, and the keyboard is back in the text.
        cx.dispatch_action(crate::ShowLineChange);
        assert!(shown(cx).is_some());
        cx.simulate_keystrokes("escape");
        assert_eq!(shown(cx), None);
        let is_back = editor.update_in(cx, |it, window, cx| {
            gpui::Focusable::focus_handle(it, cx).is_focused(window)
        });
        assert!(is_back);
        // With nothing changed any more there is nothing to show.
        cx.dispatch_action(crate::ShowLineChange);
        document.update(cx, |it, cx| {
            let all = 0..it.buffer().len();
            it.replace(&[(all, &old.join("\n"))], cx)
        });
        assert_eq!(shown(cx), None);
    }
}
