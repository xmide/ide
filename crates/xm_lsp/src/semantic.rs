//! Semantic tokens: what a server knows each word of a document to be, which syntax alone
//! does not always tell.

use lsp_types::{
    SemanticTokensClientCapabilities, SemanticTokensFullOptions, SemanticTokensOptions,
    SemanticTokensServerCapabilities, ServerCapabilities,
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

/// What the protocol says a token may also be, which this client says it knows.
pub const TOKEN_MODIFIERS: [&str; 10] = [
    "declaration",
    "definition",
    "readonly",
    "static",
    "deprecated",
    "abstract",
    "async",
    "modification",
    "documentation",
    "defaultLibrary",
];

/// What this client says of semantic tokens: it asks for those of a whole document, in
/// the only format there is, and lays them over the colours of the syntax.
pub(crate) fn client_semantic_tokens() -> SemanticTokensClientCapabilities {
    let says = json!({
        "requests": {"full": true},
        "tokenTypes": TOKEN_TYPES,
        "tokenModifiers": TOKEN_MODIFIERS,
        "formats": ["relative"],
        "overlappingTokenSupport": false,
        "multilineTokenSupport": false,
        "augmentsSyntaxTokens": true,
    });
    serde_json::from_value(says).expect("what this client says of semantic tokens is well formed")
}

/// What a server says of its tokens, if it answers `textDocument/semanticTokens/full`.
fn told_whole(capabilities: &ServerCapabilities) -> Option<&SemanticTokensOptions> {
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
    whole.then_some(options)
}

/// The kinds of token a server tells, by the number it gives each: its legend. `None` for
/// a server that does not answer `textDocument/semanticTokens/full`.
pub fn semantic_token_types(capabilities: &ServerCapabilities) -> Option<Vec<String>> {
    let types = told_whole(capabilities)?.legend.token_types.iter();
    Some(types.map(|it| it.as_str().to_owned()).collect())
}

/// What else a server tells a token is, by the bit it gives each in
/// [`SemanticToken::modifiers`], the lowest first: the other half of its legend. Empty for
/// a server that tells no tokens.
pub fn semantic_token_modifiers(capabilities: &ServerCapabilities) -> Vec<String> {
    let legend = told_whole(capabilities).map(|options| &options.legend);
    let modifiers = legend.map_or(&[][..], |legend| &legend.token_modifiers[..]);
    modifiers.iter().map(|it| it.as_str().to_owned()).collect()
}

/// The bit a server gives the modifier called `name`, as one to look for in
/// [`SemanticToken::modifiers`]. Zero, which no token has, for one it does not tell, or
/// tells past the thirty-two a token has room for.
pub fn modifier_bit(modifiers: &[String], name: &str) -> u32 {
    let place = modifiers.iter().position(|it| it == name);
    place
        .and_then(|place| 1u32.checked_shl(place as u32))
        .unwrap_or(0)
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
    /// What else it is: a bit for each of [`semantic_token_modifiers`] that it is.
    pub modifiers: u32,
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
            modifiers: five[4],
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
        let token = |line, start, length, kind, modifiers| SemanticToken {
            line,
            start,
            length,
            kind,
            modifiers,
        };
        let read = [
            token(0, 4, 3, 2, 0),
            token(0, 9, 2, 0, 1),
            token(2, 1, 6, 7, 0),
            token(2, 1, 1, 1, 0),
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

        // What else a token is has a bit each, in the order of the legend.
        let modifiers = |provider: Value| {
            let capabilities = json!({"semanticTokensProvider": provider});
            semantic_token_modifiers(&serde_json::from_value(capabilities).unwrap())
        };
        let legend = json!({"tokenTypes": [], "tokenModifiers": ["mutable", "deprecated"]});
        let told = modifiers(json!({"legend": legend, "full": true}));
        assert_eq!(told, ["mutable", "deprecated"]);
        assert_eq!(modifier_bit(&told, "mutable"), 1);
        assert_eq!(modifier_bit(&told, "deprecated"), 2);
        assert_eq!(modifier_bit(&told, "readonly"), 0);
        let many: Vec<String> = (0..40).map(|it| format!("m{it}")).collect();
        assert_eq!(modifier_bit(&many, "m31"), 1 << 31);
        assert_eq!(modifier_bit(&many, "m32"), 0);
        assert_eq!(modifiers(json!({"legend": legend, "range": true})), [""; 0]);

        // And this client says what it reads, and that it can be told to ask again.
        let client = serde_json::to_value(crate::client_capabilities()).unwrap();
        let tokens = &client["textDocument"]["semanticTokens"];
        assert_eq!(tokens["requests"]["full"], true);
        assert_eq!(tokens["formats"], json!(["relative"]));
        assert_eq!(
            tokens["tokenTypes"].as_array().map(Vec::len),
            Some(TOKEN_TYPES.len())
        );
        assert_eq!(tokens["tokenModifiers"], json!(TOKEN_MODIFIERS));
        assert_eq!(
            client["workspace"]["semanticTokens"]["refreshSupport"],
            true
        );
    }
}
