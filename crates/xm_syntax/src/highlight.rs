//! From a text to the spans an editor colours.

use std::ops::Range;

use tree_sitter::{Parser, QueryCursor, StreamingIterator};
use xm_text::{HighlightSpan, SyntaxKind};

use crate::Language;

/// Parses `text` as `language` and says what each piece is. The spans are in order and do
/// not overlap; text that is nothing in particular has no span.
///
/// The whole text is parsed each time. Text with syntax errors is still highlighted: the
/// parser recovers and carries on.
pub fn highlight(language: &Language, text: &str) -> Vec<HighlightSpan> {
    let mut parser = Parser::new();
    if parser.set_language(&language.grammar).is_err() {
        // The grammar was built for another version of tree-sitter.
        return Vec::new();
    }
    let Some(tree) = parser.parse(text, None) else {
        return Vec::new();
    };

    // Everything the query matches: where, by which pattern, and as what.
    let mut captured = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&language.query, tree.root_node(), text.as_bytes());
    while let Some(matched) = matches.next() {
        for capture in matched.captures() {
            if let Some(kind) = language.kinds[capture.index as usize] {
                let range = capture.node.byte_range();
                captured.push((range, matched.pattern_index, kind));
            }
        }
    }
    flatten(captured)
}

/// Turns captures, which nest and repeat, into spans that do not overlap.
///
/// Two rules decide who colours a piece of text, the same as in tree-sitter's own
/// highlighter. A capture inside another wins over it: the escape `\n` inside a string, a
/// name inside an attribute. And when several patterns capture exactly the same text, the
/// one written last in the query wins: queries go from general (`a field`) to specific (`a
/// field that is being called`).
fn flatten(mut captured: Vec<(Range<usize>, usize, SyntaxKind)>) -> Vec<HighlightSpan> {
    // Outer before inner; for the same text, the pattern that wins comes last, so that it
    // ends up on top of the others.
    captured.sort_by(|(a, a_pattern, _), (b, b_pattern, _)| {
        (a.start, b.end, a_pattern).cmp(&(b.start, a.end, b_pattern))
    });

    let mut spans: Vec<HighlightSpan> = Vec::new();
    let mut emit = |range: Range<usize>, kind| {
        if range.is_empty() {
            return;
        }
        match spans.last_mut() {
            // Two pieces of the same kind in a row are one span.
            Some(last) if last.kind == kind && last.range.end == range.start => {
                last.range.end = range.end
            }
            _ => spans.push(HighlightSpan::new(range, kind)),
        }
    };
    // The captures we are inside of, outermost first, each with where it ends.
    let mut open: Vec<(usize, SyntaxKind)> = Vec::new();
    // Up to where spans have been written.
    let mut position = 0;
    for (range, _, kind) in captured {
        // Leave the captures that ended before this one starts.
        while let Some(&(end, open_kind)) = open.last() {
            if end > range.start {
                break;
            }
            emit(position..end, open_kind);
            position = position.max(end);
            open.pop();
        }
        // What we were inside of colours the text up to here.
        if let Some(&(_, open_kind)) = open.last() {
            emit(position..range.start, open_kind);
        }
        position = position.max(range.start);
        open.push((range.end, kind));
    }
    while let Some((end, kind)) = open.pop() {
        emit(position..end, kind);
        position = position.max(end);
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LanguageRegistry;
    use SyntaxKind::*;

    /// The highlighted pieces of some Rust code, as (text, kind).
    fn pieces(code: &str) -> Vec<(&str, SyntaxKind)> {
        let rust = LanguageRegistry::with_builtin_languages()
            .for_path("x.rs")
            .unwrap();
        let spans = highlight(&rust, code);
        // In order, never overlapping, never empty.
        let mut end = 0;
        for span in &spans {
            assert!(span.range.start >= end && span.range.start < span.range.end);
            end = span.range.end;
        }
        spans
            .into_iter()
            .map(|span| (&code[span.range], span.kind))
            .collect()
    }

    #[test]
    fn rust_code_is_split_into_what_it_is() {
        assert_eq!(
            pieces("// hi\nfn add(a: u8) -> String { \"é\\n\".into() }"),
            [
                ("// hi", Comment),
                ("fn", Keyword),
                ("add", Function),
                ("(", Punctuation),
                ("a", Variable),
                (":", Punctuation),
                ("u8", Type),
                (")", Punctuation),
                ("String", Type),
                ("{", Punctuation),
                ("\"é", String),
                ("\\n", Constant),
                ("\"", String),
                (".", Punctuation),
                ("into", Function),
                ("()", Punctuation),
                ("}", Punctuation),
            ]
        );
    }

    #[test]
    fn the_last_pattern_wins_and_inner_captures_win() {
        // `len` matches "a field is a property" and, later in the query, "a field being
        // called is a method".
        assert!(pieces("fn f() { a.len }").contains(&("len", Property)));
        assert!(pieces("fn f() { a.len() }").contains(&("len", Function)));
        // The attribute is one capture; the brackets inside it keep their own.
        assert_eq!(
            pieces("#[test]"),
            [
                ("#", Attribute),
                ("[", Punctuation),
                ("test", Attribute),
                ("]", Punctuation)
            ]
        );
    }

    #[test]
    fn broken_or_empty_code_is_still_highlighted() {
        assert_eq!(pieces(""), []);
        assert!(pieces("fn (((( let \"unfinished").contains(&("fn", Keyword)));
    }

    #[test]
    fn flattening_keeps_the_innermost_capture() {
        let captured = vec![
            (2..4, 5, Number), // inside the string
            (0..10, 1, String),
            (0..10, 3, Comment), // same text as the string, later pattern: wins
            (12..14, 0, Keyword),
            (14..16, 0, Keyword), // touches the one before: joined
        ];
        assert_eq!(
            flatten(captured),
            [
                HighlightSpan::new(0..2, Comment),
                HighlightSpan::new(2..4, Number),
                HighlightSpan::new(4..10, Comment),
                HighlightSpan::new(12..16, Keyword),
            ]
        );
    }
}
