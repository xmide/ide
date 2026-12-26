//! Two versions of a text as one: what an editor shows to compare them in one column. The
//! lines that differ, those of the version before and then those of the version after, with
//! a few that are the same around them, and how each is to be drawn.

use std::ops::Range;

use gpui::{Context, SharedString};
use xm_diff::{Block, WhiteSpace, compare, compare_words};
use xm_editor::{
    DecorationOwner, Document, GutterMarker, MarkerIcon, MarkerLane, MarkerLook, MarkerOwner,
    RangeDecoration, RangeStyle, TextAbove,
};
use xm_text::HighlightSpan;
use xm_theme::Color;

/// How many lines that are the same are shown on each side of those that differ.
pub(crate) const AROUND: usize = 3;

/// Behind a line that was removed or added, and behind the words that differ in it.
pub(crate) const REMOVED: Color = Color::Rgba(0xf8514926);
pub(crate) const ADDED: Color = Color::Rgba(0x2ea04326);
pub(crate) const REMOVED_WORDS: Color = Color::Rgba(0xf8514959);
pub(crate) const ADDED_WORDS: Color = Color::Rgba(0x2ea04359);

/// Whose the marks and the decorations of the text are.
const OWNER: &str = "compared";

/// A version of a text, and what its pieces are in its language.
#[derive(Clone, Debug, Default)]
pub(crate) struct Side {
    pub(crate) text: String,
    pub(crate) spans: Vec<HighlightSpan>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineKind {
    Same,
    Removed,
    Added,
}

/// Two versions as one text.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct ComparedText {
    pub(crate) text: String,
    pub(crate) kinds: Vec<LineKind>,
    /// The number of each line in the version before and in the one after.
    pub(crate) numbers: Vec<(Option<usize>, Option<usize>)>,
    /// The words that differ, in the text, and whether they were added.
    pub(crate) words: Vec<(Range<usize>, bool)>,
    /// The lines that have some left out before them, and how many.
    pub(crate) left_out: Vec<(usize, usize)>,
    /// How many are left out at the end.
    pub(crate) left_out_after: usize,
    pub(crate) spans: Vec<HighlightSpan>,
}

/// A text, by its lines.
pub(crate) struct Lines<'a> {
    text: &'a str,
    spans: &'a [HighlightSpan],
    /// Where each starts, and one past the end of the text.
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(text: &'a str, spans: &'a [HighlightSpan]) -> Self {
        let breaks = text.match_indices('\n').map(|(at, _)| at + 1);
        let starts = std::iter::once(0).chain(breaks);
        let starts = starts.chain([text.len() + 1]).collect();
        Self {
            text,
            spans,
            starts,
        }
    }

    pub(crate) fn count(&self) -> usize {
        self.starts.len() - 1
    }

    /// Where a line is in its text, without its line break.
    fn range(&self, line: usize) -> Range<usize> {
        self.starts[line]..self.starts[line + 1] - 1
    }

    /// Where a line starts, or the end of the text and one more for the one after the last.
    pub(crate) fn start(&self, line: usize) -> usize {
        self.starts[line]
    }

    /// Where the lines are, without the last line break.
    pub(crate) fn ranges(&self, lines: &Range<usize>) -> Range<usize> {
        match lines.is_empty() {
            true => 0..0,
            false => self.starts[lines.start]..self.starts[lines.end] - 1,
        }
    }
}

