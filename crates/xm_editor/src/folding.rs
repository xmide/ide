//! Folding in the editor: the folds it has, the commands that make and remove them, and
//! keeping the cursor out of the lines they hide. What a fold is, is in `fold.rs`.
//!
//! The folds are of one editor, as its cursors are, and follow the edits made in any
//! editor of the document. A hidden line has no row (`wrap.rs`), so it is not drawn,
//! scrolled to, nor found under the mouse, and going up and down passes over it.
//!
//! No cursor is ever in a hidden line. Moving left or right into one goes on to the other
//! side of the fold. Anything else that puts a cursor there (a jump, a search result, an
//! undo) unfolds what hides it: [`Editor::reveal_cursors`], before every draw.

use std::collections::HashSet;
use std::ops::RangeInclusive;

use gpui::{Context, Div, MouseButton, MouseDownEvent, Stateful, Window, div, prelude::*, px};
use xm_icons::{Icon, icon};
use xm_text::{Buffer, Movement, Point, Selection, Selections};

use crate::Editor;
use crate::document::Change;
use crate::fold::{Block, blocks_by_indentation};

/// The width of what the gutter has between the line numbers and the text: the chevrons
/// that fold.
pub(crate) const FOLD_COLUMN: gpui::Pixels = px(14.0);

impl Editor {
    /// The first line of every fold, in order.
    pub fn folded_lines(&self) -> Vec<usize> {
        // A fold inside another is not seen until that one is unfolded.
        let seen =
            |line: &usize| self.folds.fold_at(*line).is_some() && !self.folds.is_hidden(*line);
        (0..self.buffer.line_count()).filter(seen).collect()
    }

    /// The blocks of the text that can be folded: those it was given, or else those its
    /// indentation tells.
    pub(crate) fn blocks(&self) -> Vec<Block> {
        // Given for a text that has changed since, some may be of lines it has no more.
        let lines = self.buffer.line_count();
        match &self.given_blocks {
            Some(blocks) => blocks
                .iter()
                .copied()
                .filter(|block| block.last < lines)
                .collect(),
            None => blocks_by_indentation(&self.buffer, self.options.tab_size),
        }
    }

    /// See [`Self::set_fold_blocks`].
    pub fn fold_blocks(&self) -> Option<Vec<RangeInclusive<usize>>> {
        let lines = |block: &Block| block.first..=block.last;
        Some(self.given_blocks.as_ref()?.iter().map(lines).collect())
    }

    /// The blocks of the text that can be folded, as the lines of each: in the order of
    /// their first line, which no two share. From whoever knows the text better than its
    /// indentation tells, and again when the text changes; `None` for those of indentation.
    /// What is folded stays so.
    pub fn set_fold_blocks(
        &mut self,
        blocks: Option<Vec<RangeInclusive<usize>>>,
        cx: &mut Context<Self>,
    ) {
        let block = |lines: RangeInclusive<usize>| Block {
            first: *lines.start(),
            last: *lines.end(),
        };
        let blocks = blocks.map(|blocks| blocks.into_iter().map(block).collect());
        if blocks != self.given_blocks {
            self.given_blocks = blocks;
            cx.notify();
        }
    }

    /// Folds the innermost block each cursor is in that is not folded yet.
    pub fn fold(&mut self, cx: &mut Context<Self>) {
        let blocks = self.blocks();
        let mut changed = false;
        for selection in self.selections.clone().iter() {
            let line = self.line_of(selection.head());
            let around = |block: &&Block| block.first <= line && line <= block.last;
            let open = blocks.iter().rev().filter(around);
            let open = open
                .copied()
                .find(|block| self.folds.fold_at(block.first).is_none());
            changed |= open.is_some_and(|block| self.folds.fold(block));
        }
        if changed {
            self.folds_changed(cx);
        }
    }

    /// Unfolds the fold that begins at the line of each cursor.
    pub fn unfold(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        for selection in self.selections.clone().iter() {
            changed |= self.folds.unfold(self.line_of(selection.head()));
        }
        if changed {
            self.folds_changed(cx);
        }
    }

