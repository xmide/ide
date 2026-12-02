//! From buffer text to what is drawn. Pure functions, no GPUI.

use xm_text::Buffer;

/// Replaces each tab with spaces up to the next tab stop.
///
/// A tab does not have a fixed width: it moves to the next column that is a multiple of
/// `tab_size`, so `"a\tb"` and `"abc\tb"` both put `b` at column 4 when `tab_size` is 4.
/// Columns are counted in characters, which is right for a monospace font except for
/// double-width characters (CJK, emoji); those are handled later.
pub(crate) fn expand_tabs(line: &str, tab_size: usize) -> String {
    let mut expanded = String::with_capacity(line.len());
    let mut column = 0;
    for character in line.chars() {
        if character == '\t' && tab_size > 0 {
            let spaces = tab_size - column % tab_size;
            expanded.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            expanded.push(character);
            column += 1;
        }
    }
    expanded
}

/// The first `max_lines` lines of the buffer, ready to draw.
pub(crate) fn display_lines(buffer: &Buffer, max_lines: usize, tab_size: usize) -> Vec<String> {
    (0..buffer.line_count().min(max_lines))
        .map(|line| {
            // The range stops at `line_count`, so the line always exists.
            let text = buffer.line_text(line).unwrap_or_default();
            expand_tabs(&text, tab_size)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_advance_to_the_next_tab_stop() {
        assert_eq!(expand_tabs("\tx", 4), "    x");
        assert_eq!(expand_tabs("a\tx", 4), "a   x");
        assert_eq!(expand_tabs("abc\tx", 4), "abc x");
        // Already on a tab stop: a full tab.
        assert_eq!(expand_tabs("abcd\tx", 4), "abcd    x");
        assert_eq!(expand_tabs("\t\tx", 2), "    x");
    }

    #[test]
    fn tab_stops_count_characters_not_bytes() {
        // "é" is two bytes but one column.
        assert_eq!(expand_tabs("é\tx", 4), "é   x");
    }

    #[test]
    fn lines_without_tabs_are_unchanged() {
        assert_eq!(expand_tabs("let x = 1;", 4), "let x = 1;");
        assert_eq!(expand_tabs("", 4), "");
    }

    #[test]
    fn display_lines_follow_the_buffer_lines() {
        let buffer = Buffer::from("fn main() {\r\n\tprintln!();\n}\n");
        assert_eq!(
            display_lines(&buffer, 100, 4),
            ["fn main() {", "    println!();", "}", ""]
        );
    }

    #[test]
    fn display_lines_stop_at_the_limit() {
        let buffer = Buffer::from("a\nb\nc\nd");
        assert_eq!(display_lines(&buffer, 2, 4), ["a", "b"]);
        assert_eq!(display_lines(&Buffer::new(), 2, 4), [""]);
    }
}
