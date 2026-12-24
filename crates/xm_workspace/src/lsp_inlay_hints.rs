//! Inlay hints: what a language server would have shown inside the lines of the file of
//! the active editor, such as the types of its variables and the names of the parameters
//! of its calls, drawn there in the muted colour of text that is not the file's.
//!
//! The server is asked when another editor becomes the active one, a moment after its
//! text stops changing, and when the server says that its hints are others now
//! (`workspace/inlayHint/refresh`); a server that gives up because it is still reading the
//! project is asked again a few times. Until it has answered the hints stay, and the document
//! moves them with what is typed. The setting `editor.inlay_hints` takes them away.

use gpui::{Context, Entity, EntityId, Task};
use serde_json::json;
use xm_editor::{DecorationOwner, Editor, InlineText};
use xm_lsp::{PositionEncoding, RequestError, inlay_hints, provides_inlay_hints};

use crate::Workspace;
use crate::asked_diagnostics::TYPING_PAUSE;

/// Whose the texts are, among those put inside lines.
fn owner() -> DecorationOwner {
    DecorationOwner {
        order: 2,
        name: "inlay-hints".into(),
    }
}

/// The codes a server refuses with when it gave up an answer because its state changed
/// meanwhile (`ContentModified`), or by itself (`ServerCancelled`).
const GAVE_UP: [i64; 2] = [-32801, -32802];

/// How many times a server that gave up is asked again.
const TRIES: usize = 5;

/// A hint: where it goes in the text, what it says, and what is said of it.
type Hint = (usize, String, Option<String>);

/// What is known of the hints of the active file.
#[derive(Default)]
pub(crate) struct InlayHints {
    /// The active editor, the version of its document, and whether hints are wanted, as
    /// last looked at.
    looked: Option<(EntityId, u64, bool)>,
    /// The question: it waits for the text to rest, then for the answer.
    looking: Option<Task<()>>,
    /// Whether a server was asked about what was looked at.
    asked: bool,
}

impl Workspace {
    /// Brings the hints in step with the active editor: called whenever another tab may
    /// have become the active one, or the text of an editor changed. Nothing is done while
    /// all of that is as it was.
    pub(crate) fn look_for_inlay_hints(&mut self, cx: &mut Context<Self>) {
        let editor = self.active_editor(cx);
        let state = |editor: &Entity<Editor>| {
            let id = editor.entity_id();
            let editor = editor.read(cx);
            let version = editor.document().read(cx).version();
            (id, version, editor.options().inlay_hints)
        };
        let looked = editor.as_ref().map(state);
        if self.inlay_hints.looked == looked {
            return;
        }
        let of = |looked: Option<(EntityId, u64, bool)>| looked.map(|(editor, ..)| editor);
        let same_editor = of(self.inlay_hints.looked) == of(looked);
        self.inlay_hints.looked = looked;
        self.inlay_hints.looking = None;
        self.inlay_hints.asked = false;
        let Some((editor, (.., wanted))) = editor.zip(looked) else {
            return;
        };
        let document = editor.read(cx).document().clone();
        if !wanted {
            document.update(cx, |document, cx| {
                document.set_inline_texts(owner(), Vec::new(), cx);
            });
            return;
        }
        // A closed editor is not kept, with its text, by a question about it.
        let (editor, document) = (editor.downgrade(), document.downgrade());
        self.inlay_hints.looking = Some(cx.spawn(async move |this, cx| {
            // Another file is asked about at once; one that is being written, when it rests.
            if same_editor {
                cx.background_executor().timer(TYPING_PAUSE).await;
            }
            let ask = |this: &mut Self, cx: &mut Context<Self>| {
                let answer = this.ask_inlay_hints(&editor.upgrade()?, cx);
                this.inlay_hints.asked = answer.is_some();
                answer
            };
            let mut again = 0;
            let hints = loop {
                let Some(answer) = this.update(cx, ask).ok().flatten() else {
                    break None;
                };
                match answer.recv().await {
                    Ok(Some(hints)) => break Some(hints),
                    // The server was not done with the text: a little later it may be.
                    Ok(None) if again < TRIES => {
                        again += 1;
                        cx.background_executor().timer(TYPING_PAUSE).await;
                    }
                    _ => break None,
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.inlay_hints.looking = None;
                // Dropped with the question if anything changed since; a server that
                // refused leaves what there was.
                let asked = this.inlay_hints.looked == looked;
                let (Some(hints), Some(document)) = (hints.filter(|_| asked), document.upgrade())
                else {
                    return;
                };
                let text = |(offset, text, hover): Hint| InlineText {
                    offset,
                    text: text.into(),
                    color: None,
                    hover: hover.map(Into::into),
                    action: None,
                };
                let texts = hints.into_iter().map(text).collect();
                document.update(cx, |document, cx| {
                    document.set_inline_texts(owner(), texts, cx)
                });
            });
        }));
    }

