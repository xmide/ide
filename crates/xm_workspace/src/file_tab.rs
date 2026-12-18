//! Files in tabs: opening a file of the project in an editor, in its language's colours.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    App, Context, Entity, EntityId, FocusHandle, Focusable, Global, SharedString, Window, div,
    prelude::*,
};
use xm_editor::{Document, DocumentEvent, Editor};
use xm_project::{FileFormat, FileStamp, LineEnding, file_stamp, read_text_file};
use xm_syntax::{Language, LanguageRegistry, SyntaxTree};
use xm_text::Buffer;

use crate::{CustomEditorRegistry, Workspace, custom_editors::OpenWith};

/// The languages files can be highlighted in, as a GPUI global set once at startup. Without
/// it every file is plain text.
pub struct Languages(pub LanguageRegistry);

impl Global for Languages {}

/// The language of a file, going by its name.
pub(crate) fn language_of(path: &Path, cx: &App) -> Option<Arc<Language>> {
    cx.try_global::<Languages>()?.0.for_path(path)
}

/// Whether `a` and `b` name the same file: the same path, or two spellings of it (through a
/// symbolic link, or with `..`) that lead to the same place. A file that does not exist is
/// only itself.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

/// A file that has a tab, or several: one in each pane it was split into. They are editors
/// of the same document, so what is typed in one shows in the others.
pub(crate) struct OpenFile {
    pub(crate) path: PathBuf,
    /// The views in its tabs, to find the tabs again.
    pub(crate) views: Vec<EntityId>,
    /// How the file was written when it was read, for writing it back the same way.
    /// `None` for a file that could not be shown.
    pub(crate) format: Option<FileFormat>,
    /// How the file looked on disk when it was read or last saved here, to notice that
    /// another program changed it. See `disk_changes.rs`.
    pub(crate) disk: Option<FileStamp>,
    /// What the file is written in, if xmide knows the language: its editor is highlighted.
    pub(crate) language: Option<Arc<Language>>,
    /// The file's text as that language understands it, made the first time the file is
    /// highlighted and brought up to date after each edit.
    pub(crate) syntax: Option<SyntaxTree>,
    /// The custom editor its tabs show instead of a text editor, by id and registration.
    /// See `custom_editors.rs`.
    pub(crate) custom_editor: Option<(SharedString, u64)>,
    /// The user asked for the file as text (Reopen With): it stays text, whatever editor
    /// is or becomes the default for it.
    pub(crate) as_text: bool,
    /// The file's text, when a text-backed custom editor shows it. (The document of a text
    /// editor's tab is the editor's.)
    pub(crate) document: Option<Entity<Document>>,
}

/// The text of a file that is already open, for the tab that takes over from its tabs.
pub(crate) struct LoadedText {
    pub(crate) document: Entity<Document>,
    pub(crate) format: FileFormat,
    pub(crate) disk: Option<FileStamp>,
}

/// What a tab shows for a file that cannot be opened as text: the reason.
pub struct FileMessage {
    message: SharedString,
    focus_handle: FocusHandle,
}

impl FileMessage {
    pub fn message(&self) -> &SharedString {
        &self.message
    }
}

impl Render for FileMessage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .text_color(xm_theme::colors(cx).text_muted)
            .child(self.message.clone())
    }
}

