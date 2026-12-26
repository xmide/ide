//! What a provider of source control can do to lines of a file that changed (decision-101): to
//! take a block of them into the next version, or to put it back. It is offered on each block
//! in the tab of a change, for the lines that are selected there, and in what the gutter shows
//! of a change.
//!
//! The provider is told the lines of both versions. Those of a file on disk are of what is on
//! disk: the file is saved first. Nothing is done if the lines are not those that the user
//! saw, for the file or a version being another by then.

use std::ops::Range;
use std::rc::Rc;

use gpui::{App, Context, Entity, EntityId, SharedString, Task, Window};
use xm_editor::{Document, Editor};
use xm_scm::Repository;

use crate::change_tabs::{ChangeOfFile, ChangeTab, Versions, versions};
use crate::files::in_open_window;
use crate::source_control_actions::{ActionTarget, ChosenLines, begin};
use crate::{SourceControl, Workspace};

/// Lines of the old version, and those in their place in the new one.
pub(crate) type LineBlock = [Range<usize>; 2];

/// One that can be done now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LineAction {
    pub(crate) id: SharedString,
    pub(crate) title: SharedString,
}

/// What the user wants done, and to which lines.
#[derive(Clone)]
pub(crate) struct ActOnLines {
    pub(crate) action: SharedString,
    pub(crate) blocks: Vec<LineBlock>,
    /// The text of the file on disk that the lines are of, if it is one of the two, and its
    /// version then.
    pub(crate) document: Option<(Entity<Document>, u64)>,
}

/// How a tab with a change says what the user wants.
pub(crate) type WantActOnLines = Rc<dyn Fn(ActOnLines, &mut Window, &mut App)>;

/// The lines that the selections of `editor` are on, in order and none twice, if anything is
/// selected.
pub(crate) fn selected_lines(editor: &Editor) -> Vec<Range<usize>> {
    let buffer = editor.buffer();
    let mut lines: Vec<Range<usize>> = Vec::new();
    for selected in editor.selections().iter() {
        let selected = selected.range();
        let point = |at| {
            buffer
                .offset_to_point(buffer.clip_offset(at))
                .unwrap_or_default()
        };
        let (start, end) = (point(selected.start), point(selected.end));
        if selected.is_empty() {
            continue;
        }
        // Up to the start of a line that one is not in it.
        let end = end.line + usize::from(end.column > 0 || end.line == start.line);
        match lines.last_mut() {
            Some(last) if last.end >= start.line => last.end = last.end.max(end),
            _ => lines.push(start.line..end),
        }
    }
    lines
}

/// The parts of `blocks` that are on `lines`, those of `side`, of `count` that there are.
///
/// Where both versions have as many lines, each goes with the one in its place. Where they do
/// not, the first part goes with all those of the other version, and the rest with none: it is
/// not known which is which.
pub(crate) fn chosen_blocks(
    blocks: &[LineBlock],
    side: usize,
    lines: &[Range<usize>],
    count: usize,
) -> Vec<LineBlock> {
    let mut chosen = Vec::new();
    for block in blocks {
        let (own, other) = (&block[side], &block[1 - side]);
        let mut left = other.clone();
        let from = lines.partition_point(|lines| lines.end < own.start);
        let near = lines[from..].iter();
        for lines in near.take_while(|lines| lines.start <= own.end) {
            // None here: between the lines, or after the last.
            let is_in = lines.contains(&own.start) || own.start >= count && lines.end >= count;
            let part = own.start.max(lines.start)..own.end.min(lines.end);
            let its = match own.is_empty() {
                true if is_in => other.clone(),
                false if part.is_empty() => continue,
                false if own.len() == other.len() => {
                    let from = |line: usize| line - own.start + other.start;
                    from(part.start)..from(part.end)
                }
                false => std::mem::replace(&mut left, other.end..other.end),
                true => continue,
            };
            let part = if own.is_empty() { own.clone() } else { part };
            chosen.push(match side {
                0 => [part, its],
                _ => [its, part],
            });
        }
    }
    chosen
}

impl Workspace {
    /// What can be done to the lines of a change now.
    fn line_actions_of(&self, of: &ChangeOfFile, cx: &App) -> Vec<LineAction> {
        let found = of.find(self.repositories(cx));
        found.map_or_else(Vec::new, |(repository, group, _)| {
            self.line_actions_in(repository, &group.id, cx)
        })
    }

    /// What can be done to the lines of the changes of a group now.
    pub(crate) fn line_actions_in(
        &self,
        repository: &Repository,
        group: &str,
        cx: &App,
    ) -> Vec<LineAction> {
        let group = repository.groups.iter().find(|it| it.id == group);
        let all = cx.try_global::<SourceControl>();
        let found = group.zip(all);
        found.map_or_else(Vec::new, |(group, all)| all.line_actions(repository, group))
    }

