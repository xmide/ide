//! Which characters of a text are not seen as they are, for every place where the user is to know what
//! they read: what they say yes to, what a plugin or a file of a project says, a name.
//!
//! - [`is_unseen`] is the rule, and the only one for a command, a path, an address and whatever else
//!   is not taken as words: there the sign of an emoji can make it another one.
//! - [`in_words`] is for words, as a name, a title or what a model reads: there what joins the parts of
//!   an emoji is right in it, and so is what a language is written with, where something is seen of it:
//!   the wide space of Japanese, the narrow one of French before a question mark, what parts two
//!   letters in Persian. An alarm at each of them would teach the user to pass over it. Anywhere else
//!   the same signs are told. So are the tags in the flags of England, Scotland and Wales, with which
//!   a whole text can be written unseen.
//!
//! What is here is of Unicode 17.0, and the tests compare it with the data of that. Which emoji are
//! joined is not in that data: the list was compared with those that the font of macOS 27 draws as
//! one sign.

mod emoji;
mod words;

pub use words::{as_it_looks, in_words};

/// Whether `it` is not seen, or not as it is: with one in it, a text is not what the user reads.
pub fn is_unseen(it: char) -> bool {
    is_hidden(it) || is_odd_space(it)
}

/// Whether `it` is a space that is not the usual one, which reads as that and is another: a shell,
/// say, does not end a word at it. Also the wide one of Chinese and Japanese.
pub fn is_odd_space(it: char) -> bool {
    it.is_whitespace() && it != ' ' && !is_hidden(it)
}

/// Whether nothing is seen of `it`, or it changes how the characters around it are. The controls are
/// among them, so the end of a line and a tab too.
pub fn is_hidden(it: char) -> bool {
    it.is_control()
        || matches!(
            it,
            // Joiners, fillers and the soft hyphen.
            '\u{ad}' | '\u{34f}' | '\u{115f}'..='\u{1160}' | '\u{3164}' | '\u{ffa0}'
            // Zero width, and those of Mongolian and Khmer.
            | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200d}'
            | '\u{2060}'..='\u{2065}' | '\u{feff}'
            // The direction of the text.
            | '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{206f}'
            // The separators of lines and paragraphs, those of notes, and what stands for an object.
            | '\u{2028}'..='\u{2029}' | '\u{fff0}'..='\u{fffc}'
            // Variants of the character before, and tags.
            | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e0fff}'
            // How signs of shorthand, music and Egyptian are put together.
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{13430}'..='\u{13440}'
            // Signs with nothing in them: of Braille, Egyptian, Khitan and music.
            | '\u{2800}' | '\u{13441}'..='\u{13442}' | '\u{16fe4}' | '\u{1d159}'
        )
        || is_no_character(it)
}

/// Whether it never stands for anything, by the rules of Unicode.
fn is_no_character(it: char) -> bool {
    matches!(it, '\u{fdd0}'..='\u{fdef}') || u32::from(it) & 0xfffe == 0xfffe
}

#[cfg(test)]
mod tests {
    use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory};
    use icu_properties::props::{GeneralCategoryGroup, PrependedConcatenationMark};
    use icu_properties::{CodePointMapData, CodePointSetData};

    use super::*;

    /// All that Unicode says is not drawn, and besides that only what is named here.
    #[test]
    fn what_is_hidden_is_what_unicode_says() {
        let ignorable = CodePointSetData::new::<DefaultIgnorableCodePoint>();
        // They are drawn, as the sign of a year in Arabic.
        let drawn = CodePointSetData::new::<PrependedConcatenationMark>();
        let kinds = CodePointMapData::<GeneralCategory>::new();
        let unseen = GeneralCategoryGroup::Control
            .union(GeneralCategoryGroup::Format)
            .union(GeneralCategoryGroup::LineSeparator)
            .union(GeneralCategoryGroup::ParagraphSeparator);
        let mut others = Vec::new();
        for it in '\0'..=char::MAX {
            let kind = kinds.get(it);
            let is_known = ignorable.contains(it)
                || unseen.contains(kind) && !drawn.contains(it)
                || is_no_character(it);
            assert!(is_hidden(it) || !is_known, "U+{:04X}", u32::from(it));
            if is_hidden(it) && !is_known {
                others.push(u32::from(it));
            }
            let is_space = kind == GeneralCategory::SpaceSeparator && it != ' ';
            assert_eq!(is_odd_space(it), is_space, "U+{:04X}", u32::from(it));
        }
        let named = [0x2800, 0xfffc, 0x13440, 0x13441, 0x13442, 0x16fe4, 0x1d159];
        assert_eq!(others, named);
    }

    #[test]
    fn there_is_one_of_each_kind() {
        for (it, is_space) in [
            // A control, a joiner, a filler, a direction, a tag, a variant, an empty sign, none.
            ('\u{1b}', false),
            ('\u{200d}', false),
            ('\u{3164}', false),
            ('\u{202e}', false),
            ('\u{e0061}', false),
            ('\u{fe0f}', false),
            ('\u{2800}', false),
            ('\u{ffff}', false),
            // Of music, of shorthand and of Egyptian.
            ('\u{1d173}', false),
            ('\u{1bca0}', false),
            ('\u{13430}', false),
            // Not to break at, of Ogham, as wide as an n, narrow, of mathematics, of Chinese.
            ('\u{a0}', true),
            ('\u{1680}', true),
            ('\u{2002}', true),
            ('\u{202f}', true),
            ('\u{205f}', true),
            ('\u{3000}', true),
        ] {
            let found = (is_unseen(it), is_odd_space(it));
            assert_eq!(found, (true, is_space), "U+{:04X}", u32::from(it));
        }
        for it in " a~\u{e9}\u{301}\u{4ed5}\u{5d0}\u{2764}\u{1f600}\u{fffd}\u{2423}".chars() {
            assert!(!is_unseen(it), "{it}");
        }
    }
}
