//! Completion: an editor asks what could be written at its cursor, and the file's language
//! servers answer.

use gpui::{App, Context, Entity};
use serde_json::json;
use xm_editor::{Completion, Editor};
use xm_lsp::{PositionEncoding, completion_items, completion_triggers, provides_completion};

use crate::Workspace;

impl Workspace {
    /// Asks every language server that has the file of `editor` open, and completes, what
    /// could be written at `place` (an offset of the text). Each answer is given to the
    /// editor when it comes, which takes it if that place is still the one it asked about.
    pub(crate) fn request_completions(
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
        // For the snippets that write the name of the file: it may have changed since.
        let name = file
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        editor.update(cx, |editor, _| editor.set_file_name(name));
        for running in &self.language_servers {
            let open = running.documents.iter().find(|open| open.path == file.path);
            let (Some(server), Some(open)) = (&running.server, open) else {
                continue;
            };
            let completes = |it: &&xm_lsp::lsp_types::ServerCapabilities| provides_completion(it);
            let Some(capabilities) = server.capabilities().filter(completes) else {
                continue;
            };
            let encoding = PositionEncoding::chosen(capabilities);
            let text = open.synced.text().to_owned();
            // Why it is asked: the character just typed is one the server wants to be
            // asked after, or else because the user is writing a word or asked.
            let typed = text
                .get(..place)
                .and_then(|before| before.chars().next_back());
            let context = match typed.filter(|c| completion_triggers(capabilities).contains(c)) {
                Some(trigger) => json!({"triggerKind": 2, "triggerCharacter": trigger.to_string()}),
                None => json!({"triggerKind": 1}),
            };
            let params = json!({
                "textDocument": {"uri": open.synced.uri()},
                "position": encoding.position(&text, place),
                "context": context,
            });
            // The answer comes on a thread of the server's, where it is read too.
            let (sender, answer) = async_channel::bounded(1);
            server.request("textDocument/completion", params, move |answer| {
                let items = answer.map(|answer| completion_items(answer, &text, encoding, place));
                let _ = sender.send_blocking(items.unwrap_or_default());
            });
            let editor = editor.downgrade();
            cx.spawn(async move |_, cx| {
                let Ok(items) = answer.recv().await else {
                    return;
                };
                let item = |item: xm_lsp::Completed| Completion {
                    label: item.label,
                    detail: item.detail,
                    filter: item.filter,
                    edit: item.edit,
                    additional: item.additional,
                    is_snippet: item.is_snippet,
                };
                let items: Vec<Completion> = items.into_iter().map(item).collect();
                let _ = editor.update(cx, |editor, cx| editor.show_completions(place, items, cx));
            })
            .detach();
        }
    }

    /// Tells the editors of each open file after which characters to ask for completions:
    /// those the servers that have the file open want to be asked after.
    pub(crate) fn give_completion_triggers(&self, cx: &mut App) {
        for file in &self.open_files {
            let mut triggers = Vec::new();
            for running in &self.language_servers {
                let open = running.documents.iter().any(|open| open.path == file.path);
                let server = running.server.as_ref().filter(|_| open);
                let capabilities = server.and_then(|server| server.capabilities());
                triggers.extend(capabilities.map(completion_triggers).unwrap_or_default());
            }
            for view in &file.views {
                if let Some(editor) = self.editor_of(*view, cx) {
                    let triggers = triggers.clone();
                    editor.update(cx, |editor, _| editor.set_completion_triggers(triggers));
                }
            }
        }
    }
}
