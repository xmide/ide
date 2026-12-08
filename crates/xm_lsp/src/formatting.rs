//! Format document: the changes a server wants made to a whole document.

use std::ops::Range;

use lsp_types::{OneOf, ServerCapabilities, TextEdit};
use serde_json::Value;

use crate::PositionEncoding;

/// Whether a server answers `textDocument/formatting`.
pub fn provides_formatting(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.document_formatting_provider,
        None | Some(OneOf::Left(false))
    )
}

/// The replacements of an answer to `textDocument/formatting`, as ranges of bytes of
/// `text`, the text the server was asked about, in the order of the text. Empty for no
/// answer, something that is not one, or replacements that overlap, which no server may
/// send.
pub fn formatting_edits(
    result: Value,
    text: &str,
    encoding: PositionEncoding,
) -> Vec<(Range<usize>, String)> {
    let edits: Vec<TextEdit> = serde_json::from_value(result).unwrap_or_default();
    let offsets = |edit: TextEdit| {
        let start = encoding.offset(text, edit.range.start);
        let end = encoding.offset(text, edit.range.end).max(start);
        (start..end, edit.new_text)
    };
    let mut edits: Vec<(Range<usize>, String)> = edits.into_iter().map(offsets).collect();
    // Stable: what is written at one place stays in the order the server gave.
    edits.sort_by_key(|(range, _)| range.start);
    let overlap = edits.windows(2).any(|pair| pair[1].0.start < pair[0].0.end);
    match overlap {
        true => Vec::new(),
        false => edits,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn edit(from: (u32, u32), to: (u32, u32), text: &str) -> Value {
        let position = |(line, character)| json!({"line": line, "character": character});
        json!({"range": {"start": position(from), "end": position(to)}, "newText": text})
    }

    #[test]
    fn an_answer_is_read_in_the_order_of_the_text() {
        // `é` is two bytes and one of the server's units.
        let text = "é  one\ntwo\n";
        let read = |result: Value| formatting_edits(result, text, PositionEncoding::Utf16);
        let answer = json!([
            edit((1, 0), (1, 0), "  "),
            edit((0, 1), (0, 3), " "),
            edit((1, 0), (1, 0), "- "),
        ]);
        let expected = [(2..4, " "), (8..8, "  "), (8..8, "- ")];
        assert_eq!(
            read(answer),
            expected.map(|(range, text)| (range, text.to_string()))
        );
        // Nothing to change, and what cannot be made.
        assert_eq!(read(Value::Null), []);
        assert_eq!(read(json!([])), []);
        assert_eq!(read(json!({"what": 1})), []);
        let overlapping = json!([edit((0, 0), (0, 3), "a"), edit((0, 2), (1, 0), "b")]);
        assert_eq!(read(overlapping), []);
    }

    #[test]
    fn a_server_says_whether_it_formats() {
        let provides = |capabilities: Value| {
            provides_formatting(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(provides(json!({"documentFormattingProvider": true})));
        assert!(provides(
            json!({"documentFormattingProvider": {"workDoneProgress": true}})
        ));
        assert!(!provides(json!({"documentFormattingProvider": false})));
        assert!(!provides(json!({})));
    }
}
