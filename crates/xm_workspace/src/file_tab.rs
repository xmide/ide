//! Files in tabs: opening a file of the project in an editor.

use std::path::{Path, PathBuf};

use gpui::{App, Context, EntityId, FocusHandle, Focusable, SharedString, Window, div, prelude::*};
use xm_project::{LineEnding, read_text_file};
use xm_text::Buffer;

use crate::Workspace;

/// A file that has a tab.
pub(crate) struct OpenFile {
    pub(crate) path: PathBuf,
    /// The view in the tab, to find the tab again.
    pub(crate) view: EntityId,
    /// How the file's lines ended when it was read, for writing it back the same way.
    /// `None` for a file that could not be shown.
    pub(crate) line_ending: Option<LineEnding>,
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
        let pane = self.pane.read(cx);
        self.open_files.retain(|file| pane.has_view(file.view));
        if let Some(file) = self.open_files.iter().find(|file| file.path == path) {
            let view = file.view;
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
        });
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
