//! Folding: which lines begin a block that can be folded, and the folds a text has. Pure
//! functions, no GPUI.
//!
//! A *block* is a line and the lines after it that belong to it. Folded, its first line
//! stays and the others are hidden. Here blocks are told by indentation, which every text
//! has: a line and the lines after it that are indented deeper.
//!
//! Folds can be inside one another: unfolding the outer one shows the inner still folded.

use std::ops::Range;

use xm_text::Buffer;

use crate::document::Change;
use crate::markers::line_after;

/// A block of lines: its first, which is seen when it is folded, and its last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    pub first: usize,
    pub last: usize,
}

/// The blocks of `buffer` as its indentation tells them, in the order of their first line:
/// a line followed by lines indented deeper, up to the last of them. Blank lines are in
/// the block they are inside of, and not at its end.
pub(crate) fn blocks_by_indentation(buffer: &Buffer, tab_size: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    // The lines that may still have lines of theirs below: each deeper than the one before.
    let mut open: Vec<(usize, usize)> = Vec::new();
    // The last line that was not blank.
    let mut before = 0;
    let lines = (0..buffer.line_count()).map(|line| (line, indentation(buffer, line, tab_size)));
    // After the last line, one that closes every block.
    for (line, indent) in lines.chain([(usize::MAX, Some(0))]) {
        let Some(indent) = indent else {
            continue;
        };
        while let Some((_, first)) = open.pop_if(|(of_first, _)| *of_first >= indent) {
            if before > first {
                blocks.push(Block {
                    first,
                    last: before,
                });
            }
        }
        open.push((indent, line));
        before = line;
    }
    blocks.sort_by_key(|block| block.first);
    blocks
}

/// How many cells the white space `line` begins with takes: `None` for a line of nothing
/// else, which has no indentation of its own.
fn indentation(buffer: &Buffer, line: usize, tab_size: usize) -> Option<usize> {
    let text = buffer.line_text(line).ok()?;
    let mut cells = 0;
    for character in text.chars() {
        match character {
            '\t' if tab_size > 0 => cells += tab_size - cells % tab_size,
            ' ' | '\t' => cells += 1,
            _ => return Some(cells),
        }
    }
    None
}

/// The folds of a text: the blocks that are folded, and the lines that are cut out.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Folds {
    /// In the order of their first line, which no two share.
    folded: Vec<Block>,
    /// Lines that are hidden by whoever compares the text with another, and belong to no
    /// block: a row in their place says how many there are. In order, none empty and none
    /// touching another.
    cuts: Vec<Range<usize>>,
}

/// How many lines around one that is to be seen are taken out of a cut with it.
const AROUND: usize = 3;

impl Folds {
    pub(crate) fn is_empty(&self) -> bool {
        self.folded.is_empty() && self.cuts.is_empty()
    }

    pub(crate) fn cuts(&self) -> &[Range<usize>] {
        &self.cuts
    }

    /// Cuts these lines out, in place of the last. Whether that changed anything.
    pub(crate) fn set_cuts(&mut self, cuts: Vec<Range<usize>>) -> bool {
        let is_new = self.cuts != cuts;
        self.cuts = cuts;
        is_new
    }

    /// For each cut, the line that its row is before: the first after it that is not
    /// hidden, of as many as `lines`, which is that itself if there is none.
    pub(crate) fn rows_of_cuts(&self, lines: usize) -> Vec<usize> {
        let hidden = self.hidden();
        let row = |cut: &Range<usize>| {
            let around = hidden.partition_point(|it| it.end <= cut.start);
            hidden.get(around).map_or(cut.end, |it| it.end).min(lines)
        };
        self.cuts.iter().map(row).collect()
    }

    /// Folds `block`. Whether that changed anything: not if the line it begins at is the
    /// first of a fold already, or it has no line to hide.
    pub(crate) fn fold(&mut self, block: Block) -> bool {
        let at = self.folded.partition_point(|it| it.first < block.first);
        let taken = self
            .folded
            .get(at)
            .is_some_and(|it| it.first == block.first);
        if taken || block.last <= block.first {
            return false;
        }
        self.folded.insert(at, block);
        true
    }

    /// The fold that begins at `line`.
    pub(crate) fn fold_at(&self, line: usize) -> Option<Block> {
        let found = self.folded.iter().find(|block| block.first == line);
        found.copied()
    }

    /// Unfolds the fold that begins at `line`. Whether there was one.
    pub(crate) fn unfold(&mut self, line: usize) -> bool {
        let before = self.folded.len();
        self.folded.retain(|block| block.first != line);
        self.folded.len() != before
    }

