//! The syntax of a text that is being edited, kept up to date cheaply.

use std::collections::{BTreeSet, HashMap};
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;

use tree_sitter::{InputEdit, Parser, Point, Tree};
use xm_text::HighlightSpan;

use crate::Language;
use crate::highlight::{captures, flatten};

/// How many languages deep the pieces of a text are coloured: a language can have pieces in
/// itself, without an end.
const MAX_DEPTH: usize = 4;

/// The parsed form of one text, with its highlight spans.
///
/// After an edit, [`SyntaxTree::update`] does not start again. Tree-sitter is told what
/// changed and reuses every part of the old tree the edit did not touch; then only the
/// pieces of the tree that came out different are asked for their colours again, and the
/// spans after the edit are moved along with the text.
///
/// A text can have pieces in other languages, as the CSS in an HTML file. Each is a text of
/// its own, with a tree of its language. Which languages they are is in
/// [`SyntaxTree::embedded`]; the pieces of a language are coloured as part of the text around
/// them until that language is given with [`SyntaxTree::embed`].
pub struct SyntaxTree {
    text: ParsedText,
    tools: Tools,
}

/// What the texts of a tree are parsed with, the whole one and its pieces.
#[derive(Default)]
struct Tools {
    /// One for each language, as they take a while to make.
    parsers: Vec<(Arc<Language>, Parser)>,
    /// The languages of the pieces, by what the text calls them.
    embedded: HashMap<String, Arc<Language>>,
}

impl Tools {
    fn parser(&mut self, language: &Arc<Language>) -> Option<&mut Parser> {
        let mut parsers = self.parsers.iter();
        let index = match parsers.position(|(of, _)| Arc::ptr_eq(of, language)) {
            Some(index) => index,
            None => {
                let parser = language.parser()?;
                self.parsers.push((language.clone(), parser));
                self.parsers.len() - 1
            }
        };
        Some(&mut self.parsers[index].1)
    }
}

impl SyntaxTree {
    /// Parses the whole text. `None` if the language's grammar cannot be used (it was built
    /// for another version of tree-sitter).
    pub fn new(language: Arc<Language>, text: &str) -> Option<Self> {
        let mut tools = Tools::default();
        let text = ParsedText::new(language, text, 0, &mut tools)?;
        Some(Self { text, tools })
    }

    /// What each piece of the text is: in order, not overlapping.
    pub fn spans(&self) -> &[HighlightSpan] {
        self.text.spans()
    }

    /// The blocks of the text that can be folded, as the lines of each: in the order of
    /// their first line, which no two share. Those of the pieces in other languages too.
    /// See `blocks.rs`.
    pub fn blocks(&self) -> Vec<RangeInclusive<usize>> {
        let mut blocks = Vec::new();
        self.text.blocks(0, &mut blocks);
        blocks.sort_by_key(|lines| (*lines.start(), std::cmp::Reverse(*lines.end())));
        blocks.dedup_by_key(|lines| *lines.start());
        blocks
    }

    /// Brings the tree and the spans up to date with the text as it is now. The result is
    /// the same as parsing `text` from scratch.
    pub fn update(&mut self, text: &str) {
        self.text.update(text, 0, &mut self.tools);
    }

    /// What the languages of the pieces are called in the text, or in its language's query:
    /// `css`, `js`. Those inside pieces too, as far as their languages are known.
    pub fn embedded(&self) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        self.text.embedded(&mut names);
        names
    }

    /// Colours the pieces whose language is called `name` as `language`, or, without one, as
    /// part of the text around them.
    pub fn embed(&mut self, name: &str, language: Option<Arc<Language>>) {
        let before = self.tools.embedded.get(name);
        if before.map(Arc::as_ptr) == language.as_ref().map(Arc::as_ptr) {
            return;
        }
        match language {
            Some(language) => self.tools.embedded.insert(name.to_owned(), language),
            None => self.tools.embedded.remove(name),
        };
        self.text.parse_pieces_in(name, 0, &mut self.tools);
        // The language it was may be gone for good: nothing of it is kept.
        let root = &self.text.language;
        let embedded = &self.tools.embedded;
        self.tools.parsers.retain(|(language, _)| {
            let is_used = |other: &Arc<Language>| Arc::ptr_eq(other, language);
            is_used(root) || embedded.values().any(is_used)
        });
    }
}

