//! The blocks of a text that an editor can fold, as its syntax tells them.
//!
//! No grammar says what a block is, so the rule is one for every language: whatever has a
//! name in the tree and takes more than one line, a function as much as the list of its
//! arguments. Folded, the line it begins at stays; so does the line it ends at when that
//! begins with what closes it, the `}` of a function. Comments that each take a line, one
//! after another, are one block too.

use std::ops::RangeInclusive;

use tree_sitter::{Node, Tree};

/// The blocks of the text `tree` is of, as the lines of each: in the order of their first
/// line, which no two share (of those that begin at the same line, the longest is taken).
/// `first_line` is the line of the whole text that this one begins at.
pub(crate) fn blocks(tree: &Tree, text: &str, first_line: usize) -> Vec<RangeInclusive<usize>> {
    let mut blocks = Vec::new();
    // The lines that are a comment and nothing else.
    let mut comments = Vec::new();
    let mut cursor = tree.walk();
    'tree: loop {
        let node = cursor.node();
        let (first, end) = lines_of(node);
        let named = node.is_named() && !node.is_error() && !node.is_missing();
        if end > first && named && node.parent().is_some() {
            let last = end - usize::from(closes_on_its_own_line(node, text));
            if last > first {
                blocks.push((first, last));
            }
        } else if end == first && node.kind().contains("comment") && begins_its_line(node, text) {
            comments.push(first);
        }
        // Nothing inside what is on one line takes more than one.
        if end == first || !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    break 'tree;
                }
            }
        }
    }
    for run in comments.chunk_by(|line, next| line + 1 == *next) {
        if run.len() > 1 {
            blocks.push((run[0], run[run.len() - 1]));
        }
    }
    blocks.sort_by_key(|(first, last)| (*first, std::cmp::Reverse(*last)));
    blocks.dedup_by_key(|(first, _)| *first);
    let block = |(first, last)| first_line + first..=first_line + last;
    blocks.into_iter().map(block).collect()
}

/// The first and the last line `node` has something on: not the line it ends at the very
/// start of, as a comment that takes its line break with it does.
fn lines_of(node: Node) -> (usize, usize) {
    let (start, end) = (node.start_position(), node.end_position());
    let ends_before = end.column == 0 && end.row > start.row;
    (start.row, end.row - usize::from(ends_before))
}

/// Whether the last line of `node` begins with what closes it: its last word, which has no
/// name of its own in the tree, as a bracket.
fn closes_on_its_own_line(node: Node, text: &str) -> bool {
    let mut last = node;
    while let Some(child) = last
        .child_count()
        .checked_sub(1)
        .and_then(|at| last.child(at as _))
    {
        last = child;
    }
    !last.is_named() && last.start_position().row == lines_of(node).1 && begins_its_line(last, text)
}

/// Whether nothing but white space is before `node` in its line.
fn begins_its_line(node: Node, text: &str) -> bool {
    let start = node.start_byte();
    let before = start.saturating_sub(node.start_position().column);
    let before = text.as_bytes().get(before..start);
    before.is_some_and(|before| before.iter().all(u8::is_ascii_whitespace))
}

#[cfg(test)]
mod tests {
    use crate::SyntaxTree;
    use crate::fixture::rust;

    fn blocks(text: &str) -> Vec<(usize, usize)> {
        let tree = SyntaxTree::new(rust(), text).unwrap();
        let blocks = tree.blocks();
        blocks
            .into_iter()
            .map(|lines| (*lines.start(), *lines.end()))
            .collect()
    }

    #[test]
    fn what_takes_several_lines_is_a_block_up_to_the_line_that_closes_it() {
        let text = "\
impl Point {
    fn length(
        &self,
    ) -> f32 {
        if self.x > 0.0 {
            self.x
        } else {
            let sum = add(
                self.x,
                self.y);
            sum
        }
    }
}
const A: u32 = 1;
";
        // The whole `impl` and the function, without their last lines; the parameters; the
        // `if` with its `else`, which is also where its first block begins; the `else`; a
        // call that closes at the end of a line, with that line.
        let expected = [(0, 12), (1, 11), (3, 11), (4, 10), (6, 10), (7, 9)];
        assert_eq!(blocks(text), expected);
        assert_eq!(blocks("fn a() {}\nfn b() { 1 }\n"), []);
    }

    #[test]
    fn comments_of_several_lines_are_blocks() {
        let text = "\
//! About
//! this.

/* One
   comment. */
fn a() {} // not this
// one
// two
// three
fn b() {
    // alone
}
// last
";
        assert_eq!(blocks(text), [(0, 1), (3, 4), (6, 8), (9, 10)]);
    }

    #[test]
    fn blocks_follow_the_edits_and_a_broken_text_has_those_that_can_be_told() {
        let mut tree = SyntaxTree::new(rust(), "fn a() {\n    1\n}\n").unwrap();
        assert_eq!(tree.blocks(), vec![0..=1; 1]);
        tree.update("\n\nfn a() {\n    1\n}\nstruct B {\n    c: u32,\n}\n");
        assert_eq!(tree.blocks(), [2..=3, 5..=6]);
        // Nothing closes the function: what does not parse is not a block.
        tree.update("struct B {\n    c: u32,\n}\nfn a() {\n    (\n");
        assert_eq!(tree.blocks(), vec![0..=1; 1]);
    }
}
