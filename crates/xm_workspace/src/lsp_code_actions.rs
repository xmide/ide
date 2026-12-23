//! Code Actions: what the language servers of a file offer to do about the place of the
//! cursor, or the selection, such as mending what is wrong there.
//!
//! Every server that has the file open and gives code actions is asked, and told which of
//! its own diagnostics are there. What they answer is listed for the user to choose from,
//! the ones a server prefers first. The chosen one is made as a workspace edit
//! (`workspace_edit.rs`): in every file or in none, and undone as one.

use std::ops::Range;
use std::path::PathBuf;

use gpui::{Context, Entity, Focusable, SharedString, Window, prelude::*};
use serde_json::json;
use xm_editor::Editor;
use xm_lsp::{CodeAction, PositionEncoding, code_actions, provides_code_actions};

use crate::{CommandPalette, Notification, NotificationLevel, PaletteEvent, Workspace, notify};

/// What the user is told when there is nothing to choose from.
const NONE: &str = "No code actions available here.";

/// An action a server offered.
struct Offered {
    /// The serial of the language server.
    server: u64,
    action: CodeAction,
    /// The documents the server had been told of when it was asked, each with its
    /// version: what its changes are for.
    asked: Vec<(PathBuf, i32)>,
}

fn tell(level: NotificationLevel, text: &'static str, cx: &mut gpui::App) {
    notify(Notification::new(level, "Code Actions", text), cx);
}

impl Workspace {
    /// Asks every language server that has the file of `editor` open, and gives code
    /// actions, what can be done about `range` of its text: the selection, or the cursor.
    /// When all have answered the user chooses one from a list, or is told there is none.
    pub(crate) fn request_code_actions(
        &mut self,
        editor: &Entity<Editor>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The servers must have the text the place is in.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        let mut answers = Vec::new();
        for running in &self.language_servers {
            let open = running.documents.iter().find(|open| open.path == file.path);
            let (Some(server), Some(open)) = (&running.server, open) else {
                continue;
            };
            let capabilities = server.capabilities();
            let Some(capabilities) = capabilities.filter(|it| provides_code_actions(it)) else {
                continue;
            };
            let encoding = PositionEncoding::chosen(capabilities);
            let text = open.synced.text();
            let position = |offset| encoding.position(text, offset);
            // Those that touch the place: at the cursor, also the one that ends there.
            let there = open
                .problems()
                .filter(|it| it.range.start <= range.end && range.start <= it.range.end);
            let diagnostics: Vec<_> = there
                .filter_map(|it| it.given_back(text, encoding))
                .collect();
            let params = json!({
                "textDocument": {"uri": open.synced.uri()},
                "range": {"start": position(range.start), "end": position(range.end)},
                // Because the user asked.
                "context": {"diagnostics": diagnostics, "triggerKind": 1},
            });
            // The answer comes on a thread of the server's; a refusal is nothing to do.
            let (sender, answer) = async_channel::bounded(1);
            server.request("textDocument/codeAction", params, move |answer| {
                let _ = sender.send_blocking(answer.map(code_actions).unwrap_or_default());
            });
            let serial = running.serial;
            answers.push((serial, self.texts_of_server(serial), answer));
        }
        if answers.is_empty() {
            return tell(NotificationLevel::Info, NONE, cx);
        }
        let asked = editor.read(cx).document().read(cx).version();
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut offered = Vec::new();
            for (server, asked, answer) in answers {
                // A server that went away answers nothing.
                let actions = answer.recv().await.unwrap_or_default();
                offered.extend(actions.into_iter().map(|action| Offered {
                    server,
                    action,
                    asked: asked.clone(),
                }));
            }
            let _ = this.update_in(cx, |this, window, cx| {
                // The user went on to something else: not the time to show a list.
                let now = editor.read(cx).document().read(cx).version();
                if now == asked && editor.focus_handle(cx).is_focused(window) {
                    this.show_code_actions(offered, window, cx);
                }
            });
        })
        .detach();
    }

    /// Lets the user choose one of `offered`, or says that there is none.
    fn show_code_actions(
        &mut self,
        mut offered: Vec<Offered>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if offered.is_empty() {
            return tell(NotificationLevel::Info, NONE, cx);
        }
        // Each server's stay in its order.
        offered.sort_by_key(|it| !it.action.preferred);
        let item = |(index, it): (usize, &Offered)| {
            let title = SharedString::from(it.action.title.clone());
            (SharedString::from(index.to_string()), title)
        };
        let items: Vec<(SharedString, SharedString)> =
            offered.iter().enumerate().map(item).collect();
        self.file_finder = None;
        let placeholder = "Code action to apply";
        let picker = cx.new(|cx| CommandPalette::pick(items, placeholder, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let chosen = match event {
                    PaletteEvent::Confirmed(id) => {
                        id.parse().ok().and_then(|it: usize| offered.get(it))
                    }
                    PaletteEvent::Dismissed => None,
                };
                if let Some(chosen) = chosen {
                    this.apply_code_action(chosen, window, cx);
                }
            },
        );
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }

    /// Makes the changes of an action, unless the texts it was offered for are no longer
    /// those: a server need not say which versions its changes are for.
    fn apply_code_action(&mut self, chosen: &Offered, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_documents(cx);
        let now = self.texts_of_server(chosen.server);
        if !chosen.asked.iter().all(|text| now.contains(text)) {
            let text = "Nothing was done: the text changed meanwhile.";
            return tell(NotificationLevel::Warning, text, cx);
        }
        // If it cannot be made, this tells the user.
        drop(self.apply_workspace_edit(chosen.server, &chosen.action.edit, window, cx));
    }
}
