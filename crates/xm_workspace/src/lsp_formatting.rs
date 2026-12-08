//! Format Document: the language server of the active tab's file says how its text should
//! be laid out, and the text is changed so.

use std::ops::Range;

use gpui::{AnyView, Context};
use serde_json::json;
use xm_lsp::{PositionEncoding, formatting_edits, provides_formatting};

use crate::Workspace;

/// How wide the editor draws a tab, which is what its tab key writes.
const TAB_SIZE: u32 = 4;

impl Workspace {
    /// Asks the first language server that has the file of the active tab open, and
    /// formats, how the document should be laid out, and makes its changes as one undo
    /// step, with the cursors kept where they were in the text. An answer that comes after
    /// the document changed again is dropped: it is about another text. Nothing happens
    /// in a tab that is not a text editor, or without such a server.
    pub fn format_active_document(&mut self, cx: &mut Context<Self>) {
        let view = self.pane.read(cx).active_view().map(AnyView::entity_id);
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
        let options = json!({"tabSize": TAB_SIZE, "insertSpaces": false});
        let params = json!({"textDocument": {"uri": open.synced.uri()}, "options": options});
        let text = open.synced.text().to_string();
        // The answer comes on a thread of the server's.
        let (sender, answer) = async_channel::bounded(1);
        server.request("textDocument/formatting", params, move |answer| {
            let edits = answer.map(|answer| formatting_edits(answer, &text, encoding));
            let _ = sender.send_blocking(edits.unwrap_or_default());
        });
        let document = editor.read(cx).document().clone();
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
