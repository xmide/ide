//! The syntax of a text that is being edited, kept up to date cheaply.

use std::sync::Arc;

use tree_sitter::{InputEdit, Parser, Point, Tree};
use xm_text::HighlightSpan;

use crate::Language;
use crate::highlight::{captures, flatten};

/// The parsed form of one text, with its highlight spans.
///
/// After an edit, [`SyntaxTree::update`] does not start again. Tree-sitter is told what
/// changed and reuses every part of the old tree the edit did not touch; then only the
/// pieces of the tree that came out different are asked for their colours again, and the
/// spans after the edit are moved along with the text.
pub struct SyntaxTree {
    language: Arc<Language>,
    parser: Parser,
    tree: Tree,
    /// The text `tree` and `spans` are about.
    text: String,
    spans: Vec<HighlightSpan>,
}

impl SyntaxTree {
    /// Parses the whole text. `None` if the language's grammar cannot be used (it was built
    /// for another version of tree-sitter).
    pub fn new(language: Arc<Language>, text: &str) -> Option<Self> {
        let mut parser = language.parser()?;
        let tree = parser.parse(text, None)?;
        let spans = flatten(captures(&language, &tree, text, None));
        Some(Self {
            language,
            parser,
            tree,
            text: text.to_string(),
            spans,
        })
    }

    /// What each piece of the text is: in order, not overlapping.
    pub fn spans(&self) -> &[HighlightSpan] {
        &self.spans
    }

    /// Brings the tree and the spans up to date with the text as it is now. The result is
    /// the same as parsing `text` from scratch.
    pub fn update(&mut self, text: &str) {
        let Some(edit) = Edit::between(&self.text, text) else {
            return;
        };
        self.tree.edit(&edit.for_tree_sitter(&self.text, text));
        let Some(tree) = self.parser.parse(text, Some(&self.tree)) else {
            return;
        };

        // The part of the new text whose colours may differ: what was typed, and every
        // stretch where the new tree is not like the old one. Typing `/*` changes what
        // everything up to the next `*/` is, far from the edit itself.
        let mut stale = edit.start..edit.new_end;
        for changed in self.tree.changed_ranges(&tree) {
            stale.start = stale.start.min(changed.start_byte);
            stale.end = stale.end.max(changed.end_byte);
        }
        // A character more on each side: an edit at the edge of a word changes that word.
        stale.start = stale.start.saturating_sub(1);
        stale.end = (stale.end + 1).min(text.len());
        // A capture is coloured as a whole, so one that sticks out of the stale part makes
        // all of itself stale; look again until nothing sticks out.
        let captured = loop {
            let captured = captures(&self.language, &tree, text, Some(stale.clone()));
            let start = captured.iter().map(|(range, ..)| range.start).min();
            let end = captured.iter().map(|(range, ..)| range.end).max();
            let wider = start.map_or(stale.start, |start| start.min(stale.start))
                ..end.map_or(stale.end, |end| end.max(stale.end));
            if wider == stale {
                break captured;
            }
            stale = wider;
        };

        let fresh = flatten(captured);
        let mut spans = Vec::with_capacity(self.spans.len() + fresh.len());
        let mut fresh = Some(fresh);
        let push = |span: HighlightSpan, spans: &mut Vec<HighlightSpan>| {
            if span.range.is_empty() {
                return;
            }
            match spans.last_mut() {
                Some(last) if last.kind == span.kind && last.range.end == span.range.start => {
                    last.range.end = span.range.end
                }
                _ => spans.push(span),
            }
        };
        for span in &self.spans {
            // Where the two ends of the old span are in the new text.
            let range = edit.moved(span.range.start, false)..edit.moved(span.range.end, true);
            // What is left of it before the stale part...
            let before = range.start..range.end.min(stale.start);
            push(HighlightSpan::new(before, span.kind), &mut spans);
            if range.end > stale.end {
                // ...and after it, with the fresh spans in between.
                for span in fresh.take().into_iter().flatten() {
                    push(span, &mut spans);
                }
                let after = range.start.max(stale.end)..range.end;
                push(HighlightSpan::new(after, span.kind), &mut spans);
            }
        }
        for span in fresh.take().into_iter().flatten() {
            push(span, &mut spans);
        }

        self.spans = spans;
        self.tree = tree;
        self.text.clear();
        self.text.push_str(text);
    }
}

