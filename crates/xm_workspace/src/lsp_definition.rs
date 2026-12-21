//! Go to definition: an editor asks where the name at a place of its text is defined, the
//! file's language servers answer, and the user is taken there.

use std::path::PathBuf;

use gpui::{Context, Entity, SharedString, Window, prelude::*};
use serde_json::json;
use xm_editor::Editor;
use xm_lsp::lsp_types::Position;
use xm_lsp::{PositionEncoding, definition_places, provides_definition};
use xm_text::Selection;

use crate::{CommandPalette, Notification, NotificationLevel, PaletteEvent, Workspace, notify};

/// Where a server says a name is defined.
pub(crate) struct Definition {
    pub(crate) path: PathBuf,
    /// Where in the file, in the units of the server that said it.
    pub(crate) position: Position,
    pub(crate) encoding: PositionEncoding,
}

impl Workspace {
    /// Asks every language server that has the file of `editor` open, and answers go to
    /// definition, where the name at `place` (an offset of the text) is defined. When all
    /// have answered the user is taken to the definition, chooses one of several from a
    /// list, or is told there is none. Without such a server nothing happens.
    pub(crate) fn request_definition(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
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
            let Some(capabilities) = capabilities.filter(|it| provides_definition(it)) else {
                continue;
            };
            let encoding = PositionEncoding::chosen(capabilities);
            let position = encoding.position(open.synced.text(), place);
            let document = json!({"uri": open.synced.uri()});
            let params = json!({"textDocument": document, "position": position});
            // The answer comes on a thread of the server's.
            let (sender, answer) = async_channel::bounded(1);
            server.request("textDocument/definition", params, move |answer| {
                let _ = sender.send_blocking(answer.map(definition_places).unwrap_or_default());
            });
            answers.push((answer, encoding));
        }
        if answers.is_empty() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut found: Vec<Definition> = Vec::new();
            for (answer, encoding) in answers {
                for (path, position) in answer.recv().await.unwrap_or_default() {
                    // Two servers may know the same place.
                    let same = |it: &Definition| it.path == path && it.position == position;
                    if !found.iter().any(same) {
                        found.push(Definition {
                            path,
                            position,
                            encoding,
                        });
                    }
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.show_definitions(found, window, cx);
            });
        })
        .detach();
    }

    /// Goes to the only definition found, lets the user pick one of several, or says that
    /// there is none.
    fn show_definitions(
        &mut self,
        mut found: Vec<Definition>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if found.len() < 2 {
            match found.pop() {
                Some(definition) => self.go_to_definition(&definition, window, cx),
                None => {
                    let text = "No definition found";
                    let level = NotificationLevel::Info;
                    notify(Notification::new(level, "Go to Definition", text), cx);
                }
            }
            return;
        }
        // Named from the folder of the project, with the line and the column.
        let root = self.project.as_ref();
        let root = root.map(|project| project.entry(project.root()).path().to_path_buf());
        let title = |definition: &Definition| {
            let path = &definition.path;
            let inside = root.as_ref().and_then(|root| path.strip_prefix(root).ok());
            let Position { line, character } = definition.position;
            let path = inside.unwrap_or(path).display();
            SharedString::from(format!("{path}:{}:{}", line + 1, character + 1))
        };
        let item = |(index, it): (usize, &Definition)| (index.to_string().into(), title(it));
        let items: Vec<(SharedString, SharedString)> = found.iter().enumerate().map(item).collect();
        self.file_finder = None;
        let placeholder = "Go to which definition";
        let picker = cx.new(|cx| CommandPalette::pick(items, placeholder, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let chosen = match event {
                    PaletteEvent::Confirmed(id) => {
                        id.parse().ok().and_then(|it: usize| found.get(it))
                    }
                    PaletteEvent::Dismissed => None,
                };
                if let Some(definition) = chosen {
                    this.go_to_definition(definition, window, cx);
                }
            },
        );
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }

    /// Shows the file of a definition, in its tab if it has one, with the cursor on it.
    pub(crate) fn go_to_definition(
        &mut self,
        definition: &Definition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file(&definition.path, window, cx);
        let editor = self.area.pane.read(cx).active_view().cloned();
        // A file that cannot be shown as text has no place to go to.
        let Some(editor) = editor.and_then(|view| view.downcast::<Editor>().ok()) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let text = editor.buffer().text();
            let offset = definition.encoding.offset(&text, definition.position);
            editor.set_selections(Selection::cursor(offset).into(), cx);
        });
    }
}
