//! What a suggestion writes and what it steps over. Where the editor wrote a closing bracket by
//! itself the suggestion says it too, as `a, b);` in `add(|)`: its `)` is the one that is there,
//! and only `a, b` and `;` are written, around it.
//!
//! However the two are matched the text is the same in the end, which is that of the suggestion.
//! It is a matter of what reads well: one part if one is enough, before or after what is there;
//! what is there in one piece, where it is first; and else its words and signs one by one, each
//! where it is first. A word is not looked for inside another, and nothing is written inside a
//! character. What is there is only that of one line, spaces as they are: nothing of it goes.

use std::ops::Range;

use xm_text::Buffer;

/// With more parts than this the line cannot be read, and none is shown.
const MOST: usize = 8;

/// In how many places something is looked for: each takes long in a character with thousands of
/// accents.
const MOST_PLACES: usize = 100;

/// A part of a suggestion that is written: before byte `at` of what is there, the bytes `text` of
/// the suggestion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) at: usize,
    pub(crate) text: Range<usize>,
}

/// The parts of `text` to write around `there`, which has no line break, for it to be `text`: in
/// order, and only one of several lines. None at all if it is that already; `None` if it takes
/// more than writing, or is not worth showing.
pub(crate) fn parts_around(text: &str, there: &str) -> Option<Vec<Part>> {
    let one = |at, text: Range<usize>| Some(vec![Part { at, text }]);
    let extra = text.len().checked_sub(there.len())?;
    if extra == 0 {
        return (text == there).then(Vec::new);
    }
    if there.is_empty() {
        return one(0, 0..text.len());
    }
    let characters = Buffer::from(text);
    let is_between = |at: usize| characters.clip_offset(at) == at;
    if text.ends_with(there) && is_between(extra) {
        return one(0, 0..extra);
    }
    if text.starts_with(there) && is_between(there.len()) {
        return one(there.len(), there.len()..text.len());
    }
    let is_in_word = |piece: &str, at: usize| {
        piece.starts_with(is_of_word) && text[..at].ends_with(is_of_word)
            || piece.ends_with(is_of_word) && text[at + piece.len()..].starts_with(is_of_word)
    };
    // What is there cannot have a line of the suggestion between two others.
    let first_line = 0..text.find('\n').unwrap_or(text.len());
    let last_line = text.rfind('\n').map_or(0, |at| at + 1)..text.len();
    let find = |piece: &str, within: &Range<usize>| {
        let found = text[within.clone()].match_indices(piece);
        let found = found.map(|(at, _)| within.start + at);
        let mut found = found.filter(|at| !is_in_word(piece, *at)).take(MOST_PLACES);
        found.find(|at| is_between(*at) && is_between(at + piece.len()))
    };
    if let Some(at) = find(there, &first_line).or_else(|| find(there, &last_line)) {
        let end = at + there.len();
        let after = Part {
            at: there.len(),
            text: end..text.len(),
        };
        return Some(vec![Part { at: 0, text: 0..at }, after]);
    }

    let pieces = pieces_of(there);
    let mut places = Vec::with_capacity(pieces.len());
    let mut from = first_line.start;
    for piece in &pieces {
        let Some(at) = find(&there[piece.clone()], &(from..first_line.end)) else {
            break;
        };
        places.push(at);
        from = at + piece.len();
    }
    // The others are in the last line, if there is one.
    let mut from = last_line.start.max(from);
    for piece in &pieces[places.len()..] {
        let at = find(&there[piece.clone()], &(from..last_line.end))?;
        places.push(at);
        from = at + piece.len();
    }
    let mut parts = Vec::new();
    let mut written = 0;
    let ends = pieces.iter().zip(&places).map(|(it, at)| (it.start, *at));
    for ((at, until), len) in ends
        .chain([(there.len(), text.len())])
        .zip(pieces.iter().map(ExactSizeIterator::len).chain([0]))
    {
        if written < until {
            let text = written..until;
            parts.push(Part { at, text });
        }
        written = until + len;
    }
    (parts.len() <= MOST).then_some(parts)
}

