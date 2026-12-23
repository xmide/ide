//! Format Document: the language server of the active tab's file says how its text should
//! be laid out, and the text is changed so. And the same before a file is saved, where
//! the setting `editor.format_on_save` asks for it, for all languages or for the file's.

use std::ops::Range;
use std::path::Path;
use std::pin::pin;
use std::time::Duration;

use async_channel::Receiver;
use futures::future::{Either, select};
use gpui::{AnyView, App, Context, Entity, Task};
use serde_json::{Value, json};
use xm_editor::{Document, Editor, FORMAT_ON_SAVE_KEY};
use xm_lsp::{PositionEncoding, formatting_edits, provides_formatting};
use xm_settings::{FromValue, Settings};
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

/// What a server says to change: where in the text, and what goes there.
type Edits = Vec<(Range<usize>, String)>;

/// How long a save waits for the server to say how the file is formatted.
pub(crate) const FORMAT_ON_SAVE_WAIT: Duration = Duration::from_secs(2);

/// Makes `edits` in `document` as one undo step, unless it changed since `asked`: they
/// are about another text then.
fn make_edits(document: &mut Document, asked: u64, edits: &Edits, cx: &mut Context<Document>) {
    if document.version() != asked || edits.is_empty() {
        return;
    }
    let mut borrowed: Vec<(Range<usize>, &str)> = Vec::new();
    for (range, text) in edits {
        borrowed.push((range.clone(), text));
    }
    document.replace(&borrowed, cx);
}

impl Workspace {
    /// Asks the first language server that has the file of `editor` open, and formats,
    /// how the document should be laid out, with the indentation it has. Where the answer
    /// comes, and the version of the document it is about; none without such a server.
    /// A server that refuses answers with no changes; one that ends, with nothing.
    fn ask_formatting(
        &mut self,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> Option<(Receiver<Edits>, u64)> {
        // The server must have the text it is to format.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let file = self.open_files.iter().find(of_view)?;
        let (server, open, capabilities) = self.language_servers.iter().find_map(|running| {
            let open = running.documents.iter().find(|open| open.path == file.path);
            let (server, open) = (running.server.as_ref()?, open?);
            let capabilities = server.capabilities()?;
            provides_formatting(capabilities).then_some((server, open, capabilities))
        })?;
        let encoding = PositionEncoding::chosen(capabilities);
        let document = editor.read(cx).document();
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
        Some((answer, document.read(cx).version()))
    }

    /// Format Document: the active tab's text is laid out as its language server says
    /// ([`Self::ask_formatting`]), the changes made as one undo step, with the cursors
    /// kept where they were in the text. An answer that comes after the document changed
    /// again is dropped: it is about another text. Nothing happens in a tab that is not a
    /// text editor, or without such a server.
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
        let Some((answer, asked)) = self.ask_formatting(&editor, cx) else {
            return;
        };
        let document = editor.read(cx).document().downgrade();
        cx.spawn(async move |_, cx| {
            let edits = answer.recv().await.unwrap_or_default();
            let _ = document.update(cx, |document, cx| make_edits(document, asked, &edits, cx));
        })
        .detach();
    }

    /// Whether the settings say that the file at `path` is formatted before it is saved:
    /// what they say for its language, or else for all.
    fn formats_on_save(&self, path: &Path, cx: &App) -> bool {
        let Some(settings) = Settings::global(cx) else {
            return false;
        };
        let (settings, project) = (settings.read(cx), self.settings_project.as_deref());
        let language = crate::languages::language_id(path, cx);
        let own = language.and_then(|language| {
            let own = settings.value_for_language(FORMAT_ON_SAVE_KEY, &language, project);
            own.and_then(bool::from_value)
        });
        let on = own.or_else(|| settings.get(FORMAT_ON_SAVE_KEY, project));
        on.unwrap_or(false)
    }

    /// Format on save: where the settings ask for it and a language server formats the
    /// file of `editor`, at `path`, what is done before writing it. The server is asked,
    /// and its changes are made, as Format Document makes them. It is waited for no
    /// longer than [`FORMAT_ON_SAVE_WAIT`]: without an answer by then, as when it
    /// refuses or has ended, the file is saved as it is.
    pub(crate) fn format_before_save(
        &mut self,
        editor: &Entity<Editor>,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<Task<()>> {
        if !self.formats_on_save(path, cx) {
            return None;
        }
        let (answer, asked) = self.ask_formatting(editor, cx)?;
        let document = editor.read(cx).document().downgrade();
        let late = cx.background_executor().timer(FORMAT_ON_SAVE_WAIT);
        Some(cx.spawn(async move |_, cx| {
            let answer = pin!(answer.recv());
            let Either::Left((Ok(edits), _)) = select(answer, pin!(late)).await else {
                return;
            };
            let _ = document.update(cx, |document, cx| make_edits(document, asked, &edits, cx));
        }))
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
