//! Workspace edits: the changes a server wants made to several files at once, as when a
//! symbol is renamed.
//!
//! A server's `WorkspaceEdit` is read into the operations it asks for, in its order, on
//! the files by their paths. The text edits of a file stay in the server's positions,
//! since they are about a text only whoever applies them has: [`text_edit_ranges`] turns
//! them into ranges of it. Nothing is applied here.

use std::ops::Range;
use std::path::PathBuf;

use lsp_types::{
    DocumentChangeOperation, DocumentChanges, OneOf, ResourceOp, TextDocumentEdit, TextEdit, Uri,
};
use serde_json::Value;

use crate::{PositionEncoding, file_path};

/// One thing a workspace edit does to a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileOperation {
    /// Changes the text of a file.
    Edit {
        path: PathBuf,
        /// The version of the document the edits were computed for, as the server was
        /// told it, when the server says.
        version: Option<i32>,
        /// As the server gave them: see [`text_edit_ranges`].
        edits: Vec<TextEdit>,
    },
    /// Makes an empty file. One that is there is emptied to `overwrite`; else left as it
    /// is to `ignore_if_exists`; else it is an error.
    Create {
        path: PathBuf,
        overwrite: bool,
        ignore_if_exists: bool,
    },
    /// Renames or moves a file or a folder. What is at `to` is replaced to `overwrite`;
    /// else nothing is done to `ignore_if_exists`; else it is an error.
    Rename {
        from: PathBuf,
        to: PathBuf,
        overwrite: bool,
        ignore_if_exists: bool,
    },
    /// Deletes a file, or a folder: with what is in it only if `recursive`. One that is
    /// not there is an error unless `ignore_if_not_exists`.
    Delete {
        path: PathBuf,
        recursive: bool,
        ignore_if_not_exists: bool,
    },
}

/// What a server wants done to the files, in the order to do it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceEdit {
    pub operations: Vec<FileOperation>,
}

/// Reads a server's `WorkspaceEdit`. Its `documentChanges` are taken where it has them,
/// in their order; else its `changes`, file by file in the order of their paths. `None`
/// for something that is not one, or that names what is not a file of this machine:
/// half of an edit is not to be applied.
pub fn workspace_edit(result: Value) -> Option<WorkspaceEdit> {
    let edit: lsp_types::WorkspaceEdit = serde_json::from_value(result).ok()?;
    let path = |uri: &Uri| file_path(uri);
    let edits_of = |it: TextDocumentEdit| {
        let plain = |edit: OneOf<TextEdit, lsp_types::AnnotatedTextEdit>| match edit {
            OneOf::Left(edit) => edit,
            OneOf::Right(annotated) => annotated.text_edit,
        };
        Some(FileOperation::Edit {
            path: path(&it.text_document.uri)?,
            version: it.text_document.version,
            edits: it.edits.into_iter().map(plain).collect(),
        })
    };
    let resource = |it: ResourceOp| {
        Some(match it {
            ResourceOp::Create(it) => {
                let options = it.options.as_ref();
                FileOperation::Create {
                    path: path(&it.uri)?,
                    overwrite: options.and_then(|it| it.overwrite) == Some(true),
                    ignore_if_exists: options.and_then(|it| it.ignore_if_exists) == Some(true),
                }
            }
            ResourceOp::Rename(it) => {
                let options = it.options.as_ref();
                FileOperation::Rename {
                    from: path(&it.old_uri)?,
                    to: path(&it.new_uri)?,
                    overwrite: options.and_then(|it| it.overwrite) == Some(true),
                    ignore_if_exists: options.and_then(|it| it.ignore_if_exists) == Some(true),
                }
            }
            ResourceOp::Delete(it) => {
                let options = it.options.as_ref();
                FileOperation::Delete {
                    path: path(&it.uri)?,
                    recursive: options.and_then(|it| it.recursive) == Some(true),
                    ignore_if_not_exists: options.and_then(|it| it.ignore_if_not_exists)
                        == Some(true),
                }
            }
        })
    };
    let operations: Option<Vec<FileOperation>> = match (edit.document_changes, edit.changes) {
        (Some(DocumentChanges::Edits(all)), _) => all.into_iter().map(edits_of).collect(),
        (Some(DocumentChanges::Operations(all)), _) => {
            let one = |it| match it {
                DocumentChangeOperation::Op(it) => resource(it),
                DocumentChangeOperation::Edit(it) => edits_of(it),
            };
            all.into_iter().map(one).collect()
        }
        (None, Some(changes)) => {
            let one = |(uri, edits): (Uri, Vec<TextEdit>)| {
                let (path, version) = (path(&uri)?, None);
                Some(FileOperation::Edit {
                    path,
                    version,
                    edits,
                })
            };
            let mut all: Vec<FileOperation> =
                changes.into_iter().map(one).collect::<Option<_>>()?;
            all.sort_by(|a, b| match (a, b) {
                (FileOperation::Edit { path: a, .. }, FileOperation::Edit { path: b, .. }) => {
                    a.cmp(b)
                }
                _ => std::cmp::Ordering::Equal,
            });
            Some(all)
        }
        (None, None) => Some(Vec::new()),
    };
    Some(WorkspaceEdit {
        operations: operations?,
    })
}

