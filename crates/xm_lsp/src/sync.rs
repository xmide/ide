//! Keeping a server's copy of a document the same as the editor's.
//!
//! A server reads the files of its project from disk, except those it was told are open:
//! for these it goes by what it is sent. [`SyncedDocument`] is one such document as one
//! server knows it: opened with its whole text, then sent each change as the difference
//! between the text it has and the new one (or the whole text, if that is what the server
//! asked for), told when the file is saved, and closed.

use std::ops::Range;
use std::path::Path;

use lsp_types::{
    ClientCapabilities, CodeActionCapabilityResolveSupport, CodeActionClientCapabilities,
    CodeActionKindLiteralSupport, CodeActionLiteralSupport, CodeLensWorkspaceClientCapabilities,
    CompletionClientCapabilities, CompletionItemCapability, DiagnosticClientCapabilities,
    DiagnosticTag, DiagnosticWorkspaceClientCapabilities, DidChangeWatchedFilesClientCapabilities,
    DocumentSymbolClientCapabilities, DynamicRegistrationClientCapabilities, FailureHandlingKind,
    FoldingRangeClientCapabilities, GeneralClientCapabilities, HoverClientCapabilities,
    InlayHintClientCapabilities, InlayHintWorkspaceClientCapabilities, MarkupKind,
    ParameterInformationSettings, PrepareSupportDefaultBehavior,
    PublishDiagnosticsClientCapabilities, RenameClientCapabilities, ResourceOperationKind,
    SemanticTokensWorkspaceClientCapabilities, ServerCapabilities, SignatureHelpClientCapabilities,
    SignatureInformationSettings, TagSupport, TextDocumentClientCapabilities,
    TextDocumentSyncCapability, TextDocumentSyncClientCapabilities, TextDocumentSyncKind, Uri,
    WindowClientCapabilities, WorkspaceClientCapabilities, WorkspaceEditClientCapabilities,
    WorkspaceFileOperationsClientCapabilities, WorkspaceSymbolClientCapabilities,
};
use serde_json::{Value, json};

use crate::code_action::KINDS;
use crate::{LanguageServer, PositionEncoding, file_uri};

