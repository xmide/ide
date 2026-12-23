//! Signature help: what a server says of the call being written, the ways it can be made
//! and the parameter the cursor is at.

use std::ops::Range;

use lsp_types::{
    Documentation, ParameterInformation, ParameterLabel, ServerCapabilities, SignatureHelp,
    SignatureInformation,
};
use serde_json::Value;

/// The characters after which a server wants to be asked for signature help: those that
/// start a call, and those that go on with one. Empty for a server that gives none.
pub fn signature_triggers(capabilities: &ServerCapabilities) -> Vec<char> {
    let Some(options) = &capabilities.signature_help_provider else {
        return Vec::new();
    };
    let said = [&options.trigger_characters, &options.retrigger_characters];
    let said = said.into_iter().flatten().flatten();
    said.filter_map(|it| it.chars().next()).collect()
}

/// Whether a server answers `textDocument/signatureHelp`.
pub fn provides_signature_help(capabilities: &ServerCapabilities) -> bool {
    capabilities.signature_help_provider.is_some()
}

/// One way a call can be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// As it is written: `deal(cards: number, to: string)`.
    pub label: String,
    /// The bytes of the label that are the parameter the cursor is at, if it is at one.
    pub parameter: Option<Range<usize>>,
    /// What is said of that parameter and of the call, in that order.
    pub documentation: Option<String>,
}

fn said(documentation: Option<Documentation>) -> Option<String> {
    let text = match documentation? {
        Documentation::String(text) => text,
        Documentation::MarkupContent(markup) => markup.value,
    };
    (!text.trim().is_empty()).then_some(text)
}

/// Where a parameter is in the label of its signature: where the server says, in UTF-16
/// units, or where its own words are.
fn place(label: &str, parameter: &ParameterInformation) -> Option<Range<usize>> {
    match &parameter.label {
        ParameterLabel::Simple(words) => {
            let start = label.find(words.as_str()).filter(|_| !words.is_empty())?;
            Some(start..start + words.len())
        }
        ParameterLabel::LabelOffsets([start, end]) => {
            let byte = |units: u32| {
                let mut left = units as usize;
                let before = label.chars().take_while(|c| {
                    let fits = left >= c.len_utf16();
                    left = left.saturating_sub(c.len_utf16());
                    fits
                });
                before.map(char::len_utf8).sum::<usize>()
            };
            let (start, end) = (byte(*start), byte(*end));
            (start < end).then_some(start..end)
        }
    }
}

fn signature(given: SignatureInformation, active: Option<u32>) -> Signature {
    let active = given.active_parameter.or(active).unwrap_or(0) as usize;
    let parameter = given.parameters.unwrap_or_default().into_iter().nth(active);
    let at = parameter.as_ref().and_then(|it| place(&given.label, it));
    let about = [
        parameter.and_then(|it| said(it.documentation)),
        said(given.documentation),
    ];
    let about: Vec<String> = about.into_iter().flatten().collect();
    Signature {
        label: given.label,
        parameter: at,
        documentation: (!about.is_empty()).then(|| about.join("\n\n")),
    }
}

/// The signatures of an answer to `textDocument/signatureHelp`, and which of them the
/// server takes the call to be. `None` for no answer, one without signatures, or something
/// that is not one: the cursor is in no call.
pub fn signature_help(result: Value) -> Option<(Vec<Signature>, usize)> {
    let help: SignatureHelp = serde_json::from_value(result).ok()?;
    let active = help.active_parameter;
    let signatures = help.signatures.into_iter();
    let signatures: Vec<Signature> = signatures.map(|it| signature(it, active)).collect();
    let chosen = help.active_signature.unwrap_or(0) as usize;
    let last = signatures.len().checked_sub(1)?;
    Some((signatures, chosen.min(last)))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_answer_says_how_the_call_is_made_and_which_parameter_is_next() {
        let deal = json!({
            "label": "d\u{e9}al(cards: number, to: string)",
            "documentation": {"kind": "markdown", "value": "Deals the **cards**."},
            "parameters": [
                {"label": "cards: number", "documentation": "How many."},
                // `é` is one of the server's units, and two bytes.
                {"label": [20, 30]},
            ],
        });
        let all =
            json!({"label": "deal(all)", "parameters": [{"label": "all"}], "activeParameter": 0});
        let read = |active: Value| {
            let help = json!({
                "signatures": [deal, all], "activeSignature": 1, "activeParameter": active,
            });
            let (signatures, chosen) = signature_help(help).unwrap();
            assert_eq!(chosen, 1);
            let marked = |it: &Signature| it.parameter.clone().map(|at| it.label[at].to_owned());
            let first = (marked(&signatures[0]), signatures[0].documentation.clone());
            (first, marked(&signatures[1]))
        };
        let words =
            |parameter: &str, about: &str| (Some(parameter.to_owned()), Some(about.to_owned()));
        let all = Some("all".to_owned());
        let first = words("cards: number", "How many.\n\nDeals the **cards**.");
        assert_eq!(read(json!(0)), (first.clone(), all.clone()));
        // A signature may say its own; without any, it is the first.
        assert_eq!(
            read(json!(1)),
            (words("to: string", "Deals the **cards**."), all.clone())
        );
        assert_eq!(read(Value::Null), (first, all.clone()));
        // Past the last one, none is marked.
        let past = (None, Some("Deals the **cards**.".to_owned()));
        assert_eq!(read(json!(2)), (past, all));

        // In no call, and what is no answer.
        assert_eq!(signature_help(Value::Null), None);
        assert_eq!(signature_help(json!({"signatures": []})), None);
        assert_eq!(signature_help(json!("what")), None);
        // A signature that is past the last is the last.
        let help = json!({"signatures": [{"label": "one()"}], "activeSignature": 4});
        let one = Signature {
            label: "one()".into(),
            parameter: None,
            documentation: None,
        };
        assert_eq!(signature_help(help), Some((vec![one], 0)));
    }

    #[test]
    fn a_server_says_after_which_characters_it_gives_signatures() {
        let says = |capabilities: Value| {
            let capabilities = serde_json::from_value(capabilities).unwrap();
            (
                provides_signature_help(&capabilities),
                signature_triggers(&capabilities),
            )
        };
        assert_eq!(says(json!({})), (false, vec![]));
        assert_eq!(says(json!({"signatureHelpProvider": {}})), (true, vec![]));
        let both = json!({"signatureHelpProvider": {
            "triggerCharacters": ["(", ""], "retriggerCharacters": [","],
        }});
        assert_eq!(says(both), (true, vec!['(', ',']));
        // And this client says that it marks the parameter by where the server says.
        let client = serde_json::to_value(crate::client_capabilities()).unwrap();
        let signature = &client["textDocument"]["signatureHelp"]["signatureInformation"];
        assert_eq!(
            signature["parameterInformation"]["labelOffsetSupport"],
            true
        );
        assert_eq!(signature["activeParameterSupport"], true);
    }
}
