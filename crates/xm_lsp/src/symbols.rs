//! The symbols of a project by name: what a server answers to `workspace/symbol`.

use std::path::PathBuf;

use lsp_types::{OneOf, Position, ServerCapabilities, SymbolKind, WorkspaceSymbol};
use serde_json::Value;

use crate::file_path;

/// Whether a server answers `workspace/symbol`.
pub fn provides_workspace_symbols(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.workspace_symbol_provider,
        None | Some(OneOf::Left(false))
    )
}

/// A symbol a server found in the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundSymbol {
    pub name: String,
    pub kind: SymbolKind,
    /// What it is in (a type, a module), if the server says.
    pub container: Option<String>,
    pub path: PathBuf,
    /// Where in the file, in the server's units. `None` if the server says only the file:
    /// it would have to be asked again for the place (`workspaceSymbol/resolve`).
    pub position: Option<Position>,
}

/// The symbols of an answer to `workspace/symbol`, in the order of the server, in whichever
/// of its two forms each came: with a place (`SymbolInformation`, and `WorkspaceSymbol`
/// with a range) or with only a file. Empty for no answer or something that is not one;
/// what is not a symbol, or is not in a file of this machine, is left out.
pub fn workspace_symbols(result: Value) -> Vec<FoundSymbol> {
    let Value::Array(items) = result else {
        return Vec::new();
    };
    // The older form has all the newer one needs, so both are read as the newer.
    let symbol = |item: Value| {
        let symbol = serde_json::from_value::<WorkspaceSymbol>(item).ok()?;
        let (uri, position) = match symbol.location {
            OneOf::Left(location) => (location.uri, Some(location.range.start)),
            OneOf::Right(file) => (file.uri, None),
        };
        Some(FoundSymbol {
            name: symbol.name,
            kind: symbol.kind,
            container: symbol.container_name.filter(|it| !it.is_empty()),
            path: file_path(&uri)?,
            position,
        })
    };
    items.into_iter().filter_map(symbol).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_server_says_whether_it_looks_for_symbols() {
        let with = |provider: Value| {
            let capabilities = json!({"workspaceSymbolProvider": provider});
            provides_workspace_symbols(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(with(json!(true)));
        assert!(with(json!({"resolveProvider": true})));
        assert!(!with(json!(false)));
        assert!(!provides_workspace_symbols(&ServerCapabilities::default()));
    }

    #[cfg(unix)]
    #[test]
    fn symbols_are_read_in_both_forms() {
        let range =
            json!({"start": {"line": 4, "character": 7}, "end": {"line": 9, "character": 1}});
        let found =
            |name: &str, kind, container: Option<&str>, path: &str, at: Option<(u32, u32)>| {
                FoundSymbol {
                    name: name.into(),
                    kind,
                    container: container.map(Into::into),
                    path: PathBuf::from(path),
                    position: at.map(|(line, character)| Position::new(line, character)),
                }
            };
        // The older form: every symbol with its place.
        let flat = json!([
            {"name": "Deck", "kind": 23, "location": {"uri": "file:///work/a.rs", "range": range}},
            {"name": "deal", "kind": 6, "containerName": "Deck", "deprecated": true,
             "location": {"uri": "file:///my%20work/b.rs", "range": range}},
        ]);
        let expected = [
            found("Deck", SymbolKind::STRUCT, None, "/work/a.rs", Some((4, 7))),
            found(
                "deal",
                SymbolKind::METHOD,
                Some("Deck"),
                "/my work/b.rs",
                Some((4, 7)),
            ),
        ];
        assert_eq!(workspace_symbols(flat), expected);
        // The newer one: a place, or only the file; what cannot be used is left out.
        let nested = json!([
            {"name": "Deck", "kind": 5, "location": {"uri": "file:///work/a.rs"}, "data": 3},
            {"name": "cut", "kind": 12, "containerName": "",
             "location": {"uri": "file:///work/a.rs", "range": range}, "tags": [1]},
            {"name": "far", "kind": 12, "location": {"uri": "file://elsewhere/a.rs"}},
            {"name": "new", "kind": 12, "location": {"uri": "untitled:Untitled-1"}},
            {"name": "no kind", "location": {"uri": "file:///work/a.rs"}},
            "not a symbol",
        ]);
        let expected = [
            found("Deck", SymbolKind::CLASS, None, "/work/a.rs", None),
            found(
                "cut",
                SymbolKind::FUNCTION,
                None,
                "/work/a.rs",
                Some((4, 7)),
            ),
        ];
        assert_eq!(workspace_symbols(nested), expected);
        // Nothing found, and what is not an answer.
        assert_eq!(workspace_symbols(Value::Null), []);
        assert_eq!(workspace_symbols(json!([])), []);
        assert_eq!(workspace_symbols(json!({"name": "Deck"})), []);
    }
}