    /// Folds every block of the text, those inside others too.
    pub fn fold_all(&mut self, cx: &mut Context<Self>) {
        let folded: Vec<bool> = self
            .blocks()
            .into_iter()
            .map(|it| self.folds.fold(it))
            .collect();
        if folded.contains(&true) {
            self.folds_changed(cx);
        }
    }

    pub fn unfold_all(&mut self, cx: &mut Context<Self>) {
        if self.folds.unfold_all() {
            self.folds_changed(cx);
        }
    }

    /// Folds the block that begins at `line`, or unfolds it if it is folded.
    pub fn toggle_fold(&mut self, line: usize, cx: &mut Context<Self>) {
        let changed = match self.folds.fold_at(line) {
            Some(_) => self.folds.unfold(line),
            None => {
                let block = self.blocks().into_iter().find(|block| block.first == line);
                block.is_some_and(|block| self.folds.fold(block))
            }
        };
        if changed {
            self.folds_changed(cx);
        }
    }

    /// The pointer is over the gutter, or left it: over it, every line that can be folded
    /// shows it.
    pub(crate) fn set_gutter_pointed(&mut self, pointed: bool, cx: &mut Context<Self>) {
        if pointed != self.gutter_pointed {
            self.gutter_pointed = pointed;
            cx.notify();
        }
    }

    /// The lines that show in the gutter that they can be folded: none unless the pointer
    /// is over it.
    pub(crate) fn foldable_lines(&self) -> HashSet<usize> {
        match self.gutter_pointed {
            true => self.blocks().into_iter().map(|block| block.first).collect(),
            false => HashSet::new(),
        }
    }

    /// Whether `line` has a chevron in the gutter, `foldable` being the lines that show
    /// that they can be folded, and if so whether it is that of a folded line.
    pub(crate) fn chevron_of(&self, line: usize, foldable: &HashSet<usize>) -> Option<bool> {
        let folded = self.folds.fold_at(line).is_some();
        (folded || foldable.contains(&line)).then_some(folded)
    }

