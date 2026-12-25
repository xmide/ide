//! Rename Symbol: the name at the cursor is changed everywhere it is used, as the file's
//! language server says.
//!
//! The server is first asked whether there is something to rename there, if it answers
//! that. A field under the line then shows the name. Enter sends the server the new one,
//! and what it answers is made as a workspace edit (`workspace_edit.rs`): in every file or
//! in none, and undone as one. Shift+Enter shows the changes first, for the user to choose
//! (`edit_preview.rs`), and so does Enter when they are in many files. The old name is then
//! also looked for where the server does not rename it (`text_matches.rs`). Escape, or
//! leaving the field, changes nothing.

use std::path::PathBuf;

use gpui::{Context, Entity, Focusable, Subscription, Window, prelude::*};
use serde_json::{Value, json};
use xm_editor::Editor;
use xm_lsp::{
    LanguageServer, PositionEncoding, RenameTarget, RequestError, prepares_rename, provides_rename,
    rename_target, workspace_edit,
};
use xm_text::{Buffer, Selection};

use crate::breakpoint_edit::{FieldEvent, LineField};
use crate::{Notification, NotificationLevel, Workspace, notify};

/// Changes in more files than this are shown before they are made.
pub(crate) const MANY_FILES: usize = 10;

/// What the keys of the field do.
const KEYS: &str = "Enter to rename, Shift+Enter to preview";

/// A rename being typed: of what, and the field it is typed in.
pub(crate) struct RenameEdit {
    host: Entity<Editor>,
    /// The serial of the language server that renames.
    server: u64,
    /// An offset of the text, in the name.
    place: usize,
    /// The version of the document `place` is about.
    version: u64,
    name: String,
    field: Entity<LineField>,
    _subscription: Subscription,
}

/// What a server is to be asked about a place, and how it counts positions.
struct Question<'a> {
    server: &'a LanguageServer,
    /// The document and the position, as the protocol names them.
    params: Value,
    text: &'a str,
    encoding: PositionEncoding,
}

fn tell(text: impl Into<gpui::SharedString>, cx: &mut gpui::App) {
    let level = NotificationLevel::Warning;
    notify(Notification::new(level, "Rename Symbol", text), cx);
}

/// What a server says of a question it did not answer.
fn refusal(error: RequestError) -> String {
    match error {
        RequestError::Response(error) => error.message,
        RequestError::Closed => "The language server ended before it answered.".into(),
    }
}

/// The word at `place`, or the one that ends there. `None` if neither is a name.
fn name_at(place: usize, buffer: &Buffer) -> Option<String> {
    let before = buffer.prev_offset(place);
    // Not the last word of the line above.
    let same_line = !buffer.text_in_range(before..place).contains(['\n', '\r']);
    let places = [Some(place), same_line.then_some(before)];
    places.into_iter().flatten().find_map(|place| {
        let word = buffer.text_in_range(Selection::word_at(place, buffer).range());
        let is_name = word.contains(|c: char| c.is_alphanumeric() || c == '_');
        is_name.then_some(word)
    })
}

