//! Document highlights: where a server says the symbol at a place is used in its file.

use lsp_types::{DocumentHighlight, DocumentHighlightKind, OneOf, Range, ServerCapabilities};
use serde_json::Value;

/// Whether a server answers `textDocument/documentHighlight`.
pub fn provides_document_highlight(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.document_highlight_provider,
        None | Some(OneOf::Left(false))
    )
}

/// The uses of an answer to `textDocument/documentHighlight`: where each is, in the
/// server's units, and whether it is one that writes the symbol, if the server says. Empty
/// for no answer or something that is not one.
pub fn document_highlights(result: Value) -> Vec<(Range, bool)> {
    let uses: Vec<DocumentHighlight> = serde_json::from_value(result).unwrap_or_default();
    let written = |it: &DocumentHighlight| it.kind == Some(DocumentHighlightKind::WRITE);
    uses.iter().map(|it| (it.range, written(it))).collect()
}

#[cfg(test)]
mod tests {
    use lsp_types::Position;
    use serde_json::json;

    use super::*;

    #[test]
    fn an_answer_says_where_a_symbol_is_used_and_which_uses_write_it() {
        let range = |line: u32| Range::new(Position::new(line, 1), Position::new(line, 4));
        let answer = json!([
            {"range": range(0), "kind": 3},
            {"range": range(2), "kind": 2},
            {"range": range(5), "kind": 1},
            {"range": range(7)},
        ]);
        let uses = [
            (range(0), true),
            (range(2), false),
            (range(5), false),
            (range(7), false),
        ];
        assert_eq!(document_highlights(answer), uses);
        assert_eq!(document_highlights(Value::Null), []);
        assert_eq!(document_highlights(json!({"what": 1})), []);

        let provides = |capabilities: Value| {
            provides_document_highlight(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(provides(json!({"documentHighlightProvider": true})));
        assert!(provides(json!({"documentHighlightProvider": {}})));
        assert!(!provides(json!({"documentHighlightProvider": false})));
        assert!(!provides(json!({})));
    }
}
