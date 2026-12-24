//! Code lenses: what a server would have said above lines of a document, such as how many
//! times a function is used, each with a command of the server to run when it is chosen.

use lsp_types::ServerCapabilities;
use serde_json::Value;

use crate::ServerCommand;

/// Whether a server answers `textDocument/codeLens`.
pub fn provides_code_lenses(capabilities: &ServerCapabilities) -> bool {
    capabilities.code_lens_provider.is_some()
}

/// Whether a server gives what a lens says later, when asked for it (`codeLens/resolve`).
pub fn resolves_code_lenses(capabilities: &ServerCapabilities) -> bool {
    let lenses = capabilities.code_lens_provider.as_ref();
    lenses.is_some_and(|lenses| lenses.resolve_provider == Some(true))
}

/// A lens a server gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeLens {
    /// The line it is above: the first is 0.
    pub line: u32,
    /// What it says. `None` for one the server is yet to be asked about
    /// ([`resolves_code_lenses`]), with [`Self::raw`].
    pub title: Option<String>,
    /// What the server runs when it is chosen, if anything.
    pub command: Option<ServerCommand>,
    /// The lens as the server gave it.
    pub raw: Value,
}

impl CodeLens {
    fn read(raw: &Value) -> Option<Self> {
        let line = raw["range"]["start"]["line"].as_u64()?;
        let command = &raw["command"];
        let title = command["title"].as_str().map(str::trim);
        let named = command["command"]
            .as_str()
            .is_some_and(|name| !name.is_empty());
        let runs = ServerCommand::read(&command["command"], &command["arguments"]);
        Some(Self {
            line: u32::try_from(line).ok()?,
            title: title.filter(|title| !title.is_empty()).map(str::to_owned),
            command: runs.filter(|_| named),
            raw: raw.clone(),
        })
    }
}

/// The lenses of an answer to `textDocument/codeLens`, in its order. Empty for no answer
/// or something that is not one.
pub fn code_lenses(result: &Value) -> Vec<CodeLens> {
    let lenses = result.as_array().map_or(&[][..], Vec::as_slice);
    lenses.iter().filter_map(CodeLens::read).collect()
}

/// The lens of an answer to `codeLens/resolve`. `None` for something that is not one.
pub fn resolved_code_lens(result: &Value) -> Option<CodeLens> {
    CodeLens::read(result)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn lenses_are_read_with_what_they_say_and_run() {
        let range = |line: u32| json!({"start": {"line": line, "character": 4}, "end": {"line": line, "character": 9}});
        let run = json!({"title": " Run ", "command": "cards.run", "arguments": [1, "two"]});
        let later = json!({"range": range(7), "data": {"id": 3}});
        let answer = json!([
            {"range": range(2), "command": run},
            later,
            {"range": range(9), "command": {"title": "2 uses", "command": ""}},
            {"command": run},
            "lens",
        ]);
        let found = code_lenses(&answer);
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].line, found[0].title.as_deref()), (2, Some("Run")));
        let command = found[0].command.as_ref().unwrap();
        assert_eq!(command.name, "cards.run");
        assert_eq!(command.arguments, [json!(1), json!("two")]);
        // One to be asked about later says nothing yet, and is kept as it was given.
        assert_eq!(
            (found[1].line, &found[1].title, &found[1].command),
            (7, &None, &None)
        );
        assert_eq!(found[1].raw, later);
        // One that says something and runs nothing.
        assert_eq!(
            (found[2].title.as_deref(), &found[2].command),
            (Some("2 uses"), &None)
        );
        assert_eq!(code_lenses(&Value::Null), []);

        let resolved = json!({"range": range(7), "command": run, "data": {"id": 3}});
        assert_eq!(
            resolved_code_lens(&resolved).unwrap().title.as_deref(),
            Some("Run")
        );
        assert_eq!(resolved_code_lens(&json!("no")), None);

        let capabilities =
            |lenses: Value| serde_json::from_value::<ServerCapabilities>(lenses).unwrap();
        let plain = capabilities(json!({"codeLensProvider": {}}));
        assert!(provides_code_lenses(&plain) && !resolves_code_lenses(&plain));
        let resolves = capabilities(json!({"codeLensProvider": {"resolveProvider": true}}));
        assert!(provides_code_lenses(&resolves) && resolves_code_lenses(&resolves));
        assert!(!provides_code_lenses(&capabilities(json!({}))));
        let client = serde_json::to_value(crate::client_capabilities()).unwrap();
        assert!(client["textDocument"]["codeLens"].is_object());
        assert_eq!(client["workspace"]["codeLens"]["refreshSupport"], true);
    }
}