    /// Unfolds everything. Whether anything was folded.
    pub(crate) fn unfold_all(&mut self) -> bool {
        !std::mem::take(&mut self.folded).is_empty()
    }

    /// Whether `line` is hidden: after the first line of a fold, up to its last.
    pub(crate) fn is_hidden(&self, line: usize) -> bool {
        let hides = |block: &Block| block.first < line && line <= block.last;
        self.folded.iter().any(hides) || self.cuts.iter().any(|cut| cut.contains(&line))
    }

    /// The lines that are hidden, as stretches in order that neither meet nor overlap.
    pub(crate) fn hidden(&self) -> Vec<Range<usize>> {
        let mut hidden: Vec<Range<usize>> = Vec::new();
        let folded = self.folded.iter();
        let folded = folded.map(|block| block.first + 1..block.last + 1);
        let mut all: Vec<_> = folded.chain(self.cuts.iter().cloned()).collect();
        all.sort_by_key(|lines| lines.start);
        for lines in all {
            match hidden.last_mut() {
                Some(last) if lines.start <= last.end => last.end = last.end.max(lines.end),
                _ => hidden.push(lines),
            }
        }
        hidden
    }

    /// Unfolds every fold that hides `line`, so that it is seen, and leaves it and some
    /// around it out of the cut it is in. Whether any did.
    pub(crate) fn reveal(&mut self, line: usize) -> bool {
        let before = self.folded.len();
        self.folded
            .retain(|block| !(block.first < line && line <= block.last));
        let cut = self.cuts.iter().position(|cut| cut.contains(&line));
        if let Some(at) = cut {
            let Range { start, end } = self.cuts[at];
            let left = [start..line.saturating_sub(AROUND), line + AROUND + 1..end];
            let left = left.into_iter().filter(|lines| lines.start < lines.end);
            self.cuts.splice(at..=at, left);
        }
        self.folded.len() != before || cut.is_some()
    }

