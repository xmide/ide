//! What changes on the other machine, in a window that works there.
//!
//! Nothing watches a folder of another machine (decision-54). So the window looks again
//! from time to time, as it does when the user comes back to it: it reads the folders it
//! has read, and asks how its open files look. Only while it is the active window and
//! the machine is connected, and no more often than what it asks allows.

use std::time::Duration;

use gpui::{Context, Window};

use crate::Workspace;

/// How often the window looks, at most.
pub(crate) const LOOK_EVERY: Duration = Duration::from_secs(10);
/// And how much time each thing it asks adds, with many of them: a folder listed or a
/// file looked at. Less than seven requests a second, however many folders are open.
const TIME_OF_A_REQUEST: Duration = Duration::from_millis(150);

impl Workspace {
    /// Starts looking at the folder of another machine, until the folder is left.
    pub(crate) fn look_at_remote_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_look = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(requests) = this.read_with(cx, |this, _| this.requests_of_a_look()) else {
                    return;
                };
                let wait = LOOK_EVERY.max(TIME_OF_A_REQUEST * requests);
                cx.background_executor().timer(wait).await;
                let looked = this.update_in(cx, |this, window, cx| {
                    // In the background nothing is asked: coming back looks at once.
                    if window.is_window_active() && this.not_connected().is_none() {
                        this.refresh_project(cx);
                        this.check_open_files(window, cx);
                        this.note_look_there(cx);
                    }
                });
                if looked.is_err() {
                    return;
                }
            }
        }));
    }

    /// Does, in a window that works on another machine, what the watch of a local folder
    /// does besides looking at the disk: keeps the project roots, their tests and what can
    /// be run in them, the language servers and what they know of the documents up to
    /// date. Nothing of it asks the other machine, except a server that is started or told
    /// something, and what a provider of tests or of runs does when it is asked.
    pub(crate) fn keep_remote_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_work = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(crate::project::WATCH_INTERVAL)
                    .await;
                let kept = this.update(cx, |this, cx| {
                    this.tell_reach(cx);
                    this.refresh_file_finder(cx);
                    this.refresh_project_roots(cx);
                    this.refresh_repositories(cx);
                    this.sync_changed_lines(cx);
                    this.sync_documents_of_pages(cx);
                    this.sync_test_roots(cx);
                    this.sync_run_roots(cx);
                    this.sync_test_markers(cx);
                    this.refresh_language_servers(cx);
                    this.sync_documents(cx);
                    this.tell_changed_files(cx);
                    this.ask_checks_again(cx);
                    this.tell_repositories(cx);
                    this.sync_decorators(cx);
                });
                if kept.is_err() {
                    return;
                }
            }
        }));
    }

    /// How many requests a look makes: a listing for each folder that was read, and one
    /// for each open file.
    fn requests_of_a_look(&self) -> u32 {
        let folders = self.project.as_ref().map_or(0, |it| it.to_refresh().len());
        u32::try_from(folders + self.open_files.len()).unwrap_or(u32::MAX)
    }
}
