//! Inlay hints: the texts a server would have shown inside the lines of a document, such
//! as the type of a variable or the name of a parameter.

use lsp_types::{
    InlayHint, InlayHintLabel, InlayHintLabelPartTooltip, InlayHintTooltip, OneOf, Position,
    ServerCapabilities,
};
use serde_json::Value;

/// Whether a server answers `textDocument/inlayHint`.
pub fn provides_inlay_hints(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.inlay_hint_provider,
        None | Some(OneOf::Left(false))
    )
}

/// A hint a server gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlayHintFound {
    /// Where it goes, in the server's units.
    pub position: Position,
    /// What it says, with the space the server wants before or after it.
    pub text: String,
    /// More about it, if the server says, as plain text.
    pub tooltip: Option<String>,
}

/// The hints of an answer to `textDocument/inlayHint`, in the order of the server. Empty
/// for no answer or something that is not one; a hint that says nothing is left out.
pub fn inlay_hints(result: Value) -> Vec<InlayHintFound> {
    let Value::Array(hints) = result else {
        return Vec::new();
    };
    // One that cannot be read does not take the others with it.
    let hint = |hint: Value| {
        let hint: InlayHint = serde_json::from_value(hint).ok()?;
        let of_hint = hint.tooltip.map(|tooltip| match tooltip {
            InlayHintTooltip::String(text) => text,
            InlayHintTooltip::MarkupContent(markup) => markup.value,
        });
        let (label, of_parts) = match hint.label {
            InlayHintLabel::String(label) => (label, None),
            InlayHintLabel::LabelParts(parts) => {
                let label: String = parts.iter().map(|part| part.value.as_str()).collect();
                let said = parts.into_iter().filter_map(|part| match part.tooltip? {
                    InlayHintLabelPartTooltip::String(text) => Some(text),
                    InlayHintLabelPartTooltip::MarkupContent(markup) => Some(markup.value),
                });
                let said: Vec<String> = said.collect();
                (label, (!said.is_empty()).then(|| said.join("\n\n")))
            }
        };
        if label.trim().is_empty() {
            return None;
        }
        let before = if hint.padding_left == Some(true) {
            " "
        } else {
            ""
        };
        let after = if hint.padding_right == Some(true) {
            " "
        } else {
            ""
        };
        Some(InlayHintFound {
            position: hint.position,
            text: format!("{before}{label}{after}"),
            tooltip: of_hint.or(of_parts).filter(|it| !it.trim().is_empty()),
        })
    };
    hints.into_iter().filter_map(hint).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn hints_are_read_with_their_space_and_what_is_said_of_them() {
        let at = |line: u32, character: u32| json!({"line": line, "character": character});
        let found = inlay_hints(json!([
            {"position": at(0, 7), "label": ": u32", "kind": 1},
            {
                "position": at(2, 9), "kind": 2, "paddingLeft": true, "paddingRight": true,
                "label": [{"value": "cards", "tooltip": "How many."}, {"value": ":"}],
            },
            {"position": at(3, 0), "label": "x", "tooltip": {"kind": "markdown", "value": "**x**"}},
            {"position": at(4, 0), "label": " "},
            {"position": "nowhere", "label": "lost"},
        ]));
        let hint = |line: u32, character: u32, text: &str, tooltip: Option<&str>| InlayHintFound {
            position: Position::new(line, character),
            text: text.into(),
            tooltip: tooltip.map(Into::into),
        };
        let read = [
            hint(0, 7, ": u32", None),
            hint(2, 9, " cards: ", Some("How many.")),
            hint(3, 0, "x", Some("**x**")),
        ];
        assert_eq!(found, read);
        assert_eq!(inlay_hints(Value::Null), []);
        assert_eq!(inlay_hints(json!({"what": 1})), []);

        let provides = |capabilities: Value| {
            provides_inlay_hints(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(provides(json!({"inlayHintProvider": true})));
        assert!(provides(
            json!({"inlayHintProvider": {"resolveProvider": true}})
        ));
        assert!(!provides(json!({"inlayHintProvider": false})));
        assert!(!provides(json!({})));
        // And this client says that it can be told to ask again.
        let client = serde_json::to_value(crate::client_capabilities()).unwrap();
        assert_eq!(client["workspace"]["inlayHint"]["refreshSupport"], true);
        assert!(client["textDocument"]["inlayHint"].is_object());
    }
}
