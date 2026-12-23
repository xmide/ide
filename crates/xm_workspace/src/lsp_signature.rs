//! Signature help: an editor asks how the call its cursor is in can be made, and the
//! file's language server answers.

use gpui::{App, Context, Entity};
use serde_json::json;
use xm_editor::{Editor, Signature};
use xm_lsp::{PositionEncoding, provides_signature_help, signature_help, signature_triggers};

use crate::Workspace;

impl Workspace {
    /// Asks the first language server that has the file of `editor` open, and gives
    /// signature help, about the call at `place` (an offset of the text). The answer is
    /// given to the editor when it comes, which shows it if the cursor is still there. No
    /// answer, or a refusal, is given as no signatures: the editor closes what it shows.
    pub(crate) fn request_signature_help(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
        cx: &mut Context<Self>,
    ) {
        // The server must have the text the place is in.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let file = self.open_files.iter().find(of_view);
        let asked = file.and_then(|file| {
            self.language_servers.iter().find_map(|running| {
                let open = running
                    .documents
                    .iter()
                    .find(|open| open.path == file.path)?;
                let server = running.server.as_ref()?;
                let capabilities = server.capabilities()?;
                provides_signature_help(capabilities).then_some((server, open, capabilities))
            })
        });
        let Some((server, open, capabilities)) = asked else {
            editor.update(cx, |editor, cx| {
                editor.show_signatures(place, Vec::new(), 0, cx)
            });
            return;
        };
        let encoding = PositionEncoding::chosen(capabilities);
        let params = json!({
            "textDocument": {"uri": open.synced.uri()},
            "position": encoding.position(open.synced.text(), place),
        });
        // The answer comes on a thread of the server's.
        let (sender, answer) = async_channel::bounded(1);
        server.request("textDocument/signatureHelp", params, move |answer| {
            let _ = sender.send_blocking(answer.ok().and_then(signature_help));
        });
        let editor = editor.downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(answer) = answer.recv().await else {
                return;
            };
            let (signatures, active) = answer.unwrap_or_default();
            let signature = |it: xm_lsp::Signature| Signature {
                label: it.label,
                parameter: it.parameter,
                documentation: it.documentation,
            };
            let signatures: Vec<Signature> = signatures.into_iter().map(signature).collect();
            let _ = editor.update(cx, |editor, cx| {
                editor.show_signatures(place, signatures, active, cx)
            });
        })
        .detach();
    }

    /// Tells the editors of each open file after which characters to ask for the signature
    /// of a call: those the servers that have the file open want to be asked after.
    pub(crate) fn give_signature_triggers(&self, cx: &mut App) {
        for file in &self.open_files {
            let mut triggers = Vec::new();
            for running in &self.language_servers {
                let open = running.documents.iter().any(|open| open.path == file.path);
                let server = running.server.as_ref().filter(|_| open);
                let capabilities = server.and_then(|server| server.capabilities());
                triggers.extend(capabilities.map(signature_triggers).unwrap_or_default());
            }
            for view in &file.views {
                if let Some(editor) = self.editor_of(*view, cx) {
                    let triggers = triggers.clone();
                    editor.update(cx, |editor, _| editor.set_signature_triggers(triggers));
                }
            }
        }
    }
}
