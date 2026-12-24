//! Completion: what a server says could be written at a place in a document.

use std::ops::Range;

use lsp_types::{
    CompletionItem, CompletionResponse, CompletionTextEdit, InsertTextFormat, ServerCapabilities,
};
use serde_json::Value;

use crate::PositionEncoding;

/// Whether a server answers `textDocument/completion`.
pub fn provides_completion(capabilities: &ServerCapabilities) -> bool {
    capabilities.completion_provider.is_some()
}

/// The characters that, once typed, are a reason to ask a server for completions, besides
/// the letters of a word: the `.` after a value, the `::` after a module.
pub fn completion_triggers(capabilities: &ServerCapabilities) -> Vec<char> {
    let options = capabilities.completion_provider.as_ref();
    let triggers = options.and_then(|options| options.trigger_characters.as_ref());
    let one_char = |trigger: &String| {
        let mut chars = trigger.chars();
        chars.next().filter(|_| chars.next().is_none())
    };
    triggers.map_or_else(Vec::new, |all| all.iter().filter_map(one_char).collect())
}

/// One thing a server says could be written, with its ranges as byte offsets of the
/// document's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completed {
    /// What a list shows.
    pub label: String,
    /// More about it, to show next to the label: a type, a module.
    pub detail: Option<String>,
    /// What the typed text is matched with.
    pub filter: String,
    /// What choosing it writes, and in place of what.
    pub edit: (Range<usize>, String),
    /// Whether what it writes is a snippet, with places to fill in (`$1`, `${2:name}`),
    /// which the client said it takes; else it is written as it is.
    pub is_snippet: bool,
    /// Other replacements that come with it, elsewhere in the text: an import.
    pub additional: Vec<(Range<usize>, String)>,
}

