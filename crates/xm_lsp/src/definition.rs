//! Go to definition: where a server says a name is defined.

use std::path::PathBuf;

use lsp_types::{GotoDefinitionResponse, OneOf, Position, ServerCapabilities, Uri};
use serde_json::Value;

/// Whether a server answers `textDocument/definition`.
pub fn provides_definition(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.definition_provider,
        None | Some(OneOf::Left(false))
    )
}

/// The places of an answer to `textDocument/definition`, in whichever of its forms it came
/// (a location, several, or links): for each, the file and where in it the name is, in the
/// server's units. Empty for no answer or something that is not one; a place that is not in
/// a file of this machine is left out.
pub fn definition_places(result: Value) -> Vec<(PathBuf, Position)> {
    let Ok(response) = serde_json::from_value::<GotoDefinitionResponse>(result) else {
        return Vec::new();
    };
    let places: Vec<(Uri, Position)> = match response {
        GotoDefinitionResponse::Scalar(one) => vec![(one.uri, one.range.start)],
        GotoDefinitionResponse::Array(several) => {
            let place = |it: lsp_types::Location| (it.uri, it.range.start);
            several.into_iter().map(place).collect()
        }
        GotoDefinitionResponse::Link(links) => {
            // The name itself, not all of what it names.
            let place =
                |it: lsp_types::LocationLink| (it.target_uri, it.target_selection_range.start);
            links.into_iter().map(place).collect()
        }
    };
    let in_a_file = |(uri, position): (Uri, Position)| Some((file_path(&uri)?, position));
    places.into_iter().filter_map(in_a_file).collect()
}

/// The path a `file:` URI names: [`crate::file_uri`] the other way round. `None` for any
/// other URI, or a file of another machine.
pub fn file_path(uri: &Uri) -> Option<PathBuf> {
    let rest = uri.as_str().strip_prefix("file://")?;
    // Before the path comes the machine: not said, or this one.
    let path = &rest[rest.find('/')?..];
    if !matches!(&rest[..rest.len() - path.len()], "" | "localhost") {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut left = path.bytes();
    while let Some(byte) = left.next() {
        if byte == b'%' {
            let hex = [left.next()?, left.next()?];
            let hex = std::str::from_utf8(&hex).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    // A Windows path starts with its drive, not with a separator.
    let drive = cfg!(windows) && path.as_bytes().get(2) == Some(&b':');
    let path = &path[usize::from(drive)..];
    Some(PathBuf::from(
        path.replace('/', std::path::MAIN_SEPARATOR_STR),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_answer_is_read_in_each_of_its_forms() {
        let range = |line: u32, character: u32| {
            let position = json!({"line": line, "character": character});
            json!({"start": position, "end": {"line": line + 1, "character": 0}})
        };
        let location = |uri: &str, line| json!({"uri": uri, "range": range(line, 2)});
        let at =
            |path: &str, line, character| (PathBuf::from(path), Position::new(line, character));

        let one = definition_places(location("file:///work/a.rs", 3));
        assert_eq!(one, [at("/work/a.rs", 3, 2)]);
        let several = json!([
            location("file:///work/a.rs", 3),
            location("file://localhost/my%20work/caf%C3%A9.rs", 0),
            // Not files of this machine.
            location("file://elsewhere/work/a.rs", 1),
            location("untitled:Untitled-1", 1),
        ]);
        let several = definition_places(several);
        assert_eq!(
            several,
            [at("/work/a.rs", 3, 2), at("/my work/caf\u{e9}.rs", 0, 2)]
        );
        // A link says where the name is inside what it names.
        let link = json!([{
            "targetUri": "file:///work/b.rs",
            "targetRange": range(4, 0),
            "targetSelectionRange": range(5, 7),
        }]);
        assert_eq!(definition_places(link), [at("/work/b.rs", 5, 7)]);
        // No definition.
        assert_eq!(definition_places(Value::Null), []);
        assert_eq!(definition_places(json!([])), []);
        assert_eq!(definition_places(json!("what")), []);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_uri_names_the_path_it_was_made_from() {
        let path = std::path::Path::new("/my work/caf\u{e9} #1/a+b.rs");
        let uri = crate::file_uri(path).unwrap();
        assert_eq!(file_path(&uri).as_deref(), Some(path));
    }

    #[test]
    fn a_server_says_whether_it_answers_definition() {
        let provides = |capabilities: Value| {
            provides_definition(&serde_json::from_value(capabilities).unwrap())
        };
        assert!(provides(json!({"definitionProvider": true})));
        assert!(provides(
            json!({"definitionProvider": {"workDoneProgress": true}})
        ));
        assert!(!provides(json!({"definitionProvider": false})));
        assert!(!provides(json!({})));
    }
}