impl Workspace {
    /// Starts renaming the name at `place` (an offset of the text) of `editor`, through the
    /// first language server that has its file open and renames. The user is told if there
    /// is none, or if it says that nothing can be renamed there.
    pub(crate) fn request_rename(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The server must have the text the place is in.
        self.sync_documents(cx);
        let mut unable = None;
        let mut found = None;
        for running in &self.language_servers {
            if self
                .rename_question(running.serial, editor, place)
                .is_none()
            {
                continue;
            }
            let server = running.server.as_ref();
            let capabilities = server.and_then(LanguageServer::capabilities);
            if let Some(capabilities) = capabilities.filter(|it| provides_rename(it)) {
                found = Some((running.serial, prepares_rename(capabilities)));
                break;
            }
            unable.get_or_insert(running.declared.owner_name.clone());
        }
        let Some((server, prepares)) = found else {
            let text = match unable {
                Some(name) => format!("The language server of {name} does not rename symbols."),
                None => "No language server is ready for this file.".into(),
            };
            return tell(text, cx);
        };
        if !prepares {
            return self.show_rename_field(editor, server, place, RenameTarget::Word, window, cx);
        }
        let Some(question) = self.rename_question(server, editor, place) else {
            return;
        };
        let (text, encoding) = (question.text.to_string(), question.encoding);
        // The answer comes on a thread of the server's.
        let (sender, answer) = async_channel::bounded(1);
        let method = "textDocument/prepareRename";
        let send = move |answer| drop(sender.send_blocking(answer));
        question.server.request(method, question.params, send);
        let asked = editor.read(cx).document().read(cx).version();
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.recv().await.unwrap_or(Err(RequestError::Closed));
            let _ = this.update_in(cx, |this, window, cx| {
                // The user went on to something else: not the time to open a field.
                let now = editor.read(cx).document().read(cx).version();
                if now != asked || !editor.focus_handle(cx).contains_focused(window, cx) {
                    return;
                }
                match answer.map(|answer| rename_target(answer, &text, encoding)) {
                    Ok(Some(target)) => {
                        this.show_rename_field(&editor, server, place, target, window, cx)
                    }
                    Ok(None) => tell("There is nothing to rename here.", cx),
                    Err(error) => tell(refusal(error), cx),
                }
            });
        })
        .detach();
    }

    /// What to ask the language server started as `server` about `place` in `editor`.
    /// `None` if it does not have the file open.
    fn rename_question(
        &self,
        server: u64,
        editor: &Entity<Editor>,
        place: usize,
    ) -> Option<Question<'_>> {
        let view = editor.entity_id();
        let file = self.open_files.iter().find(|it| it.views.contains(&view))?;
        let running = self
            .language_servers
            .iter()
            .find(|it| it.serial == server)?;
        let open = running.documents.iter().find(|it| it.path == file.path)?;
        let server = running.server.as_ref()?;
        let encoding = PositionEncoding::chosen(server.capabilities()?);
        let text = open.synced.text();
        let position = encoding.position(text, place);
        let document = json!({"uri": open.synced.uri()});
        Some(Question {
            server,
            params: json!({"textDocument": document, "position": position}),
            text,
            encoding,
        })
    }

    /// Shows the field under the line of `place`, with the name that is there selected.
    fn show_rename_field(
        &mut self,
        editor: &Entity<Editor>,
        server: u64,
        place: usize,
        target: RenameTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let buffer = editor.read(cx).buffer().clone();
        let name = match target {
            RenameTarget::Name(name) => Some(name),
            RenameTarget::Word => name_at(place, &buffer),
        };
        let Some(name) = name else {
            return tell("There is nothing to rename here.", cx);
        };
        // There is one field at a time under the lines of an editor.
        self.close_breakpoint_field(cx);
        self.close_rename_field(cx);
        self.close_change_peek(cx);
        let all = Selection::new(0, name.len());
        let field = cx
            .new(|cx| LineField::new("Rename", "New name", &name, all, window, cx).with_keys(KEYS));
        let subscription = cx.subscribe_in(&field, window, Self::leave_rename_field);
        let line = buffer.offset_to_point(place).map_or(0, |point| point.line);
        editor.update(cx, |host, cx| host.show_under_line(line, field.clone(), cx));
        self.rename_edit = Some(RenameEdit {
            host: editor.clone(),
            server,
            place,
            version: editor.read(cx).document().read(cx).version(),
            name,
            field,
            _subscription: subscription,
        });
    }

    /// Takes the field away, if it is open, without renaming anything.
    pub(crate) fn close_rename_field(&mut self, cx: &mut Context<Self>) -> Option<RenameEdit> {
        let edit = self.rename_edit.take()?;
        edit.host.update(cx, |host, cx| host.hide_under_line(cx));
        Some(edit)
    }

    /// The user is done with the field.
    fn leave_rename_field(
        &mut self,
        field: &Entity<LineField>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.rename_edit.as_ref();
        if open.is_none_or(|edit| edit.field != *field) {
            return;
        }
        let Some(edit) = self.close_rename_field(cx) else {
            return;
        };
        // Where the keyboard went by itself, it stays.
        if !matches!(event, FieldEvent::Left) {
            edit.host.focus_handle(cx).focus(window);
        }
        if let FieldEvent::Entered { text, shift } = event {
            let name = text.trim();
            if !name.is_empty() && name != edit.name {
                self.rename_symbol(&edit, name, *shift, window, cx);
            }
        }
    }

    /// Asks the server for the changes that give the symbol its new name, and makes them, or
    /// shows them first: if `preview`, or if they are in many files.
    /// An answer about texts that are no longer those is not used: a server need not say
    /// which versions its changes are for.
    fn rename_symbol(
        &mut self,
        edit: &RenameEdit,
        name: &str,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        const CHANGED: &str = "Nothing was renamed: the text changed meanwhile.";
        self.sync_documents(cx);
        if edit.host.read(cx).document().read(cx).version() != edit.version {
            return tell(CHANGED, cx);
        }
        let server = edit.server;
        let Some(question) = self.rename_question(server, &edit.host, edit.place) else {
            return tell(refusal(RequestError::Closed), cx);
        };
        let mut params = question.params;
        params["newName"] = json!(name);
        // The answer comes on a thread of the server's.
        let (sender, answer) = async_channel::bounded(1);
        let send = move |answer| drop(sender.send_blocking(answer));
        question.server.request("textDocument/rename", params, send);
        let asked = self.texts_of_server(server);
        let title = format!("Rename '{}' to '{name}'", edit.name);
        let (old, new) = (edit.name.clone(), name.to_string());
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.recv().await.unwrap_or(Err(RequestError::Closed));
            let _ = this.update_in(cx, |this, window, cx| {
                let changes = match answer {
                    Ok(Value::Null) => return tell("There is nothing to rename here.", cx),
                    Ok(changes) => workspace_edit(changes),
                    Err(error) => return tell(refusal(error), cx),
                };
                let Some(changes) = changes else {
                    return tell("The language server's answer cannot be understood.", cx);
                };
                this.sync_documents(cx);
                let now = this.texts_of_server(server);
                if !asked.iter().all(|text| now.contains(text)) {
                    return tell(CHANGED, cx);
                }
                if preview || changes.operations.len() > MANY_FILES {
                    let edits = vec![(server, changes)];
                    let shown = move |this: &mut Self,
                                      shown: Result<(), (String, _)>,
                                      _: &mut Window,
                                      cx: &mut Context<Self>| {
                        match shown {
                            Ok(()) => this.offer_old_name(server, old, new, cx),
                            Err((why, _)) => this.tell_not_made(server, &why, cx),
                        }
                    };
                    let shown = this.preview_edits(edits, title, None, window, cx, shown);
                    return shown.detach();
                }
                // If it cannot be made, this tells the user.
                drop(this.apply_workspace_edit(server, &changes, window, cx));
            });
        })
        .detach();
    }

    /// Looks for the old name in the project of the language server started as `server`, to
    /// offer what it did not rename in the preview that is open.
    fn offer_old_name(&mut self, server: u64, old: String, new: String, cx: &mut Context<Self>) {
        let running = self.language_servers.iter().find(|it| it.serial == server);
        let (Some(project), Some(running)) = (&self.project, running) else {
            return;
        };
        let folder = project.entry(project.root()).path().join(&running.root);
        if let Some(matches) = self.text_matches(folder, old, new, cx) {
            self.offer_matches(matches, None, cx);
        }
    }

    /// The documents a server was told are open, each with its version.
    pub(crate) fn texts_of_server(&self, server: u64) -> Vec<(PathBuf, i32)> {
        let running = self.language_servers.iter().find(|it| it.serial == server);
        let documents = running.into_iter().flat_map(|running| &running.documents);
        let text =
            |open: &crate::document_sync::OpenDocument| (open.path.clone(), open.synced.version());
        documents.map(text).collect()
    }

    /// What the field that is open has in it, for tests.
    #[cfg(test)]
    pub(crate) fn rename_field_text(&self, cx: &gpui::App) -> Option<String> {
        Some(self.rename_edit.as_ref()?.field.read(cx).text(cx))
    }
}