/// The text edits of a file as ranges of bytes of `text`, the text they were computed
/// for, in the order of the text; what is written at one place stays in the order
/// given. `None` for edits that overlap, which no server may send.
pub fn text_edit_ranges(
    edits: &[TextEdit],
    text: &str,
    encoding: PositionEncoding,
) -> Option<Vec<(Range<usize>, String)>> {
    let offsets = |edit: &TextEdit| {
        let start = encoding.offset(text, edit.range.start);
        let end = encoding.offset(text, edit.range.end).max(start);
        (start..end, edit.new_text.clone())
    };
    let mut ranges: Vec<(Range<usize>, String)> = edits.iter().map(offsets).collect();
    // Stable, for what is written at one place.
    ranges.sort_by_key(|(range, _)| range.start);
    let overlap = ranges
        .windows(2)
        .any(|pair| pair[1].0.start < pair[0].0.end);
    (!overlap).then_some(ranges)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn edit(from: (u32, u32), to: (u32, u32), text: &str) -> Value {
        let position = |(line, character)| json!({"line": line, "character": character});
        json!({"range": {"start": position(from), "end": position(to)}, "newText": text})
    }

    fn text_edit(from: (u32, u32), to: (u32, u32), text: &str) -> TextEdit {
        serde_json::from_value(edit(from, to, text)).unwrap()
    }

    #[test]
    fn document_changes_are_read_in_their_order_with_versions_and_options() {
        let result = json!({
            // Left alone where there are document changes.
            "changes": {"file:///home/other.rs": [edit((0, 0), (0, 0), "x")]},
            "documentChanges": [
                {"kind": "create", "uri": "file:///home/new.rs", "options": {"overwrite": true}},
                {
                    "textDocument": {"uri": "file:///home/a%20b.rs", "version": 7},
                    "edits": [
                        edit((1, 0), (1, 3), "two"),
                        {"range": edit((0, 0), (0, 1), "")["range"], "newText": "One",
                         "annotationId": "rename"},
                    ],
                },
                {"kind": "rename", "oldUri": "file:///home/old.rs", "newUri": "file:///home/src/old.rs",
                 "options": {"ignoreIfExists": true}},
                {"kind": "delete", "uri": "file:///home/gone", "options": {"recursive": true}},
                {"kind": "delete", "uri": "file:///home/maybe.rs"},
                {"textDocument": {"uri": "file:///home/c.rs", "version": null}, "edits": []},
            ],
        });
        let expected = vec![
            FileOperation::Create {
                path: "/home/new.rs".into(),
                overwrite: true,
                ignore_if_exists: false,
            },
            FileOperation::Edit {
                path: "/home/a b.rs".into(),
                version: Some(7),
                edits: vec![
                    text_edit((1, 0), (1, 3), "two"),
                    text_edit((0, 0), (0, 1), "One"),
                ],
            },
            FileOperation::Rename {
                from: "/home/old.rs".into(),
                to: "/home/src/old.rs".into(),
                overwrite: false,
                ignore_if_exists: true,
            },
            FileOperation::Delete {
                path: "/home/gone".into(),
                recursive: true,
                ignore_if_not_exists: false,
            },
            FileOperation::Delete {
                path: "/home/maybe.rs".into(),
                recursive: false,
                ignore_if_not_exists: false,
            },
            FileOperation::Edit {
                path: "/home/c.rs".into(),
                version: None,
                edits: Vec::new(),
            },
        ];
        assert_eq!(workspace_edit(result).unwrap().operations, expected);
    }

    #[test]
    fn changes_are_read_by_file_in_the_order_of_the_paths() {
        let result = json!({"changes": {
            "file:///home/b.rs": [edit((0, 0), (0, 1), "b")],
            "file:///home/a.rs": [edit((2, 0), (2, 0), "a"), edit((0, 0), (0, 0), "A")],
        }});
        let file = |path: &str, edits| FileOperation::Edit {
            path: path.into(),
            version: None,
            edits,
        };
        let a = vec![
            text_edit((2, 0), (2, 0), "a"),
            text_edit((0, 0), (0, 0), "A"),
        ];
        let expected = vec![
            file("/home/a.rs", a),
            file("/home/b.rs", vec![text_edit((0, 0), (0, 1), "b")]),
        ];
        assert_eq!(workspace_edit(result).unwrap().operations, expected);
        // The edits of document changes without operations on files.
        let versioned = json!({"documentChanges": [
            {"textDocument": {"uri": "file:///home/b.rs", "version": 2}, "edits": []},
        ]});
        let expected = [FileOperation::Edit {
            path: "/home/b.rs".into(),
            version: Some(2),
            edits: Vec::new(),
        }];
        assert_eq!(workspace_edit(versioned).unwrap().operations, expected);
        // Nothing to do.
        assert_eq!(workspace_edit(json!({})), Some(WorkspaceEdit::default()));
    }

    #[test]
    fn what_is_not_a_workspace_edit_or_not_about_files_is_refused_whole() {
        assert_eq!(workspace_edit(Value::Null), None);
        assert_eq!(workspace_edit(json!([1])), None);
        assert_eq!(workspace_edit(json!({"changes": 3})), None);
        // One thing that is not a file of this machine among others that are.
        let elsewhere = json!({"changes": {
            "file:///home/a.rs": [edit((0, 0), (0, 0), "a")],
            "untitled:Untitled-1": [edit((0, 0), (0, 0), "b")],
        }});
        assert_eq!(workspace_edit(elsewhere), None);
        let renamed = json!({"documentChanges": [
            {"textDocument": {"uri": "file:///home/a.rs", "version": 1}, "edits": []},
            {"kind": "rename", "oldUri": "file:///home/a.rs", "newUri": "file://other/home/b.rs"},
        ]});
        assert_eq!(workspace_edit(renamed), None);
    }

    #[test]
    fn the_text_edits_of_a_file_are_ranges_of_its_text_in_its_order() {
        // `é` is two bytes and one of the server's units.
        let text = "é  one\ntwo\n";
        let ranges = |edits: &[TextEdit]| text_edit_ranges(edits, text, PositionEncoding::Utf16);
        let edits = [
            text_edit((1, 0), (1, 0), "  "),
            text_edit((0, 1), (0, 3), " "),
            text_edit((1, 0), (1, 0), "- "),
        ];
        let expected = [(2..4, " "), (8..8, "  "), (8..8, "- ")];
        let expected = expected.map(|(range, text)| (range, text.to_string()));
        assert_eq!(ranges(&edits), Some(expected.to_vec()));
        assert_eq!(ranges(&[]), Some(Vec::new()));
        let overlapping = [
            text_edit((0, 0), (0, 3), "a"),
            text_edit((0, 2), (1, 0), "b"),
        ];
        assert_eq!(ranges(&overlapping), None);
    }
}
