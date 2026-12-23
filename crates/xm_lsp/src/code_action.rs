//! Code actions: what a server offers to do about a place of a document, such as mending
//! what is wrong there or rewriting it another way.

use lsp_types::{CodeActionProviderCapability, ServerCapabilities};
use serde_json::Value;

use crate::{WorkspaceEdit, workspace_edit};

/// The kinds of action this client says it knows
/// ([`client_capabilities`](crate::client_capabilities)): a server gives actions, and not
/// only commands, to a client that names some.
pub(crate) const KINDS: [&str; 9] = [
    "",
    "quickfix",
    "refactor",
    "refactor.extract",
    "refactor.inline",
    "refactor.rewrite",
    "source",
    "source.organizeImports",
    "source.fixAll",
];

/// Whether a server answers `textDocument/codeAction`.
pub fn provides_code_actions(capabilities: &ServerCapabilities) -> bool {
    use CodeActionProviderCapability::Simple;
    !matches!(
        capabilities.code_action_provider,
        None | Some(Simple(false))
    )
}

/// Something a server offers to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeAction {
    /// What the user reads.
    pub title: String,
    /// What sort of action it is, from the general to the particular: `quickfix`,
    /// `refactor.extract`, `source.organizeImports`.
    pub kind: Option<String>,
    /// Whether it is the one most likely wanted of those offered with it.
    pub preferred: bool,
    /// The changes that do it.
    pub edit: WorkspaceEdit,
}

/// The actions of an answer to `textDocument/codeAction`, in its order: those that are
/// done by changes they come with. Left out are the ones the server says cannot be done
/// there, and what is done some other way: by a command, or by changes yet to be asked
/// for. Empty for no answer or something that is not one.
pub fn code_actions(result: Value) -> Vec<CodeAction> {
    let Value::Array(offered) = result else {
        return Vec::new();
    };
    offered.into_iter().filter_map(code_action).collect()
}

fn code_action(mut offered: Value) -> Option<CodeAction> {
    // A command alone names itself there, and an action the command to run after its edit.
    if !offered["command"].is_null() || !offered["disabled"].is_null() {
        return None;
    }
    let edit = workspace_edit(offered.get_mut("edit")?.take())?;
    if edit.operations.is_empty() {
        return None;
    }
    Some(CodeAction {
        title: offered["title"].as_str()?.to_owned(),
        kind: offered["kind"].as_str().map(str::to_owned),
        preferred: offered["isPreferred"] == true,
        edit,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::FileOperation;

    #[test]
    fn the_actions_of_an_answer_are_those_that_come_with_their_changes() {
        let range = json!({
            "start": {"line": 0, "character": 0},
            "end": {"line": 0, "character": 3},
        });
        let edit = json!({"changes": {"file:///deck/a.card": [{"range": range, "newText": "x"}]}});
        let answer = json!([
            {"title": "Mend", "kind": "quickfix", "isPreferred": true, "edit": edit},
            {"title": "Plain", "edit": edit, "isPreferred": false},
            // What is done some other way.
            {"title": "A command", "command": "deck.shuffle", "arguments": [1]},
            {"title": "With a command", "edit": edit, "command": {"title": "x", "command": "deck.shuffle"}},
            {"title": "Not yet", "kind": "refactor", "data": 7},
            {"title": "Not here", "edit": edit, "disabled": {"reason": "no card"}},
            {"title": "Nothing", "edit": {"changes": {}}},
            {"title": "Elsewhere", "edit": {"changes": {"fake:/deck": []}}},
            {"edit": edit},
            7,
        ]);
        let actions = code_actions(answer);
        let said = |it: &CodeAction| (it.title.clone(), it.kind.clone(), it.preferred);
        let expected = [
            ("Mend".to_owned(), Some("quickfix".to_owned()), true),
            ("Plain".to_owned(), None, false),
        ];
        assert_eq!(actions.iter().map(said).collect::<Vec<_>>(), expected);
        let FileOperation::Edit { path, edits, .. } = &actions[0].edit.operations[0] else {
            panic!("it changes a text");
        };
        assert!(path.ends_with("a.card"));
        assert_eq!(edits[0].new_text, "x");
        // Nothing to do, and what is no answer.
        assert!(code_actions(Value::Null).is_empty());
        assert!(code_actions(json!([])).is_empty());
        assert!(code_actions(json!({"title": "Mend", "edit": edit})).is_empty());
    }

    #[test]
    fn a_server_says_whether_it_gives_code_actions() {
        let provides = |capabilities: Value| {
            provides_code_actions(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(provides(json!({"codeActionProvider": true})));
        assert!(provides(
            json!({"codeActionProvider": {"codeActionKinds": ["quickfix"]}})
        ));
        assert!(!provides(json!({"codeActionProvider": false})));
        assert!(!provides(json!({})));
        // And this client says that it takes actions, with the one that is preferred, and
        // wants what a diagnostic was published with.
        let client = serde_json::to_value(crate::client_capabilities()).unwrap();
        let actions = &client["textDocument"]["codeAction"];
        let kinds = &actions["codeActionLiteralSupport"]["codeActionKind"]["valueSet"];
        assert_eq!(kinds.as_array().map(Vec::len), Some(KINDS.len()));
        assert_eq!(actions["isPreferredSupport"], true);
        assert_eq!(actions["resolveSupport"], Value::Null);
        let published = &client["textDocument"]["publishDiagnostics"];
        assert_eq!(published["dataSupport"], true);
    }
}
