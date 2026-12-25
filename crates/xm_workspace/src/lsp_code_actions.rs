//! Code Actions: what the language servers of a file offer to do about the place of the
//! cursor, or the selection, such as mending what is wrong there.
//!
//! Every server that has the file open and gives code actions is asked, and told which of
//! its own diagnostics are there. What they answer is listed for the user to choose from,
//! the ones a server prefers first. The chosen one is made as a workspace edit
//! (`workspace_edit.rs`): in every file or in none, and undone as one.
//!
//! An action may come without its changes: the server is asked for them when it is chosen
//! (`codeAction/resolve`). It may also have a command, or be only that: the server is told
//! to run it (`workspace/executeCommand`) once the changes are made. What a server asks to
//! have changed meanwhile, or at any other time (`workspace/applyEdit`), is made the same
//! way, and the server is told whether it was.

use std::ops::Range;
use std::path::PathBuf;

use async_channel::Receiver;
use gpui::{Context, Entity, Focusable, SharedString, Window, prelude::*};
use serde_json::{Value, json};
use xm_editor::Editor;
use xm_lsp::{
    CodeAction, PositionEncoding, RequestError, RequestId, ServerCommand, code_actions,
    provides_code_actions, resolved_code_action, resolves_code_actions, runs_command,
    workspace_edit,
};

use crate::edit_preview::Shown;
use crate::{CommandPalette, Notification, NotificationLevel, PaletteEvent, Workspace, notify};

/// What the user is told when there is nothing to choose from.
pub(crate) const NONE: &str = "No code actions available here.";
const NO_SOURCE: &str = "No such source action is available for this file.";
const NO_REFACTORING: &str = "No refactorings available here.";

/// The kind of the actions that are about a whole file, such as organising its imports.
pub(crate) const SOURCE: &str = "source";

/// The kind of the actions that change how code is written and not what it does:
/// extracting a function, inlining a variable, moving something.
pub(crate) const REFACTOR: &str = "refactor";

/// An action a server offered.
#[derive(Clone)]
pub(crate) struct Offered {
    /// The serial of the language server.
    server: u64,
    action: CodeAction,
    /// The documents the server had been told of when it was asked, each with its
    /// version: what its changes are for.
    asked: Vec<(PathBuf, i32)>,
}

/// What the user is told of an action for texts that are no longer those.
const CHANGED: &str = "Nothing was done: the text changed meanwhile.";

fn tell(level: NotificationLevel, text: impl Into<SharedString>, cx: &mut gpui::App) {
    notify(Notification::new(level, "Code Actions", text), cx);
}

/// The answers that are on their way: the serial of each server asked, the documents it
/// had been told of, each with its version, and where its actions come.
pub(crate) type Answers = Vec<(u64, Vec<(PathBuf, i32)>, Receiver<Vec<CodeAction>>)>;

/// All that the servers offer, once every one has answered: each server's in its order.
pub(crate) async fn all_offered(answers: Answers) -> Vec<Offered> {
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
    offered
}

