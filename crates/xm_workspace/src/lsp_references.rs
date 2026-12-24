//! Go to References and Find All References: where the symbol at the cursor is used, as
//! the language servers of its file say.
//!
//! Every server that has the file open and finds references is asked. The places they
//! answer are put in the order of their files, each with the text of its line: that of
//! the document the server was told of, for a file that is open, and else what the files
//! of the window say is in it (decision-54). For Go to References the user chooses one
//! from a list and is taken there; Find All References lists them by file in the
//! References panel of the bottom dock (`references_panel.rs`), where they stay.

use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui::{Context, Entity, SharedString, Window, prelude::*};
use serde_json::json;
use xm_editor::Editor;
use xm_lsp::lsp_types;
use xm_lsp::{PositionEncoding, provides_references, reference_places};
use xm_text::Selection;

use crate::lsp_definition::Definition;
use crate::references_panel::{FoundReferences, ReferencesPanel};
use crate::seen::{Seen, ToSee};
use crate::{CommandPalette, Notification, NotificationLevel, PaletteEvent, Workspace, notify};

/// How much of a line is shown, in bytes: some files have very long lines.
const MAX_LINE: usize = 200;

/// A place a server says a symbol is used.
struct Place {
    path: PathBuf,
    range: lsp_types::Range,
    encoding: PositionEncoding,
}

/// A place a symbol is used, with the line it is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reference {
    /// The file, as the server names it.
    pub(crate) path: PathBuf,
    /// Where in the file, in the units of the server that said it.
    pub(crate) position: lsp_types::Position,
    pub(crate) encoding: PositionEncoding,
    /// The text of its line, without the spaces around it, and the bytes of it that are
    /// the symbol. Empty for a file that could not be read.
    pub(crate) text: String,
    pub(crate) symbol: Range<usize>,
}

impl Reference {
    /// The reference at `range` of the file at `path`, whose text is `text`.
    fn in_text(place: &Place, text: &str) -> Self {
        let Place {
            path,
            range,
            encoding,
        } = place;
        let offset = |position| encoding.offset(text, position);
        let start = offset(range.start);
        let before = &text[..start];
        let line_start = before.rfind('\n').map_or(0, |ending| ending + 1);
        let rest = &text[line_start..];
        let line = &rest[..rest.find(['\n', '\r']).unwrap_or(rest.len())];
        // A symbol does not go on to the next line; a place past the text is its end.
        let end = offset(range.end).clamp(start, line_start + line.len());
        let indent = line.len() - line.trim_start().len();
        let mut shown = line.trim().to_owned();
        let symbol = (start - line_start).saturating_sub(indent)..(end - line_start - indent);
        if let Some((cut, _)) = shown.char_indices().find(|(at, _)| *at >= MAX_LINE) {
            shown.truncate(cut);
        }
        let within = |at: usize| at.min(shown.len());
        Self {
            path: path.clone(),
            position: range.start,
            encoding: *encoding,
            symbol: within(symbol.start)..within(symbol.end),
            text: shown,
        }
    }
}

/// Where the references are to be listed.
#[derive(Clone)]
pub(crate) enum ListIn {
    /// A list to choose one from.
    Picker,
    /// The References panel, as those of the symbol written so.
    Panel(String),
}

fn tell(level: NotificationLevel, text: impl Into<SharedString>, cx: &mut gpui::App) {
    notify(Notification::new(level, "References", text), cx);
}