/// A piece of a text that is in another language.
struct Piece {
    range: Range<usize>,
    /// What its language is called.
    name: String,
    /// `None` if that language is not known.
    parsed: Option<ParsedText>,
}

impl Piece {
    fn parse(name: &str, text: &str, depth: usize, tools: &mut Tools) -> Option<ParsedText> {
        let language = tools.embedded.get(name)?.clone();
        ParsedText::new(language, text, depth, tools)
    }
}

/// A text in one language, with its pieces in others: the whole text of a tree, or a piece.
struct ParsedText {
    language: Arc<Language>,
    tree: Tree,
    /// The text `tree` and `spans` are about.
    text: String,
    /// What its own language says of all of it.
    spans: Vec<HighlightSpan>,
    /// In order, not overlapping.
    pieces: Vec<Piece>,
    /// `spans` with those of the pieces in their place, if there are pieces to colour.
    with_pieces: Option<Vec<HighlightSpan>>,
}

impl ParsedText {
    fn new(language: Arc<Language>, text: &str, depth: usize, tools: &mut Tools) -> Option<Self> {
        let tree = tools.parser(&language)?.parse(text, None)?;
        let spans = flatten(captures(&language, &tree, text, None));
        let mut parsed = Self {
            language,
            tree,
            text: text.to_string(),
            spans,
            pieces: Vec::new(),
            with_pieces: None,
        };
        parsed.find_pieces(depth, tools);
        Some(parsed)
    }

    fn spans(&self) -> &[HighlightSpan] {
        self.with_pieces.as_ref().unwrap_or(&self.spans)
    }

    /// Adds its blocks and those of its pieces, `first_line` being the line of the whole
    /// text that this one begins at.
    fn blocks(&self, first_line: usize, blocks: &mut Vec<RangeInclusive<usize>>) {
        blocks.extend(crate::blocks::blocks(&self.tree, &self.text, first_line));
        for piece in &self.pieces {
            if let Some(parsed) = &piece.parsed {
                let line = first_line + point_at(&self.text, piece.range.start).row;
                parsed.blocks(line, blocks);
            }
        }
    }

    fn embedded(&self, names: &mut BTreeSet<String>) {
        for piece in &self.pieces {
            names.insert(piece.name.clone());
            if let Some(parsed) = &piece.parsed {
                parsed.embedded(names);
            }
        }
    }

    /// Finds the pieces in other languages again, after the text was parsed. Those that were
    /// there before keep their trees: only what changed in them is parsed.
    fn find_pieces(&mut self, depth: usize, tools: &mut Tools) {
        let Some(query) = self.language.pieces.as_ref().filter(|_| depth < MAX_DEPTH) else {
            return;
        };
        let found = query.find(&self.tree, &self.text);
        let mut before = std::mem::take(&mut self.pieces);
        // An edit is in one place: the pieces before it and after it are as they were, and
        // those between are taken to be the same ones in the same order.
        let is_same = |piece: &Piece, (range, name): &(Range<usize>, String)| {
            let text = &self.text[range.clone()];
            piece.name == *name && piece.parsed.as_ref().is_none_or(|it| it.text == text)
        };
        let pairs = before.iter().zip(&found);
        let at_start = pairs.take_while(|(old, new)| is_same(old, new)).count();
        let rest = before[at_start..].iter().rev();
        let pairs = rest.zip(found[at_start..].iter().rev());
        let at_end = pairs.take_while(|(old, new)| is_same(old, new)).count();
        let mut end = before.split_off(before.len() - at_end).into_iter();
        let mut before = before.into_iter();
        let end_from = found.len() - at_end;
        for (index, (range, name)) in found.into_iter().enumerate() {
            let old = match index < end_from {
                true => before.next(),
                false => end.next(),
            };
            let text = &self.text[range.clone()];
            let old = old.filter(|old| old.name == name);
            let parsed = match old.and_then(|old| old.parsed) {
                Some(mut parsed) => {
                    parsed.update(text, depth + 1, tools);
                    Some(parsed)
                }
                None => Piece::parse(&name, text, depth + 1, tools),
            };
            self.pieces.push(Piece {
                range,
                name,
                parsed,
            });
        }
        self.put_in_pieces();
    }