/// What this client can do, for [`ServerSpec::capabilities`](crate::ServerSpec).
pub fn client_capabilities() -> ClientCapabilities {
    ClientCapabilities {
        general: Some(GeneralClientCapabilities {
            position_encodings: Some(PositionEncoding::offered()),
            ..GeneralClientCapabilities::default()
        }),
        text_document: Some(TextDocumentClientCapabilities {
            synchronization: Some(TextDocumentSyncClientCapabilities {
                did_save: Some(true),
                ..TextDocumentSyncClientCapabilities::default()
            }),
            // The first is the one preferred.
            // Items may be snippets, with places to go through (see `completion.rs`).
            completion: Some(CompletionClientCapabilities {
                completion_item: Some(CompletionItemCapability {
                    snippet_support: Some(true),
                    ..CompletionItemCapability::default()
                }),
                ..CompletionClientCapabilities::default()
            }),
            hover: Some(HoverClientCapabilities {
                content_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
                ..HoverClientCapabilities::default()
            }),
            document_symbol: Some(DocumentSymbolClientCapabilities {
                hierarchical_document_symbol_support: Some(true),
                ..DocumentSymbolClientCapabilities::default()
            }),
            inlay_hint: Some(InlayHintClientCapabilities::default()),
            call_hierarchy: Some(Default::default()),
            code_lens: Some(Default::default()),
            type_hierarchy: Some(Default::default()),
            semantic_tokens: Some(crate::semantic::client_semantic_tokens()),
            signature_help: Some(SignatureHelpClientCapabilities {
                signature_information: Some(SignatureInformationSettings {
                    documentation_format: Some(vec![MarkupKind::PlainText]),
                    parameter_information: Some(ParameterInformationSettings {
                        label_offset_support: Some(true),
                    }),
                    active_parameter_support: Some(true),
                }),
                ..SignatureHelpClientCapabilities::default()
            }),
            rename: Some(RenameClientCapabilities {
                prepare_support: Some(true),
                prepare_support_default_behavior: Some(PrepareSupportDefaultBehavior::IDENTIFIER),
                ..RenameClientCapabilities::default()
            }),
            // Without these a server may leave the related places and the tags out.
            publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
                related_information: Some(true),
                tag_support: Some(TagSupport {
                    value_set: vec![DiagnosticTag::UNNECESSARY, DiagnosticTag::DEPRECATED],
                }),
                // A server is given its diagnostics back whole when it is asked what can be
                // done about them.
                data_support: Some(true),
                ..PublishDiagnosticsClientCapabilities::default()
            }),
            // Some servers find nothing unless they can be asked for it, and others then
            // publish less.
            diagnostic: Some(DiagnosticClientCapabilities::default()),
            // A fold hides whole lines: the server gives the last line to hide.
            folding_range: Some(FoldingRangeClientCapabilities {
                line_folding_only: Some(true),
                ..FoldingRangeClientCapabilities::default()
            }),
            // The changes of an action may be asked for when it is chosen.
            code_action: Some(CodeActionClientCapabilities {
                code_action_literal_support: Some(CodeActionLiteralSupport {
                    code_action_kind: CodeActionKindLiteralSupport {
                        value_set: KINDS.iter().map(ToString::to_string).collect(),
                    },
                }),
                is_preferred_support: Some(true),
                data_support: Some(true),
                resolve_support: Some(CodeActionCapabilityResolveSupport {
                    properties: vec!["edit".to_owned()],
                }),
                ..CodeActionClientCapabilities::default()
            }),
            ..TextDocumentClientCapabilities::default()
        }),
        // What `apply_workspace_edit` of the workspace does.
        workspace: Some(WorkspaceClientCapabilities {
            // A server asks for changes while it runs a command.
            apply_edit: Some(true),
            execute_command: Some(DynamicRegistrationClientCapabilities::default()),
            workspace_edit: Some(WorkspaceEditClientCapabilities {
                document_changes: Some(true),
                resource_operations: Some(vec![
                    ResourceOperationKind::Create,
                    ResourceOperationKind::Rename,
                    ResourceOperationKind::Delete,
                ]),
                failure_handling: Some(FailureHandlingKind::Undo),
                ..WorkspaceEditClientCapabilities::default()
            }),
            // Asked for by `ask_project_symbols` of the workspace.
            symbol: Some(WorkspaceSymbolClientCapabilities::default()),
            diagnostic: Some(DiagnosticWorkspaceClientCapabilities {
                refresh_support: Some(true),
            }),
            inlay_hint: Some(InlayHintWorkspaceClientCapabilities {
                refresh_support: Some(true),
            }),
            semantic_tokens: Some(SemanticTokensWorkspaceClientCapabilities {
                refresh_support: Some(true),
            }),
            code_lens: Some(CodeLensWorkspaceClientCapabilities {
                refresh_support: Some(true),
            }),
            did_change_watched_files: Some(DidChangeWatchedFilesClientCapabilities {
                dynamic_registration: Some(true),
                relative_pattern_support: Some(true),
            }),
            file_operations: Some(WorkspaceFileOperationsClientCapabilities {
                will_rename: Some(true),
                did_rename: Some(true),
                ..WorkspaceFileOperationsClientCapabilities::default()
            }),
            ..WorkspaceClientCapabilities::default()
        }),
        // A server says then when it starts to look at the project, and when it is done.
        window: Some(WindowClientCapabilities {
            work_done_progress: Some(true),
            ..WindowClientCapabilities::default()
        }),
        ..ClientCapabilities::default()
    }
}

/// How a server wants to be told of changes: not at all, with the whole text, or with what
/// changed. Not at all if it did not say.
fn change_kind(capabilities: &ServerCapabilities) -> TextDocumentSyncKind {
    let kind = match &capabilities.text_document_sync {
        Some(TextDocumentSyncCapability::Kind(kind)) => Some(*kind),
        Some(TextDocumentSyncCapability::Options(options)) => options.change,
        None => None,
    };
    kind.unwrap_or(TextDocumentSyncKind::NONE)
}