/// The items of an answer to `textDocument/completion` asked at the byte `place` of
/// `text`, in the order the server wants them (by `sortText`, else by label). An answer
/// can be a list of items or an object holding one. An item that does not say what it
/// replaces is written in place of the word that ends at `place`; one that gives a range
/// to insert at and another to replace uses the first, which leaves what is after the
/// cursor. Empty for no answer or something that is not one.
pub fn completion_items(
    result: Value,
    text: &str,
    encoding: PositionEncoding,
    place: usize,
) -> Vec<Completed> {
    let mut items = match serde_json::from_value(result) {
        Ok(Some(CompletionResponse::Array(items))) => items,
        Ok(Some(CompletionResponse::List(list))) => list.items,
        Ok(None) | Err(_) => return Vec::new(),
    };
    let key = |item: &CompletionItem| item.sort_text.clone().unwrap_or_else(|| item.label.clone());
    items.sort_by_cached_key(key);

    let place = place.min(text.len());
    let in_word = |c: &char| c.is_alphanumeric() || *c == '_';
    let line = text[..place].rsplit('\n').next().unwrap_or_default();
    let word: usize = line
        .chars()
        .rev()
        .take_while(in_word)
        .map(char::len_utf8)
        .sum();
    let offsets = |range: lsp_types::Range| {
        let start = encoding.offset(text, range.start);
        start..encoding.offset(text, range.end).max(start)
    };
    let completed = |item: CompletionItem| {
        let edit = match item.text_edit {
            Some(CompletionTextEdit::Edit(edit)) => (offsets(edit.range), edit.new_text),
            Some(CompletionTextEdit::InsertAndReplace(edit)) => {
                (offsets(edit.insert), edit.new_text)
            }
            None => {
                let written = item.insert_text.unwrap_or_else(|| item.label.clone());
                (place - word..place, written)
            }
        };
        let additional = item.additional_text_edits.unwrap_or_default();
        Completed {
            is_snippet: item.insert_text_format == Some(InsertTextFormat::SNIPPET),
            filter: item.filter_text.unwrap_or_else(|| item.label.clone()),
            label: item.label,
            detail: item.detail,
            edit,
            additional: additional
                .into_iter()
                .map(|edit| (offsets(edit.range), edit.new_text))
                .collect(),
        }
    };
    items.into_iter().map(completed).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_server_says_whether_and_when_it_completes() {
        let capabilities =
            |value: Value| -> ServerCapabilities { serde_json::from_value(value).unwrap() };
        let none = capabilities(json!({}));
        assert!(!provides_completion(&none));
        assert_eq!(completion_triggers(&none), []);
        let plain = capabilities(json!({"completionProvider": {}}));
        assert!(provides_completion(&plain));
        assert_eq!(completion_triggers(&plain), []);
        // A trigger of several characters is not something one key types.
        let triggers = json!({"completionProvider": {"triggerCharacters": [".", "::", "é", ""]}});
        assert_eq!(completion_triggers(&capabilities(triggers)), ['.', 'é']);
    }

    #[test]
    fn items_come_sorted_with_their_edits_as_offsets() {
        // `wö` is being typed on the second line: the cursor is after it.
        let text = "use a;\nlet x = wö";
        let place = text.len();
        let at = |line: u32, from: u32, to: u32| json!({"start": {"line": line, "character": from}, "end": {"line": line, "character": to}});
        let items = json!([
            {"label": "world", "sortText": "2", "detail": "noun"},
            {"label": "wörk()", "sortText": "1", "insertText": "wörk", "filterText": "wörk"},
            {"label": "Wolf", "sortText": "0", "textEdit": {"range": at(1, 8, 10), "newText": "a::Wolf"},
             "additionalTextEdits": [{"range": at(0, 0, 6), "newText": "use a::Wolf;"}]},
            {"label": "woe", "textEdit": {"insert": at(1, 8, 10), "replace": at(1, 8, 12), "newText": "woe"}},
            {"label": "wrap(…)", "sortText": "3", "insertText": "wrap(${1:it})$0", "insertTextFormat": 2},
            {"label": "w$", "sortText": "4", "textEdit": {"range": at(1, 8, 10), "newText": "w$1"}, "insertTextFormat": 1},
            {"label": "wx", "sortText": "5", "textEdit": {"range": at(1, 8, 10), "newText": "wx($0)"}, "insertTextFormat": 2},
        ]);
        let item = |label: &str, detail: Option<&str>, filter: &str, edit: (Range<usize>, &str)| {
            Completed {
                label: label.to_owned(),
                detail: detail.map(str::to_owned),
                filter: filter.to_owned(),
                edit: (edit.0, edit.1.to_owned()),
                is_snippet: false,
                additional: Vec::new(),
            }
        };
        let snippet = |item: Completed| Completed {
            is_snippet: true,
            ..item
        };
        // The word is 15..18 in bytes: `ö` is two bytes and one UTF-16 unit.
        let mut wolf = item("Wolf", None, "Wolf", (15..18, "a::Wolf"));
        wolf.additional = vec![(0..6, "use a::Wolf;".to_owned())];
        let expected = vec![
            wolf,
            item("wörk()", None, "wörk", (15..18, "wörk")),
            item("world", Some("noun"), "world", (15..18, "world")),
            // Snippets say so, from either place the text can be in; plain text with a
            // `$` is plain text.
            snippet(item(
                "wrap(…)",
                None,
                "wrap(…)",
                (15..18, "wrap(${1:it})$0"),
            )),
            item("w$", None, "w$", (15..18, "w$1")),
            snippet(item("wx", None, "wx", (15..18, "wx($0)"))),
            // Without a place in the order it has that of its label.
            item("woe", None, "woe", (15..18, "woe")),
        ];
        let utf16 = PositionEncoding::Utf16;
        assert_eq!(
            completion_items(items.clone(), text, utf16, place),
            expected
        );
        // The other form of the answer holds the same items.
        let list = json!({"isIncomplete": false, "items": items});
        assert_eq!(completion_items(list, text, utf16, place), expected);

        // No answer, or not one.
        assert_eq!(completion_items(Value::Null, text, utf16, place), []);
        assert_eq!(completion_items(json!("what"), text, utf16, place), []);
    }
}