    /// What the gutter has after the number of `line`, as wide as [`FOLD_COLUMN`]: if the
    /// line is folded, a chevron to the right that unfolds it; if it is one of `foldable`,
    /// one that points down and folds it; or else the marker a feature has there, if any.
    pub(crate) fn fold_chevron(
        &self,
        line: usize,
        foldable: &HashSet<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let cell = div().id(("fold", line)).flex_none().w(FOLD_COLUMN);
        let Some(folded) = self.chevron_of(line, foldable) else {
            let marker = self.fold_column_marker(line, cx);
            return cell.h_full().flex().items_center().children(marker);
        };
        let colors = xm_theme::colors(cx);
        let (shape, color) = match folded {
            true => (Icon::ChevronRight, colors.text),
            false => (Icon::ChevronDown, colors.text_muted),
        };
        let pressed =
            move |editor: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                editor.toggle_fold(line, cx);
            };
        cell.debug_selector(|| format!("fold-chevron-{line}"))
            .h_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .child(icon(shape, px(12.0), color))
            .on_mouse_down(MouseButton::Left, cx.listener(pressed))
    }

    /// The folds are others: the rows are made again, and a cursor in a line that is hidden
    /// now goes to the end of the line its fold shows.
    fn folds_changed(&mut self, cx: &mut Context<Self>) {
        let selections = self.selections_out_of_hidden(cx);
        self.set_selection(selections, cx);
    }

    /// The hidden lines are others: makes the rows again, and says where the cursors go so
    /// that none is in one.
    pub(crate) fn selections_out_of_hidden(&mut self, cx: &mut Context<Self>) -> Selections {
        self.folds_text = self.buffer.clone();
        self.remake_rows();
        cx.notify();
        let out = |offset: usize| self.out_of_hidden(offset, false);
        let out = |it: Selection| match (out(it.anchor()), out(it.head())) {
            ends if ends == (it.anchor(), it.head()) => it,
            (anchor, head) => Selection::new(anchor, head),
        };
        self.selections.map(out)
    }

    /// Where a cursor that would be at `offset` is instead, if that is in a hidden line:
    /// going `forward`, at the start of the line after what is hidden, or else at the end
    /// of the line before it, which is the first of its fold. There too if what is hidden
    /// is the end of the text; and if it is the start, always after it.
    pub(crate) fn out_of_hidden(&self, offset: usize, forward: bool) -> usize {
        let line = self.line_of(offset);
        let hidden = self.folds.hidden();
        let Some(lines) = hidden.iter().find(|lines| lines.contains(&line)) else {
            return offset;
        };
        let start = |line| self.buffer.point_to_offset(Point::new(line, 0)).ok();
        let is_first = lines.start == 0;
        let after = start(lines.end).filter(|_| forward || is_first);
        let before = start(lines.start).map(|next| self.buffer.prev_offset(next));
        after.or(before).unwrap_or(offset)
    }

    /// `selections` are where `movement` took the cursors: those it took into a hidden
    /// line go on to the other side of the fold.
    pub(crate) fn over_folds(&self, selections: Selections, movement: Movement) -> Selections {
        if self.folds.is_empty() {
            return selections;
        }
        use Movement::{BufferStart, Left, LineStart, Up, WordLeft};
        let forward = !matches!(movement, Left | WordLeft | LineStart | BufferStart | Up);
        selections.map(|selection| {
            let head = self.out_of_hidden(selection.head(), forward);
            match (head == selection.head(), selection.is_empty()) {
                (true, _) => selection,
                (false, true) => Selection::cursor(head),
                (false, false) => Selection::new(selection.anchor(), head),
            }
        })
    }

    /// Unfolds whatever hides an end of a selection. Whether anything did.
    pub(crate) fn reveal_cursors(&mut self) -> bool {
        if self.folds.is_empty() {
            return false;
        }
        let mut revealed = false;
        for selection in self.selections.clone().iter() {
            for end in [selection.anchor(), selection.head()] {
                revealed |= self.folds.reveal(self.line_of(end));
            }
        }
        if revealed {
            self.remake_rows();
        }
        revealed
    }

    /// The text of the document is `new` now: the folds go where their lines went. With
    /// the `changes` that made it, or else, after an undo or a redo, taking what is not at
    /// its start nor at its end for one change.
    pub(crate) fn follow_folds(&mut self, changes: Option<&[Change]>, new: &Buffer) {
        if self.folds.is_empty() {
            return;
        }
        let old = std::mem::replace(&mut self.folds_text, new.clone());
        match changes {
            Some(changes) => self.folds.follow(&old, changes, new),
            None => self
                .folds
                .follow(&old, &[change_between(&old.text(), &new.text())], new),
        }
        self.remake_rows();
    }
}

