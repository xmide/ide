//! Two spellings of a path that are one file: through a symbolic link, or with `..`.
//!
//! Where a path really is, is asked of the files of the window (decision-54), not of the
//! disk of this machine, and kept: what compares paths reads what was answered, and never
//! waits. Files that are quick, as those of this machine are, have answered by the time
//! the path is compared; on another machine a path is only itself until the answer is in.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{Context, Window};
use xm_text::{Point, Selection};

use crate::Workspace;

impl Workspace {
    /// Asks the files where what is at `path` really is, again if it was asked before:
    /// links change. Whatever shows files is drawn again if the answer is another.
    pub(crate) fn learn_real_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let (asked, files) = (path.to_path_buf(), self.files.clone());
        let request = self.files.real_path(path);
        self.when_files(request, cx, move |this, real, cx| {
            // The window went to another machine meanwhile: the answer is not of its files.
            if !Arc::ptr_eq(&this.files, &files) {
                return;
            }
            // With nothing there, it is only itself.
            let real = real.ok();
            if this.real_paths.insert(asked, real.clone()) != Some(real) {
                cx.notify();
            }
        });
    }

    /// [`Self::learn_real_path`] for a file that is being opened. Files that are not quick
    /// answer after its tab is there: if they say it is a file that had a tab already,
    /// under another spelling, the new tab goes and that one is shown. One file, one tab.
    pub(crate) fn learn_opened_path(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.is_quick() || self.real_paths.contains_key(path) {
            return self.learn_real_path(path, cx);
        }
        let (asked, files) = (path.to_path_buf(), self.files.clone());
        let request = self.files.real_path(path);
        let then = move |this: &mut Self,
                         real: std::io::Result<PathBuf>,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            if !Arc::ptr_eq(&this.files, &files) {
                return;
            }
            this.real_paths.insert(asked.clone(), real.ok());
            this.join_tabs_of(&asked, window, cx);
            cx.notify();
        };
        self.after_files(request, window, cx, then).detach();
    }

    /// Closes the tabs of the file opened as `path` if another file that was open before
    /// is the same one, and shows that one. Not if it was edited meanwhile.
    fn join_tabs_of(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_closed_tabs(cx);
        let Some(new) = self.open_files.iter().position(|file| file.path == path) else {
            return;
        };
        let before = self.open_files[..new].iter();
        let Some(first) = before.clone().find(|file| self.same_file(&file.path, path)) else {
            return;
        };
        let (kept, gone) = (first.views.clone(), self.open_files[new].views.clone());
        let modified = self.modified_views(cx);
        if gone.iter().any(|view| modified.contains(view)) {
            return;
        }
        // What was to be done in the editor of the new tab once its file was read, as going
        // to a position, is done in the tab that stays. Or the file was read already: the
        // cursor the new tab was given, if it is not at the very start, is where to go.
        let wanted = gone
            .iter()
            .find_map(|view| self.wanted_in_editor.remove(view));
        let cursor = gone.iter().find_map(|view| {
            let editor = self.editor_of(*view, cx)?;
            let editor = editor.read(cx);
            let head = editor.selection().head();
            editor
                .buffer()
                .offset_to_point(head)
                .ok()
                .filter(|_| head > 0)
        });
        for view in gone {
            self.close_view(view, window, cx);
        }
        let here = |view: &&gpui::EntityId| self.area.pane.read(cx).has_view(**view);
        let Some(view) = kept.iter().find(here).or(kept.first()).copied() else {
            return;
        };
        if let Some(pane) = self.pane_of(view, cx) {
            self.activate_pane(&pane, cx);
        }
        self.update_pane(window, cx, |pane| pane.activate_view(view));
        if let Some(wanted) = wanted {
            self.in_active_editor(cx, wanted);
        } else if let Some(at) = cursor {
            self.in_active_editor(cx, move |_, editor, cx| {
                editor.update(cx, |editor, cx| {
                    // The tab that stays may have another text: as near as there is.
                    let buffer = editor.buffer();
                    let line = at.line.min(buffer.line_count() - 1);
                    let offset = buffer
                        .point_to_offset(Point::new(line, at.column))
                        .or_else(|_| buffer.point_to_offset(Point::new(line, 0)));
                    editor.jump_to(Selection::cursor(offset.unwrap_or(0)), cx);
                });
            });
        }
    }

    /// Where what is at `path` really is, if the files said: see
    /// [`Self::learn_real_path`].
    pub(crate) fn real_path(&self, path: &Path) -> Option<&Path> {
        self.real_paths.get(path)?.as_deref()
    }

    /// Asks about the open files that were not asked about yet: one whose path changed,
    /// as with Save As.
    pub(crate) fn learn_open_paths(&mut self, cx: &mut Context<Self>) {
        let open = self.open_files.iter().map(|file| &file.path);
        let new: Vec<PathBuf> = open
            .filter(|path| !self.real_paths.contains_key(*path))
            .cloned()
            .collect();
        for path in new {
            self.learn_real_path(&path, cx);
        }
    }

    /// Whether `a` and `b` name the same file: the same path, or two spellings of it that
    /// the files said lead to the same place. A file that does not exist is only itself.
    pub(crate) fn same_file(&self, a: &Path, b: &Path) -> bool {
        let real = |path| self.real_path(path).unwrap_or(path);
        a == b || real(a) == real(b)
    }

    /// The files are others from now on: what the ones before said is forgotten.
    pub(crate) fn forget_real_paths(&mut self) {
        self.real_paths.clear();
    }
}