/// One replacement that turns a text into another: the bytes `start..old_end` of the old
/// one became `start..new_end` of the new one.
#[derive(Debug, PartialEq, Eq)]
struct Edit {
    start: usize,
    old_end: usize,
    new_end: usize,
}

impl Edit {
    /// The smallest such replacement, found by skipping what the two texts have in common
    /// at the start and at the end. `None` if they are equal.
    fn between(old: &str, new: &str) -> Option<Self> {
        if old == new {
            return None;
        }
        let (old_bytes, new_bytes) = (old.as_bytes(), new.as_bytes());
        let mut start = old_bytes
            .iter()
            .zip(new_bytes)
            .take_while(|(a, b)| a == b)
            .count();
        // Not in the middle of a character.
        while !new.is_char_boundary(start) {
            start -= 1;
        }
        let longest = old.len().min(new.len()) - start;
        let mut same_at_end = old_bytes
            .iter()
            .rev()
            .zip(new_bytes.iter().rev())
            .take(longest)
            .take_while(|(a, b)| a == b)
            .count();
        while !new.is_char_boundary(new.len() - same_at_end) {
            same_at_end -= 1;
        }
        Some(Self {
            start,
            old_end: old.len() - same_at_end,
            new_end: new.len() - same_at_end,
        })
    }

    /// Where a position of the old text is in the new one. A position inside the replaced
    /// part goes to its start, or to its end when `to_end`.
    fn moved(&self, offset: usize, to_end: bool) -> usize {
        if offset <= self.start {
            offset
        } else if offset >= self.old_end {
            offset - self.old_end + self.new_end
        } else if to_end {
            self.new_end
        } else {
            self.start
        }
    }

    /// The same edit the way tree-sitter wants it, with each position also as row and column.
    fn for_tree_sitter(&self, old: &str, new: &str) -> InputEdit {
        InputEdit {
            start_byte: self.start,
            old_end_byte: self.old_end,
            new_end_byte: self.new_end,
            start_position: point_at(new, self.start),
            old_end_position: point_at(old, self.old_end),
            new_end_position: point_at(new, self.new_end),
        }
    }
}

/// Row and column (in bytes) of an offset.
fn point_at(text: &str, offset: usize) -> Point {
    let before = &text.as_bytes()[..offset];
    let row = before.iter().filter(|byte| **byte == b'\n').count();
    let line_start = before
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |newline| newline + 1);
    Point::new(row, offset - line_start)
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;
    use crate::fixture::rust;

    fn edit(old: &str, new: &str) -> Option<(Range<usize>, Range<usize>)> {
        Edit::between(old, new).map(|edit| (edit.start..edit.old_end, edit.start..edit.new_end))
    }

    #[test]
    fn the_edit_between_two_texts_is_found() {
        assert_eq!(edit("same", "same"), None);
        assert_eq!(edit("abc", "abXc"), Some((2..2, 2..3))); // typed
        assert_eq!(edit("abXc", "abc"), Some((2..3, 2..2))); // deleted
        assert_eq!(edit("abc", "aXYc"), Some((1..2, 1..3))); // replaced
        assert_eq!(edit("", "abc"), Some((0..0, 0..3)));
        assert_eq!(edit("abc", ""), Some((0..3, 0..0)));
        // The same letter typed next to itself: which of the two is the new one cannot be
        // told, and does not matter.
        assert_eq!(edit("aa", "aaa"), Some((2..2, 2..3)));
        // `é` and `è` share their first byte; the edit is the whole character.
        assert_eq!(edit("é", "è"), Some((0..2, 0..2)));
        assert_eq!(edit("añ", "añañ"), Some((3..3, 3..6)));
    }

    #[test]
    fn positions_are_also_rows_and_columns() {
        let text = "ab\ncdé\n";
        assert_eq!(point_at(text, 0), Point::new(0, 0));
        assert_eq!(point_at(text, 2), Point::new(0, 2));
        assert_eq!(point_at(text, 3), Point::new(1, 0));
        assert_eq!(point_at(text, 7), Point::new(1, 4));
        assert_eq!(point_at(text, 8), Point::new(2, 0));
    }

    const CODE: &str = r#"//! A module.
