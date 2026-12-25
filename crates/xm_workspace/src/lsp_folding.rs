//! What can be folded in a file, as its language server says: where a server gives
//! folding ranges, those are the blocks its editors fold, in place of the ones of the
//! syntax tree or of indentation.
//!
//! A server is asked about a document when it is opened and, once the typing stops, when
//! it changed. Its answer is for the text it was asked about: after a change, and until
//! the answer for the new text comes, the editors fold as they would without a server. So
//! do they when the server says nothing can be folded, or refuses.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use gpui::{Context, EntityId, Task};
use serde_json::json;
use xm_lsp::{folding_ranges, provides_folding_ranges};
use xm_syntax::SyntaxTree;

use crate::Workspace;
use crate::asked_diagnostics::TYPING_PAUSE;

/// The lines of each block.
type Blocks = Vec<RangeInclusive<usize>>;

/// What the servers said can be folded.
#[derive(Default)]
pub(crate) struct FoldingRanges {
    /// By the file's path as its tab has it: the version of its document the answer is
    /// about, and the answer.
    found: HashMap<PathBuf, (u64, Blocks)>,
    /// The servers that will be asked once the typing stops, by their serial.
    asking: HashMap<u64, Task<()>>,
}

impl Workspace {
    /// Asks the server about its documents, unless this is called again within the pause.
    pub(crate) fn ask_folding_later(&mut self, serial: u64, cx: &mut Context<Self>) {
        let asking = cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let _ = workspace.update(cx, |workspace, cx| workspace.ask_folding(serial, cx));
        });
        self.folding.asking.insert(serial, asking);
    }

    /// Asks the server, if it gives folding ranges, for those of each of its documents
    /// that it has not answered about as it is now.
    pub(crate) fn ask_folding(&mut self, serial: u64, cx: &mut Context<Self>) {
        self.folding.asking.remove(&serial);
        // What was said of files that no server has open any more is forgotten.
        let servers = &self.language_servers;
        let is_open = |path: &PathBuf| {
            let mut documents = servers.iter().flat_map(|running| &running.documents);
            documents.any(|open| open.path == *path)
        };
        self.folding.found.retain(|path, _| is_open(path));
        let mut servers = self.language_servers.iter();
        let Some(running) = servers.find(|running| running.serial == serial) else {
            return;
        };
        let Some(server) = &running.server else {
            return;
        };
        if !server.capabilities().is_some_and(provides_folding_ranges) {
            return;
        }
        for open in &running.documents {
            let (path, version) = (open.path.clone(), open.seen);
            let known = self.folding.found.get(&path);
            if known.is_some_and(|(of, _)| *of == version) {
                continue;
            }
            let params = json!({"textDocument": {"uri": open.synced.uri()}});
            // The answer comes on a thread of the server's; a refusal is nothing to fold.
            let (sender, answer) = async_channel::bounded(1);
            server.request("textDocument/foldingRange", params, move |answer| {
                let _ = sender.send_blocking(answer.map(folding_ranges).unwrap_or_default());
            });
            cx.spawn(async move |workspace, cx| {
                // A server that went away answers nothing.
                let blocks = answer.recv().await.unwrap_or_default();
                let _ = workspace.update(cx, |workspace, cx| {
                    workspace.folding_answered(&path, version, blocks, cx);
                });
            })
            .detach();
        }
    }

    /// A server said that `blocks` can be folded in the file at `path`, as it was at
    /// `version` of its document.
    fn folding_answered(
        &mut self,
        path: &Path,
        version: u64,
        blocks: Blocks,
        cx: &mut Context<Self>,
    ) {
        match blocks.is_empty() {
            true => self.folding.found.remove(path),
            false => self
                .folding
                .found
                .insert(path.to_owned(), (version, blocks)),
        };
        let file = self.open_files.iter().find(|file| file.path == path);
        if let Some(view) = file.and_then(|file| self.text_view(file, cx)) {
            self.give_fold_blocks(view, cx);
        }
    }

    /// Gives the editors of the file that the tab showing `view` belongs to the blocks
    /// they fold: what a language server said of the text as it is now, or else what the
    /// syntax tree of the file says, or else, with neither, none, and they go by
    /// indentation.
    pub(crate) fn give_fold_blocks(&mut self, view: EntityId, cx: &mut Context<Self>) {
        let Some(editor) = self.editor_of(view, cx) else {
            return;
        };
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        let version = editor.read(cx).document().read(cx).version();
        let said = self.folding.found.get(&file.path);
        let said = said
            .filter(|(of, _)| *of == version)
            .map(|(_, blocks)| blocks.clone());
        let blocks = said.or_else(|| file.syntax.as_ref().map(SyntaxTree::blocks));
        for view in file.views.clone() {
            if let Some(editor) = self.editor_of(view, cx) {
                editor.update(cx, |editor, cx| editor.set_fold_blocks(blocks.clone(), cx));
            }
        }
    }
}
