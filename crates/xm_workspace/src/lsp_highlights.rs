//! The uses of the symbol at the cursor: when the cursor of the active editor rests on a
//! name, a language server of the file is asked where else in the file it is used, and
//! those places are marked, the ones that write it more than the ones that read it.
//!
//! The marks are of that symbol in that text. They stay while the cursor moves inside any
//! of them, and go when it leaves them, when the text changes, when another editor becomes
//! the active one, and when the setting `editor.occurrences_highlight` is turned off; then
//! the server is asked again for where the cursor is, a moment after it stops.

use std::ops::Range;

use gpui::{Context, Entity, EntityId, Task, WeakEntity};
use serde_json::json;
use xm_editor::{DecorationOwner, Document, Editor, RangeDecoration, RangeStyle};
use xm_lsp::{PositionEncoding, document_highlights, provides_document_highlight};
use xm_theme::Color;

use crate::Workspace;
use crate::asked_diagnostics::TYPING_PAUSE;

/// What marks the uses: under what is said of them, such as a diagnostic's line.
fn owner() -> DecorationOwner {
    DecorationOwner {
        order: 1,
        name: "symbol-uses".into(),
    }
}

/// Behind a use that reads the symbol, or of which the server does not say: a grey that
/// shows on a dark and on a light background.
const READ: Color = Color::Rgba(0x8080_8040);
/// Behind a use that writes it.
const WRITTEN: Color = Color::Rgba(0x8080_8080);

/// What the marks are about: the editor, where its one cursor is (nowhere if it has
/// several, or a selection), the version of its document, and whether marks are wanted.
type Looked = (EntityId, Option<usize>, u64, bool);

/// The uses a server found: where each is in the text, and whether it writes the symbol.
type Uses = Vec<(Range<usize>, bool)>;

/// What is known of the uses of the symbol at the cursor.
#[derive(Default)]
pub(crate) struct SymbolUses {
    looked: Option<Looked>,
    /// The question: it waits for the cursor to rest, then for the answer.
    looking: Option<Task<()>>,
    /// The document that has the marks, the version of its text they are of, and where
    /// they are.
    marked: Option<(WeakEntity<Document>, u64, Vec<Range<usize>>)>,
}

impl Workspace {
    /// Brings the marks in step with the active editor, if `editor` is that one: called
    /// whenever its cursor may have moved or its text changed. Nothing is done while all
    /// of that is as it was.
    pub(crate) fn look_for_symbol_uses(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        if self.active_editor(cx).as_ref() != Some(editor) {
            return;
        }
        let document = editor.read(cx).document().clone();
        let version = document.read(cx).version();
        let (head, wanted) = {
            let editor = editor.read(cx);
            let selection = editor.selection();
            let one = editor.selections().len() == 1 && selection.is_empty();
            (
                one.then(|| selection.head()),
                editor.options().occurrences_highlight,
            )
        };
        let looked = (editor.entity_id(), head, version, wanted);
        if self.symbol_uses.looked == Some(looked) {
            return;
        }
        self.symbol_uses.looked = Some(looked);
        self.symbol_uses.looking = None;
        // The cursor is still in one of the uses that are marked: they are the same.
        let inside = |(marked, of, uses): &(WeakEntity<Document>, u64, Vec<Range<usize>>)| {
            let here = marked.entity_id() == document.entity_id() && *of == version;
            let on = |head| uses.iter().any(|it| it.start <= head && head <= it.end);
            here && wanted && head.is_some_and(on)
        };
        if self.symbol_uses.marked.as_ref().is_some_and(inside) {
            return;
        }
        if let Some((marked, ..)) = self.symbol_uses.marked.take() {
            let _ = marked.update(cx, |marked, cx| {
                marked.set_range_decorations(owner(), Vec::new(), cx);
            });
        }
        let Some(head) = head.filter(|_| wanted) else {
            return;
        };
        // A closed editor is not kept, with its text, by a question about it.
        let (editor, document) = (editor.downgrade(), document.downgrade());
        self.symbol_uses.looking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let ask = |this: &mut Self, cx: &mut Context<Self>| {
                let editor = editor.upgrade()?;
                this.ask_symbol_uses(&editor, head, cx)
            };
            let Ok(Some(answer)) = this.update(cx, ask) else {
                return;
            };
            let Ok(uses) = answer.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                // Dropped with the question if anything changed since.
                let asked = this.symbol_uses.looked == Some(looked);
                let Some(document) = document.upgrade().filter(|_| asked && !uses.is_empty())
                else {
                    return;
                };
                let decoration = |(range, written): &(Range<usize>, bool)| RangeDecoration {
                    range: range.clone(),
                    style: RangeStyle {
                        background: Some(if *written { WRITTEN } else { READ }),
                        ..RangeStyle::default()
                    },
                    hover: None,
                };
                let decorations = uses.iter().map(decoration).collect();
                document.update(cx, |document, cx| {
                    document.set_range_decorations(owner(), decorations, cx);
                });
                let ranges = uses.into_iter().map(|(range, _)| range).collect();
                this.symbol_uses.marked = Some((document.downgrade(), version, ranges));
            });
        }));
    }

    /// Asks the first language server that has the file of `editor` open, and highlights,
    /// for the uses of the symbol at `place` (an offset of the text). The answer is where
    /// they are in the text and whether each writes the symbol; `None` without such a
    /// server.
    fn ask_symbol_uses(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
        cx: &mut Context<Self>,
    ) -> Option<async_channel::Receiver<Uses>> {
        // The server must have the text the place is in.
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
            provides_document_highlight(capabilities).then_some((server, open, capabilities))
        })?;
        let encoding = PositionEncoding::chosen(capabilities);
        let text = open.synced.text().to_owned();
        let params = json!({
            "textDocument": {"uri": open.synced.uri()},
            "position": encoding.position(&text, place),
        });
        // The answer comes on a thread of the server's, where it is read too.
        let (sender, answer) = async_channel::bounded(1);
        server.request("textDocument/documentHighlight", params, move |answer| {
            let uses = answer.map(document_highlights).unwrap_or_default();
            let place = |(range, written): (xm_lsp::lsp_types::Range, bool)| {
                let range = encoding.offset(&text, range.start)..encoding.offset(&text, range.end);
                (range, written)
            };
            let _ = sender.send_blocking(uses.into_iter().map(place).collect());
        });
        Some(answer)
    }

    /// Where the uses are marked in the document of `editor`, and whether each is marked
    /// as one that writes the symbol, for tests.
    #[cfg(test)]
    pub(crate) fn symbol_uses_marked(
        &self,
        editor: &Entity<Editor>,
        cx: &gpui::App,
    ) -> Vec<(Range<usize>, bool)> {
        let document = editor.read(cx).document().read(cx);
        let marked = document.range_decorations(&owner()).iter();
        let written = |it: &RangeDecoration| it.style.background == Some(WRITTEN);
        marked.map(|it| (it.range.clone(), written(it))).collect()
    }
}