impl ComparedText {
    /// The two versions, whose line breaks are all `\n`. With no difference there is no text.
    pub(crate) fn new(before: &Side, after: &Side) -> Self {
        let blocks = compare(&before.text, &after.text, WhiteSpace::Counts);
        let (old, new) = (
            Lines::new(&before.text, &before.spans),
            Lines::new(&after.text, &after.spans),
        );
        let mut this = Self::default();
        // The next line that was not shown, on each side: between blocks they are the same.
        let (mut old_at, mut new_at) = (0, 0);
        for (index, block) in blocks.iter().enumerate() {
            let same = block.before.start - old_at;
            // After the block before this one, and before this.
            let (after_last, before_this) = match index {
                0 => (0, same.min(AROUND)),
                _ if same <= 2 * AROUND => (same, 0),
                _ => (AROUND, AROUND),
            };
            this.push_same(&old, &new, (old_at, new_at), after_last);
            let left_out = same - after_last - before_this;
            if left_out > 0 {
                this.left_out.push((this.kinds.len(), left_out));
            }
            let skipped = after_last + left_out;
            this.push_same(
                &old,
                &new,
                (old_at + skipped, new_at + skipped),
                before_this,
            );

            this.push_block(&old, &new, block);
            (old_at, new_at) = (block.before.end, block.after.end);
        }
        if !blocks.is_empty() {
            let rest = old.count() - old_at;
            this.push_same(&old, &new, (old_at, new_at), rest.min(AROUND));
            this.left_out_after = rest.saturating_sub(AROUND);
        }
        this
    }

    /// All the lines of the only version there is, which are of this kind.
    pub(crate) fn of_one(side: &Side, kind: LineKind) -> Self {
        let lines = Lines::new(&side.text, &side.spans);
        let mut this = Self::default();
        for line in 0..lines.count() {
            let numbers = match kind {
                LineKind::Removed => (Some(line), None),
                _ => (None, Some(line)),
            };
            this.push(&lines, line, kind, numbers);
        }
        this
    }

    /// Only the block of `blocks`, all of those of the two versions, that is at `index`.
    pub(crate) fn of_block(before: &Side, after: &Side, blocks: &[Block], index: usize) -> Self {
        let (old, new) = (
            Lines::new(&before.text, &before.spans),
            Lines::new(&after.text, &after.spans),
        );
        let mut this = Self::default();
        let Some(block) = blocks.get(index) else {
            return this;
        };
        let last = index.checked_sub(1).map_or(0, |it| blocks[it].before.end);
        let next = blocks.get(index + 1).map(|it| it.before.start);
        let above = (block.before.start - last).min(AROUND);
        let below = next.unwrap_or(old.count()) - block.before.end;
        let start = (block.before.start - above, block.after.start - above);
        this.push_same(&old, &new, start, above);
        this.push_block(&old, &new, block);
        let end = (block.before.end, block.after.end);
        this.push_same(&old, &new, end, below.min(AROUND));
        this
    }

