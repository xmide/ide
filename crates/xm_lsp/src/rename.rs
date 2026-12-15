//! Rename: whether a server renames, and what it says of the name at a place.

use lsp_types::{OneOf, PrepareRenameResponse, ServerCapabilities};
use serde_json::Value;

use crate::PositionEncoding;

/// Whether a server answers `textDocument/rename`.
pub fn provides_rename(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.rename_provider,
        None | Some(OneOf::Left(false))
    )
}

/// Whether it also answers `textDocument/prepareRename`: if not, it is not to be asked.
pub fn prepares_rename(capabilities: &ServerCapabilities) -> bool {
    match &capabilities.rename_provider {
        Some(OneOf::Right(options)) => options.prepare_provider == Some(true),
        _ => false,
    }
}

/// What can be renamed at a place, as an answer to `textDocument/prepareRename` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenameTarget {
    /// This name.
    Name(String),
    /// The word that is there, whichever the client takes it to be.
    Word,
}

/// Reads an answer to `textDocument/prepareRename`, asked about `text`. `None` if nothing
/// can be renamed there, or it is not an answer.
pub fn rename_target(
    result: Value,
    text: &str,
    encoding: PositionEncoding,
) -> Option<RenameTarget> {
    match serde_json::from_value(result).ok()? {
        PrepareRenameResponse::Range(range) => {
            let (start, end) = (
                encoding.offset(text, range.start),
                encoding.offset(text, range.end),
            );
            let name = text.get(start..end)?;
            Some(RenameTarget::Name(name.to_string()))
        }
        PrepareRenameResponse::RangeWithPlaceholder { placeholder, .. } => {
            Some(RenameTarget::Name(placeholder))
        }
        PrepareRenameResponse::DefaultBehavior { default_behavior } => {
            default_behavior.then_some(RenameTarget::Word)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_answer_to_prepare_rename_is_read_in_each_of_its_forms() {
        // `é` is two bytes and one of the server's units.
        let read = |result: Value| rename_target(result, "é one\n", PositionEncoding::Utf16);
        let range = json!({
            "start": {"line": 0, "character": 2},
            "end": {"line": 0, "character": 5},
        });
        let name = |name: &str| Some(RenameTarget::Name(name.to_string()));
        assert_eq!(read(range.clone()), name("one"));
        let named = json!({"range": range, "placeholder": "r#one"});
        assert_eq!(read(named), name("r#one"));
        let default = json!({"defaultBehavior": true});
        assert_eq!(read(default), Some(RenameTarget::Word));
        assert_eq!(read(Value::Null), None);
        assert_eq!(read(json!("what")), None);
    }

    #[test]
    fn a_server_says_whether_it_renames_and_prepares() {
        let says = |capabilities: Value| {
            let capabilities = serde_json::from_value(capabilities).unwrap();
            (
                provides_rename(&capabilities),
                prepares_rename(&capabilities),
            )
        };
        assert_eq!(says(json!({})), (false, false));
        assert_eq!(says(json!({"renameProvider": false})), (false, false));
        assert_eq!(says(json!({"renameProvider": true})), (true, false));
        assert_eq!(says(json!({"renameProvider": {}})), (true, false));
        let prepares = json!({"renameProvider": {"prepareProvider": true}});
        assert_eq!(says(prepares), (true, true));
    }
}
