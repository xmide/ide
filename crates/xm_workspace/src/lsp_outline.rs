//! The outline: the symbols of the file of the active editor, as a language server of the
//! file tells them, kept for whoever shows them.
//!
//! The server is asked when another editor becomes the active one, and again a moment
//! after its text stops changing. Until it has answered for the new text the symbols of
//! the old one stay, so that what shows them does not blink while the user types; those
//! of another file go at once. Whoever observes the workspace is notified when they change.

use std::ops::Range;

use gpui::{App, Context, Entity, EntityId, Task, Window};
use serde_json::json;
use xm_editor::Editor;
use xm_lsp::lsp_types::SymbolKind;
use xm_lsp::{PositionEncoding, document_symbols, provides_document_symbols};
use xm_text::Selection;

use crate::Workspace;
use crate::asked_diagnostics::TYPING_PAUSE;

/// A symbol of the active file, in the tree of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineSymbol {
    pub name: String,
    /// More about it, such as its signature, if the server says.
    pub detail: Option<String>,
    pub kind: SymbolKind,
    /// All of it, in offsets of the text it was asked about.
    pub range: Range<usize>,
    /// Where its name is: the place to go to.
    pub place: usize,
    /// How many symbols it is inside of. A symbol comes after the one it is in and before
    /// those in it.
    pub depth: usize,
}

/// What is known of the symbols of the active file.
#[derive(Default)]
pub(crate) struct Outline {
    /// The active editor and the version of its document that were last looked at.
    looked: Option<(EntityId, u64)>,
    /// The question: it waits for the text to rest, then for the answer.
    looking: Option<Task<()>>,
    /// Whether a server was asked about what was looked at.
    asked: bool,
    symbols: Vec<OutlineSymbol>,
}

impl Workspace {
    /// The symbols of the file of the active editor, in the order of the text. Empty while
    /// no server has told them.
    pub fn outline(&self) -> &[OutlineSymbol] {
        &self.outline.symbols
    }

    /// Which of [`Workspace::outline`] the cursor of the active editor is in: the innermost.
    pub fn outline_at_cursor(&self, cx: &App) -> Option<usize> {
        let head = self.active_editor(cx)?.read(cx).selection().head();
        let around = |it: &OutlineSymbol| it.range.start <= head && head <= it.range.end;
        // A symbol comes before those in it.
        self.outline.symbols.iter().rposition(around)
    }

    /// Puts the cursor of the active editor on the name of the symbol at `index` of
    /// [`Workspace::outline`], and the keyboard in the editor if `focus`.
    pub fn go_to_outline_symbol(
        &mut self,
        index: usize,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.outline.symbols.get(index).map(|symbol| symbol.place) else {
            return;
        };
        self.in_active_editor(cx, move |_, editor, cx| {
            editor.update(cx, |editor, cx| {
                // The text may be shorter than when the server was asked.
                let place = editor.buffer().clip_offset(place);
                editor.jump_to(Selection::cursor(place), cx);
            });
        });
        if focus {
            self.focus_active_tab(window, cx);
        }
    }

    /// Brings the outline in step with the active editor: called whenever another tab may
    /// have become the active one, or the text of an editor changed. Nothing is done while
    /// all of that is as it was.
    pub(crate) fn look_for_outline(&mut self, cx: &mut Context<Self>) {
        let editor = self.active_editor(cx);
        let version = |editor: &Entity<Editor>| editor.read(cx).document().read(cx).version();
        let looked = editor.as_ref().map(|it| (it.entity_id(), version(it)));
        if self.outline.looked == looked {
            return;
        }
        let of = |looked: Option<(EntityId, u64)>| looked.map(|(editor, _)| editor);
        let same_editor = of(self.outline.looked) == of(looked);
        self.outline.looked = looked;
        self.outline.looking = None;
        self.outline.asked = false;
        if !same_editor && !self.outline.symbols.is_empty() {
            self.outline.symbols.clear();
            cx.notify();
        }
        let Some(editor) = editor else {
            return;
        };
        // A closed editor is not kept by a question about it.
        let editor = editor.downgrade();
        self.outline.looking = Some(cx.spawn(async move |this, cx| {
            // Another file is asked about at once; one that is being written, when it rests.
            if same_editor {
                cx.background_executor().timer(TYPING_PAUSE).await;
            }
            let ask = |this: &mut Self, cx: &mut Context<Self>| {
                let answer = this.ask_outline(&editor.upgrade()?, cx);
                this.outline.asked = answer.is_some();
                answer
            };
            let answer = this.update(cx, ask).ok().flatten();
            let symbols = match answer {
                Some(answer) => answer.recv().await.unwrap_or_default(),
                None => Vec::new(),
            };
            let _ = this.update(cx, |this, cx| {
                // Dropped with the question if anything changed since.
                if this.outline.looked == looked && this.outline.symbols != symbols {
                    this.outline.symbols = symbols;
                    cx.notify();
                }
                this.outline.looking = None;
            });
        }));
    }

    /// A server may have become ready for the file of the active editor since its symbols
    /// were looked for: if none was asked then, and one can be now, they are looked for
    /// again.
    pub(crate) fn look_again_for_outline(&mut self, cx: &mut Context<Self>) {
        if self.outline.asked || self.outline.looking.is_some() {
            return;
        }
        let Some(view) = self.active_editor(cx).map(|editor| editor.entity_id()) else {
            return;
        };
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        let tells = self.language_servers.iter().any(|running| {
            let open = running.documents.iter().any(|open| open.path == file.path);
            let server = running.server.as_ref().filter(|_| open);
            let capabilities = server.and_then(|server| server.capabilities());
            capabilities.is_some_and(provides_document_symbols)
        });
        if tells {
            self.outline.looked = None;
            self.look_for_outline(cx);
        }
    }

    /// Asks the first language server that has the file of `editor` open, and knows the
    /// symbols of a document, for those of that file. `None` without such a server.
    fn ask_outline(
        &mut self,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> Option<async_channel::Receiver<Vec<OutlineSymbol>>> {
        // The server must have the text the symbols are in.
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
            provides_document_symbols(capabilities).then_some((server, open, capabilities))
        })?;
        let encoding = PositionEncoding::chosen(capabilities);
        let text = open.synced.text().to_owned();
        let params = json!({"textDocument": {"uri": open.synced.uri()}});
        // The answer comes on a thread of the server's, where it is read too.
        let (sender, answer) = async_channel::bounded(1);
        server.request("textDocument/documentSymbol", params, move |answer| {
            let found = answer.map(document_symbols).unwrap_or_default();
            let symbol = |it: xm_lsp::DocumentSymbolFound| {
                let start = encoding.offset(&text, it.range.start);
                let place = encoding.offset(&text, it.selection.start);
                OutlineSymbol {
                    name: it.name,
                    detail: it.detail,
                    kind: it.kind,
                    range: start..encoding.offset(&text, it.range.end).max(start),
                    place: place.max(start),
                    depth: it.depth,
                }
            };
            let _ = sender.send_blocking(found.into_iter().map(symbol).collect());
        });
        Some(answer)
    }
}
