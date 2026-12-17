//! Hover: what a server has to say about a place in a document.

use lsp_types::{
    Hover, HoverContents, HoverProviderCapability, MarkedString, MarkupKind, ServerCapabilities,
};
use serde_json::Value;

/// Whether a server answers `textDocument/hover`.
pub fn provides_hover(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.hover_provider,
        None | Some(HoverProviderCapability::Simple(false))
    )
}

/// What a server says about a place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverText {
    pub text: String,
    /// Whether it is Markdown, or else plain text.
    pub markdown: bool,
}

/// The text of an answer to `textDocument/hover`, in whichever of its forms it came: plain
/// text and Markdown as they are, and a piece of code between lines of three backticks,
/// the first with its language, as Markdown writes code. `None` for no answer, an empty
/// one, or something that is not one.
pub fn hover_text(result: Value) -> Option<HoverText> {
    let hover: Hover = serde_json::from_value(result).ok()?;
    let marked = |marked: MarkedString| match marked {
        MarkedString::String(text) => text,
        MarkedString::LanguageString(code) => {
            format!("```{}\n{}\n```", code.language, code.value)
        }
    };
    // The forms without a kind, from before there was one, are Markdown.
    let markdown = match &hover.contents {
        HoverContents::Markup(markup) => markup.kind == MarkupKind::Markdown,
        HoverContents::Scalar(_) | HoverContents::Array(_) => true,
    };
    let text = match hover.contents {
        HoverContents::Markup(markup) => markup.value,
        HoverContents::Scalar(one) => marked(one),
        HoverContents::Array(several) => {
            let parts: Vec<String> = several.into_iter().map(marked).collect();
            parts.join("\n\n")
        }
    };
    (!text.trim().is_empty()).then_some(HoverText { text, markdown })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_answer_is_read_in_each_of_its_forms() {
        let hover = |contents: Value| hover_text(json!({"contents": contents}));
        let plain = hover(json!({"kind": "plaintext", "value": "plain"})).unwrap();
        assert_eq!((plain.text.as_str(), plain.markdown), ("plain", false));
        // All the others are Markdown.
        let text = |contents: Value| {
            let hover = hover(contents)?;
            assert!(hover.markdown);
            Some(hover.text)
        };
        let markdown = json!({"kind": "markdown", "value": "**bold**\n```rust\nfn f()\n```"});
        assert_eq!(text(markdown).unwrap(), "**bold**\n```rust\nfn f()\n```");
        assert_eq!(text(json!("a string")).unwrap(), "a string");
        let code = json!({"language": "rust", "value": "fn f()"});
        assert_eq!(text(code.clone()).unwrap(), "```rust\nfn f()\n```");
        let several = text(json!(["first", code])).unwrap();
        assert_eq!(several, "first\n\n```rust\nfn f()\n```");
        // Nothing to say.
        assert_eq!(hover_text(Value::Null), None);
        assert_eq!(text(json!("  \n")), None);
        assert_eq!(text(json!([])), None);
        assert_eq!(hover_text(json!({"contents": 5})), None);
    }

    #[test]
    fn a_server_says_whether_it_answers_hover() {
        let provides =
            |capabilities: Value| provides_hover(&serde_json::from_value(capabilities).unwrap());
        assert!(provides(json!({"hoverProvider": true})));
        assert!(provides(
            json!({"hoverProvider": {"workDoneProgress": true}})
        ));
        assert!(!provides(json!({"hoverProvider": false})));
        assert!(!provides(json!({})));
    }
}
