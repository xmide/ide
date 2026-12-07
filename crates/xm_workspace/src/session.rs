//! The files open in the project's folder are remembered, and opened again with it.
//!
//! What is remembered is the file tabs, in order, and the one the user was in: see
//! [`xm_project::Session`]. Untitled tabs and how the panes were split are not.

use std::path::PathBuf;

use gpui::{App, Context, Global, Window};
use xm_project::{Session, SessionTab};

use crate::Workspace;

/// The folder the sessions are kept in. While this global is not set, nothing is
/// remembered.
pub struct SessionStore(pub PathBuf);

impl SessionStore {
    /// The user's own sessions folder: see [`xm_project::sessions_dir`].
    pub fn of_user() -> Option<Self> {
        xm_project::sessions_dir().map(Self)
    }
}

impl Global for SessionStore {}

impl Workspace {
    /// The project's folder, if one is open and sessions are kept.
    fn session_place(&self, cx: &App) -> Option<(PathBuf, PathBuf)> {
        let project = self.project.as_ref()?;
        let folder = project.entry(project.root()).path().to_path_buf();
        Some((cx.try_global::<SessionStore>()?.0.clone(), folder))
    }

    /// What is open now: every file that has a tab, pane after pane, once each.
    fn session_now(&self, cx: &App) -> Session {
        let mut session = Session::default();
        for pane in &self.panes {
            let pane = pane.read(cx);
            for index in 0..pane.tab_count() {
                let view = pane.view(index).map(|view| view.entity_id());
                let of_tab = |file: &&crate::file_tab::OpenFile| {
                    view.is_some_and(|view| file.views.contains(&view))
                };
                let Some(file) = self.open_files.iter().find(of_tab) else {
                    continue;
                };
                let listed = |tab: &SessionTab| tab.file == file.path;
                let place = session.tabs.iter().position(listed).unwrap_or_else(|| {
                    session.tabs.push(SessionTab {
                        file: file.path.clone(),
                    });
                    session.tabs.len() - 1
                });
                if pane.is_active() && pane.active_index() == Some(index) {
                    session.active = Some(place);
                }
            }
        }
        session
    }

    /// Writes down what is open, if it is not what was written last. Called whenever a
    /// pane changes.
    pub(crate) fn save_session(&mut self, cx: &App) {
        let Some((sessions, folder)) = self.session_place(cx) else {
            return;
        };
        let session = self.session_now(cx);
        if self.restoring_session || self.session == session {
            return;
        }
        if let Err(error) = session.save(&sessions, &folder) {
            eprintln!(
                "xmide: cannot remember what is open in {}: {error}",
                folder.display()
            );
        }
        self.session = session;
    }

    /// Opens again the files that were open in the project's folder the last time, those
    /// that are still there. Called when the folder becomes the project.
    pub(crate) fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.session_place(cx);
        let saved = place.and_then(|(sessions, folder)| Session::load(&sessions, &folder));
        // With nothing saved, what is open now is this folder's session from the next
        // change on.
        self.session = Session::default();
        let Some(saved) = saved else {
            return;
        };
        self.restoring_session = true;
        let still_there = |tab: &&SessionTab| tab.file.is_file();
        for tab in saved.tabs.iter().filter(still_there) {
            self.open_file(&tab.file, window, cx);
        }
        // Opening a file that has a tab goes to that tab.
        let active = saved.active.and_then(|active| saved.tabs.get(active));
        if let Some(tab) = active.filter(still_there) {
            self.open_file(&tab.file, window, cx);
        }
        self.restoring_session = false;
        self.session = saved;
    }
}