/// The one replacement that turns `old` into `new`: of what is between the start they
/// share and the end they share.
fn change_between(old: &str, new: &str) -> Change {
    let same = |(a, b): (u8, u8)| a == b;
    let shared = |a: &str, b: &str| a.bytes().zip(b.bytes()).take_while(|it| same(*it)).count();
    let start = old.floor_char_boundary(shared(old, new));
    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let ends = old_rest.bytes().rev().zip(new_rest.bytes().rev());
    let end = ends.take_while(|it| same(*it)).count();
    let end = old_rest.len() - old_rest.ceil_char_boundary(old_rest.len() - end);
    Change {
        range: start..old.len() - end,
        new_len: new_rest.len() - end,
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::{at, click_in_the_editor, open_editor};

    // Blocks by indentation: lines 0 to 3, inside it 1 to 2, and 5 to 6.
    const TEXT: &str = "fn a() {\n    if b {\n        c\n    }\n}\nfn d() {\n    e\n}\nend";

    /// The offset of the start of `line` of the text.
    fn start(line: usize) -> usize {
        TEXT.split_inclusive('\n').take(line).map(str::len).sum()
    }

    fn folding(cx: &mut TestAppContext) -> (Entity<Editor>, &mut VisualTestContext) {
        let (editor, cx) = open_editor(TEXT, cx);
        click_in_the_editor(cx);
        (editor, cx)
    }

    fn go(offset: usize, editor: &Entity<Editor>, cx: &mut VisualTestContext) {
        editor.update(cx, |editor, cx| {
            editor.jump_to(Selection::cursor(offset), cx)
        });
        cx.run_until_parked();
    }

    /// Presses `keys`: the first line of each fold seen, and the selection.
    fn after(
        keys: &str,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> (Vec<usize>, (usize, usize)) {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        editor.read_with(cx, |editor, _| {
            let selection = editor.selection();
            (
                editor.folded_lines(),
                (selection.anchor(), selection.head()),
            )
        })
    }

    fn drawn(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<String> {
        editor.read_with(cx, |editor, _| editor.drawn_rows.borrow().clone())
    }

    #[gpui::test]
    fn blocks_are_folded_and_unfolded_at_the_cursor_and_all_at_once(cx: &mut TestAppContext) {
        let (editor, cx) = folding(cx);
        // In the inner block: that one is folded, and the cursor leaves the hidden line
        // for the end of the one that is shown.
        go(start(2) + 8, &editor, cx);
        let end_of = |line: usize| start(line + 1) - 1;
        assert_eq!(
            after("cmd-alt-[", &editor, cx),
            (vec![1], (end_of(1), end_of(1)))
        );
        let rows = drawn(&editor, cx);
        assert_eq!(rows[..4], ["fn a() {", "    if b {", "    }", "}"]);
        assert!(cx.debug_bounds("fold-mark-1").is_some());
        assert!(cx.debug_bounds("fold-mark-0").is_none());
        // Again: the block around it.
        assert_eq!(
            after("cmd-alt-[", &editor, cx),
            (vec![0], (end_of(0), end_of(0)))
        );
        assert_eq!(drawn(&editor, cx)[..3], ["fn a() {", "}", "fn d() {"]);
        // Unfolded, what is folded inside it still is.
        assert_eq!(after("cmd-alt-]", &editor, cx).0, [1]);
        assert_eq!(
            after("cmd-alt-]", &editor, cx).0,
            [1],
            "no fold begins at this line"
        );

        assert_eq!(after("cmd-k cmd-0", &editor, cx).0, [0, 5]);
        assert_eq!(
            drawn(&editor, cx),
            ["fn a() {", "}", "fn d() {", "}", "end"]
        );
        // As many rows as lines are seen: the last can be scrolled to the top and no more.
        let rows = editor.read_with(cx, |editor, _| editor.rows.row_count());
        assert_eq!(rows, 5);
        assert!(after("cmd-k cmd-j", &editor, cx).0.is_empty());
        assert_eq!(drawn(&editor, cx).len(), 9);
    }

    #[gpui::test]
    fn the_cursor_goes_over_a_fold_and_never_into_it(cx: &mut TestAppContext) {
        let (editor, cx) = folding(cx);
        go(2, &editor, cx);
        let end = start(1) - 1;
        let folded = vec![0, 5];
        assert_eq!(after("cmd-k cmd-0", &editor, cx), (folded.clone(), (2, 2)));
        // Down is the line below the fold, at the same cell if it has it.
        let below = start(4) + 1;
        assert_eq!(after("down", &editor, cx), (folded.clone(), (below, below)));
        assert_eq!(after("up", &editor, cx), (folded.clone(), (2, 2)));
        // Right at the end of the folded line is the start of what comes after the fold.
        assert_eq!(
            after("end right", &editor, cx),
            (folded.clone(), (start(4), start(4)))
        );
        assert_eq!(after("left", &editor, cx), (folded.clone(), (end, end)));
        // Selecting over it selects what it hides, and unfolds nothing.
        assert_eq!(
            after("shift-right", &editor, cx),
            (folded.clone(), (end, start(4)))
        );
        assert_eq!(after("left shift-down", &editor, cx).1, (end, start(4) + 1));
        // A click on the second row is in the line that is drawn there.
        let position = at(1, 0.2, &editor, cx);
        cx.simulate_click(position, Modifiers::default());
        assert_eq!(
            after("", &editor, cx),
            (folded.clone(), (start(4), start(4)))
        );
        // The end of the text is not hidden here, and is gone to.
        assert_eq!(after("cmd-down", &editor, cx).1, (TEXT.len(), TEXT.len()));
    }

    /// The middle of the chevron in the gutter of each of these lines that has one.
    fn chevrons(cx: &mut VisualTestContext) -> Vec<(usize, gpui::Point<gpui::Pixels>)> {
        const NAMES: [&str; 3] = ["fold-chevron-0", "fold-chevron-1", "fold-chevron-5"];
        let lines = [0, 1, 5].into_iter().zip(NAMES);
        let shown = lines.filter_map(|(line, name)| Some((line, cx.debug_bounds(name)?.center())));
        shown.collect()
    }

    /// The lines with a chevron in the gutter, and whether it is that of a folded line.
    /// Not by what is drawn: GPUI keeps the bounds of what was drawn once.
    fn chevron_lines(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<(usize, bool)> {
        cx.run_until_parked();
        editor.read_with(cx, |editor, _| {
            let foldable = editor.foldable_lines();
            let chevron = |line| Some((line, editor.chevron_of(line, &foldable)?));
            (0..9).filter_map(chevron).collect()
        })
    }

    #[gpui::test]
    fn blocks_are_folded_and_unfolded_with_a_click_in_the_gutter(cx: &mut TestAppContext) {
        let (editor, cx) = folding(cx);
        assert!(chevrons(cx).is_empty(), "the pointer is in the text");
        // Over the gutter, on any line: the lines that begin a block show it.
        let width = editor.read_with(cx, |editor, _| editor.gutter_width);
        let in_gutter = at(8, 0.0, &editor, cx) - gpui::point(width / 2.0, px(0.0));
        cx.simulate_mouse_move(in_gutter, None, Modifiers::default());
        assert_eq!(
            chevron_lines(&editor, cx),
            [(0, false), (1, false), (5, false)]
        );
        assert_eq!(chevrons(cx).len(), 3);
        // A click on one folds its block. The cursor was not in it and stays.
        let chevron = chevrons(cx)[2].1;
        let cursor = editor.read_with(cx, |editor, _| editor.selection());
        cx.simulate_click(chevron, Modifiers::default());
        assert_eq!(
            after("", &editor, cx),
            (vec![5], (cursor.anchor(), cursor.head()))
        );
        assert_eq!(drawn(&editor, cx)[5..], ["fn d() {", "}", "end"]);
        // Folded, the line shows it without the pointer, and no other does.
        let in_text = at(7, 3.0, &editor, cx);
        cx.simulate_mouse_move(in_text, None, Modifiers::default());
        assert_eq!(chevron_lines(&editor, cx), [(5, true)]);
        // A click there unfolds it, the pointer being over the gutter again.
        cx.simulate_mouse_move(chevron, None, Modifiers::default());
        cx.simulate_click(chevron, Modifiers::default());
        assert!(after("", &editor, cx).0.is_empty());
        assert_eq!(
            chevron_lines(&editor, cx),
            [(0, false), (1, false), (5, false)]
        );
        // The outer block, over one folded inside it.
        for line in [1, 0] {
            let chevron = chevrons(cx)[line].1;
            cx.simulate_click(chevron, Modifiers::default());
            cx.run_until_parked();
        }
        assert_eq!(after("", &editor, cx).0, [0]);
        assert_eq!(drawn(&editor, cx)[..2], ["fn a() {", "}"]);
    }

    #[gpui::test]
    fn blocks_given_to_the_editor_are_folded_in_place_of_those_of_indentation(
        cx: &mut TestAppContext,
    ) {
        let (editor, cx) = folding(cx);
        // As a syntax tree tells them: the closing lines stay, and a block of the last two
        // lines that indentation does not see. One is of lines the text does not have.
        let given = vec![0..=3, 1..=2, 5..=6, 7..=8, 9..=12];
        editor.update(cx, |editor, cx| {
            editor.set_fold_blocks(Some(given.clone()), cx)
        });
        assert_eq!(
            editor.read_with(cx, |editor, _| editor.fold_blocks()),
            Some(given)
        );
        go(TEXT.len(), &editor, cx);
        let end = start(8) - 1;
        assert_eq!(after("cmd-alt-[", &editor, cx), (vec![7], (end, end)));
        assert_eq!(after("cmd-k cmd-0", &editor, cx).0, [0, 5, 7]);
        assert_eq!(drawn(&editor, cx), ["fn a() {", "}", "fn d() {", "}"]);
        // Without them, by indentation again; what is folded stays so.
        editor.update(cx, |editor, cx| editor.set_fold_blocks(None, cx));
        assert_eq!(after("cmd-k cmd-j", &editor, cx).0, Vec::<usize>::new());
        assert_eq!(after("cmd-alt-[", &editor, cx).0, Vec::<usize>::new());
    }

    #[gpui::test]
    fn going_to_a_hidden_place_unfolds_it(cx: &mut TestAppContext) {
        let (editor, cx) = folding(cx);
        assert_eq!(after("cmd-k cmd-0", &editor, cx).0, [0, 5]);
        // Where a search result or Go to Line would put the cursor: both folds around the
        // line are unfolded, and the other stays.
        go(start(2) + 8, &editor, cx);
        assert_eq!(
            after("", &editor, cx),
            (vec![5], (start(2) + 8, start(2) + 8))
        );
        assert_eq!(
            drawn(&editor, cx)[..3],
            ["fn a() {", "    if b {", "        c"]
        );
    }

    #[gpui::test]
    fn folds_follow_the_edits_made_in_any_editor(cx: &mut TestAppContext) {
        let (editor, cx) = folding(cx);
        go(TEXT.len(), &editor, cx);
        assert_eq!(after("cmd-k cmd-0", &editor, cx).0, [0, 5]);
        // By another editor, or anything that changes the document.
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| document.replace(&[(0..0, "x\ny\n")], cx));
        assert_eq!(after("", &editor, cx).0, [2, 7]);
        assert_eq!(drawn(&editor, cx)[..4], ["x", "y", "fn a() {", "}"]);
        // By this one, at its cursor.
        cx.simulate_input("!");
        assert_eq!(after("enter", &editor, cx).0, [2, 7]);
        // Taken back, which is not told change by change.
        assert_eq!(after("cmd-z cmd-z cmd-z", &editor, cx).0, [0, 5]);
        assert_eq!(
            drawn(&editor, cx),
            ["fn a() {", "}", "fn d() {", "}", "end"]
        );
        // A fold whose hidden lines are deleted is no more.
        document.update(cx, |document, cx| {
            document.replace(&[(start(6)..start(7), "")], cx)
        });
        assert_eq!(after("", &editor, cx).0, [0]);
    }

    #[test]
    fn two_texts_differ_by_what_is_between_their_shared_ends() {
        let change = |old, new| {
            let Change { range, new_len } = change_between(old, new);
            (range, new_len)
        };
        assert_eq!(change("abc", "abc"), (3..3, 0));
        assert_eq!(change("a\nb\nc", "a\nc"), (2..4, 0));
        assert_eq!(change("a\nc", "a\nb\nc"), (2..2, 2));
        assert_eq!(change("one two", "one 2 two"), (4..4, 2));
        assert_eq!(change("", "x"), (0..0, 1));
        // Never inside a character: `é` and `è` share their first byte.
        assert_eq!(change("aé", "aè"), (1..3, 2));
    }
}