impl Workspace {
    /// Asks every language server that has the file of `editor` open, and finds
    /// references, where the symbol at `place` (an offset of the text) is used, its
    /// declaration included. When all have answered they are listed, in a list to choose
    /// from or, if `all`, in the References panel; or the user is told there is none, and
    /// so is told if no server of the file finds references.
    pub(crate) fn request_references(
        &mut self,
        editor: &Entity<Editor>,
        place: usize,
        all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list_in = match all {
            true => {
                let buffer = editor.read(cx).buffer();
                let word = Selection::word_at(place, buffer).range();
                ListIn::Panel(buffer.text_in_range(word))
            }
            false => ListIn::Picker,
        };
        // The servers must have the text the place is in.
        self.sync_documents(cx);
        let view = editor.entity_id();
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        let (mut answers, mut unable) = (Vec::new(), None);
        for running in &self.language_servers {
            let open = running.documents.iter().find(|open| open.path == file.path);
            let (Some(server), Some(open)) = (&running.server, open) else {
                continue;
            };
            let capabilities = server.capabilities();
            let Some(capabilities) = capabilities.filter(|it| provides_references(it)) else {
                unable.get_or_insert(running.declared.owner_name.clone());
                continue;
            };
            let encoding = PositionEncoding::chosen(capabilities);
            let params = json!({
                "textDocument": {"uri": open.synced.uri()},
                "position": encoding.position(open.synced.text(), place),
                "context": {"includeDeclaration": true},
            });
            // The answer comes on a thread of the server's; a refusal is no reference.
            let (sender, answer) = async_channel::bounded(1);
            server.request("textDocument/references", params, move |answer| {
                let _ = sender.send_blocking(answer.map(reference_places).unwrap_or_default());
            });
            answers.push((answer, encoding));
        }
        if answers.is_empty() {
            let text = match unable {
                Some(name) => format!("The language server of {name} does not find references."),
                None => "No language server is ready for this file.".into(),
            };
            return tell(NotificationLevel::Warning, text, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut places: Vec<Place> = Vec::new();
            for (answer, encoding) in answers {
                for (path, range) in answer.recv().await.unwrap_or_default() {
                    // Two servers may know the same place.
                    if !places.iter().any(|it| it.path == path && it.range == range) {
                        places.push(Place {
                            path,
                            range,
                            encoding,
                        });
                    }
                }
            }
            places.sort_by(|a, b| (&a.path, a.range.start).cmp(&(&b.path, b.range.start)));
            let _ = this.update_in(cx, |this, window, cx| {
                if places.is_empty() {
                    return tell(NotificationLevel::Info, "No references found.", cx);
                }
                this.read_references(places, list_in, window, cx);
            });
        })
        .detach();
    }

    /// Lists `places`, which a server that counts as `encoding` does gave as the places of
    /// `title`, in the References panel.
    pub(crate) fn show_places(
        &mut self,
        title: String,
        places: Vec<(PathBuf, lsp_types::Range)>,
        encoding: PositionEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = |(path, range)| Place {
            path,
            range,
            encoding,
        };
        let mut places: Vec<Place> = places.into_iter().map(place).collect();
        places.sort_by(|a, b| (&a.path, a.range.start).cmp(&(&b.path, b.range.start)));
        self.read_references(places, ListIn::Panel(title), window, cx);
    }

    /// The text a language server was told the file it calls `path` has, if it was told.
    fn text_told(&self, path: &Path) -> Option<&str> {
        let servers = self.language_servers.iter();
        let mut documents = servers.flat_map(|running| &running.documents);
        let open = documents.find(|open| open.real_path == path)?;
        Some(open.synced.text())
    }

    /// Gives each of `places` the text of its line, and lists them.
    fn read_references(
        &mut self,
        places: Vec<Place>,
        list_in: ListIn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let closed = places.iter().map(|place| place.path.clone());
        let closed = closed.filter(|path| self.text_told(path).is_none());
        let to_see = ToSee {
            texts: closed.collect(),
            ..ToSee::default()
        };
        let request = Seen::ask(&self.files(), to_see);
        let listed = self.after_files(request, window, cx, move |this, seen, window, cx| {
            let reference = |place: &Place| {
                let read = seen.text(&place.path).ok().map(|file| file.text.as_str());
                let text = this.text_told(&place.path).or(read);
                Reference::in_text(place, text.unwrap_or_default())
            };
            let references = places.iter().map(reference).collect();
            match list_in {
                ListIn::Picker => this.list_references(references, window, cx),
                ListIn::Panel(name) => this.show_references(name, references, window, cx),
            }
        });
        listed.detach();
    }

    /// Lists `references`, those of the symbol written `name`, in the References panel, in
    /// place of what it listed, and shows the panel.
    fn show_references(
        &mut self,
        name: String,
        references: Vec<Reference>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let serial = self.found_references.as_ref().map_or(0, |it| it.serial) + 1;
        self.found_references = Some(FoundReferences {
            serial,
            name,
            references,
        });
        self.show_bottom_panel(&ReferencesPanel::ID.into(), window, cx);
        cx.notify();
    }