    fn push_block(&mut self, old: &Lines, new: &Lines, block: &Block) {
        let (removed, added) = (old.ranges(&block.before), new.ranges(&block.after));
        let (old_words, new_words) = match block.before.is_empty() || block.after.is_empty() {
            true => Default::default(),
            false => compare_words(&old.text[removed], &new.text[added]),
        };
        let at = self.next_start();
        self.push_words(old_words, at, false);
        for line in block.before.clone() {
            self.push(old, line, LineKind::Removed, (Some(line), None));
        }
        let at = self.next_start();
        self.push_words(new_words, at, true);
        for line in block.after.clone() {
            self.push(new, line, LineKind::Added, (None, Some(line)));
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }

    pub(crate) fn count(&self, kind: LineKind) -> usize {
        self.kinds.iter().filter(|it| **it == kind).count()
    }

    /// Where the next line will start.
    fn next_start(&self) -> usize {
        match self.kinds.is_empty() {
            true => 0,
            false => self.text.len() + 1,
        }
    }

    /// `words` of a part of a version whose first line will be at `at`.
    fn push_words(&mut self, words: Vec<Range<usize>>, at: usize, added: bool) {
        let words = words.into_iter();
        let words = words.map(|word| (at + word.start..at + word.end, added));
        self.words.extend(words);
    }

    fn push_same(&mut self, old: &Lines, new: &Lines, at: (usize, usize), count: usize) {
        for index in 0..count {
            let numbers = (Some(at.0 + index), Some(at.1 + index));
            debug_assert_eq!(
                old.text[old.range(at.0 + index)],
                new.text[new.range(at.1 + index)]
            );
            self.push(new, at.1 + index, LineKind::Same, numbers);
        }
    }

    fn push(
        &mut self,
        lines: &Lines,
        line: usize,
        kind: LineKind,
        numbers: (Option<usize>, Option<usize>),
    ) {
        if !self.kinds.is_empty() {
            self.text.push('\n');
        }
        let (at, range) = (self.text.len(), lines.range(line));
        self.text.push_str(&lines.text[range.clone()]);
        self.kinds.push(kind);
        self.numbers.push(numbers);
        // The pieces do not overlap and are in order, so those of the line are together.
        let spans = lines.spans;
        let first = spans.partition_point(|span| span.range.end <= range.start);
        let of_line = spans[first..].iter();
        let of_line = of_line.take_while(|span| span.range.start < range.end);
        self.spans.extend(of_line.map(|span| {
            let start = span.range.start.max(range.start) - range.start;
            let end = span.range.end.min(range.end) - range.start;
            HighlightSpan::new(at + start..at + end, span.kind)
        }));
    }

    /// The numbers of the lines, in two columns: before and after.
    pub(crate) fn labels(&self) -> Vec<SharedString> {
        let digits = |most: Option<usize>| most.map_or(1, |most| (most + 1).to_string().len());
        let old = digits(self.numbers.iter().filter_map(|it| it.0).max());
        let new = digits(self.numbers.iter().filter_map(|it| it.1).max());
        let shown = |number: Option<usize>, width: usize| match number {
            Some(number) => format!("{:>width$}", number + 1),
            None => " ".repeat(width),
        };
        let labels = self.numbers.iter();
        let labels = labels.map(|it| format!("{} {}", shown(it.0, old), shown(it.1, new)));
        labels.map(Into::into).collect()
    }

    /// Draws in `document`, which has the text, what each line is and which words differ.
    pub(crate) fn decorate(&self, document: &mut Document, cx: &mut Context<Document>) {
        let marker = |(line, kind): (usize, &LineKind)| {
            let (sign, color, behind) = match kind {
                LineKind::Same => return None,
                LineKind::Removed => ("−", Color::TestFailed, REMOVED),
                LineKind::Added => ("+", Color::TestPassed, ADDED),
            };
            let look = MarkerLook {
                icon: MarkerIcon::Glyph(sign.into()),
                color,
                tooltip: None,
                line_background: Some(behind),
            };
            Some(GutterMarker { line, look })
        };
        let markers = self.kinds.iter().enumerate().filter_map(marker).collect();
        let owner = MarkerOwner {
            order: 0,
            lane: MarkerLane::FoldColumn,
            name: OWNER.into(),
        };
        document.set_gutter_markers(owner, markers, cx);

        let owner = DecorationOwner {
            order: 0,
            name: OWNER.into(),
        };
        let words = self.words.iter().map(|(range, added)| RangeDecoration {
            range: range.clone(),
            style: RangeStyle {
                background: Some(if *added { ADDED_WORDS } else { REMOVED_WORDS }),
                ..RangeStyle::default()
            },
            hover: None,
        });
        document.set_range_decorations(owner.clone(), words.collect(), cx);
        let above = self.left_out.iter().map(|(line, count)| TextAbove {
            line: *line,
            text: xm_editor::same_lines(*count).into(),
            action: None,
        });
        document.set_texts_above(owner, above.collect(), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xm_text::SyntaxKind;

    fn side(text: &str) -> Side {
        Side {
            text: text.into(),
            spans: Vec::new(),
        }
    }

    /// The lines as they are drawn: their numbers, their sign and their text.
    fn drawn(it: &ComparedText) -> Vec<String> {
        let signs = it.kinds.iter().map(|kind| match kind {
            LineKind::Same => ' ',
            LineKind::Removed => '-',
            LineKind::Added => '+',
        });
        let lines = it.labels().into_iter().zip(signs).zip(it.text.split('\n'));
        let lines = lines.map(|((label, sign), line)| format!("{label}{sign}{line}"));
        lines.collect()
    }

    #[test]
    fn what_differs_is_shown_with_some_lines_around() {
        let lines = |change: &dyn Fn(usize) -> Option<String>| {
            let lines: Vec<_> = (1..=30).filter_map(change).collect();
            lines.join("\n")
        };
        let before = lines(&|n| Some(format!("line {n}")));
        let after = lines(&|n| match n {
            6 => Some("line six".into()),
            14 => None,
            21 => Some("line 21\nnew".into()),
            _ => Some(format!("line {n}")),
        });
        let it = ComparedText::new(&side(&before), &side(&after));
        let expected = [
            " 3  3 line 3",
            " 4  4 line 4",
            " 5  5 line 5",
            " 6   -line 6",
            "    6+line six",
            " 7  7 line 7",
            " 8  8 line 8",
            " 9  9 line 9",
            "11 11 line 11",
            "12 12 line 12",
            "13 13 line 13",
            "14   -line 14",
            "15 14 line 15",
            "16 15 line 16",
            "17 16 line 17",
            "18 17 line 18",
            "19 18 line 19",
            "20 19 line 20",
            "21 20 line 21",
            "   21+new",
            "22 22 line 22",
            "23 23 line 23",
            "24 24 line 24",
        ];
        // Between 9 and 11 one is left out; the seven from 15 to 21 are more than are shown.
        assert_eq!(it.left_out, [(0, 2), (8, 1), (15, 1)]);
        let mut expected: Vec<_> = expected.map(String::from).into();
        expected.retain(|line| !line.starts_with("18"));
        assert_eq!(drawn(&it), expected);
        assert_eq!(it.left_out_after, 6);
        let words: Vec<_> = it
            .words
            .iter()
            .map(|(at, _)| &it.text[at.clone()])
            .collect();
        assert_eq!(words, ["6", "six"]);
        assert_eq!(
            (it.count(LineKind::Added), it.count(LineKind::Removed)),
            (2, 2)
        );
    }

    #[test]
    fn equal_texts_empty_ones_and_the_end_of_the_text() {
        let compared = |before: &str, after: &str| {
            let it = ComparedText::new(&side(before), &side(after));
            (drawn(&it), it.left_out.clone(), it.left_out_after)
        };
        assert!(ComparedText::new(&side("a\nb"), &side("a\nb")).is_empty());
        let lines = |lines: &[&str]| lines.iter().map(|it| (*it).to_owned()).collect::<Vec<_>>();
        assert_eq!(compared("", "a\nb").0, lines(&["1  -", "  1+a", "  2+b"]));
        assert_eq!(compared("a", "a\n").0, lines(&["1 1 a", "  2+"]));
        assert_eq!(
            compared("x\na", "a"),
            (lines(&["1  -x", "2 1 a"]), vec![], 0)
        );
    }

    /// Each line keeps the colours it has in its own version, also in the middle of a piece
    /// of several lines.
    #[test]
    fn the_colours_of_each_version_go_with_its_lines() {
        let spans = |ranges: &[(usize, usize)]| {
            let spans = ranges.iter();
            let spans = spans.map(|at| HighlightSpan::new(at.0..at.1, SyntaxKind::Comment));
            spans.collect::<Vec<_>>()
        };
        let before = Side {
            text: "/* a\nb */ x".into(),
            spans: spans(&[(0, 9)]),
        };
        let after = Side {
            text: "/* a\nc */ x\n// y".into(),
            spans: spans(&[(0, 9), (12, 16)]),
        };
        let it = ComparedText::new(&before, &after);
        assert_eq!(it.text, "/* a\nb */ x\nc */ x\n// y");
        assert_eq!(it.spans, spans(&[(0, 4), (5, 9), (12, 16), (19, 23)]));
        let words: Vec<_> = it
            .words
            .iter()
            .map(|(at, _)| &it.text[at.clone()])
            .collect();
        assert_eq!(words[0], "b");
    }
}
