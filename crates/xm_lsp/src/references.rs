//! Find references: where a server says a symbol is used.

use std::path::PathBuf;

use lsp_types::{Location, OneOf, Range, ServerCapabilities};
use serde_json::Value;

use crate::file_path;

/// Whether a server answers `textDocument/references`.
pub fn provides_references(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.references_provider,
        None | Some(OneOf::Left(false))
    )
}

/// The places of an answer to `textDocument/references`, in its order: for each, the file
/// and what of it is the symbol, in the server's units. Empty for no answer or something
/// that is not one; a place that is not in a file of this machine is left out.
pub fn reference_places(result: Value) -> Vec<(PathBuf, Range)> {
    let places: Vec<Location> = serde_json::from_value(result).unwrap_or_default();
    let in_a_file = |place: Location| Some((file_path(&place.uri)?, place.range));
    places.into_iter().filter_map(in_a_file).collect()
}

#[cfg(test)]
mod tests {
    use lsp_types::Position;
    use serde_json::json;

    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_places_of_an_answer_are_those_in_files() {
        let location = |uri: &str, line: u32| {
            let range = json!({
                "start": {"line": line, "character": 2},
                "end": {"line": line, "character": 5},
            });
            json!({"uri": uri, "range": range})
        };
        let at = |path: &str, line| {
            let range = Range::new(Position::new(line, 2), Position::new(line, 5));
            (PathBuf::from(path), range)
        };
        let answer = json!([
            location("file:///work/b.rs", 7),
            location("file:///work/a.rs", 3),
            // Not files of this machine.
            location("file://elsewhere/work/a.rs", 1),
            location("untitled:Untitled-1", 1),
        ]);
        let places = reference_places(answer);
        assert_eq!(places, [at("/work/b.rs", 7), at("/work/a.rs", 3)]);
        // No references, and what is no answer.
        assert_eq!(reference_places(Value::Null), []);
        assert_eq!(reference_places(json!([])), []);
        assert_eq!(reference_places(json!("what")), []);
    }

    #[test]
    fn a_server_says_whether_it_finds_references() {
        let provides = |capabilities: Value| {
            provides_references(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(provides(json!({"referencesProvider": true})));
        assert!(provides(
            json!({"referencesProvider": {"workDoneProgress": true}})
        ));
        assert!(!provides(json!({"referencesProvider": false})));
        assert!(!provides(json!({})));
    }
}
