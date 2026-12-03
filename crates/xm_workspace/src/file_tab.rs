//! Files in tabs: opening a file of the project in an editor, in its language's colours.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    App, Context, Entity, EntityId, FocusHandle, Focusable, Global, SharedString, Window, div,
    prelude::*,
};
use xm_editor::Editor;
use xm_project::{LineEnding, read_text_file};
use xm_syntax::{Language, LanguageRegistry, SyntaxTree};
use xm_text::Buffer;

use crate::Workspace;

/// The languages files can be highlighted in, as a GPUI global set once at startup. Without
/// it every file is plain text.
pub struct Languages(pub LanguageRegistry);

impl Global for Languages {}

/// The language of a file, going by its name.
pub(crate) fn language_of(path: &Path, cx: &App) -> Option<Arc<Language>> {
    cx.try_global::<Languages>()?.0.for_path(path)
}

/// A file that has a tab.
pub(crate) struct OpenFile {
    pub(crate) path: PathBuf,
    /// The view in the tab, to find the tab again.
    pub(crate) view: EntityId,
    /// How the file's lines ended when it was read, for writing it back the same way.
    /// `None` for a file that could not be shown.
    pub(crate) line_ending: Option<LineEnding>,
    /// What the file is written in, if xmide knows the language: its editor is highlighted.
    pub(crate) language: Option<Arc<Language>>,
    /// The editor's text as that language understands it, made the first time the editor is
    /// highlighted and brought up to date after each edit.
    pub(crate) syntax: Option<SyntaxTree>,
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
    /// activated instead of opening a second one.
    ///
    /// A file that cannot be shown (too large, not UTF-8 text, unreadable) still gets a tab,
    /// with the reason in place of an editor.
    pub fn open_file(
        &mut self,
        path: impl AsRef<Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = path.as_ref();
        // Tabs are closed inside the pane without telling us, so files whose tab is gone
        // are forgotten here, when it matters.
        let panes = self.panes.clone();
        self.open_files
            .retain(|file| panes.iter().any(|pane| pane.read(cx).has_view(file.view)));
        if let Some(file) = self.open_files.iter().find(|file| file.path == path) {
            let view = file.view;
            // Its tab may be in another pane: go there.
            if let Some(pane) = self.pane_of(view, cx) {
                self.activate_pane(&pane, cx);
            }
            self.update_pane(window, cx, |pane| pane.activate_view(view));
            return;
        }

        let title = tab_title(path);
        let (view, line_ending) = match read_text_file(path) {
            Ok(file) => {
                let buffer = Buffer::from(file.text.as_str());
                let editor = self.open_editor_tab(title, buffer, window, cx);
                (editor.entity_id(), Some(file.line_ending))
            }
            Err(error) => {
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
                (view, None)
            }
        };
        self.open_files.push(OpenFile {
            path: path.to_path_buf(),
            view,
            line_ending,
            language: language_of(path, cx),
            syntax: None,
        });
        self.highlight_view(view, cx);
    }

    /// Colours the editor in the tab showing `view` according to its file's language. Called
    /// when a file is opened and after every edit: the first time the whole text is parsed,
    /// after that only what the edit changed. Does nothing for a tab without a file or a
    /// file without a known language.
    pub(crate) fn highlight_view(&mut self, view: EntityId, cx: &mut Context<Self>) {
        let Some(editor) = self.editor_of(view, cx) else {
            return;
        };
        let Some(file) = self.open_files.iter_mut().find(|file| file.view == view) else {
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
        editor.update(cx, |editor, cx| editor.set_highlights(spans, cx));
    }

    /// The editor in the tab showing `view`, in whichever pane, if that tab shows one.
    fn editor_of(&self, view: EntityId, cx: &App) -> Option<Entity<Editor>> {
        let pane = self.pane_of(view, cx)?;
        let pane = pane.read(cx);
        let view = pane.view(pane.index_of(view)?)?.clone();
        view.downcast::<Editor>().ok()
    }

    /// The line ending remembered for an open file. `None` if the file has no editor tab.
    pub fn line_ending_of(&self, path: impl AsRef<Path>) -> Option<LineEnding> {
        let path = path.as_ref();
        self.open_files
            .iter()
            .find(|file| file.path == path)?
            .line_ending
    }
}
