//! What is right in the words of a language, and not seen as it is in any other place. Each is right
//! only beside a letter or a sign that is seen, so no text can be written unseen with them.

use crate::emoji::with_emoji;

/// The characters of `text`, which is only words, each with whether it is right where it is although
/// [`is_unseen`](crate::is_unseen) says that it is not seen. Whoever goes through them takes such a one
/// as it is.
pub fn in_words(text: &str) -> impl Iterator<Item = (char, bool)> {
    let letters: Vec<char> = text.chars().collect();
    with_emoji(text)
        .enumerate()
        .map(move |(at, (it, is_part))| (it, is_part || is_right(&letters, at)))
}

/// `text` to be compared with another: without what is not seen by itself, for which two that look the
/// same can be different.
pub fn as_it_looks(text: &str) -> String {
    text.chars().filter(|it| !crate::is_hidden(*it)).collect()
}

fn is_right(letters: &[char], at: usize) -> bool {
    let before = at.checked_sub(1).map(|at| letters[at]);
    let after = letters.get(at + 1).copied();
    let is_so = |it: Option<char>, is: fn(char) -> bool| it.is_some_and(is);
    match letters[at] {
        // As wide as the signs beside it. Two begin a paragraph, or part two names.
        '\u{3000}' => {
            let before = before.filter(|it| *it != '\u{3000}').or_else(|| {
                let at = at.checked_sub(2)?;
                Some(letters[at])
            });
            let after = after.filter(|it| *it != '\u{3000}');
            let after = after.or_else(|| letters.get(at + 2).copied());
            is_so(before, is_wide) || is_so(after, is_wide)
        }
        // That no line ends there: in a number and before its unit, and in French before a sign of
        // two parts and inside the quotation marks.
        '\u{a0}' | '\u{202f}' | '\u{2009}' => match (before, after) {
            (Some('0'..='9'), Some(after)) if after.is_alphanumeric() => true,
            (Some(before), Some('?' | '!' | ':' | ';' | '\u{bb}' | '%' | '\u{20ac}' | '$')) => {
                !crate::is_unseen(before) && before != ' '
            }
            (Some('\u{ab}'), Some(after)) => !crate::is_unseen(after) && after != ' ',
            _ => false,
        },
        // Two letters that would be joined are not: that is seen, as in Persian.
        '\u{200c}' if is_so(before, joins_next) => {
            is_so(after, joins_next) || is_so(after, joins_before)
        }
        // How the sign that takes the vowel away is drawn, in the scripts of India.
        '\u{200c}' | '\u{200d}' => before.zip(after).is_some_and(|(before, after)| {
            let block = |it: char| u32::from(it) >> 7;
            NO_VOWEL.contains(before) && after.is_alphabetic() && block(before) == block(after)
        }),
        _ => false,
    }
}

/// The signs of Chinese, Japanese and Korean, and what is written between them.
fn is_wide(it: char) -> bool {
    matches!(it, '\u{3001}'..='\u{3029}' | '\u{3030}'..='\u{303f}' | '\u{3041}'..='\u{30ff}'
        | '\u{31f0}'..='\u{31ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{ac00}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}' | '\u{ff01}'..='\u{ff60}'
        | '\u{20000}'..='\u{2fa1f}' | '\u{30000}'..='\u{3347f}')
}

/// Of Devanagari, Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam and Sinhala.
const NO_VOWEL: &str = "\u{94d}\u{9cd}\u{a4d}\u{acd}\u{b4d}\u{bcd}\u{c4d}\u{ccd}\u{d4d}\u{dca}";

/// Whether it is a letter of the Arabic script that is joined to the next.
fn joins_next(it: char) -> bool {
    matches!(it, '\u{620}' | '\u{626}' | '\u{628}' | '\u{62a}'..='\u{62e}' | '\u{633}'..='\u{63f}'
        | '\u{641}'..='\u{647}' | '\u{649}'..='\u{64a}' | '\u{66e}'..='\u{66f}'
        | '\u{678}'..='\u{687}' | '\u{69a}'..='\u{6bf}' | '\u{6c1}'..='\u{6c2}' | '\u{6cc}'
        | '\u{6ce}' | '\u{6d0}'..='\u{6d1}' | '\u{6fa}'..='\u{6fc}' | '\u{6ff}')
}

/// Whether it is one that is joined only to the one before.
fn joins_before(it: char) -> bool {
    matches!(it, '\u{622}'..='\u{625}' | '\u{627}' | '\u{629}' | '\u{62f}'..='\u{632}' | '\u{648}'
        | '\u{671}'..='\u{673}' | '\u{675}'..='\u{677}' | '\u{688}'..='\u{699}' | '\u{6c0}'
        | '\u{6c3}'..='\u{6cb}' | '\u{6cd}' | '\u{6cf}' | '\u{6d2}'..='\u{6d3}' | '\u{6d5}'
        | '\u{6ee}'..='\u{6ef}')
}