/// Whether an action of kind `kind` is one of the kind `wanted`: that one, or one under it
/// (`quickfix.spelling` is a `quickfix`).
fn is_of_kind(kind: Option<&str>, wanted: &str) -> bool {
    let rest = kind.and_then(|kind| kind.strip_prefix(wanted));
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

impl Workspace {
    /// Asks every language server that has the file of `editor` open, and gives code
    /// actions, what can be done about `range` of its text, telling each which of its own
    /// diagnostics are there. With `only`, for the actions of that kind alone. `by_user`
    /// is whether the user asked, which servers are told.
    pub(crate) fn ask_code_actions(
        &mut self,
        editor: &Entity<Editor>,
        range: Range<usize>,
        only: Option<&'static str>,
        by_user: bool,
        cx: &mut Context<Self>,
    ) -> Answers {
        // The servers must have the text the place is in.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return Vec::new();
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
            let mut context = json!({
                "diagnostics": diagnostics,
                "triggerKind": if by_user { 1 } else { 2 },
            });
            if let Some(only) = only {
                context["only"] = json!([only]);
            }
            let params = json!({
                "textDocument": {"uri": open.synced.uri()},
                "range": {"start": position(range.start), "end": position(range.end)},
                "context": context,
            });
            // The answer comes on a thread of the server's; a refusal is nothing to do.
            let (sender, answer) = async_channel::bounded(1);
            let resolves = resolves_code_actions(capabilities);
            server.request("textDocument/codeAction", params, move |answer| {
                let actions = answer.map(|answer| code_actions(answer, resolves));
                let mut actions = actions.unwrap_or_default();
                // A server may give more than it was asked for.
                if let Some(only) = only {
                    actions.retain(|it| is_of_kind(it.kind.as_deref(), only));
                }
                let _ = sender.send_blocking(actions);
            });
            let serial = running.serial;
            answers.push((serial, self.texts_of_server(serial), answer));
        }
        answers
    }

    /// Code Actions: what can be done about `range` of the text of `editor`, the
    /// selection or the cursor, is asked ([`Self::ask_code_actions`]). When all have
    /// answered the user chooses one from a list, or is told there is none.
    pub(crate) fn request_code_actions(
        &mut self,
        editor: &Entity<Editor>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choose_code_action(editor, range, None, window, cx);
    }

    /// Source Action, Organize Imports and Fix All: the actions of kind `kind` for the
    /// whole file of the active tab, which is what source actions are about. All of them
    /// (`source`) are listed for the user to choose one; of a kind under that, the only
    /// one there is is done at once, and several are listed. Nothing happens in a tab that
    /// is not a text editor.
    pub fn request_source_actions(
        &mut self,
        kind: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        let all = 0..editor.read(cx).buffer().len();
        self.choose_code_action(&editor, all, Some(kind), window, cx);
    }

    /// Refactor: the refactorings a language server offers for the selection of the active
    /// tab, or for where its cursor is, are listed for the user to choose one. Nothing
    /// happens in a tab that is not a text editor.
    pub fn request_refactorings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        let selected = editor.read(cx).selection().range();
        self.choose_code_action(&editor, selected, Some(REFACTOR), window, cx);
    }

    /// Asks for the actions of `range` of the text of `editor`, of the kind `only` if
    /// one is given, and has the user choose one of them when all have answered.
    fn choose_code_action(
        &mut self,
        editor: &Entity<Editor>,
        range: Range<usize>,
        only: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let none = match only {
            Some(REFACTOR) => NO_REFACTORING,
            Some(_) => NO_SOURCE,
            None => NONE,
        };
        let answers = self.ask_code_actions(editor, range, only, true, cx);
        if answers.is_empty() {
            return tell(NotificationLevel::Info, none, cx);
        }
        let asked = editor.read(cx).document().read(cx).version();
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let offered = all_offered(answers).await;
            let _ = this.update_in(cx, |this, window, cx| {
                // The user went on to something else: not the time to show a list.
                let now = editor.read(cx).document().read(cx).version();
                if now != asked || !editor.focus_handle(cx).contains_focused(window, cx) {
                    return;
                }
                // What was asked for by its name needs no choosing.
                let named = only.is_some_and(|kind| kind != SOURCE && kind != REFACTOR);
                match &offered[..] {
                    [one] if named => this.apply_code_action(one, window, cx),
                    _ => this.show_code_actions(offered, none, window, cx),
                }
            });
        })
        .detach();
    }

    /// Lets the user choose one of `offered`, or says that there is none, with `none`.
    pub(crate) fn show_code_actions(
        &mut self,
        mut offered: Vec<Offered>,
        none: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if offered.is_empty() {
            return tell(NotificationLevel::Info, none, cx);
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
        let placeholder = match none {
            NO_REFACTORING => "Refactoring to apply",
            _ => "Code action to apply",
        };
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

    /// Whether the texts `chosen` was offered for are still those: a server need not say
    /// which versions its changes are for.
    fn is_for_these_texts(&mut self, chosen: &Offered, cx: &mut Context<Self>) -> bool {
        self.sync_documents(cx);
        let now = self.texts_of_server(chosen.server);
        chosen.asked.iter().all(|text| now.contains(text))
    }

    /// Does what an action is: its changes are made, asked for first if it came without
    /// them, and then its command is run by the server. Nothing is done for texts that are
    /// no longer those it was offered for, and no command is run if the changes were not
    /// made.
    ///
    /// A refactoring that changes several files is shown first, for the user to make it or
    /// not (`edit_preview.rs`); its command, if it has one, is then not run.
    fn apply_code_action(&mut self, chosen: &Offered, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_for_these_texts(chosen, cx) {
            return tell(NotificationLevel::Warning, CHANGED, cx);
        }
        let server = chosen.server;
        let running = self.language_servers.iter().find(|it| it.serial == server);
        let Some(running) = running.and_then(|it| it.server.as_ref()) else {
            return tell(
                NotificationLevel::Warning,
                refusal(RequestError::Closed),
                cx,
            );
        };
        // The answer comes on a thread of the server's.
        let resolved = chosen.action.to_resolve.clone().map(|given| {
            let (sender, answer) = async_channel::bounded(1);
            let send = move |answer| drop(sender.send_blocking(answer));
            running.request("codeAction/resolve", given, send);
            answer
        });
        let chosen = chosen.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut action = chosen.action.clone();
            if let Some(answer) = resolved {
                let answer = answer.recv().await.unwrap_or(Err(RequestError::Closed));
                let resolved = answer.map(|answer| resolved_code_action(answer, &action));
                let nothing = "The language server gave nothing to do.".to_owned();
                match resolved.map_err(refusal).and_then(|it| it.ok_or(nothing)) {
                    Ok(resolved) => action = resolved,
                    Err(why) => {
                        let warning = NotificationLevel::Warning;
                        return this.update(cx, |_, cx| tell(warning, why, cx)).ok();
                    }
                }
            }
            if let Some(edit) = action.edit.filter(|it| !it.operations.is_empty()) {
                let made = this.update_in(cx, |this, window, cx| {
                    if !this.is_for_these_texts(&chosen, cx) {
                        tell(NotificationLevel::Warning, CHANGED, cx);
                        return None;
                    }
                    let refactoring = is_of_kind(action.kind.as_deref(), REFACTOR);
                    if refactoring && edit.operations.len() > 1 {
                        let (title, edits) = (action.title.clone(), vec![(server, edit.clone())]);
                        let shown =
                            move |this: &mut Self,
                                  shown: Shown,
                                  _: &mut Window,
                                  cx: &mut Context<Self>| {
                                if let Err((why, _)) = shown {
                                    this.tell_not_made(server, &why, cx);
                                }
                            };
                        this.preview_edits(edits, title, None, window, cx, shown)
                            .detach();
                        return None;
                    }
                    // If it cannot be made, this tells the user.
                    Some(this.apply_workspace_edit(server, &edit, window, cx))
                });
                if !matches!(made.ok()??.await, Ok(Ok(()))) {
                    return None;
                }
            }
            let command = action.command?;
            this.update(cx, |this, cx| this.run_server_command(server, &command, cx))
                .ok()
        })
        .detach();
    }

    /// Has the language server started as `server` run a command of its own. The user is
    /// told if it is not one of its commands, or if it fails.
    pub(crate) fn run_server_command(
        &mut self,
        server: u64,
        command: &ServerCommand,
        cx: &mut Context<Self>,
    ) {
        let warning = NotificationLevel::Warning;
        // One that its plugin runs is the plugin's.
        if self.give_command_to_owner(server, command, cx) {
            return;
        }
        let running = self.language_servers.iter().find(|it| it.serial == server);
        let Some(running) = running.and_then(|it| it.server.as_ref()) else {
            return tell(warning, refusal(RequestError::Closed), cx);
        };
        if !running
            .capabilities()
            .is_some_and(|it| runs_command(it, &command.name))
        {
            let name = &command.name;
            let text = format!("The language server does not run the command {name}.");
            return tell(warning, text, cx);
        }
        // The answer comes on a thread of the server's.
        let (sender, answer) = async_channel::bounded(1);
        let send = move |answer| drop(sender.send_blocking(answer));
        running.request("workspace/executeCommand", command.params(), send);
        cx.spawn(async move |_, cx| {
            let answer = answer.recv().await.unwrap_or(Err(RequestError::Closed));
            if let Err(error) = answer {
                let _ = cx.update(|cx| tell(warning, refusal(error), cx));
            }
        })
        .detach();
    }

    /// The language server started as `serial` asks for changes to the files
    /// (`workspace/applyEdit`): they are made as a workspace edit, and it is answered with
    /// whether they were.
    pub(crate) fn server_asks_edit(
        &mut self,
        serial: u64,
        id: RequestId,
        params: &Value,
        cx: &mut Context<Self>,
    ) {
        let edit = workspace_edit(params["edit"].clone());
        let window = self.main_window;
        cx.spawn(async move |this, cx| {
            let made = match edit {
                Some(edit) => {
                    // If it cannot be made, this tells the user.
                    let told = window.update(cx, |_, window, cx| {
                        let apply = |this: &mut Self, cx: &mut Context<Self>| {
                            this.apply_workspace_edit(serial, &edit, window, cx)
                        };
                        this.update(cx, apply)
                    });
                    match told {
                        Ok(Ok(told)) => told.await.unwrap_or(Err("the window was closed".into())),
                        _ => Err("the window was closed".into()),
                    }
                }
                None => Err("the changes cannot be understood".into()),
            };
            let answer = match made {
                Ok(()) => json!({"applied": true}),
                Err(why) => json!({"applied": false, "failureReason": why}),
            };
            let _ = this.update(cx, |this, _| {
                let running = this.language_servers.iter().find(|it| it.serial == serial);
                if let Some(server) = running.and_then(|it| it.server.as_ref()) {
                    server.respond(&id, Ok(answer));
                }
            });
        })
        .detach();
    }
}

/// What a server says of a question it did not answer.
fn refusal(error: RequestError) -> String {
    match error {
        RequestError::Response(error) => error.message,
        RequestError::Closed => "The language server ended before it answered.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_is_of_a_kind_or_of_one_above_it() {
        assert!(is_of_kind(Some("quickfix"), "quickfix"));
        assert!(is_of_kind(Some("quickfix.spelling"), "quickfix"));
        assert!(is_of_kind(Some("source.organizeImports"), "source"));
        assert!(!is_of_kind(Some("quickfixes"), "quickfix"));
        assert!(!is_of_kind(Some("refactor"), "quickfix"));
        assert!(!is_of_kind(Some("source"), "source.organizeImports"));
        assert!(!is_of_kind(None, "quickfix"));
    }
}