    /// What Find All References last found, which the References panel lists.
    pub(crate) fn found_references(&self) -> Option<&FoundReferences> {
        self.found_references.as_ref()
    }

    /// Lets the user choose one of `references`, which is then gone to.
    fn list_references(
        &mut self,
        references: Vec<Reference>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Named from the folder of the project, with the line and the column.
        let root = self.project.as_ref();
        let root = root.map(|project| project.entry(project.root()).path().to_path_buf());
        let title = |it: &Reference| {
            let inside = root
                .as_ref()
                .and_then(|root| it.path.strip_prefix(root).ok());
            let path = inside.unwrap_or(&it.path).display();
            let lsp_types::Position { line, character } = it.position;
            let text = &it.text;
            SharedString::from(format!("{path}:{}:{}  {text}", line + 1, character + 1))
        };
        let item = |(index, it): (usize, &Reference)| (index.to_string().into(), title(it));
        let items: Vec<(SharedString, SharedString)> =
            references.iter().enumerate().map(item).collect();
        self.file_finder = None;
        let placeholder = "Go to which reference";
        let picker = cx.new(|cx| CommandPalette::pick(items, placeholder, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let chosen = match event {
                    PaletteEvent::Confirmed(id) => {
                        id.parse().ok().and_then(|it: usize| references.get(it))
                    }
                    PaletteEvent::Dismissed => None,
                };
                if let Some(reference) = chosen {
                    this.go_to_reference(reference, window, cx);
                }
            },
        );
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }

    /// Shows the file of a reference, in its tab if it has one, with the cursor on it.
    pub(crate) fn go_to_reference(
        &mut self,
        reference: &Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = Definition {
            path: reference.path.clone(),
            position: reference.position,
            encoding: reference.encoding,
        };
        self.go_to_definition(&place, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_has_the_text_of_its_line_and_where_the_symbol_is_in_it() {
        let text = "one\r\n\tcall(\u{e9}t\u{e9}, one)  \nlast";
        let read = |from: (u32, u32), to: (u32, u32)| {
            let position = |(line, character)| lsp_types::Position { line, character };
            let place = Place {
                path: "a.card".into(),
                range: lsp_types::Range::new(position(from), position(to)),
                encoding: PositionEncoding::Utf16,
            };
            let found = Reference::in_text(&place, text);
            let symbol = found.text[found.symbol.clone()].to_owned();
            (found.text, symbol)
        };
        let found = |line: &str, symbol: &str| (line.to_owned(), symbol.to_owned());
        assert_eq!(read((0, 0), (0, 3)), found("one", "one"));
        // Without the indentation, and in the server's units: `é` is one, and two bytes.
        let call = "call(\u{e9}t\u{e9}, one)";
        assert_eq!(read((1, 6), (1, 9)), found(call, "\u{e9}t\u{e9}"));
        assert_eq!(read((1, 11), (1, 14)), found(call, "one"));
        assert_eq!(read((2, 0), (2, 4)), found("last", "last"));
        // What goes on to other lines, or is not in the text, is what there is of it.
        assert_eq!(read((0, 1), (2, 2)), found("one", "ne"));
        assert_eq!(read((9, 0), (9, 3)), found("last", ""));
        let empty = Place {
            path: "a.card".into(),
            range: lsp_types::Range::default(),
            encoding: PositionEncoding::Utf16,
        };
        assert_eq!(Reference::in_text(&empty, "").text, "");
        // A long line is cut, and the symbol with it.
        let long = format!("{}one", "x".repeat(MAX_LINE));
        let end = lsp_types::Position::new(0, MAX_LINE as u32 + 3);
        let place = Place {
            range: lsp_types::Range::new(lsp_types::Position::new(0, MAX_LINE as u32), end),
            ..empty
        };
        let cut = Reference::in_text(&place, &long);
        assert_eq!((cut.text.len(), cut.symbol), (MAX_LINE, MAX_LINE..MAX_LINE));
    }
}
