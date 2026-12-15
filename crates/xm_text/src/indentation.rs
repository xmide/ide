//! How a text is indented, told from the text itself.

use crate::Buffer;

/// What one level of indentation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indentation {
    Tab,
    Spaces(usize),
}

/// Only the first lines of a text are looked at: enough to tell, and quick in a large one.
const MAX_LINES: usize = 1000;

/// The levels that are told, in spaces. One space more than the line before is not a level
/// but how the lines of a block comment are aligned.
const LEVELS: std::ops::RangeInclusive<usize> = 2..=8;

impl Indentation {
    /// How most of `buffer` is indented. `None` if nothing in it tells.
    ///
    /// With spaces, a level is what lines most often have more than the line before: some
    /// have more than a level, to be aligned with something, but fewer.
    pub fn detect(buffer: &Buffer) -> Option<Self> {
        let (mut tabs, mut spaces) = (0, 0);
        // How many lines have so many spaces more than the one before.
        let mut deeper = [0; *LEVELS.end() + 1];
        let mut before: usize = 0;
        for line in buffer.lines_chars().take(MAX_LINES) {
            let mut line = line.peekable();
            let mut tabbed = false;
            while line.next_if_eq(&'\t').is_some() {
                tabbed = true;
            }
            let mut width: usize = 0;
            while line.next_if_eq(&' ').is_some() {
                width += 1;
            }
            // A blank line is as deep as it happens to be, and spaces before a tab are none
            // of the two.
            if line.peek().is_none_or(|next| next.is_whitespace()) {
                continue;
            }
            if tabbed {
                tabs += 1;
                continue;
            }
            spaces += usize::from(width > 0);
            let more = width.saturating_sub(before);
            if LEVELS.contains(&more) {
                deeper[more] += 1;
            }
            before = width;
        }
        if tabs > spaces {
            return Some(Self::Tab);
        }
        // With as many of two, the smaller one: the larger may be two levels.
        let level = LEVELS.rev().max_by_key(|level| deeper[*level])?;
        (deeper[level] > 0).then_some(Self::Spaces(level))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect(text: &str) -> Option<Indentation> {
        Indentation::detect(&Buffer::from(text))
    }

    #[test]
    fn the_level_is_what_lines_most_often_have_more() {
        let spaces = |count| Some(Indentation::Spaces(count));
        assert_eq!(detect("a {\n  b {\n    c\n  }\n}\n"), spaces(2));
        assert_eq!(detect("a {\n    b {\n        c\n    }\n}\n"), spaces(4));
        assert_eq!(detect("a:\r\n   b\r\n"), spaces(3));
        assert_eq!(detect("a:\n\tb:\n\t\tc\n"), Some(Indentation::Tab));
        // Aligned lines and comments are fewer, or of one space.
        let aligned = "/**\n * one\n */\nf(a,\n  b)\ng {\n    c\n}\nh {\n    d\n}\n";
        assert_eq!(detect(aligned), spaces(4));
        // As many of two: the larger may be two levels.
        assert_eq!(detect("a\n    b\nc\n        d\n"), spaces(4));
        // Blank lines do not count, nor do they come between two others.
        assert_eq!(detect("a\n       \n  b\n\n    c\n"), spaces(2));
        // What most lines have, when there is of both.
        assert_eq!(detect("a\n\tb\n\tc\nd\n  e\n"), Some(Indentation::Tab));
        assert_eq!(detect("a\n\tb\nd\n  e\n  f\n"), spaces(2));
    }

    #[test]
    fn a_text_that_does_not_tell_has_none() {
        for text in ["", "one\ntwo\n", "/*\n * a\n */\n", "\t\n   \n", " \ta\n"] {
            assert_eq!(detect(text), None, "{text:?}");
        }
        // Only the start of a large text is read.
        let late = format!("{}a\n  b\n", "x\n".repeat(MAX_LINES));
        assert_eq!(detect(&late), None);
    }
}
