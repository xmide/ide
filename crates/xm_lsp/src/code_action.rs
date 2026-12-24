//! Code actions: what a server offers to do about a place of a document, such as mending
//! what is wrong there or rewriting it another way.

use lsp_types::{CodeActionProviderCapability, ServerCapabilities};
use serde_json::{Value, json};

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

/// Whether a server also answers `codeAction/resolve`: it may then give an action without
/// its changes, to be asked for when the action is chosen.
pub fn resolves_code_actions(capabilities: &ServerCapabilities) -> bool {
    match &capabilities.code_action_provider {
        Some(CodeActionProviderCapability::Options(options)) => {
            options.resolve_provider == Some(true)
        }
        _ => false,
    }
}

/// Whether `command` is one the server runs when asked (`workspace/executeCommand`).
pub fn runs_command(capabilities: &ServerCapabilities, command: &str) -> bool {
    let runs = capabilities.execute_command_provider.as_ref();
    runs.is_some_and(|runs| runs.commands.iter().any(|it| it == command))
}

/// A command of a server, as an action names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerCommand {
    pub name: String,
    pub arguments: Vec<Value>,
}

impl ServerCommand {
    pub(crate) fn read(command: &Value, arguments: &Value) -> Option<Self> {
        Some(Self {
            name: command.as_str()?.to_owned(),
            arguments: arguments.as_array().cloned().unwrap_or_default(),
        })
    }

    /// What the server is sent to have it run (`workspace/executeCommand`).
    pub fn params(&self) -> Value {
        json!({"command": self.name, "arguments": self.arguments})
    }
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
    /// The changes that do it. `None` for one done by its command alone, or whose changes
    /// the server is yet to be asked for ([`Self::to_resolve`]).
    pub edit: Option<WorkspaceEdit>,
    /// What the server is to run after the changes are made.
    pub command: Option<ServerCommand>,
    /// The action as the server gave it, if it is to be asked for its changes
    /// (`codeAction/resolve`), which it is sent for that.
    pub to_resolve: Option<Value>,
}

/// The actions of an answer to `textDocument/codeAction`, in its order. `resolves` is
/// whether the server gives the changes of an action later
/// ([`resolves_code_actions`]). Left out are the ones the server says cannot be done
/// there, and those that would do nothing: without changes, a command, or a way to ask.
/// Empty for no answer or something that is not one.
pub fn code_actions(result: Value, resolves: bool) -> Vec<CodeAction> {
    let Value::Array(offered) = result else {
        return Vec::new();
    };
    let offered = offered.into_iter();
    offered.filter_map(|it| code_action(it, resolves)).collect()
}

/// The action of an answer to `codeAction/resolve`, asked about `action`: with its
/// changes now, and the command of either. `None` for an answer that is not an action, or
/// is one that does nothing.
pub fn resolved_code_action(result: Value, action: &CodeAction) -> Option<CodeAction> {
    let mut resolved = code_action(result, false)?;
    resolved.command = resolved.command.or_else(|| action.command.clone());
    Some(resolved)
}