    /// Says to the tab of a change what can be done to its lines.
    pub(crate) fn offer_line_actions(&self, tab: &ChangeTab, cx: &mut Context<Self>) {
        let view = tab.view;
        let Some(diff) = self.diff_of(view, cx) else {
            return;
        };
        // While it is read again they stay, not to blink: a click does nothing then.
        let actions = match tab.has_failed() {
            true => Vec::new(),
            false => self.line_actions_of(&tab.of, cx),
        };
        let this = cx.weak_entity();
        let act: WantActOnLines = Rc::new(move |wanted, window, cx| {
            let _ = this.update(cx, |this, cx| {
                this.act_on_lines_of_tab(view, wanted, window, cx);
            });
        });
        diff.update(cx, |diff, cx| diff.offer_line_actions(actions, act, cx));
    }

    fn act_on_lines_of_tab(
        &mut self,
        view: EntityId,
        wanted: ActOnLines,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = self.change_tabs.iter().find(|tab| tab.view == view);
        if let Some(tab) = tab.filter(|tab| tab.is_as_it_says()) {
            let (of, versions) = (tab.of.clone(), tab.versions.clone());
            self.act_on_lines((of, versions), wanted, window, cx);
        }
    }

    /// What can be done to a change that the gutter of `document` marks: nothing if none of
    /// the groups compares the file on disk with the version that the marks are of.
    pub(crate) fn line_actions_of_marks(
        &self,
        document: &Entity<Document>,
        cx: &App,
    ) -> Vec<LineAction> {
        let change = self.change_of_marks(document, cx);
        change.map_or_else(Vec::new, |(of, _)| self.line_actions_of(&of, cx))
    }

    /// Has the provider do its action to these lines of a change, whose versions were
    /// `compared` when the user saw them.
    pub(crate) fn act_on_lines(
        &mut self,
        (of, compared): (ChangeOfFile, Versions),
        wanted: ActOnLines,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saving = wanted.document.as_ref().and_then(|(document, _)| {
            let is_modified = document.read(cx).is_modified();
            is_modified.then(|| self.save_text_of(&document.clone(), window, cx))
        });
        let Some(saving) = saving else {
            return self.begin_on_lines(&of, &compared, wanted, cx);
        };
        cx.spawn_in(window, async move |this, cx| {
            if saving.await {
                in_open_window(&this, cx, |this, _, cx| {
                    this.begin_on_lines(&of, &compared, wanted, cx);
                });
            }
        })
        .detach();
    }

    /// Saves the file of `document` as it is: formatted, its lines would be others.
    fn save_text_of(
        &mut self,
        document: &Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(file) = self.file_of_document(document, cx) else {
            return Task::ready(false);
        };
        let (path, format) = (file.path.clone(), file.format.unwrap_or_default());
        self.save_document(document, &path, format, window, cx)
    }

