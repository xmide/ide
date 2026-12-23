//! The symbols of a document: what a server answers to `textDocument/documentSymbol`.

use lsp_types::{DocumentSymbol, OneOf, Range, ServerCapabilities, SymbolInformation, SymbolKind};
use serde_json::Value;

/// Whether a server answers `textDocument/documentSymbol`.
pub fn provides_document_symbols(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.document_symbol_provider,
        None | Some(OneOf::Left(false))
    )
}

/// A symbol of a document, in the tree of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSymbolFound {
    pub name: String,
    /// More about it, such as its signature, if the server says.
    pub detail: Option<String>,
    pub kind: SymbolKind,
    /// All of it, in the server's units: what the cursor is in when it is in the symbol.
    pub range: Range,
    /// Its name: where to go to.
    pub selection: Range,
    /// How many symbols it is inside of.
    pub depth: usize,
}

fn nested(symbols: Vec<DocumentSymbol>, depth: usize, found: &mut Vec<DocumentSymbolFound>) {
    let mut symbols = symbols;
    symbols.sort_by_key(|it| (it.range.start, std::cmp::Reverse(it.range.end)));
    for symbol in symbols {
        found.push(DocumentSymbolFound {
            name: symbol.name,
            detail: symbol.detail.filter(|it| !it.is_empty()),
            kind: symbol.kind,
            range: symbol.range,
            selection: symbol.selection_range,
            depth,
        });
        nested(symbol.children.unwrap_or_default(), depth + 1, found);
    }
}

/// The symbols of an answer to `textDocument/documentSymbol`, each after the one it is in
/// and before those in it, in the order of the text. The answer comes as a tree, or in
/// the older form as a list, where a symbol is in those whose place contains its own.
/// Empty for no answer or something that is not one.
pub fn document_symbols(result: Value) -> Vec<DocumentSymbolFound> {
    let mut found = Vec::new();
    if let Ok(symbols) = serde_json::from_value::<Vec<DocumentSymbol>>(result.clone()) {
        nested(symbols, 0, &mut found);
        return found;
    }
    let mut flat: Vec<SymbolInformation> = serde_json::from_value(result).unwrap_or_default();
    flat.sort_by_key(|it| {
        (
            it.location.range.start,
            std::cmp::Reverse(it.location.range.end),
        )
    });
    // The symbols the one at hand is in, the outermost first.
    let mut around: Vec<Range> = Vec::new();
    for symbol in flat {
        let range = symbol.location.range;
        while around.last().is_some_and(|it| it.end < range.end) {
            around.pop();
        }
        found.push(DocumentSymbolFound {
            name: symbol.name,
            detail: None,
            kind: symbol.kind,
            range,
            // The older form does not say where the name is.
            selection: Range::new(range.start, range.start),
            depth: around.len(),
        });
        around.push(range);
    }
    found
}

#[cfg(test)]
mod tests {
    use lsp_types::Position;
    use serde_json::json;

    use super::*;

    fn range(from: (u32, u32), to: (u32, u32)) -> Range {
        Range::new(Position::new(from.0, from.1), Position::new(to.0, to.1))
    }

    /// The names of the symbols, each after as many dots as it is deep.
    fn tree(found: &[DocumentSymbolFound]) -> Vec<String> {
        let line = |it: &DocumentSymbolFound| format!("{}{}", ".".repeat(it.depth), it.name);
        found.iter().map(line).collect()
    }

    #[test]
    fn a_tree_of_symbols_is_read_in_the_order_of_the_text() {
        let symbol = |name: &str, lines: (u32, u32), children: Value| {
            json!({
                "name": name, "kind": 12, "detail": "",
                "range": range((lines.0, 0), (lines.1, 1)),
                "selectionRange": range((lines.0, 3), (lines.0, 6)),
                "children": children,
            })
        };
        let inner = json!([
            symbol("late", (7, 8), json!([])),
            symbol("early", (5, 6), Value::Null)
        ]);
        let mut deck = symbol("Deck", (4, 9), inner);
        deck["detail"] = json!("struct");
        let found = document_symbols(json!([deck, symbol("first", (0, 2), Value::Null)]));
        assert_eq!(tree(&found), ["first", "Deck", ".early", ".late"]);
        assert_eq!(found[1].detail.as_deref(), Some("struct"));
        assert_eq!(found[2].detail, None);
        assert_eq!(found[2].kind, SymbolKind::FUNCTION);
        assert_eq!(found[2].range, range((5, 0), (6, 1)));
        assert_eq!(found[2].selection, range((5, 3), (5, 6)));
    }

    #[test]
    fn a_list_of_symbols_is_a_tree_by_what_contains_what() {
        let symbol = |name: &str, from: (u32, u32), to: (u32, u32)| {
            let location = json!({"uri": "file:///a.card", "range": range(from, to)});
            json!({"name": name, "kind": 5, "location": location, "containerName": "x"})
        };
        let found = document_symbols(json!([
            symbol("method", (2, 4), (3, 5)),
            symbol("after", (9, 0), (9, 4)),
            symbol("Type", (1, 0), (6, 1)),
            symbol("deep", (2, 8), (2, 12)),
            symbol("other", (4, 4), (5, 5)),
        ]));
        assert_eq!(
            tree(&found),
            ["Type", ".method", "..deep", ".other", "after"]
        );
        assert_eq!(found[1].selection, range((2, 4), (2, 4)));

        assert_eq!(document_symbols(Value::Null), []);
        assert_eq!(document_symbols(json!([])), []);
        assert_eq!(document_symbols(json!({"what": 1})), []);
    }

    #[test]
    fn a_server_says_whether_it_knows_the_symbols_of_a_document() {
        let provides = |capabilities: Value| {
            provides_document_symbols(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(provides(json!({"documentSymbolProvider": true})));
        assert!(provides(json!({"documentSymbolProvider": {"label": "x"}})));
        assert!(!provides(json!({"documentSymbolProvider": false})));
        assert!(!provides(json!({})));
        // And this client says that it reads a tree.
        let client = serde_json::to_value(crate::client_capabilities()).unwrap();
        let symbols = &client["textDocument"]["documentSymbol"];
        assert_eq!(symbols["hierarchicalDocumentSymbolSupport"], true);
    }
}
