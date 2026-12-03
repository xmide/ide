//! Open files whose file was changed by another program.
//!
//! Every open file remembers how its file looked on disk when it was read or last saved (a
//! [`FileStamp`]). When the file no longer looks like that, someone else wrote it. If
//! nothing was changed here, the new text is taken, in every tab of the file. If there are
//! unsaved changes here, nothing is touched and the user is asked which of the two to keep.
//!
//! A file that is gone from disk keeps its tab and its text: saving puts it back.

use std::path::{Path, PathBuf};

use gpui::{Context, Entity, PromptLevel, Window};
use xm_editor::Editor;
use xm_project::{file_stamp, read_text_file};

use crate::Workspace;
use crate::file_tab::tab_title;

impl Workspace {
    /// Looks at the file of every open tab and deals with those another program changed.
    /// Called when the user comes back to the window and when the watcher of the project's
    /// folder reports a change.
    pub(crate) fn check_open_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for index in 0..self.open_files.len() {
            let file = &self.open_files[index];
            let Some(stamp) = file_stamp(&file.path) else {
                continue;
            };
            if file.disk == Some(stamp) {
                continue;
            }
            let editor = |view| self.editor_of(view, cx);
            let Some(editor) = file.views.iter().copied().find_map(editor) else {
                continue;
            };
            let path = file.path.clone();
            // Whatever is decided about this version of the file, it is decided once.
            self.open_files[index].disk = Some(stamp);
            if editor.read(cx).is_modified(cx) {
                self.ask_about_changed_file(path, editor, window, cx);
            } else {
                self.reload_file(&path, &editor, cx);
            }
        }
    }

    /// Replaces the text of an open file with what is on disk now, in all its tabs. If the
    /// file cannot be read any more, the text stays.
    fn reload_file(&mut self, path: &Path, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let Ok(read) = read_text_file(path) else {
            return;
        };
        if let Some(file) = self.open_files.iter_mut().find(|file| file.path == path) {
            file.line_ending = Some(read.line_ending);
        }
        let document = editor.read(cx).document().clone();
        document.update(cx, |document, cx| document.reload(&read.text, cx));
    }

    /// The file changed on disk and has unsaved changes here: only the user knows which
    /// version they want.
    fn ask_about_changed_file(
        &mut self,
        path: PathBuf,
        editor: Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("{} was changed by another program", tab_title(&path)),
            Some(
                "It has unsaved changes here, so it was not reloaded. \
                 Saving will replace the version on disk.",
            ),
            &["Keep My Changes", "Reload from Disk"],
            cx,
        );
        cx.spawn(async move |workspace, cx| {
            // The index of the button, in the order given above.
            if answer.await == Ok(1) {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.reload_file(&path, &editor, cx)
                    })
                    .ok();
            }
        })
        .detach();
    }
}