use std::fmt;

/// A point.
#[derive(Clone, Debug)]
pub struct Point { x: f32, y: f32 }

impl Point {
    pub fn length(&self) -> f32 {
        let squared = self.x * self.x + self.y * self.y; // sum
        squared.sqrt()
    }
}

fn main() {
    let name = "wörld\n";
    println!("hello {}", name.len());
    /* done */
}
"#;

    /// Parses whole texts, each from scratch, as `highlight` does, but with one parser: they
    /// take a while to make.
    fn parse_again() -> impl FnMut(&str) -> Vec<HighlightSpan> {
        let rust = rust();
        let mut parser = rust.parser().unwrap();
        move |text| {
            let tree = parser.parse(text, None).unwrap();
            flatten(captures(&rust, &tree, text, None))
        }
    }

    /// Applies each (range, replacement) in turn and checks that updating gives what a
    /// full parse of the same text gives.
    fn check(edits: &[(Range<usize>, &str)]) {
        let mut again = parse_again();
        let mut text = CODE.to_string();
        let mut tree = SyntaxTree::new(rust(), &text).unwrap();
        for (range, replacement) in edits {
            text.replace_range(range.clone(), replacement);
            tree.update(&text);
            assert_eq!(
                tree.spans(),
                again(&text),
                "after replacing {range:?} with {replacement:?}:\n{text}"
            );
        }
    }

    #[test]
    fn updating_gives_the_same_as_parsing_again() {
        let at = |needle: &str| CODE.find(needle).unwrap();
        // Typing a word letter by letter, then taking it back.
        let end = at("squared.sqrt()") + 14;
        check(&[
            (end..end, "."),
            (end + 1..end + 1, "a"),
            (end + 2..end + 2, "bs"),
            (end + 4..end + 4, "()"),
            (end..end + 6, ""),
        ]);
        // Changes whose effect reaches far from where they are made.
        let comment = at("/// A point");
        check(&[
            (0..0, "/* "),            // everything becomes a comment
            (0..3, ""),               // and stops being one
            (comment..comment, "\""), // an unfinished string
            (comment..comment + 1, ""),
            (at("fn main")..at("fn main") + 2, "struct"),
            (0..0, "fn first() {}\n"),
        ]);
        // What a name is depends on what is around it.
        let len = at("name.len()");
        check(&[
            (len + 8..len + 10, ""), // `len` is no longer called: a field
            (len + 8..len + 8, "()"),
            (at("Point {")..at("Point {") + 5, "point"),
            (at("\"wörld") + 2..at("\"wörld") + 4, "o"),
        ]);
        // Emptying the file and filling it again.
        check(&[(0..CODE.len(), ""), (0..0, "fn f() {}"), (0..9, CODE)]);
    }

    #[test]
    fn many_small_edits_everywhere_give_the_same_as_parsing_again() {
        let mut again = parse_again();
        let mut text = CODE.to_string();
        let mut tree = SyntaxTree::new(rust(), &text).unwrap();
        let pieces = [
            "a", " ", "\n", "{", "}", "(", ")", "\"", "//", "/*", "*/", "fn ", "é", ";", "#[",
        ];
        // A fixed sequence of pseudo-random numbers, so a failure can be reproduced.
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut random = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below.max(1) as u64) as usize
        };
        for step in 0..400 {
            let mut start = random(text.len() + 1);
            while !text.is_char_boundary(start) {
                start -= 1;
            }
            let mut end = (start + random(4)).min(text.len());
            while !text.is_char_boundary(end) {
                end += 1;
            }
            // Mostly typing, sometimes deleting or replacing.
            let range = if random(3) == 0 {
                start..end
            } else {
                start..start
            };
            let replacement = if random(4) == 0 {
                ""
            } else {
                pieces[random(pieces.len())]
            };
            text.replace_range(range.clone(), replacement);
            tree.update(&text);
            assert_eq!(
                tree.spans(),
                again(&text),
                "step {step}: replacing {range:?} with {replacement:?} gave\n{text}"
            );
        }
    }
}