pub(crate) fn is_of_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// The words of `text`, and what is between them character by character.
fn pieces_of(text: &str) -> Vec<Range<usize>> {
    let characters = Buffer::from(text);
    let mut pieces: Vec<Range<usize>> = Vec::new();
    let (mut at, mut in_word) = (0, false);
    while at < text.len() {
        let end = characters.next_offset(at);
        let is_word = text[at..].starts_with(is_of_word);
        match pieces.last_mut() {
            Some(piece) if in_word && is_word => piece.end = end,
            _ => pieces.push(at..end),
        }
        (at, in_word) = (end, is_word);
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `there` with what is written in it between brackets of its own.
    fn around(text: &str, there: &str) -> Option<String> {
        let parts = parts_around(text, there)?;
        let (mut shown, mut accepted, mut from) = (String::new(), String::new(), 0);
        for Part { at, text: part } in &parts {
            shown += &format!("{}[{}]", &there[from..*at], &text[part.clone()]);
            accepted += &format!("{}{}", &there[from..*at], &text[part.clone()]);
            from = *at;
        }
        // Whatever is shown, accepting it gives what was suggested.
        assert_eq!(accepted + &there[from..], text);
        let several = parts
            .iter()
            .filter(|it| text[it.text.clone()].contains('\n'));
        assert!(several.count() <= 1, "{shown}");
        Some(shown + &there[from..])
    }

    #[test]
    fn it_is_written_around_what_is_there() {
        for (text, there, shown) in [
            ("a, b", "", "[a, b]"),
            ("a, b)", ")", "[a, b])"),
            ("a, b);", ")", "[a, b])[;]"),
            (") {\n  a\n}", ")", ")[ {\n  a\n}]"),
            ("a) {\n  b(c);\n}", ")", "[a])[ {\n  b(c);\n}]"),
            // One part is enough, though the first bracket is before.
            ("a(b), c)", ")", "[a(b), c])"),
            ("a(b));", ")", "[a(b])[);]"),
            // The one of the last line, as no line can be between two others.
            ("\n  a(b),\n);", ")", "[\n  a(b),\n])[;]"),
            ("a\", \"b\", c);", "\")", "[a]\"[, \"b\", c])[;]"),
            ("a\", \"b\");", "\");", "[a\", \"b]\");"),
            ("x: 1 }, y }", " }", "[x: 1 }, y] }"),
            ("x }, [y]", " }", "[x] }[, [y]]"),
            // In pieces, some in the last line.
            ("a) => {\n  b\n});", ")});", "[a])[ => {\n  b\n]});"),
            ("a)(b]\n]c", ")]", "[a])[(b]][\n]c]"),
            ("a) { b(\n)c}", "){}", "[a])[ ]{[ b(\n)c]}"),
            // Together, though its first word is before; a word is one piece.
            ("b, a b, c d", "b, c", "[b, a ]b, c[ d]"),
            ("a, bc] d) e", "bc)", "[a, ]bc[] d])[ e]"),
            // Spaces are as any other text.
            ("a,  b, c", ", c", "[a,  b], c"),
            ("a , b", " ,", "[a] ,[ b]"),
        ] {
            assert_eq!(around(text, there).as_deref(), Some(shown), "{text:?}");
        }
        assert_eq!(parts_around(")", ")"), Some(Vec::new()));
        assert_eq!(parts_around("", ""), Some(Vec::new()));
    }

    #[test]
    fn it_is_none_without_what_is_there_or_if_it_cannot_be_read() {
        for (text, there) in [
            ("a, b", ")"),
            ("a", "a, b"),
            ("a]) b", ")]"),
            ("a,b", " ,"),
            // Only in a line between two others.
            ("a\nb)\nc", ")"),
            ("a)\n(\nb", ")("),
            // In another word, or letter by letter.
            ("a counted b", "count"),
            ("not even extra text", "next"),
            // More parts than can be read.
            ("a,b,c,d,e,f,g,h,i", ",,,,,,,,"),
        ] {
            assert_eq!(around(text, there), None, "{text:?}");
        }
        assert!(around("a,b,c,d,e,f,g,h", ",,,,,,,").is_some());
    }

    #[test]
    fn whole_characters_and_words_are_matched() {
        // An accent of its own, and two people that are one picture.
        for (text, there) in [
            ("xe\u{301}y", "e"),
            ("e\u{301}y", "e"),
            ("x👩\u{200d}👧", "👧"),
            ("x👩\u{200d}👧y", "👩"),
            ("a\u{301}, b", "a,"),
        ] {
            assert_eq!(around(text, there), None, "{text:?}");
        }
        let shown = around("ñe\u{301} (👩\u{200d}👧) ü", "e\u{301})");
        assert_eq!(shown, None, "inside a word");
        let shown = around("ñ.e\u{301} (👩\u{200d}👧) ü", "e\u{301})");
        assert_eq!(shown.as_deref(), Some("[ñ.]e\u{301}[ (👩\u{200d}👧])[ ü]"));
        // The rest of the word the cursor is in goes on with it.
        assert_eq!(around("ocess int", "int").as_deref(), Some("[ocess ]int"));
        assert_eq!(around("al_b", "al").as_deref(), Some("al[_b]"));
    }

    #[test]
    fn it_is_worked_out_soon_for_long_ones() {
        let there = ", ".repeat(30_000);
        let text = format!("{}\n{}x", ", ".repeat(16_000), "a, ".repeat(16_000));
        let start = std::time::Instant::now();
        assert_eq!(parts_around(&text, &there), None);
        assert_eq!(parts_around(&there.replace(' ', "  "), &there), None);
        let accents = format!("e{} x", "\u{301}".repeat(30_000));
        assert_eq!(parts_around(&accents, "\u{301}"), None);
        assert!(start.elapsed().as_secs() < 5);
    }
}
