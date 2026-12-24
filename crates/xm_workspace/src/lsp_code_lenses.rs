//! Code lenses: what a language server says above lines of the file of the active editor,
//! such as how many times a function is used, each drawn in a row before its line
//! ([`xm_editor::TextAbove`]) and run by the server when it is clicked.
//!
//! The server is asked when another editor becomes the active one, a moment after its
//! text stops changing, and when the server says that its lenses are others now
//! (`workspace/codeLens/refresh`); one that gives up because it is still reading the
//! project is asked again a few times. A lens that comes without what it says is asked
//! for (`codeLens/resolve`) before any is shown. Until the server has answered the lenses
//! stay, and the document moves them with what is typed. The setting `editor.code_lens`
//! takes them away.
//!
//! A click runs the command of the lens as the commands of code actions are run: by its
//! server (`workspace/executeCommand`), if it is one of the server's.

use gpui::{Context, Entity, EntityId, Task};
use serde_json::json;
use xm_editor::{DecorationOwner, Editor, TextAbove};
use xm_lsp::{
    CodeLens, RequestError, ServerCommand, code_lenses, provides_code_lenses, resolved_code_lens,
    resolves_code_lenses,
};

use crate::Workspace;
use crate::asked_diagnostics::TYPING_PAUSE;

/// Whose the texts are, among those put above lines.
pub(crate) fn owner() -> DecorationOwner {
    DecorationOwner {
        order: 0,
        name: "code-lenses".into(),
    }
}

/// The codes a server refuses with when it gave up an answer because its state changed
/// meanwhile (`ContentModified`), or by itself (`ServerCancelled`).
const GAVE_UP: [i64; 2] = [-32801, -32802];

/// How many times a server that gave up is asked again.
const TRIES: usize = 5;

/// What a server answered: `None` if it gave up, which is a reason to ask again.
type Answer = async_channel::Receiver<Option<Vec<CodeLens>>>;

/// What is known of the lenses of the active file.
#[derive(Default)]
pub(crate) struct CodeLenses {
    /// The active editor, the version of its document, and whether lenses are wanted, as
    /// last looked at.
    looked: Option<(EntityId, u64, bool)>,
    /// The question: it waits for the text to rest, then for the answers.
    looking: Option<Task<()>>,
    /// Whether a server was asked about what was looked at.
    asked: bool,
    /// Which answer the lenses shown are of: a click on one of an answer before, which is
    /// still drawn in a file that is not the active one, runs nothing.
    serial: u64,
    /// The server that gave them, by the start of this workspace it was, and what each
    /// runs, by its place among them.
    server: u64,
    commands: Vec<Option<ServerCommand>>,
}

