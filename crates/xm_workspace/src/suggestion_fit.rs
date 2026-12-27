//! A suggestion made an insertion at the cursor, which is what the editor shows.
//!
//! A source of suggestions is asked about a text and a place of it, and answers when the user
//! may have gone on writing. It can also replace what is around the cursor: many give the line
//! again from its start. Both are the same question: whether the text there would be with the
//! suggestion is the text there is now with something more at the cursor. Or after it in its
//! line: what is in place of the rest of the line can have more on both sides of a bracket, and
//! the editor says whether it has what is there (`xm_editor::Suggestion::over`).

use std::ops::Range;

/// What a source of suggestions gives: `text` in place of the bytes `range` of the text that it
/// was asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GivenSuggestion {
    pub range: Range<usize>,
    pub text: String,
}

/// The bytes of the text of `given`, for the text `asked`, that are to be written at `cursor` of
/// the text `now` for it to be as `given` wants, and how many bytes after the cursor they are in
/// place of, which are of its line. `None` if it takes more than that, or nothing.
pub(crate) fn left_to_write(
    given: &GivenSuggestion,
    asked: &str,
    now: &str,
    cursor: usize,
) -> Option<(Range<usize>, usize)> {
    let Range { start, end } = given.range;
    asked.get(start..end)?;
    let written = now.get(start..cursor)?;
    let is_same_before = now.get(..start)? == asked.get(..start)?;
    let after = now.get(cursor..)?.strip_suffix(&asked[end..])?;
    // The lines after that of the cursor are to be there as they are.
    let (over, lines) = after.split_at(after.find(['\n', '\r']).unwrap_or(after.len()));
    let rest = given.text.strip_prefix(written)?.strip_suffix(lines)?;
    let left = written.len()..written.len() + rest.len();
    (is_same_before && !left.is_empty()).then_some((left, over.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is left of `text`, given in place of what is between the brackets of `asked`, once
    /// the text is `now`, with `|` where the cursor is.
    /// With what of the line it is in place of after a bar.
    fn left(asked: &str, text: &str, now: &str) -> Option<String> {
        let start = asked.find('[').unwrap();
        let end = asked.find(']').unwrap() - 1;
        let given = GivenSuggestion {
            range: start..end,
            text: text.into(),
        };
        let cursor = now.find('|').unwrap();
        let (asked, now) = (asked.replace(['[', ']'], ""), now.replace('|', ""));
        let (left, over) = left_to_write(&given, &asked, &now, cursor)?;
        let over = &now[cursor..cursor + over];
        let bar = if over.is_empty() { "" } else { "|" };
        Some(format!("{}{bar}{over}", &text[left]))
    }

    #[test]
    fn what_was_typed_since_is_taken_off_it() {
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(left("let a[];\n", " = 1", "let a|;\n"), some(" = 1"));
        assert_eq!(left("let a[];\n", " = 1", "let a =|;\n"), some(" 1"));
        assert_eq!(left("let ñ[];\n", " = é", "let ñ = |;\n"), some("é"));
        // All of it, or something else, or something elsewhere too.
        assert_eq!(left("let a[];\n", " = 1", "let a = 1|;\n"), None);
        assert_eq!(left("let a[];\n", " = 1", "let a:|;\n"), None);
        assert_eq!(left("let a[];\n", " = 1", "let b =|;\n"), None);
        assert_eq!(left("let a[];\n", " = 1", "let a =|;\n\n"), None);
        // The other half of a pair, which came by itself.
        assert_eq!(left("f[];", "(a, b)", "f(|);"), some("a, b)|)"));
        assert_eq!(left("f[];", "(a, b) + 1", "f(|);"), some("a, b) + 1|)"));
        // Something was deleted: not what it goes after, but some of what it says again.
        assert_eq!(left("let a[]", " = 1", "let |"), None);
        assert_eq!(left("let [ab]", "abc = 1", "let a|"), some("bc = 1"));
    }

    #[test]
    fn one_that_replaces_what_is_around_the_cursor_is_only_what_is_new() {
        let some = |text: &str| Some(text.to_owned());
        let line = "    let total = 1;\n    total";
        assert_eq!(left("[    let]", line, "    let|"), some(&line[7..]));
        assert_eq!(
            left("[call(a)]\n", "call(a, b)", "call(a|)\n"),
            some(", b)|)")
        );
        // What is after the line of the cursor stays.
        let lines = |text| left("f([]);\n}\n", text, "f(|);\n}\n");
        assert_eq!(lines("a"), some("a"));
        let block = |text| left("[a {}\n)] b", text, "a {|}\n) b");
        assert_eq!(block("a { c } d\n)"), some(" c } d|}"));
        assert_eq!(block("a { c }\n e"), None);
        // It changes what is there.
        assert_eq!(left("[    let]", "\tlet a", "    let|"), None);
        assert_eq!(left("[call(a)]\n", "call(b, a)", "call(a|)\n"), None);
        assert_eq!(left("[one] two", "three", "one two|"), None);
        assert_eq!(left("one [two]", "two three", "one| two"), None);
    }

    #[test]
    fn places_that_are_not_in_the_text_are_refused() {
        let given = |range| GivenSuggestion {
            range,
            text: "x".into(),
        };
        let left = |range| left_to_write(&given(range), "ñ", "ñ", 2);
        assert_eq!(left(2..2), Some((0..1, 0)));
        assert_eq!((left(1..2), left(2..3), left(9..9)), (None, None, None));
        #[allow(clippy::reversed_empty_ranges)]
        let backwards = left(2..0);
        assert_eq!(backwards, None);
    }
}