    /// Parses the pieces whose language is called `name` again: it is another one now.
    fn parse_pieces_in(&mut self, name: &str, depth: usize, tools: &mut Tools) {
        for piece in &mut self.pieces {
            if piece.name == name {
                let text = &self.text[piece.range.clone()];
                piece.parsed = Piece::parse(name, text, depth + 1, tools);
            } else if let Some(parsed) = &mut piece.parsed {
                parsed.parse_pieces_in(name, depth + 1, tools);
            }
        }
        self.put_in_pieces();
    }

    /// Puts the spans of the pieces where the pieces are, in place of what the language around
    /// them says there.
    fn put_in_pieces(&mut self) {
        if self.pieces.iter().all(|piece| piece.parsed.is_none()) {
            self.with_pieces = None;
            return;
        }
        let mut all = Vec::with_capacity(self.spans.len());
        // The spans of this text between two places, cut there.
        let between = |from: usize, to: usize, all: &mut Vec<HighlightSpan>| {
            let first = self.spans.partition_point(|span| span.range.end <= from);
            let spans = self.spans[first..].iter();
            for span in spans.take_while(|span| span.range.start < to) {
                let range = span.range.start.max(from)..span.range.end.min(to);
                push(HighlightSpan::new(range, span.kind), all);
            }
        };
        let mut position = 0;
        for piece in &self.pieces {
            let Some(parsed) = &piece.parsed else {
                continue;
            };
            let start = piece.range.start;
            between(position, start, &mut all);
            for span in parsed.spans() {
                let range = start + span.range.start..start + span.range.end;
                push(HighlightSpan::new(range, span.kind), &mut all);
            }
            position = piece.range.end;
        }
        between(position, self.text.len(), &mut all);
        self.with_pieces = Some(all);
    }