fn code_action(offered: Value, resolves: bool) -> Option<CodeAction> {
    if !offered.is_object() || !offered["disabled"].is_null() {
        return None;
    }
    let title = offered["title"].as_str()?.to_owned();
    // A command alone names itself where an action has the command to run.
    if offered["command"].is_string() {
        let command = ServerCommand::read(&offered["command"], &offered["arguments"]);
        return Some(CodeAction {
            title,
            kind: None,
            preferred: false,
            edit: None,
            command,
            to_resolve: None,
        });
    }
    let command = &offered["command"];
    let command = ServerCommand::read(&command["command"], &command["arguments"]);
    let edit = match &offered["edit"] {
        Value::Null => None,
        // Half of what it does is not to be done.
        edit => Some(workspace_edit(edit.clone())?),
    };
    let changes = edit.as_ref().is_some_and(|it| !it.operations.is_empty());
    let asked_later = edit.is_none() && resolves;
    if !changes && command.is_none() && !asked_later {
        return None;
    }
    Some(CodeAction {
        title,
        kind: offered["kind"].as_str().map(str::to_owned),
        preferred: offered["isPreferred"] == true,
        to_resolve: asked_later.then_some(offered),
        edit,
        command,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::FileOperation;

    #[test]
    fn the_actions_of_an_answer_are_those_that_do_something() {
        let range = json!({
            "start": {"line": 0, "character": 0},
            "end": {"line": 0, "character": 3},
        });
        let edit = json!({"changes": {"file:///deck/a.card": [{"range": range, "newText": "x"}]}});
        let shuffle = json!({"title": "x", "command": "deck.shuffle", "arguments": [1, "two"]});
        let answer = json!([
            {"title": "Mend", "kind": "quickfix", "isPreferred": true, "edit": edit},
            {"title": "Plain", "edit": edit, "isPreferred": false},
            {"title": "A command", "command": "deck.cut"},
            {"title": "Both", "edit": edit, "command": shuffle},
            {"title": "Only its command", "edit": {"changes": {}}, "command": shuffle},
            {"title": "Later", "kind": "refactor", "data": 7},
            // What cannot be done, or does nothing.
            {"title": "Not here", "edit": edit, "disabled": {"reason": "no card"}},
            {"title": "Nothing", "edit": {"changes": {}}},
            {"title": "Elsewhere", "edit": {"changes": {"fake:/deck": []}}, "command": shuffle},
            {"edit": edit},
            7,
        ]);
        let said = |it: &CodeAction| {
            let command = it.command.as_ref().map(|it| it.params());
            let does = (it.edit.is_some(), command, it.to_resolve.is_some());
            (it.title.clone(), it.kind.clone(), it.preferred, does)
        };
        let said = |resolves| -> Vec<_> {
            let actions = code_actions(answer.clone(), resolves);
            actions.iter().map(said).collect()
        };
        let shuffles = json!({"command": "deck.shuffle", "arguments": [1, "two"]});
        let action = |title: &str, edit, command: Option<&Value>, later| {
            (
                title.to_owned(),
                None,
                false,
                (edit, command.cloned(), later),
            )
        };
        let cut = json!({"command": "deck.cut", "arguments": []});
        let mut expected = vec![
            (
                "Mend".to_owned(),
                Some("quickfix".to_owned()),
                true,
                (true, None, false),
            ),
            action("Plain", true, None, false),
            action("A command", false, Some(&cut), false),
            action("Both", true, Some(&shuffles), false),
            action("Only its command", true, Some(&shuffles), false),
        ];
        assert_eq!(said(false), expected);
        // From a server that gives the changes later, also the one that has none yet: it
        // is sent back as it came.
        expected.push((
            "Later".to_owned(),
            Some("refactor".to_owned()),
            false,
            (false, None, true),
        ));
        assert_eq!(said(true), expected);
        let actions = code_actions(answer, true);
        let later = json!({"title": "Later", "kind": "refactor", "data": 7});
        assert_eq!(actions[5].to_resolve, Some(later.clone()));
        let FileOperation::Edit { path, edits, .. } =
            &actions[0].edit.as_ref().unwrap().operations[0]
        else {
            panic!("it changes a text");
        };
        assert!(path.ends_with("a.card"));
        assert_eq!(edits[0].new_text, "x");

        // Resolved, it has its changes; its command is the one it had, unless it has
        // another now. One that still does nothing is none.
        let mut asked = actions[5].clone();
        let mut resolved = later.clone();
        assert_eq!(resolved_code_action(resolved.clone(), &asked), None);
        resolved["edit"] = edit.clone();
        let read = resolved_code_action(resolved.clone(), &asked).unwrap();
        assert_eq!((read.edit, read.command), (actions[0].edit.clone(), None));
        asked.command = actions[2].command.clone();
        let read = resolved_code_action(resolved.clone(), &asked).unwrap();
        assert_eq!(read.command, actions[2].command);
        resolved["command"] = shuffle;
        let read = resolved_code_action(resolved, &asked).unwrap();
        assert_eq!(read.command, actions[3].command);
        assert_eq!(resolved_code_action(Value::Null, &asked), None);

        // Nothing to do, and what is no answer.
        assert!(code_actions(Value::Null, true).is_empty());
        assert!(code_actions(json!([]), true).is_empty());
        assert!(code_actions(json!({"title": "Mend", "edit": edit}), true).is_empty());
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
        assert_eq!(actions["resolveSupport"]["properties"], json!(["edit"]));
        assert_eq!(client["workspace"]["applyEdit"], true);
        // Whether it asks for changes later, and the commands it runs.
        let says = |capabilities: Value| {
            let capabilities = serde_json::from_value(capabilities).unwrap();
            let runs = |name| runs_command(&capabilities, name);
            (
                resolves_code_actions(&capabilities),
                runs("deck.cut"),
                runs("deck"),
            )
        };
        assert_eq!(
            says(json!({"codeActionProvider": true})),
            (false, false, false)
        );
        let server = json!({
            "codeActionProvider": {"resolveProvider": true},
            "executeCommandProvider": {"commands": ["deck.shuffle", "deck.cut"]},
        });
        assert_eq!(says(server), (true, true, false));
        let published = &client["textDocument"]["publishDiagnostics"];
        assert_eq!(published["dataSupport"], true);
    }
}