    pub(crate) fn begin_on_lines(
        &mut self,
        of: &ChangeOfFile,
        compared: &Versions,
        wanted: ActOnLines,
        cx: &mut Context<Self>,
    ) {
        let is_other = |(document, version): &(Entity<Document>, u64)| {
            let document = document.read(cx);
            document.version() != *version || document.is_modified()
        };
        if wanted.blocks.is_empty() || wanted.document.as_ref().is_some_and(is_other) {
            return;
        }
        let actions = self.line_actions_of(of, cx);
        let action = actions.into_iter().find(|it| it.id == wanted.action);
        let Some((action, (repository, group, file))) = action.zip(of.find(self.repositories(cx)))
        else {
            return;
        };
        let is_as_seen = versions(repository, group, file).as_ref() == Some(compared);
        let Some(compare) = group.compare.clone().filter(|_| is_as_seen) else {
            return;
        };
        let target = ActionTarget {
            group: of.group.clone(),
            files: vec![of.path.clone()],
            items: Vec::new(),
            lines: Some(ChosenLines {
                compare,
                blocks: wanted.blocks,
            }),
        };
        let Repository { id, owner, .. } = repository;
        let (id, owner) = (*id, owner.to_string());
        // What it does may move the lines, which are told only once it is done.
        let all = cx.try_global::<SourceControl>();
        if all.is_some_and(|all| all.is_done_to_lines(id)) {
            return;
        }
        begin(id, owner, (action.id, action.title), vec![target], None, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use xm_scm::{FileState, RepositoryId};

    use super::*;
    use crate::change_tabs::tests::{answer_with, open, press, row, say, texts};
    use crate::tests::wait_until;
    use crate::{ActionOn, ProviderAction};

    #[test]
    fn a_part_of_a_block_goes_with_the_lines_in_its_place() {
        // Two lines for two, one added, three removed, two for three, and one after the last.
        let blocks = [
            [2..4, 2..4],
            [6..6, 6..7],
            [8..11, 9..9],
            [14..16, 12..15],
            [20..21, 19..19],
        ];
        let new = |lines: &[Range<usize>]| chosen_blocks(&blocks, 1, lines, 19);
        let old = |lines: &[Range<usize>]| chosen_blocks(&blocks, 0, lines, 21);
        let one = |lines: Range<usize>| new(&[lines]);
        assert_eq!(one(0..2), [] as [LineBlock; 0]);
        assert_eq!(one(3..5), [[3..4, 3..4]]);
        assert_eq!(one(0..8), blocks[..2]);
        assert_eq!(one(9..10), blocks[2..3]);
        assert_eq!(one(8..9), [] as [LineBlock; 0]);
        assert_eq!(one(13..18), [[14..16, 13..15]]);
        assert_eq!(new(&[12..13, 14..15]), [[14..16, 12..13], [16..16, 14..15]]);
        assert_eq!(one(0..19), blocks);
        assert_eq!(old(&[3..4, 9..10]), [[3..4, 3..4], [9..10, 9..9]]);
        assert_eq!(new(&[]), [] as [LineBlock; 0]);
    }

    fn action(id: &str, groups: &[&str], when_offered: bool) -> ProviderAction {
        ProviderAction {
            id: id.to_owned().into(),
            title: id.to_owned().into(),
            on: ActionOn::Lines,
            groups: groups.iter().map(ToString::to_string).collect(),
            button: None,
            names: Vec::new(),
            opens: false,
            when_offered,
            of_file: false,
        }
    }

    /// The provider says that its action has ended.
    fn ended(run: u64, cx: &mut VisualTestContext) {
        cx.update(|_, cx| {
            crate::finish_repository_action("acme", crate::ActionRun(run), None, cx);
        });
    }

    #[gpui::test]
    fn a_provider_is_told_the_lines_of_a_block_and_those_selected(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("line-actions", cx);
        let on_disk = || std::fs::read_to_string(folder.0.join("w/a")).unwrap();
        cx.update(|_, cx| {
            let actions = vec![
                action("take", &["changes"], false),
                action("leave", &["staged"], false),
                action("bury", &[], true),
            ];
            cx.global_mut::<SourceControl>()
                .set_actions("acme", actions);
        });
        let changed = [("a", FileState::Modified)];
        say(&[], &changed, cx);
        press(row(3), 1, cx);
        answer_with(Some(""), &["index:a"], &asked, cx);
        // What is for its group, and can be done now.
        assert!(cx.debug_bounds("diff-lines-leave-0").is_none());
        assert!(cx.debug_bounds("diff-lines-bury-0").is_none());
        press("diff-lines-take-0", 1, cx);
        assert_eq!(
            asked.take(),
            ["run 1 take in 1 changes[\"a\"] 0..1 as 0..1"]
        );
        // Once: the lines may be others when it is done.
        press("diff-lines-take-0", 1, cx);
        assert_eq!(asked.take(), [""; 0]);
        ended(1, cx);

        // What is typed is saved first, and of what is selected only that is told.
        let editor = workspace.read_with(cx, |it, cx| {
            it.active_diff(cx).unwrap().read(cx).editors[1].clone()
        });
        let document = editor.read_with(cx, |it, _| it.document().clone());
        document.update(cx, |it, cx| {
            let end = it.buffer().len();
            it.replace(&[(0..end, "one\ntwo\nthree\n")], cx);
        });
        cx.run_until_parked();
        let select = |range: Range<usize>, cx: &mut VisualTestContext| {
            editor.update(cx, |it, cx| {
                let selection = xm_text::Selection::new(range.start, range.end);
                it.set_selections(selection.into(), cx);
            });
            cx.run_until_parked();
        };
        // Of a block that the cursor is not in, with the pointer on it.
        document.update(cx, |it, cx| it.replace(&[(0..0, "index:a\n\n")], cx));
        cx.run_until_parked();
        select(0..0, cx);
        let place = cx.debug_bounds("diff-block-0").unwrap();
        cx.simulate_mouse_move(place.center(), None, gpui::Modifiers::default());
        press("diff-lines-take-0", 1, cx);
        wait_until(&workspace, "the action", cx, &|_| {
            !asked.borrow().is_empty()
        });
        let told = "run 2 take in 1 changes[\"a\"] 1..1 as 1..5";
        assert_eq!(asked.take(), [told]);
        ended(2, cx);
        document.update(cx, |it, cx| it.replace(&[(0..9, "")], cx));
        cx.run_until_parked();
        select(5..8, cx);
        press("diff-lines-take-selected", 1, cx);
        wait_until(&workspace, "the action", cx, &|_| {
            !asked.borrow().is_empty()
        });
        assert_eq!(
            asked.take(),
            ["run 3 take in 1 changes[\"a\"] 0..1 as 1..2"]
        );
        ended(3, cx);
        assert_eq!(on_disk(), "one\ntwo\nthree\n");
        assert!(document.read_with(cx, |it, _| !it.is_modified()));

        // The provider has done it, and says so: what differs is another thing now.
        say(&[], &changed, cx);
        let block = workspace.read_with(cx, |it, cx| it.active_diff(cx).unwrap());
        // Until it is known what the version holds nothing is done.
        press("diff-lines-take-selected", 1, cx);
        let read = asked.take();
        assert_eq!(read.len(), 1, "{read:?}");
        let request = read[0].split(' ').nth(1).unwrap().parse().unwrap();
        let text = crate::FileContent::Text("two\n".into());
        cx.update(|_, cx| {
            crate::give_file_version("acme", crate::VersionRequest(request), Ok(text), cx);
        });
        assert_eq!(texts(&workspace, cx), ["two\n", "one\ntwo\nthree\n"]);
        let blocks = block.read_with(cx, |it, _| it.blocks.clone());
        assert_eq!(blocks, [[0..0, 0..1], [1..1, 2..3]]);
        select(0..13, cx);
        press("diff-lines-take-selected", 1, cx);
        let told = "run 4 take in 1 changes[\"a\"] 0..0 as 0..1 1..1 as 2..3";
        assert_eq!(asked.take(), [told]);
        ended(4, cx);

        // The version is another and cannot be read: the lines are of the one before.
        say(&[], &changed, cx);
        answer_with(None, &["index:a"], &asked, cx);
        press("diff-lines-take-selected", 1, cx);
        assert_eq!(asked.take(), [""; 0]);
    }

    #[gpui::test]
    fn a_file_that_is_in_one_version_only_is_told_to_its_end(cx: &mut TestAppContext) {
        let (_folder, workspace, asked, cx) = open("line-actions-new", cx);
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>();
            all.set_actions("acme", vec![action("leave", &["staged"], false)]);
        });
        say(&[("a", FileState::Added)], &[], cx);
        press(row(2), 1, cx);
        // With a line break at the end the last line is one with nothing in it.
        let texts_told = [("one\ntwo", "0..1 as 0..2"), ("one\ntwo\n", "0..0 as 0..2")];
        for (run, (text, told)) in (1..).zip(texts_told) {
            cx.run_until_parked();
            for line in asked.take() {
                let request = line.split(' ').nth(1).unwrap().parse().unwrap();
                let content = match line.contains("head:") {
                    true => crate::FileContent::Missing,
                    false => crate::FileContent::Text(text.into()),
                };
                cx.update(|_, cx| {
                    let request = crate::VersionRequest(request);
                    crate::give_file_version("acme", request, Ok(content), cx);
                });
            }
            assert_eq!(texts(&workspace, cx), ["", text]);
            press("diff-lines-leave-0", 1, cx);
            let told = format!("run {run} leave in 1 staged[\"a\"] {told}");
            assert_eq!(asked.take(), [told]);
            ended(run, cx);
            say(&[("a", FileState::Added)], &[], cx);
        }
    }