/// The part of `old` that is different in `new`, and what is there in `new`: everything
/// between what the two have in common at the start and at the end. `None` if they are the
/// same.
pub fn difference<'a>(old: &str, new: &'a str) -> Option<(Range<usize>, &'a str)> {
    if old == new {
        return None;
    }
    let same = |(a, b): &(&u8, &u8)| a == b;
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(start) {
        start -= 1;
    }
    let (old_rest, new_rest) = (&old.as_bytes()[start..], &new.as_bytes()[start..]);
    let mut end = old_rest
        .iter()
        .rev()
        .zip(new_rest.iter().rev())
        .take_while(same)
        .count();
    while !old.is_char_boundary(old.len() - end) {
        end -= 1;
    }
    Some((start..old.len() - end, &new[start..new.len() - end]))
}

/// The `contentChanges` that turn `old` into `new` for a server that is told of changes
/// the `kind` way. `None` if there is nothing to tell.
fn content_changes(
    old: &str,
    new: &str,
    kind: TextDocumentSyncKind,
    encoding: PositionEncoding,
) -> Option<Value> {
    let (range, text) = difference(old, new)?;
    if kind == TextDocumentSyncKind::INCREMENTAL {
        let (start, end) = (
            encoding.position(old, range.start),
            encoding.position(old, range.end),
        );
        Some(json!([{"range": {"start": start, "end": end}, "text": text}]))
    } else if kind == TextDocumentSyncKind::FULL {
        Some(json!([{"text": new}]))
    } else {
        None
    }
}

/// A document a server was told is open, as the server knows it.
pub struct SyncedDocument {
    uri: Uri,
    /// Goes up with every change the server is sent.
    version: i32,
    /// The text the server has.
    text: String,
}

impl SyncedDocument {
    /// Tells `server`, which must be ready, that the file at `path` is open, written in
    /// `language` and with `text` in it. `None`, and nothing is sent, for a path the
    /// protocol cannot name.
    pub fn open(
        server: &LanguageServer,
        path: &Path,
        language: &str,
        text: String,
    ) -> Option<Self> {
        let document = Self {
            uri: file_uri(path)?,
            version: 1,
            text,
        };
        let item = json!({
            "uri": document.uri,
            "languageId": language,
            "version": document.version,
            "text": document.text,
        });
        server.notify("textDocument/didOpen", json!({"textDocument": item}));
        Some(document)
    }

    pub fn uri(&self) -> &Uri {
        &self.uri
    }

    /// The version of the text the server has.
    pub fn version(&self) -> i32 {
        self.version
    }

    /// The text the server has.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text is now `text`: the server is sent what changed, the way it asked for, under
    /// the next version. Nothing is sent if the text is the same. Returns what changed,
    /// whether or not the server wanted to know: the range of the old text that was
    /// replaced, and how many bytes are there now.
    pub fn change(
        &mut self,
        server: &LanguageServer,
        text: String,
    ) -> Option<(Range<usize>, usize)> {
        let (range, new) = difference(&self.text, &text)?;
        let changed = (range, new.len());
        let capabilities = server.capabilities()?;
        let encoding = PositionEncoding::chosen(capabilities);
        let changes = content_changes(&self.text, &text, change_kind(capabilities), encoding);
        if let Some(changes) = changes {
            self.version += 1;
            let document = json!({"uri": self.uri, "version": self.version});
            let params = json!({"textDocument": document, "contentChanges": changes});
            server.notify("textDocument/didChange", params);
        }
        self.text = text;
        Some(changed)
    }

    /// The file was saved with the text the server has.
    pub fn save(&self, server: &LanguageServer) {
        let params = json!({"textDocument": {"uri": self.uri}});
        server.notify("textDocument/didSave", params);
    }

