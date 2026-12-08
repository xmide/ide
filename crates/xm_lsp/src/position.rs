//! Places in a text, as the protocol names them: a line, and a count of code units into it.
//!
//! Which code units is agreed at the start: the client says which encodings it knows and
//! the server picks one, UTF-16 if it says nothing. Here a place is a byte offset into
//! UTF-8 text whose lines end with `\n`.

use lsp_types::{Position, PositionEncodingKind, ServerCapabilities};

/// What the `character` of a [`Position`] counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PositionEncoding {
    /// Bytes of UTF-8.
    Utf8,
    /// Code units of UTF-16: two for a character outside the basic plane.
    #[default]
    Utf16,
    /// Characters.
    Utf32,
}

impl PositionEncoding {
    /// The encodings this client knows, the one it likes best first: UTF-8 is what its
    /// texts are in.
    pub fn offered() -> Vec<PositionEncodingKind> {
        let (utf8, utf16) = (PositionEncodingKind::UTF8, PositionEncodingKind::UTF16);
        vec![utf8, utf16, PositionEncodingKind::UTF32]
    }

    /// The encoding a server chose. UTF-16 if it did not say, or said something unknown.
    pub fn chosen(capabilities: &ServerCapabilities) -> Self {
        match capabilities
            .position_encoding
            .as_ref()
            .map(|kind| kind.as_str())
        {
            Some("utf-8") => Self::Utf8,
            Some("utf-32") => Self::Utf32,
            _ => Self::Utf16,
        }
    }

    /// How many code units `text` is.
    fn units(self, text: &str) -> usize {
        match self {
            Self::Utf8 => text.len(),
            Self::Utf16 => text.encode_utf16().count(),
            Self::Utf32 => text.chars().count(),
        }
    }

    /// The position of the byte `offset` of `text`. An offset past the end is the end, and
    /// one inside a character is the start of that character.
    pub fn position(self, text: &str, offset: usize) -> Position {
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let before = &text[..offset];
        let line = before.bytes().filter(|byte| *byte == b'\n').count();
        let line_start = before.rfind('\n').map_or(0, |at| at + 1);
        let character = self.units(&before[line_start..]);
        Position::new(to_u32(line), to_u32(character))
    }

    /// The byte offset of `position` in `text`. A line past the last one is the end of the
    /// text; a character past the end of its line is the end of that line, and one inside a
    /// character is the start of that character.
    pub fn offset(self, text: &str, position: Position) -> usize {
        let mut line_start = 0;
        for _ in 0..position.line {
            match text[line_start..].find('\n') {
                Some(end) => line_start += end + 1,
                None => return text.len(),
            }
        }
        let line = text[line_start..].split('\n').next().unwrap_or_default();
        let mut units = 0;
        for (at, character) in line.char_indices() {
            units += self.units(character.encode_utf8(&mut [0; 4]));
            if units > position.character as usize {
                return line_start + at;
            }
        }
        line_start + line.len()
    }
}

fn to_u32(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use PositionEncoding::{Utf8, Utf16, Utf32};

    /// é is two bytes, € three, 😀 four (and two UTF-16 units).
    const TEXT: &str = "héllo\n€ 😀 x\n\nend";

    #[test]
    fn offsets_become_positions_in_the_encoding_and_back() {
        let at = |needle: &str| TEXT.find(needle).unwrap();
        // (offset, line, character in UTF-8, UTF-16, UTF-32)
        let places = [
            (0, 0, 0, 0, 0),
            (at("llo"), 0, 3, 2, 2),
            (at("\n"), 0, 6, 5, 5),
            (at("€"), 1, 0, 0, 0),
            (at("😀"), 1, 4, 2, 2),
            (at(" x"), 1, 8, 4, 3),
            (at("x"), 1, 9, 5, 4),
            (at("\n\n") + 1, 2, 0, 0, 0),
            (at("end"), 3, 0, 0, 0),
            (TEXT.len(), 3, 3, 3, 3),
        ];
        for (offset, line, utf8, utf16, utf32) in places {
            for (encoding, character) in [(Utf8, utf8), (Utf16, utf16), (Utf32, utf32)] {
                let position = Position::new(line, character);
                let what = format!("{encoding:?} at {offset}");
                assert_eq!(encoding.position(TEXT, offset), position, "{what}");
                assert_eq!(encoding.offset(TEXT, position), offset, "{what}");
            }
        }
    }

    #[test]
    fn places_that_are_not_in_the_text_are_brought_into_it() {
        let smiley = TEXT.find('😀').unwrap();
        // Inside a character: its start, from both sides.
        assert_eq!(Utf16.position(TEXT, smiley + 2), Position::new(1, 2));
        assert_eq!(Utf16.offset(TEXT, Position::new(1, 3)), smiley);
        assert_eq!(Utf8.offset(TEXT, Position::new(0, 2)), 1);
        // Past the end of a line: its end, not the next line.
        assert_eq!(Utf16.offset(TEXT, Position::new(0, 99)), 6);
        assert_eq!(
            Utf16.offset(TEXT, Position::new(2, 1)),
            TEXT.find("end").unwrap() - 1
        );
        // Past the end of the text: its end.
        assert_eq!(Utf16.offset(TEXT, Position::new(9, 0)), TEXT.len());
        assert_eq!(Utf16.position(TEXT, 999), Position::new(3, 3));
        assert_eq!(Utf16.offset("", Position::new(0, 0)), 0);
    }

    #[test]
    fn the_encoding_is_the_one_the_server_chose_or_utf_16() {
        let chose = |kind: Option<PositionEncodingKind>| {
            PositionEncoding::chosen(&ServerCapabilities {
                position_encoding: kind,
                ..ServerCapabilities::default()
            })
        };
        assert_eq!(chose(None), Utf16);
        assert_eq!(chose(Some(PositionEncodingKind::UTF8)), Utf8);
        assert_eq!(chose(Some(PositionEncodingKind::UTF16)), Utf16);
        assert_eq!(chose(Some(PositionEncodingKind::UTF32)), Utf32);
        assert_eq!(chose(Some(PositionEncodingKind::new("ebcdic"))), Utf16);
        assert_eq!(PositionEncoding::offered()[0], PositionEncodingKind::UTF8);
    }
}