    /// The server `serial` says that its hints are others now, or one may have become
    /// ready for the file of the active editor: they are asked for again. With `only_new`,
    /// only if no server was asked the last time.
    pub(crate) fn look_again_for_inlay_hints(&mut self, only_new: bool, cx: &mut Context<Self>) {
        let waits = self.inlay_hints.asked || self.inlay_hints.looking.is_some();
        if only_new && waits {
            return;
        }
        let Some(view) = self.active_editor(cx).map(|editor| editor.entity_id()) else {
            return;
        };
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        let hints = self.language_servers.iter().any(|running| {
            let open = running.documents.iter().any(|open| open.path == file.path);
            let server = running.server.as_ref().filter(|_| open);
            let capabilities = server.and_then(|server| server.capabilities());
            capabilities.is_some_and(provides_inlay_hints)
        });
        if hints {
            self.inlay_hints.looked = None;
            self.look_for_inlay_hints(cx);
        }
    }

    /// Asks the first language server that has the file of `editor` open, and gives inlay
    /// hints, for those of all its text. `None` without such a server. The answer is the
    /// hints, or `None` if the server gave up because its own state was changing, which is
    /// a reason to ask again; nothing is sent down the channel if it refuses otherwise.
    fn ask_inlay_hints(
        &mut self,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> Option<async_channel::Receiver<Option<Vec<Hint>>>> {
        // The server must have the text the hints are in.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let file = self.open_files.iter().find(of_view)?;
        let (server, open, capabilities) = self.language_servers.iter().find_map(|running| {
            let open = running
                .documents
                .iter()
                .find(|open| open.path == file.path)?;
            let server = running.server.as_ref()?;
            let capabilities = server.capabilities()?;
            provides_inlay_hints(capabilities).then_some((server, open, capabilities))
        })?;
        let encoding = PositionEncoding::chosen(capabilities);
        let text = open.synced.text().to_owned();
        let range = json!({
            "start": encoding.position(&text, 0),
            "end": encoding.position(&text, text.len()),
        });
        let params = json!({"textDocument": {"uri": open.synced.uri()}, "range": range});
        // The answer comes on a thread of the server's, where it is read too.
        let (sender, answer) = async_channel::bounded(1);
        server.request("textDocument/inlayHint", params, move |answer| {
            let answer = match answer {
                Ok(answer) => answer,
                Err(RequestError::Response(error)) if GAVE_UP.contains(&error.code) => {
                    let _ = sender.send_blocking(None);
                    return;
                }
                Err(_) => return,
            };
            let hint = |hint: xm_lsp::InlayHintFound| {
                (
                    encoding.offset(&text, hint.position),
                    hint.text,
                    hint.tooltip,
                )
            };
            let hints = inlay_hints(answer).into_iter().map(hint).collect();
            let _ = sender.send_blocking(Some(hints));
        });
        Some(answer)
    }

    /// The hints drawn in the document of `editor`: where each is and what it says, for
    /// tests.
    #[cfg(test)]
    pub(crate) fn inlay_hints_shown(
        &self,
        editor: &Entity<Editor>,
        cx: &gpui::App,
    ) -> Vec<(usize, String)> {
        let document = editor.read(cx).document().read(cx);
        let texts = document.inline_texts(&owner()).iter();
        texts.map(|it| (it.offset, it.text.to_string())).collect()
    }
}
