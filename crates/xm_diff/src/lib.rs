//! What is different between two versions of a text: the blocks of lines that were added,
//! removed or changed, and the words that differ inside a block.
//!
//! Lines are those of the editor, from 0: a text that ends in a line break has an empty last
//! line. Comparing takes a few milliseconds for a file of many thousand lines, so whoever
//! has a window to draw does it in the background.

use std::borrow::Cow;
use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput, TokenSource};

/// How the differences are looked for. The other one of the library, `Histogram`, reads the
/// rest of the text again for each block: in a file of 50 000 lines with one in 10 changed
/// it takes 280 ms, and this one 2.
const ALGORITHM: Algorithm = Algorithm::Myers;

/// The words of texts with more bytes than this are not compared: nobody looks for a word
/// in so much that differs, and the time grows with the square.
pub const MAX_WORDS_SIZE: usize = 20_000;

/// Lines that are not the same in two versions. One of the two can be none: the other were
/// added or removed there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub before: Range<usize>,
    pub after: Range<usize>,
}

/// What happened to the lines of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Added,
    Removed,
    Changed,
}

impl Block {
    pub fn kind(&self) -> BlockKind {
        match (self.before.is_empty(), self.after.is_empty()) {
            (true, _) => BlockKind::Added,
            (_, true) => BlockKind::Removed,
            _ => BlockKind::Changed,
        }
    }
}

/// Which white space counts when two lines are compared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WhiteSpace {
    #[default]
    Counts,
    /// That at the ends of the lines does not.
    IgnoredAtEnds,
    /// None does. Lines with nothing else are still lines: one more of them is a difference.
    Ignored,
}

/// A line as it is compared.
#[derive(PartialEq, Eq, Hash)]
struct Line<'a>(Cow<'a, str>);

impl AsRef<[u8]> for Line<'_> {
    fn as_ref(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

struct Lines<'a> {
    text: &'a str,
    white_space: WhiteSpace,
}

impl<'a> TokenSource for Lines<'a> {
    type Token = Line<'a>;
    type Tokenizer = Box<dyn Iterator<Item = Line<'a>> + 'a>;

    fn tokenize(&self) -> Self::Tokenizer {
        let lines = self.text.split('\n');
        match self.white_space {
            WhiteSpace::Counts => Box::new(lines.map(|line| Line(line.into()))),
            WhiteSpace::IgnoredAtEnds => Box::new(lines.map(|line| Line(line.trim_end().into()))),
            WhiteSpace::Ignored => Box::new(lines.map(|line| Line(without_white_space(line)))),
        }
    }

    fn estimate_tokens(&self) -> u32 {
        u32::try_from(self.text.len() / 32 + 1).unwrap_or(u32::MAX)
    }
}

fn without_white_space(line: &str) -> Cow<'_, str> {
    match line.contains(char::is_whitespace) {
        true => {
            let mut kept = String::with_capacity(line.len());
            kept.extend(line.split_whitespace());
            kept.into()
        }
        false => line.into(),
    }
}

/// The blocks of lines that differ, in order. Between two of them there is always a line
/// that is the same in both.
pub fn compare(before: &str, after: &str, white_space: WhiteSpace) -> Vec<Block> {
    let lines = |text| Lines { text, white_space };
    let input = InternedInput::new(lines(before), lines(after));
    let mut diff = Diff::compute(ALGORITHM, &input);
    // Of the places where a block could be, the one a person would say.
    diff.postprocess_lines(&input);
    let blocks = diff.hunks().map(|hunk| Block {
        before: places(&hunk.before),
        after: places(&hunk.after),
    });
    blocks.collect()
}

fn places(range: &Range<u32>) -> Range<usize> {
    range.start as usize..range.end as usize
}

/// The pieces of a text that words are compared by: a run of letters, digits and `_`, one of
/// white space inside a line, or any other character, as a line break.
struct Words<'a>(&'a str);

impl<'a> TokenSource for Words<'a> {
    type Token = &'a str;
    type Tokenizer = Pieces<'a>;

    fn tokenize(&self) -> Pieces<'a> {
        Pieces(self.0)
    }

    fn estimate_tokens(&self) -> u32 {
        u32::try_from(self.0.len() / 4 + 1).unwrap_or(u32::MAX)
    }
}