    /// As [`SyntaxTree::update`].
    fn update(&mut self, text: &str, depth: usize, tools: &mut Tools) {
        let Some(edit) = Edit::between(&self.text, text) else {
            return;
        };
        self.tree.edit(&edit.for_tree_sitter(&self.text, text));
        let parser = tools.parser(&self.language);
        let Some(tree) = parser.and_then(|parser| parser.parse(text, Some(&self.tree))) else {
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
        self.find_pieces(depth, tools);
    }
}

/// Adds a span after the others: two of the same kind in a row are one.
fn push(span: HighlightSpan, spans: &mut Vec<HighlightSpan>) {
    if span.range.is_empty() {
        return;
    }
    match spans.last_mut() {
        Some(last) if last.kind == span.kind && last.range.end == span.range.start => {
            last.range.end = span.range.end
        }
        _ => spans.push(span),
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
    use super::*;
    use crate::fixture::{GRAMMAR, QUERY, rust};
    use xm_text::SyntaxKind;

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

    /// Rust whose raw strings are in other languages: called as the macro they are in, or
    /// else `raw`.
    fn with_pieces() -> Arc<Language> {
        const INJECTIONS: &str = r#"
            ((raw_string_literal (string_content) @injection.content)
             (#set! injection.language "raw"))
            (macro_invocation
              macro: (identifier) @injection.language
              (token_tree (raw_string_literal (string_content) @injection.content)))
        "#;
        let load = || Language::from_wasm("outer", "Outer", "rust", GRAMMAR, QUERY);
        Arc::new(load().unwrap().with_injections(INJECTIONS).unwrap())
    }

    /// The pieces of `text` and what they are.
    fn coloured<'a>(tree: &SyntaxTree, text: &'a str) -> Vec<(&'a str, SyntaxKind)> {
        let spans = tree.spans().iter();
        spans
            .map(|span| (&text[span.range.clone()], span.kind))
            .collect()
    }

    #[test]
    fn a_piece_in_another_language_has_the_colours_of_that_language() {
        use SyntaxKind::{Constant, Keyword, String};
        let text = "const A: T = r\"if 1\"; // é\nconst B: T = r\"\";";
        let mut tree = SyntaxTree::new(with_pieces(), text).unwrap();
        assert_eq!(tree.embedded(), BTreeSet::from(["raw".to_owned()]));
        // Until its language is known it is what the language around it says.
        let string = ("r\"if 1\"", String);
        assert!(coloured(&tree, text).contains(&string));
        tree.embed("other", Some(rust()));
        assert!(coloured(&tree, text).contains(&string));

        tree.embed("raw", Some(rust()));
        let inside = coloured(&tree, text);
        let at = inside.iter().position(|it| *it == ("r\"", String)).unwrap();
        let expected = [
            ("r\"", String),
            ("if", Keyword),
            ("1", Constant),
            ("\"", String),
        ];
        assert_eq!(inside[at..at + 4], expected);
        // Nothing around it changed, and an empty one is no piece.
        assert!(inside.contains(&("// é", SyntaxKind::Comment)));
        assert!(inside.contains(&("r\"\"", String)));

        // Its language is gone.
        tree.embed("raw", None);
        assert!(coloured(&tree, text).contains(&string));
    }

    #[test]
    fn a_text_can_say_what_the_language_of_a_piece_is_and_pieces_have_pieces() {
        // The second query pattern is about the same text: the first one found is used.
        let text = r###"fn f() { web!(r##"let a = r#"let"#;"##); }"###;
        let mut tree = SyntaxTree::new(with_pieces(), text).unwrap();
        let names = |tree: &SyntaxTree| tree.embedded().into_iter().collect::<Vec<_>>();
        let outer = names(&tree);
        assert_eq!(outer.len(), 1, "{outer:?}");
        let lets = |tree: &SyntaxTree| {
            let coloured = coloured(tree, text);
            coloured.iter().filter(|it| it.0 == "let").count()
        };
        assert_eq!(lets(&tree), 0);
        // A language with pieces of its own, in itself: what is inside is found once it is
        // there, and coloured once its language is too.
        tree.embed(&outer[0], Some(with_pieces()));
        assert!(names(&tree).contains(&"raw".to_owned()));
        tree.embed("raw", Some(with_pieces()));
        assert_eq!(lets(&tree), 2);
    }

    #[test]
    fn pieces_follow_the_edits() {
        const START: &str = "const A: T = r\"if 1\";\nfn f() { let b = r\"fn x() {}\"; }\n\
            const C: T = r\"let y = 2; // z\";\n";
        let outer = with_pieces();
        let mut tree = SyntaxTree::new(outer.clone(), START).unwrap();
        tree.embed("raw", Some(rust()));
        // Parsing again, with parsers that are kept, as they take a while to make.
        let mut tools = Tools::default();
        tools.embedded.insert("raw".into(), rust());
        let mut check = |text: &str, what: &str| {
            tree.update(text);
            let again = ParsedText::new(outer.clone(), text, 0, &mut tools).unwrap();
            assert_eq!(tree.spans(), again.spans(), "{what} gave\n{text}");
        };
        // One more before the others, one less, and none at all.
        let more = format!("const O: T = r\"while\";\n{START}");
        check(&more, "a piece more");
        check(START, "a piece less");
        check("", "nothing");
        check(START, "all again");
        let inserted = [
            "a", " ", "\"", "r\"", "r\"if\"", "//", "/*", "*/", "é", ";", "fn ", "",
        ];
        let mut text = START.to_owned();
        random_edits(300, &inserted, &mut text, |text, what| check(text, what));
    }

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
        let inserted = [
            "a", " ", "\n", "{", "}", "(", ")", "\"", "//", "/*", "*/", "fn ", "é", ";", "#[",
        ];
        random_edits(400, &inserted, &mut text, |text, what| {
            tree.update(text);
            assert_eq!(tree.spans(), again(text), "{what} gave\n{text}");
        });
    }

    /// Makes `count` small edits in `text`, anywhere, mostly typing one of `inserted`, and
    /// calls `check` after each with the text and what was done.
    fn random_edits(
        count: usize,
        inserted: &[&str],
        text: &mut String,
        mut check: impl FnMut(&str, &str),
    ) {
        // A fixed sequence of pseudo-random numbers, so a failure can be reproduced.
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut random = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below.max(1) as u64) as usize
        };
        for step in 0..count {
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
                inserted[random(inserted.len())]
            };
            text.replace_range(range.clone(), replacement);
            let what = format!("step {step}: replacing {range:?} with {replacement:?}");
            check(text, &what);
        }
    }
}