impl Focusable for FileMessage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The name a file's tab carries: the file's name, without its folders.
pub(crate) fn tab_title(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Workspace {
    /// Shows a file in a tab named after it. If the file already has a tab, that tab is
    /// activated instead of opening a second one: the one in the active pane if it has one
    /// there, or else the user is taken to the pane that has it.
    ///
    /// A file that cannot be shown (too large, not UTF-8 text, unreadable) still gets a tab,
    /// with the reason in place of an editor. A file that a custom editor is the default
    /// for gets a tab with that editor's view, and is not read here.
    pub fn open_file(
        &mut self,
        path: impl AsRef<Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file_with(path.as_ref(), OpenWith::Default, None, window, cx);
        self.sync_decorators(cx);
    }

    /// [`Workspace::open_file`], saying what the file opens in if it has no tab yet, and
    /// with its text if that is loaded already.
    pub(crate) fn open_file_with(
        &mut self,
        path: &Path,
        with: OpenWith,
        loaded: Option<LoadedText>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_recent_file(path);
        self.forget_closed_tabs(cx);
        // However the path is spelled: one file, one tab. The tab keeps the first spelling.
        if let Some(file) = self
            .open_files
            .iter()
            .find(|file| same_file(&file.path, path))
        {
            let here = |view: &&EntityId| self.pane.read(cx).has_view(**view);
            let view = *file.views.iter().find(here).unwrap_or(&file.views[0]);
            // Its tab may be in another pane: go there.
            if let Some(pane) = self.pane_of(view, cx) {
                self.activate_pane(&pane, cx);
            }
            self.update_pane(window, cx, |pane| pane.activate_view(view));
            return;
        }

        let title = tab_title(path);
        let registry = cx.try_global::<CustomEditorRegistry>();
        let editor = registry.and_then(|registry| match &with {
            OpenWith::Default => registry.default_for(path),
            OpenWith::Text => None,
            // Only if it is for this file: a wrong id opens the file as text.
            OpenWith::Editor(id) => registry.get(id).filter(|editor| (editor.opens)(path)),
        });
        let editor = editor.cloned();
        // Before reading: a change made while reading is then noticed, not missed.
        let disk = file_stamp(path);
        let mut file = OpenFile {
            path: path.to_path_buf(),
            views: Vec::new(),
            format: None,
            disk,
            language: None,
            syntax: None,
            custom_editor: None,
            as_text: matches!(with, OpenWith::Text),
            document: None,
        };
        // An editor that shows the file its own way: the file is not read here.
        if let Some(editor) = editor.as_ref().filter(|editor| !editor.text_backed) {
            file.views
                .push(self.open_custom_tab(editor, path, None, title, window, cx));
            file.custom_editor = Some((editor.id.clone(), editor.registration));
            self.open_files.push(file);
            self.watch_loaded_directories();
            return;
        }
        let loaded = loaded.map(Ok).unwrap_or_else(|| {
            read_text_file(path).map(|read| LoadedText {
                document: cx.new(|_| Document::new(Buffer::from(read.text.as_str()))),
                format: read.format,
                disk,
            })
        });
        match (loaded, editor) {
            // A text-backed editor: its view works on the document, which is ours to save.
            (Ok(loaded), Some(editor)) => {
                let document = &loaded.document;
                let view = self.open_custom_tab(&editor, path, Some(document), title, window, cx);
                cx.subscribe(document, |this, document, event: &DocumentEvent, cx| {
                    if matches!(event, DocumentEvent::ModifiedChanged) {
                        this.show_document_state(&document, cx);
                    }
                })
                .detach();
                file.views.push(view);
                file.custom_editor = Some((editor.id, editor.registration));
                (file.format, file.disk) = (Some(loaded.format), loaded.disk);
                file.document = Some(loaded.document);
            }
            (Ok(loaded), None) => {
                let editor = self.open_document_tab(title, loaded.document, window, cx);
                file.views.push(editor.entity_id());
                (file.format, file.disk) = (Some(loaded.format), loaded.disk);
                file.language = language_of(path, cx);
            }
            (Err(error), _) => {
                let message = cx.new(|cx| FileMessage {
                    message: error.to_string().into(),
                    focus_handle: cx.focus_handle(),
                });
                let view = message.entity_id();
                self.pane.update(cx, |pane, cx| {
                    pane.open_tab(title, message, cx);
                    cx.notify();
                });
                self.focus_active_tab(window, cx);
                file.views.push(view);
                file.language = language_of(path, cx);
            }
        }
        self.add_text_file(file, cx);
    }

    /// `file` has its tabs, which show it as text: it is an open file from now on, with
    /// all that comes with it. For a file that was opened, and for a new text that was
    /// given a file to be saved in.
    pub(crate) fn add_text_file(&mut self, file: OpenFile, cx: &mut Context<Self>) {
        let (path, view) = (file.path.clone(), file.views.first().copied());
        self.open_files.push(file);
        if let Some(view) = view {
            self.highlight_view(view, cx);
            self.check_run_file(view, cx);
        }
        self.track_breakpoints(&path, cx);
        self.tell_languages(cx);
        // Its folder is watched from now on, wherever it is.
        self.watch_loaded_directories();
    }

    /// Colours the editors of the file that the tab showing `view` belongs to, according to
    /// the file's language. Called when a file is opened and after every edit: the first
    /// time the whole text is parsed, after that only what the edit changed (nothing, when
    /// another editor of the file already reported that edit). Does nothing for a tab
    /// without a file or a file without a known language.
    pub(crate) fn highlight_view(&mut self, view: EntityId, cx: &mut Context<Self>) {
        let Some(editor) = self.editor_of(view, cx) else {
            return;
        };
        let of_view = |file: &&mut OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter_mut().find(of_view) else {
            return;
        };
        let Some(language) = file.language.clone() else {
            return;
        };
        let text = editor.read(cx).buffer().text();
        match &mut file.syntax {
            Some(syntax) => syntax.update(&text),
            None => file.syntax = SyntaxTree::new(language, &text),
        }
        let Some(syntax) = &file.syntax else {
            return;
        };
        let spans = syntax.spans().to_vec();
        for view in file.views.clone() {
            if let Some(editor) = self.editor_of(view, cx) {
                editor.update(cx, |editor, cx| editor.set_highlights(spans.clone(), cx));
            }
        }
    }

    /// The editors showing `document` in a tab, in whichever pane.
    pub(crate) fn editors_of_document(
        &self,
        document: &Entity<Document>,
        cx: &App,
    ) -> Vec<Entity<Editor>> {
        let mut editors = Vec::new();
        for pane in &self.panes {
            let pane = pane.read(cx);
            let views = (0..pane.tab_count()).filter_map(|index| pane.view(index));
            let of_document = |editor: &Entity<Editor>| editor.read(cx).document() == document;
            editors.extend(
                views
                    .filter_map(|view| view.clone().downcast::<Editor>().ok())
                    .filter(of_document),
            );
        }
        editors
    }

    /// The editor in the tab showing `view`, in whichever pane, if that tab shows one.
    /// Tabs are closed inside the pane without telling us, so files whose tab is gone are
    /// forgotten when it matters, by calling this.
    pub(crate) fn forget_closed_tabs(&mut self, cx: &App) {
        let panes = self.panes.clone();
        let has_tab = |view: &EntityId| panes.iter().any(|pane| pane.read(cx).has_view(*view));
        self.open_files.retain_mut(|file| {
            file.views.retain(has_tab);
            !file.views.is_empty()
        });
        self.editor_data.retain(|view, _| has_tab(view));
        self.editor_moves.retain(|view, _| has_tab(view));
        self.view_states.retain(|view, _| has_tab(view));
    }

    /// After `from` was renamed to `to`: the open files at `from`, or inside it, take the
    /// new path, their tabs its name, and their highlighting its language.
    pub(crate) fn move_open_files(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let mut moved = Vec::new();
        for file in &mut self.open_files {
            let Ok(inside) = file.path.strip_prefix(from) else {
                continue;
            };
            file.path = match inside.as_os_str().is_empty() {
                true => to.to_path_buf(),
                false => to.join(inside),
            };
            let language = language_of(&file.path, cx);
            let name =
                |language: &Option<Arc<Language>>| language.as_ref().map(|l| l.name().to_string());
            if name(&language) != name(&file.language) {
                file.language = language;
                file.syntax = None;
            }
            moved.push((file.path.clone(), file.views.clone(), file.syntax.is_none()));
        }
        for recent in &mut self.recent_files {
            if let Ok(inside) = recent.strip_prefix(from) {
                *recent = match inside.as_os_str().is_empty() {
                    true => to.to_path_buf(),
                    false => to.join(inside),
                };
            }
        }
        for (path, views, recolour) in moved {
            let title = tab_title(&path);
            for &view in &views {
                if let Some(pane) = self.pane_of(view, cx) {
                    pane.update(cx, |pane, cx| {
                        pane.set_title(view, title.clone());
                        cx.notify();
                    });
                }
                // A custom editor may hold the path: it is told the new one.
                if let Some(editor_moved) = self.editor_moves.get(&view).cloned() {
                    editor_moved(&path, cx);
                }
                // Another language: none of the old one's colours.
                if recolour && let Some(editor) = self.editor_of(view, cx) {
                    editor.update(cx, |editor, cx| editor.set_highlights(Vec::new(), cx));
                }
            }
            if recolour && let Some(&view) = views.first() {
                self.highlight_view(view, cx);
            }
        }
        // Their folders are watched, wherever they now are.
        self.watch_loaded_directories();
        let inside = |file: &&Path| file.starts_with(from);
        let before: Vec<PathBuf> = self
            .breakpoints
            .files()
            .filter(inside)
            .map(Into::into)
            .collect();
        self.breakpoints.rename(from, to);
        // What is being debugged has none where they were, and has them where they are.
        for file in before {
            self.send_breakpoints(&file, cx);
            if let Ok(rest) = file.strip_prefix(from) {
                let empty = rest.as_os_str().is_empty();
                let file = if empty {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                };
                self.send_breakpoints(&file, cx);
            }
        }
        // Under another name a file may be of another language.
        self.refresh_breakpoints(cx);
        self.tell_languages(cx);
        self.save_session(cx);
    }

    /// Whether the file at `path` has a tab.
    pub(crate) fn has_tab(&mut self, path: &Path, cx: &App) -> bool {
        self.forget_closed_tabs(cx);
        self.open_files
            .iter()
            .any(|file| same_file(&file.path, path))
    }

    pub(crate) fn editor_of(&self, view: EntityId, cx: &App) -> Option<Entity<Editor>> {
        let pane = self.pane_of(view, cx)?;
        let pane = pane.read(cx);
        let view = pane.view(pane.index_of(view)?)?.clone();
        view.downcast::<Editor>().ok()
    }

    /// The line ending remembered for an open file. `None` if the file has no editor tab.
    pub fn line_ending_of(&self, path: impl AsRef<Path>) -> Option<LineEnding> {
        let path = path.as_ref();
        let file = self.open_files.iter().find(|file| file.path == path)?;
        file.format.map(|format| format.line_ending)
    }
}
