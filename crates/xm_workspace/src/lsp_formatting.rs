//! Format Document: the language server of the active tab's file says how its text should
//! be laid out, and the text is changed so.

use std::ops::Range;

use gpui::{AnyView, Context};
use serde_json::{Value, json};
use xm_lsp::{PositionEncoding, formatting_edits, provides_formatting};
use xm_text::Indentation;

use crate::Workspace;

/// The options of a formatting request for a text indented so, a tab being drawn as wide as
/// `tab_size`.
fn formatting_options(indentation: Indentation, tab_size: usize) -> Value {
    match indentation {
        Indentation::Tab => json!({"tabSize": tab_size, "insertSpaces": false}),
        Indentation::Spaces(count) => json!({"tabSize": count, "insertSpaces": true}),
    }
}

impl Workspace {
    /// Asks the first language server that has the file of the active tab open, and
    /// formats, how the document should be laid out, with the indentation it has, and makes
    /// its changes as one undo step, with the cursors kept where they were in the text. An answer that comes after
    /// the document changed again is dropped: it is about another text. Nothing happens
    /// in a tab that is not a text editor, or without such a server.
    pub fn format_active_document(&mut self, cx: &mut Context<Self>) {
        let view = self
            .area
            .pane
            .read(cx)
            .active_view()
            .map(AnyView::entity_id);
        let Some(editor) = view.and_then(|view| self.editor_of(view, cx)) else {
            return;
        };
        // The server must have the text it is to format.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        let formats = self.language_servers.iter().find_map(|running| {
            let open = running.documents.iter().find(|open| open.path == file.path);
            let (server, open) = (running.server.as_ref()?, open?);
            let capabilities = server.capabilities()?;
            provides_formatting(capabilities).then_some((server, open, capabilities))
        });
        let Some((server, open, capabilities)) = formats else {
            return;
        };
        let encoding = PositionEncoding::chosen(capabilities);
        let document = editor.read(cx).document().clone();
        let options = formatting_options(
            document.read(cx).indentation(),
            editor.read(cx).options().tab_size,
        );
        let params = json!({"textDocument": {"uri": open.synced.uri()}, "options": options});
        let text = open.synced.text().to_string();
        // The answer comes on a thread of the server's.
        let (sender, answer) = async_channel::bounded(1);
        server.request("textDocument/formatting", params, move |answer| {
            let edits = answer.map(|answer| formatting_edits(answer, &text, encoding));
            let _ = sender.send_blocking(edits.unwrap_or_default());
        });
        let asked = document.read(cx).version();
        let document = document.downgrade();
        cx.spawn(async move |_, cx| {
            let edits = answer.recv().await.unwrap_or_default();
            let _ = document.update(cx, |document, cx| {
                if document.version() == asked && !edits.is_empty() {
                    let mut borrowed: Vec<(Range<usize>, &str)> = Vec::new();
                    for (range, text) in &edits {
                        borrowed.push((range.clone(), text));
                    }
                    document.replace(&borrowed, cx);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_is_asked_for_the_indentation_of_the_text() {
        let tabs = json!({"tabSize": 4, "insertSpaces": false});
        assert_eq!(formatting_options(Indentation::Tab, 4), tabs);
        let spaces = json!({"tabSize": 2, "insertSpaces": true});
        assert_eq!(formatting_options(Indentation::Spaces(2), 4), spaces);
    }
}