impl Workspace {
    /// Brings the lenses in step with the active editor: called whenever another tab may
    /// have become the active one, or the text of an editor changed. Nothing is done while
    /// all of that is as it was.
    pub(crate) fn look_for_code_lenses(&mut self, cx: &mut Context<Self>) {
        let editor = self.active_editor(cx);
        let state = |editor: &Entity<Editor>| {
            let id = editor.entity_id();
            let editor = editor.read(cx);
            let version = editor.document().read(cx).version();
            (id, version, editor.options().code_lens)
        };
        let looked = editor.as_ref().map(state);
        if self.code_lenses.looked == looked {
            return;
        }
        let of = |looked: Option<(EntityId, u64, bool)>| looked.map(|(editor, ..)| editor);
        let same_editor = of(self.code_lenses.looked) == of(looked);
        self.code_lenses.looked = looked;
        self.code_lenses.looking = None;
        self.code_lenses.asked = false;
        let Some((editor, (.., wanted))) = editor.zip(looked) else {
            return;
        };
        let document = editor.read(cx).document().clone();
        if !wanted {
            self.code_lenses.commands.clear();
            document.update(cx, |document, cx| {
                document.set_texts_above(owner(), Vec::new(), cx);
            });
            return;
        }
        // A closed editor is not kept, with its text, by a question about it.
        let (editor, document) = (editor.downgrade(), document.downgrade());
        self.code_lenses.looking = Some(cx.spawn(async move |this, cx| {
            // Another file is asked about at once; one that is being written, when it rests.
            if same_editor {
                cx.background_executor().timer(TYPING_PAUSE).await;
            }
            let ask = |this: &mut Self, cx: &mut Context<Self>| {
                let asked = this.ask_code_lenses(&editor.upgrade()?, cx);
                this.code_lenses.asked = asked.is_some();
                asked
            };
            let mut again = 0;
            let found = loop {
                let Some((server, answer)) = this.update(cx, ask).ok().flatten() else {
                    break None;
                };
                match answer.recv().await {
                    Ok(Some(lenses)) => break Some((server, lenses)),
                    // The server was not done with the text: a little later it may be.
                    Ok(None) if again < TRIES => {
                        again += 1;
                        cx.background_executor().timer(TYPING_PAUSE).await;
                    }
                    _ => break None,
                }
            };
            // Those that say nothing yet are asked for, all at once.
            let mut found = found;
            if let Some((server, lenses)) = &mut found {
                let resolve = |this: &mut Self, _: &mut Context<Self>| {
                    let silent = lenses
                        .iter()
                        .enumerate()
                        .filter(|(_, it)| it.title.is_none());
                    let ask = |(at, lens)| Some((at, this.resolve_code_lens(*server, lens)?));
                    silent.filter_map(ask).collect::<Vec<_>>()
                };
                for (at, answer) in this.update(cx, resolve).unwrap_or_default() {
                    if let Ok(Some(resolved)) = answer.recv().await {
                        lenses[at] = resolved;
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.code_lenses.looking = None;
                // Dropped with the question if anything changed since; a server that
                // refused leaves what there was.
                let asked = this.code_lenses.looked == looked;
                let (Some((server, lenses)), Some(document)) =
                    (found.filter(|_| asked), document.upgrade())
                else {
                    return;
                };
                let said = lenses
                    .into_iter()
                    .filter_map(|lens| Some((lens.title?, lens.line, lens.command)));
                let said: Vec<_> = said.collect();
                let serial = this.code_lenses.serial + 1;
                let text = |(at, (title, line, command)): (usize, &(String, u32, Option<_>))| {
                    let runs: &Option<ServerCommand> = command;
                    TextAbove {
                        line: *line as usize,
                        text: title.clone().into(),
                        action: runs.is_some().then(|| format!("{serial}:{at}").into()),
                    }
                };
                let texts = said.iter().enumerate().map(text).collect();
                this.code_lenses.serial = serial;
                this.code_lenses.server = server;
                this.code_lenses.commands = said.into_iter().map(|(.., runs)| runs).collect();
                document.update(cx, |document, cx| {
                    document.set_texts_above(owner(), texts, cx)
                });
            });
        }));
    }

    /// A server says that its lenses are others now, or one may have become ready for the
    /// file of the active editor: they are asked for again. With `only_new`, only if no
    /// server was asked the last time.
    pub(crate) fn look_again_for_code_lenses(&mut self, only_new: bool, cx: &mut Context<Self>) {
        let waits = self.code_lenses.asked || self.code_lenses.looking.is_some();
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
        let gives = self.language_servers.iter().any(|running| {
            let open = running.documents.iter().any(|open| open.path == file.path);
            let server = running.server.as_ref().filter(|_| open);
            let capabilities = server.and_then(|server| server.capabilities());
            capabilities.is_some_and(provides_code_lenses)
        });
        if gives {
            self.code_lenses.looked = None;
            self.look_for_code_lenses(cx);
        }
    }

    /// Asks the first language server that has the file of `editor` open, and gives code
    /// lenses, for those of the file: which server it is, and where its answer comes.
    /// `None` without such a server; nothing is sent down the channel if it refuses for
    /// another reason than having given up.
    fn ask_code_lenses(
        &mut self,
        editor: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) -> Option<(u64, Answer)> {
        // The server must have the text the lenses are of.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let file = self.open_files.iter().find(of_view)?;
        let (serial, server, open) = self.language_servers.iter().find_map(|running| {
            let open = running
                .documents
                .iter()
                .find(|open| open.path == file.path)?;
            let server = running.server.as_ref()?;
            let provides = provides_code_lenses(server.capabilities()?);
            provides.then_some((running.serial, server, open))
        })?;
        let params = json!({"textDocument": {"uri": open.synced.uri()}});
        // The answer comes on a thread of the server's, where it is read too.
        let (sender, answer) = async_channel::bounded(1);
        server.request("textDocument/codeLens", params, move |answer| {
            let lenses = match answer {
                Ok(answer) => Some(code_lenses(&answer)),
                Err(RequestError::Response(error)) if GAVE_UP.contains(&error.code) => None,
                Err(_) => return,
            };
            let _ = sender.send_blocking(lenses);
        });
        Some((serial, answer))
    }

    /// Asks the server started as `server` what a lens it gave says and runs. `None` if
    /// it is gone, or does not say such things later.
    fn resolve_code_lens(
        &self,
        server: u64,
        lens: &CodeLens,
    ) -> Option<async_channel::Receiver<Option<CodeLens>>> {
        let running = self
            .language_servers
            .iter()
            .find(|it| it.serial == server)?;
        let running = running.server.as_ref()?;
        if !running.capabilities().is_some_and(resolves_code_lenses) {
            return None;
        }
        let (sender, answer) = async_channel::bounded(1);
        running.request("codeLens/resolve", lens.raw.clone(), move |answer| {
            let resolved = answer.ok().and_then(|answer| resolved_code_lens(&answer));
            let _ = sender.send_blocking(resolved);
        });
        Some(answer)
    }

    /// A lens was clicked: `action` is what it was drawn with. Its server runs its
    /// command, unless it is a lens of an answer before the last.
    pub(crate) fn code_lens_clicked(&mut self, action: &str, cx: &mut Context<Self>) {
        let place = action.split_once(':');
        let place = place.and_then(|(serial, at)| Some((serial.parse().ok()?, at.parse().ok()?)));
        let Some((serial, at)): Option<(u64, usize)> = place else {
            return;
        };
        if serial != self.code_lenses.serial {
            return;
        }
        let command = self.code_lenses.commands.get(at).cloned().flatten();
        if let Some(command) = command {
            self.run_server_command(self.code_lenses.server, &command, cx);
        }
    }

    /// The lenses drawn in the document of `editor`: the line each is above, what it says
    /// and what a click on it tells, for tests.
    #[cfg(test)]
    pub(crate) fn code_lenses_shown(
        &self,
        editor: &Entity<Editor>,
        cx: &gpui::App,
    ) -> Vec<(usize, String, Option<String>)> {
        let document = editor.read(cx).document().read(cx);
        let texts = document.texts_above(&owner()).iter();
        let shown = |it: &TextAbove| {
            let action = it.action.as_ref().map(ToString::to_string);
            (it.line, it.text.to_string(), action)
        };
        texts.map(shown).collect()
    }
}
