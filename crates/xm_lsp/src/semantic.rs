//! Semantic tokens: what a server knows each word of a document to be, which syntax alone
//! does not always tell.

use lsp_types::{
    SemanticTokensClientCapabilities, SemanticTokensFullOptions, SemanticTokensServerCapabilities,
    ServerCapabilities,
};
use serde_json::{Value, json};

/// The kinds of token the protocol names, which this client says it knows.
pub const TOKEN_TYPES: [&str; 23] = [
    "namespace",
    "type",
    "class",
    "enum",
    "interface",
    "struct",
    "typeParameter",
    "parameter",
    "variable",
    "property",
    "enumMember",
    "event",
    "function",
    "method",
    "macro",
    "keyword",
    "modifier",
    "comment",
    "string",
    "number",
    "regexp",
    "operator",
    "decorator",
];

/// What this client says of semantic tokens: it asks for those of a whole document, in
/// the only format there is, and lays them over the colours of the syntax.
pub(crate) fn client_semantic_tokens() -> SemanticTokensClientCapabilities {
    let says = json!({
        "requests": {"full": true},
        "tokenTypes": TOKEN_TYPES,
        "tokenModifiers": [],
        "formats": ["relative"],
        "overlappingTokenSupport": false,
        "multilineTokenSupport": false,
        "augmentsSyntaxTokens": true,
    });
    serde_json::from_value(says).expect("what this client says of semantic tokens is well formed")
}

/// The kinds of token a server tells, by the number it gives each: its legend. `None` for
/// a server that does not answer `textDocument/semanticTokens/full`.
pub fn semantic_token_types(capabilities: &ServerCapabilities) -> Option<Vec<String>> {
    let options = match capabilities.semantic_tokens_provider.as_ref()? {
        SemanticTokensServerCapabilities::SemanticTokensOptions(options) => options,
        SemanticTokensServerCapabilities::SemanticTokensRegistrationOptions(registration) => {
            &registration.semantic_tokens_options
        }
    };
    let whole = !matches!(
        options.full,
        None | Some(SemanticTokensFullOptions::Bool(false))
    );
    let types = options.legend.token_types.iter();
    whole.then(|| types.map(|it| it.as_str().to_owned()).collect())
}

/// A word of a document and the kind of token it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemanticToken {
    /// Where it starts, and how long it is, in the server's units: it is on one line.
    pub line: u32,
    pub start: u32,
    pub length: u32,
    /// Which of the server's kinds: an index of [`semantic_token_types`].
    pub kind: u32,
}

/// The tokens of an answer to `textDocument/semanticTokens/full`, in the order of the
/// text: the answer gives each from where the one before starts. Empty for no answer or
/// something that is not one.
pub fn semantic_tokens(result: &Value) -> Vec<SemanticToken> {
    let data = result["data"].as_array().map_or(&[][..], Vec::as_slice);
    let numbers: Vec<u32> = data
        .iter()
        .map_while(Value::as_u64)
        .map(|it| it as u32)
        .collect();
    let (mut line, mut start) = (0, 0);
    let token = |five: &[u32; 5]| {
        // On another line it starts from the beginning of that one.
        start = if five[0] == 0 {
            start + five[1]
        } else {
            five[1]
        };
        line += five[0];
        SemanticToken {
            line,
            start,
            length: five[2],
            kind: five[3],
        }
    };
    numbers.as_chunks::<5>().0.iter().map(token).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_read_from_where_the_one_before_starts() {
        let answer = json!({"resultId": "1", "data": [
            0, 4, 3, 2, 0,
            0, 5, 2, 0, 1,
            2, 1, 6, 7, 0,
            0, 0, 1, 1, 0,
            9,
        ]});
        let token = |line, start, length, kind| SemanticToken {
            line,
            start,
            length,
            kind,
        };
        let read = [
            token(0, 4, 3, 2),
            token(0, 9, 2, 0),
            token(2, 1, 6, 7),
            token(2, 1, 1, 1),
        ];
        assert_eq!(semantic_tokens(&answer), read);
        assert_eq!(semantic_tokens(&Value::Null), []);
        assert_eq!(semantic_tokens(&json!({"data": "x"})), []);
        assert_eq!(semantic_tokens(&json!({"data": [0, 1, 2, "x", 0]})), []);
    }

    #[test]
    fn a_server_says_which_kinds_of_token_it_tells() {
        let types = |provider: Value| {
            let capabilities = json!({"semanticTokensProvider": provider});
            semantic_token_types(&serde_json::from_value(capabilities).unwrap())
        };
        let legend = json!({"tokenTypes": ["type", "lifetime"], "tokenModifiers": []});
        let both = Some(vec!["type".to_owned(), "lifetime".to_owned()]);
        assert_eq!(types(json!({"legend": legend, "full": true})), both);
        assert_eq!(
            types(json!({"legend": legend, "full": {"delta": true}})),
            both
        );
        // One that only tells a range of a document is not asked.
        assert_eq!(types(json!({"legend": legend, "range": true})), None);
        assert_eq!(types(json!({"legend": legend, "full": false})), None);
        assert_eq!(semantic_token_types(&ServerCapabilities::default()), None);

        // And this client says what it reads, and that it can be told to ask again.
        let client = serde_json::to_value(crate::client_capabilities()).unwrap();
        let tokens = &client["textDocument"]["semanticTokens"];
        assert_eq!(tokens["requests"]["full"], true);
        assert_eq!(tokens["formats"], json!(["relative"]));
        assert_eq!(
            tokens["tokenTypes"].as_array().map(Vec::len),
            Some(TOKEN_TYPES.len())
        );
        assert_eq!(
            client["workspace"]["semanticTokens"]["refreshSupport"],
            true
        );
    }
}