    /// The file is no longer open: the server goes by what is on disk again.
    pub fn close(self, server: &LanguageServer) {
        let params = json!({"textDocument": {"uri": self.uri}});
        server.notify("textDocument/didClose", params);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_client_says_what_it_knows_of_a_diagnostic() {
        let said = serde_json::to_value(client_capabilities()).unwrap();
        let known = &said["textDocument"]["publishDiagnostics"];
        // Unnecessary and deprecated code.
        assert_eq!(known["tagSupport"], json!({"valueSet": [1, 2]}));
        assert_eq!(known["relatedInformation"], json!(true));
    }

    #[test]
    fn the_client_says_which_workspace_edits_it_makes() {
        let said = serde_json::to_value(client_capabilities()).unwrap();
        let expected = json!({
            "documentChanges": true,
            "resourceOperations": ["create", "rename", "delete"],
            "failureHandling": "undo",
        });
        assert_eq!(said["workspace"]["workspaceEdit"], expected);
    }

    #[test]
    fn the_difference_is_what_lies_between_the_common_start_and_end() {
        let different = |old: &str, new: &str| {
            difference(old, new).map(|(range, text)| (range, text.to_owned()))
        };
        assert_eq!(different("same", "same"), None);
        assert_eq!(different("", "new"), Some((0..0, "new".into())));
        assert_eq!(different("old", ""), Some((0..3, String::new())));
        assert_eq!(
            different("let a = 1;", "let ab = 1;"),
            Some((5..5, "b".into()))
        );
        assert_eq!(
            different("let ab = 1;", "let a = 1;"),
            Some((5..6, String::new()))
        );
        assert_eq!(different("one two", "one 2"), Some((4..7, "2".into())));
        // A repeated character is taken from the end: the start is not counted twice.
        assert_eq!(different("aa", "aaa"), Some((2..2, "a".into())));
        assert_eq!(different("aaa", "aa"), Some((2..3, String::new())));
        // Characters are never cut at the start: é and è share their first byte, 😀 and 😁
        // three...
        assert_eq!(different("é", "è"), Some((0..2, "è".into())));
        assert_eq!(different("a😀b", "a😁b"), Some((1..5, "😁".into())));
        // ... nor at the end: é and ĩ share their last byte.
        assert_eq!(different("xéy", "xĩy"), Some((1..3, "ĩ".into())));
    }

    #[test]
    fn a_change_is_told_the_way_the_server_asked_for() {
        let (old, new) = ("héllo 😀\nworld", "héllo 😀\nwörld!");
        let told = |kind, encoding| content_changes(old, new, kind, encoding);
        let range = |start: u32, end: u32| json!({"start": {"line": 1, "character": start}, "end": {"line": 1, "character": end}});
        let incremental = TextDocumentSyncKind::INCREMENTAL;
        assert_eq!(
            told(incremental, PositionEncoding::Utf16),
            Some(json!([{"range": range(1, 5), "text": "örld!"}]))
        );
        // The first line is not counted: its é and 😀 do not move what is on the second.
        assert_eq!(
            told(incremental, PositionEncoding::Utf8),
            Some(json!([{"range": range(1, 5), "text": "örld!"}]))
        );
        let full = told(TextDocumentSyncKind::FULL, PositionEncoding::Utf16);
        assert_eq!(full, Some(json!([{"text": new}])));
        assert_eq!(
            told(TextDocumentSyncKind::NONE, PositionEncoding::Utf16),
            None
        );
        let same = content_changes(old, old, incremental, PositionEncoding::Utf16);
        assert_eq!(same, None);

        // On one line, what comes before counts in the server's units.
        let told = |encoding| content_changes("é😀 a", "é😀 b", incremental, encoding);
        let range = |at: u32| json!({"start": {"line": 0, "character": at}, "end": {"line": 0, "character": at + 1}});
        for (encoding, at) in [
            (PositionEncoding::Utf8, 7),
            (PositionEncoding::Utf16, 4),
            (PositionEncoding::Utf32, 3),
        ] {
            let expected = json!([{"range": range(at), "text": "b"}]);
            assert_eq!(told(encoding), Some(expected), "{encoding:?}");
        }
    }

    #[test]
    fn a_server_says_how_it_wants_changes_in_either_form() {
        let kind = |sync: Value| {
            let capabilities = json!({"textDocumentSync": sync});
            change_kind(&serde_json::from_value(capabilities).unwrap())
        };
        assert_eq!(kind(json!(2)), TextDocumentSyncKind::INCREMENTAL);
        assert_eq!(kind(json!(1)), TextDocumentSyncKind::FULL);
        assert_eq!(
            kind(json!({"openClose": true, "change": 2})),
            TextDocumentSyncKind::INCREMENTAL
        );
        assert_eq!(kind(json!({"openClose": true})), TextDocumentSyncKind::NONE);
        assert_eq!(
            change_kind(&ServerCapabilities::default()),
            TextDocumentSyncKind::NONE
        );
    }
}