    /// Moves every fold to where its lines went: `changes` were made one after another and
    /// turned the text `old` into `new`. A fold goes from the start of its first line to
    /// the start of the line after its last, so a line joined to that one from inside the
    /// fold does not bring it in; it is dropped when nothing is left in between to hide.
    pub(crate) fn follow(&mut self, old: &Buffer, changes: &[Change], new: &Buffer) {
        let moved = |line| line_after(line, old, changes, new);
        let folded = std::mem::take(&mut self.folded);
        for block in folded {
            let last = match block.last + 1 < old.line_count() {
                true => moved(block.last + 1).saturating_sub(1),
                // Nothing after it to go by: it ends where its last line went.
                false => moved(block.last),
            };
            // Two that came to begin at the same line: the one that was first stays.
            self.fold(Block {
                first: moved(block.first),
                last,
            });
        }
        // A line that comes to be next to a cut, before it or after, is not in it.
        let cuts = std::mem::take(&mut self.cuts).into_iter();
        let cuts = cuts.map(|cut| match cut.end < old.line_count() {
            true => moved(cut.start)..moved(cut.end - 1) + 1,
            false => moved(cut.start)..new.line_count(),
        });
        self.cuts = cuts.filter(|cut| cut.start < cut.end).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(first: usize, last: usize) -> Block {
        Block { first, last }
    }

    /// The stretches of hidden lines: the first of each, and the one after its last.
    fn hidden(folds: &Folds) -> Vec<(usize, usize)> {
        let hidden = folds.hidden().into_iter();
        hidden.map(|lines| (lines.start, lines.end)).collect()
    }

    fn blocks(text: &str) -> Vec<(usize, usize)> {
        let blocks = blocks_by_indentation(&Buffer::from(text), 4);
        blocks.iter().map(|it| (it.first, it.last)).collect()
    }

    #[test]
    fn a_line_and_the_deeper_lines_after_it_are_a_block() {
        assert_eq!(blocks(""), []);
        assert_eq!(blocks("a\nb\nc"), []);
        assert_eq!(blocks("a\n  b\n  c\nd"), [(0, 2)]);
        // Up to the end of the text.
        assert_eq!(blocks("a\n  b\n  c"), [(0, 2)]);
        // One inside another: the closing line of a block is not in it.
        let text = "fn a() {\n    if b {\n        c\n    }\n}\nfn d() {\n    e\n}";
        assert_eq!(blocks(text), [(0, 3), (1, 2), (5, 6)]);
        // A tab is as deep as its stop, whatever the spaces it is compared with.
        assert_eq!(blocks("a\n\tb\n    c\n  d\ne"), [(0, 3)]);
    }

    #[test]
    fn blank_lines_are_inside_a_block_but_not_at_its_end() {
        assert_eq!(blocks("a\n  b\n\n  c\n\n\nd"), [(0, 3)]);
        assert_eq!(blocks("a\n\n  b\n   \n"), [(0, 2)]);
        // Only blank lines after it: nothing to fold.
        assert_eq!(blocks("a\n\n  \n"), []);
    }

    #[test]
    fn folds_are_made_and_removed_and_hide_their_lines() {
        let mut folds = Folds::default();
        assert!(folds.is_empty() && hidden(&folds).is_empty());
        assert!(folds.fold(block(5, 9)));
        assert!(folds.fold(block(1, 3)));
        // Already folded there, and nothing to hide.
        assert!(!folds.fold(block(1, 8)) && !folds.fold(block(4, 4)));
        let lines: Vec<usize> = (0..12).filter(|line| folds.is_hidden(*line)).collect();
        assert_eq!(lines, [2, 3, 6, 7, 8, 9]);
        assert_eq!(hidden(&folds), [(2, 4), (6, 10)]);
        assert_eq!(
            (folds.fold_at(5), folds.fold_at(6)),
            (Some(block(5, 9)), None)
        );

        assert!(folds.unfold(1) && !folds.unfold(1) && !folds.unfold(6));
        assert_eq!(hidden(&folds), [(6, 10)]);
        assert!(folds.unfold_all() && !folds.unfold_all());
        assert!(folds.is_empty());
    }

    #[test]
    fn folds_inside_one_another_hide_what_either_does() {
        let mut folds = Folds::default();
        for (first, last) in [(6, 8), (2, 10), (10, 12), (20, 21)] {
            folds.fold(block(first, last));
        }
        // The one that begins on the last line of another goes on from it.
        assert_eq!(hidden(&folds), [(3, 13), (21, 22)]);
        // Unfolding the outer one leaves the inner folded.
        folds.unfold(2);
        assert_eq!(hidden(&folds), [(7, 9), (11, 13), (21, 22)]);

        // A line is seen once nothing hides it: its own first line does not.
        folds.fold(block(2, 10));
        assert!(!folds.reveal(2) && !folds.reveal(0));
        assert!(folds.reveal(7));
        assert_eq!(hidden(&folds), [(11, 13), (21, 22)]);
    }

    /// The folds `folded` of `old`, after the one replacement that turns it into `new`.
    fn after(old: &str, folded: &[(usize, usize)], range: Range<usize>, text: &str) -> Folds {
        let mut folds = Folds::default();
        for (first, last) in folded {
            folds.fold(block(*first, *last));
        }
        let old = Buffer::from(old);
        let mut new = old.clone();
        new.edit(range.clone(), text).unwrap();
        let change = Change {
            range,
            new_len: text.len(),
        };
        folds.follow(&old, &[change], &new);
        folds
    }

    #[test]
    fn folds_follow_edits_and_go_with_their_block() {
        // Lines of two bytes: `a`, `b`, ... each with its line break.
        let text = "a\nb\nc\nd\ne\nf\n";
        // Lines put in above move it; text typed in its first line does not.
        assert_eq!(hidden(&after(text, &[(2, 4)], 0..0, "x\ny\n")), [(5, 7)]);
        assert_eq!(hidden(&after(text, &[(2, 4)], 5..5, "xyz")), [(3, 5)]);
        // A line taken out of it makes it shorter, one put in longer.
        assert_eq!(hidden(&after(text, &[(2, 4)], 6..8, "")), [(3, 4)]);
        assert_eq!(hidden(&after(text, &[(2, 4)], 6..6, "x\n")), [(3, 6)]);
        // All of its hidden lines deleted: there is no fold left.
        assert!(after(text, &[(2, 4)], 6..10, "").is_empty());
        // Everything replaced.
        assert!(after(text, &[(0, 1), (2, 4)], 0..12, "x").is_empty());
        // The line after it joined to its last: that one is not hidden.
        assert_eq!(hidden(&after(text, &[(2, 4)], 9..10, "")), [(3, 4)]);
        // A fold that ends the text ends where its last line went.
        assert_eq!(hidden(&after("a\nb\nc", &[(1, 2)], 0..0, "x\n")), [(3, 4)]);
        // Two that come to begin at the same line are one.
        assert_eq!(hidden(&after(text, &[(1, 3), (2, 4)], 2..4, "")), [(2, 3)]);
    }
}