#[cfg(test)]
mod tests {
    use icu_properties::CodePointMapData;
    use icu_properties::props::{EastAsianWidth, JoiningType};

    use super::*;

    /// `text` with a sign for what is not right where it is.
    fn drawn(text: &str) -> String {
        let all = in_words(text).map(|(it, is_right)| match crate::is_unseen(it) && !is_right {
            true => '~',
            false => it,
        });
        all.collect()
    }

    #[test]
    fn the_letters_are_those_of_unicode() {
        let joins = CodePointMapData::<JoiningType>::new();
        // The block of the Arabic script.
        for it in '\u{600}'..='\u{6ff}' {
            let its = joins.get(it);
            let code = u32::from(it);
            assert_eq!(
                joins_next(it),
                its == JoiningType::DualJoining,
                "U+{code:04X}"
            );
            assert_eq!(
                joins_before(it),
                its == JoiningType::RightJoining,
                "U+{code:04X}"
            );
        }
        let widths = CodePointMapData::<EastAsianWidth>::new();
        for it in ('\0'..=char::MAX).filter(|it| is_wide(*it)) {
            let is_so = matches!(
                widths.get(it),
                EastAsianWidth::Wide | EastAsianWidth::Fullwidth
            );
            // One half of a space, and what stands for nothing yet.
            let code = u32::from(it);
            assert!(
                is_so || it == '\u{303f}' || !it.is_alphanumeric(),
                "U+{code:04X}"
            );
            assert!(!crate::is_unseen(it), "U+{code:04X}");
        }
    }

    #[test]
    fn a_text_of_a_language_has_nothing_hidden() {
        for text in [
            // Japanese: the start of a paragraph, after a sign, between two names, and two of them.
            "\u{3000}\u{3042}\u{306a}\u{305f}\u{306f}\u{ff01}\u{3000}\u{6b21}\u{306b}",
            "\u{5c71}\u{7530}\u{3000}\u{592a}\u{90ce}",
            "\u{3000}\u{3000}\u{4e00}",
            // French, with both spaces, and numbers.
            "Pr\u{ea}t\u{202f}? Oui\u{a0}! \u{ab}\u{a0}Non\u{202f}\u{bb}\u{a0}: 10\u{202f}000\u{a0}\u{20ac}",
            "5\u{a0}km, 20\u{2009}%",
            // Persian: I want, books, software.
            "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645} \u{6a9}\u{62a}\u{627}\u{628}\u{200c}\u{647}\u{627}",
            "\u{646}\u{631}\u{645}\u{200c}\u{627}\u{641}\u{632}\u{627}\u{631}",
            // Hindi, and the name of Sri Lanka in Sinhala.
            "\u{915}\u{94d}\u{200d}\u{937} \u{dc1}\u{dca}\u{200d}\u{dbb}\u{dd3}",
            // And an emoji.
            "\u{2764}\u{fe0f}",
        ] {
            assert_eq!(drawn(text), text);
        }
    }

    #[test]
    fn the_same_are_told_in_any_other_place() {
        for (text, told) in [
            // A wide space between letters of ours, and more than two.
            ("rm\u{3000}a", "rm~a"),
            (
                "\u{4e00}\u{3000}\u{3000}\u{3000}\u{3000}\u{3000}a",
                "\u{4e00}\u{3000}\u{3000}~~~a",
            ),
            // Another between words, twice, and at an end.
            ("a\u{a0}b", "a~b"),
            ("a\u{a0}\u{a0}?", "a~~?"),
            ("a \u{202f}?", "a ~?"),
            ("5\u{a0}", "5~"),
            ("a\u{2003}?", "a~?"),
            // Where the letters are not joined anyway, at the end of a word, twice, and in ours.
            ("\u{631}\u{200c}\u{647}", "\u{631}~\u{647}"),
            ("\u{6cc}\u{200c} \u{647}", "\u{6cc}~ \u{647}"),
            ("\u{6cc}\u{200c}\u{200c}\u{647}", "\u{6cc}~~\u{647}"),
            ("a\u{200c}b", "a~b"),
            ("\u{6cc}\u{200d}\u{647}", "\u{6cc}~\u{647}"),
            ("\u{915}\u{200d}\u{937}", "\u{915}~\u{937}"),
            ("\u{94d}\u{200d}a", "\u{94d}~a"),
            // Nothing else is ever right.
            (
                "\u{6cc}\u{200b}\u{647}\u{202e}\u{2800}\u{e0061}",
                "\u{6cc}~\u{647}~~~",
            ),
        ] {
            assert_eq!(drawn(text), told);
        }
    }

    #[test]
    fn two_that_look_the_same_are_the_same() {
        let plain = as_it_looks("\u{2705} Tester");
        assert_eq!(as_it_looks("\u{2705}\u{fe0f} Tester"), plain);
        assert_ne!(as_it_looks("\u{274c} Tester"), plain);
    }
}
