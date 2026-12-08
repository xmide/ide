//! Hover: an editor asks about a place of its text, and the file's language servers answer.

use gpui::{Context, Entity};
use serde_json::json;
use xm_editor::Editor;
use xm_lsp::{PositionEncoding, hover_text, provides_hover};

use crate::Workspace;

impl Workspace {
    /// Asks every language server that has the file of `editor` open, and answers hover,
    /// about the place at `place` (an offset of the text). Each answer is given to the
    /// editor when it comes, which shows it if that place is still the one it wants to
    /// know about.
    pub(crate) fn request_hover(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
        cx: &mut Context<Self>,
    ) {
        // The servers must have the text the place is in.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        for running in &self.language_servers {
            let open = running.documents.iter().find(|open| open.path == file.path);
            let (Some(server), Some(open)) = (&running.server, open) else {
                continue;
            };
            let Some(capabilities) = server.capabilities().filter(|it| provides_hover(it)) else {
                continue;
            };
            let encoding = PositionEncoding::chosen(capabilities);
            let position = encoding.position(open.synced.text(), place);
            let document = json!({"uri": open.synced.uri()});
            let params = json!({"textDocument": document, "position": position});
            // The answer comes on a thread of the server's.
            let (sender, answer) = async_channel::bounded(1);
            server.request("textDocument/hover", params, move |answer| {
                let _ = sender.send_blocking(answer.ok().and_then(hover_text));
            });
            let editor = editor.downgrade();
            cx.spawn(async move |_, cx| {
                if let Ok(Some(text)) = answer.recv().await {
                    let _ = editor.update(cx, |editor, cx| editor.show_hover(place, &text, cx));
                }
            })
            .detach();
        }
    }
}