struct Pieces<'a>(&'a str);

impl<'a> Iterator for Pieces<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let is_word = |it: char| it.is_alphanumeric() || it == '_';
        let first = self.0.chars().next()?;
        let is_space = |it: char| it.is_whitespace() && it != '\n';
        let other = |it: char| match is_word(first) {
            true => !is_word(it),
            false => !is_space(it),
        };
        let end = match is_word(first) || is_space(first) {
            true => self.0.find(other).unwrap_or(self.0.len()),
            false => first.len_utf8(),
        };
        let (piece, rest) = self.0.split_at(end);
        self.0 = rest;
        Some(piece)
    }
}

/// The words that differ between two texts, usually those of a block: where they are in the
/// first and in the second, in bytes, in order. White space between two that differ goes
/// with them, but not a line break. None are told of texts over [`MAX_WORDS_SIZE`].
pub fn compare_words(before: &str, after: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if before.len().max(after.len()) > MAX_WORDS_SIZE {
        return (Vec::new(), Vec::new());
    }
    let input = InternedInput::new(Words(before), Words(after));
    let mut diff = Diff::compute(ALGORITHM, &input);
    diff.postprocess_no_heuristic(&input);
    let is_blank = |between: &str| between.trim().is_empty() && !between.contains('\n');
    let differing = |text, is_other: &dyn Fn(u32) -> bool| {
        let mut ranges: Vec<Range<usize>> = Vec::new();
        let mut at = 0;
        for (index, piece) in (0..).zip(Pieces(text)) {
            let range = at..at + piece.len();
            at = range.end;
            if !is_other(index) {
                continue;
            }
            match ranges.last_mut() {
                Some(last) if is_blank(&text[last.end..range.start]) && piece != "\n" => {
                    last.end = range.end;
                }
                _ => ranges.push(range),
            }
        }
        ranges
    };
    let removed = differing(before, &|index| diff.is_removed(index));
    let added = differing(after, &|index| diff.is_added(index));
    (removed, added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use BlockKind::{Added, Changed, Removed};

    fn blocks(before: &str, after: &str, white_space: WhiteSpace) -> Vec<Block> {
        compare(before, after, white_space)
    }

    /// The words that differ, as texts.
    fn words<'a>(before: &'a str, after: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
        let (removed, added) = compare_words(before, after);
        let of = |text: &'a str, ranges: Vec<Range<usize>>| {
            ranges.into_iter().map(|range| &text[range]).collect()
        };
        (of(before, removed), of(after, added))
    }

    #[test]
    fn lines_are_added_removed_and_changed() {
        let before = "one\ntwo\nthree\nfour\nfive\n";
        let after = "zero\none\ntwo\n3\nfour\n";
        let found = blocks(before, after, WhiteSpace::Counts);
        let kinds: Vec<_> = found.iter().map(Block::kind).collect();
        assert_eq!(kinds, [Added, Changed, Removed]);
        let of = |before, after| Block { before, after };
        assert_eq!(found, [of(0..0, 0..1), of(2..3, 3..4), of(4..5, 5..5)]);

        assert_eq!(blocks(before, before, WhiteSpace::Counts), []);
        // An empty text has one line, which is empty; so has the end of one with a break.
        assert_eq!(blocks("", "a", WhiteSpace::Counts), [of(0..1, 0..1)]);
        assert_eq!(blocks("a", "a\n", WhiteSpace::Counts), [of(1..1, 1..2)]);
    }

    /// A function put between two others is that function, and not the end of one and the
    /// start of the next.
    #[test]
    fn a_block_is_where_a_person_would_say() {
        let before = "fn a() {\n    x\n}\n\nfn c() {\n    x\n}\n";
        let after = "fn a() {\n    x\n}\n\nfn b() {\n    x\n}\n\nfn c() {\n    x\n}\n";
        let added = Block {
            before: 4..4,
            after: 4..8,
        };
        assert_eq!(blocks(before, after, WhiteSpace::Counts), [added]);
    }

    #[test]
    fn white_space_can_be_left_out() {
        let before = "a b\n  c\nd\u{3000}\r\n";
        let ends = "a b  \n  c\t\r\nd\n";
        assert_eq!(blocks(before, ends, WhiteSpace::Counts).len(), 1);
        assert_eq!(blocks(before, ends, WhiteSpace::IgnoredAtEnds), []);
        let all = "ab\n\tc\n d\n";
        assert_eq!(blocks(before, all, WhiteSpace::IgnoredAtEnds).len(), 1);
        assert_eq!(blocks(before, all, WhiteSpace::Ignored), []);
        assert_eq!(blocks("a\nb", "a\n\nb", WhiteSpace::Ignored).len(), 1);
    }

    #[test]
    fn the_words_that_differ_are_told() {
        assert_eq!(
            words("let total = count + 1;", "let sum = count + 10;"),
            (vec!["total", "1"], vec!["sum", "10"])
        );
        // The space between two that differ goes with them.
        assert_eq!(
            words("a one two b", "a 1 2 b"),
            (vec!["one two"], vec!["1 2"])
        );
        assert_eq!(words("añadió ñ", "añadió ñu"), (vec!["ñ"], vec!["ñu"]));
        assert_eq!(words("f(x)", "f(x, y)"), (vec![], vec![", y"]));
        assert_eq!(words("", "a"), (vec![], vec!["a"]));
        assert_eq!(words("same", "same"), (vec![], vec![]));
        assert_eq!(words("a\nb", "a\n  b"), (vec![], vec!["  "]));
        assert_eq!(
            words("a b\nc", "d e\nf"),
            (vec!["a b", "c"], vec!["d e", "f"])
        );
        let long = "a ".repeat(MAX_WORDS_SIZE);
        assert_eq!(words(&long, "b"), (vec![], vec![]));
    }

    /// Run by hand, in a release build: `cargo test --release -p xm_diff -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "it measures, and says nothing in a debug build"]
    fn comparing_a_long_file_is_quick() {
        let line = |n: usize| format!("    let value_{n} = compute(input, {}, \"text\");", n % 97);
        let of = |line: &dyn Fn(usize) -> String| {
            let lines: Vec<_> = (0..50_000).map(line).collect();
            lines.join("\n")
        };
        let before = of(&line);
        let some = of(&|n| match n % 10 {
            0 => format!("{} // changed", line(n)),
            _ => line(n),
        });
        let every = of(&|n| format!("{};", line(n)));
        let repeated = of(&|n| {
            if n % 3 == 0 {
                "}".to_owned()
            } else {
                line(n % 40)
            }
        });
        for (what, after) in [
            ("one in 10", &some),
            ("all", &every),
            ("repeated", &repeated),
        ] {
            for white_space in [WhiteSpace::Counts, WhiteSpace::Ignored] {
                let start = std::time::Instant::now();
                let found = compare(&before, after, white_space).len();
                println!(
                    "{what}, {white_space:?}: {found} blocks in {:?}",
                    start.elapsed()
                );
            }
        }
        // Nothing is the same but lines that there are many of.
        let indented = |indent: &str| {
            of(&|n| match n % 10 {
                0 => String::new(),
                _ => format!("{indent}{}", line(n)),
            })
        };
        let start = std::time::Instant::now();
        let found = compare(&indented("  "), &indented("\t"), WhiteSpace::Counts).len();
        println!("indented anew: {found} blocks in {:?}", start.elapsed());

        let numbers = |by: usize| -> String {
            let numbers = (0..MAX_WORDS_SIZE).map(|n| format!("{}, ", n * 7919 % 900_001 + by));
            numbers.collect()
        };
        let (one, other) = (numbers(1_000_000), numbers(2_000_000));
        let start = std::time::Instant::now();
        let found = compare_words(&one[..MAX_WORDS_SIZE], &other[..MAX_WORDS_SIZE])
            .1
            .len();
        println!(
            "a table of other numbers: {found} words in {:?}",
            start.elapsed()
        );

        let (before, after) = (&before[..MAX_WORDS_SIZE], &every[..MAX_WORDS_SIZE]);
        let start = std::time::Instant::now();
        let found = compare_words(before, after).1.len();
        println!("the most words: {found} in {:?}", start.elapsed());
    }
}