    #[gpui::test]
    fn what_the_gutter_shows_of_a_change_has_them_too(cx: &mut TestAppContext) {
        let (folder, workspace, asked, cx) = open("line-actions-peek", cx);
        cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>();
            all.set_actions("acme", vec![action("take", &["changes"], false)]);
        });
        say(&[], &[("a", FileState::Modified)], cx);
        let groups = cx.update(|_, cx| {
            let all = cx.global_mut::<SourceControl>().repositories_mut();
            let its = all.get(RepositoryId(1)).unwrap();
            let (mut info, groups) = (its.info.clone().unwrap(), its.groups.clone());
            info.base = Some(xm_scm::FileVersion {
                id: "index".into(),
                title: "Index".into(),
                stamp: None,
            });
            assert!(all.set_info("acme", RepositoryId(1), info));
            groups
        });
        cx.run_until_parked();
        let change = |groups: &[xm_scm::ChangeGroup], cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let all = cx.global_mut::<SourceControl>().repositories_mut();
                assert!(all.set_changes("acme", RepositoryId(1), groups.to_vec()));
            });
            answer_with(Some(""), &["index:a"], &asked, cx);
        };
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.open_file(folder.0.canonicalize().unwrap().join("w/a"), window, cx);
        });
        answer_with(Some(""), &["index:a"], &asked, cx);
        // The provider does not say yet that the file changed; then it does.
        change(&[], cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.show_change_at_cursor(window, cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("change-peek-revert").is_some());
        assert!(cx.debug_bounds("change-peek-act-take").is_none());
        change(&groups, cx);
        press("change-peek-act-take", 1, cx);
        assert_eq!(
            asked.take(),
            ["run 1 take in 1 changes[\"a\"] 0..1 as 0..1"]
        );
    }
}
