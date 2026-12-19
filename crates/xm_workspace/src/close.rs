//! Closing tabs, the window and the application, without losing what was typed.

use gpui::{App, Context, EntityId, PromptLevel, Task, Window};

use crate::Workspace;

impl Workspace {
    /// Closes the tab showing `view` (`entity.entity_id()`). If its editor has unsaved
    /// changes the user is asked what to do with them: save them and close, close without
    /// saving, or not close after all. Nothing is asked while another tab shows the same
    /// text: the changes stay there.
    pub fn request_close(&mut self, view: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tab_asking(view, window, cx).detach();
    }

    /// Does what [`Self::request_close`] says. The answer, once the user has given theirs,
    /// is whether the tab is closed: `false` if they cancelled or the save did not work.
    fn close_tab_asking(
        &mut self,
        view: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        // The tab may be in a pane the user is not in: the question is asked there.
        let Some(pane) = self.pane_of(view, cx) else {
            return Task::ready(true);
        };
        self.activate_pane(&pane, cx);
        let pane = self.pane.read(cx);
        let Some(index) = pane.index_of(view) else {
            return Task::ready(true);
        };
        // With the same text in another tab, closing this one loses nothing.
        let shown_elsewhere = match self.editor_of(view, cx) {
            Some(editor) => {
                let document = editor.read(cx).document().clone();
                self.editors_of_document(&document, cx).len() > 1
            }
            // The tabs of a text-backed custom editor all show the file's document.
            None => self.open_files.iter().any(|file| {
                let views = file.views.iter();
                file.document.is_some()
                    && file.views.contains(&view)
                    && views
                        .filter(|other| self.pane_of(**other, cx).is_some())
                        .count()
                        > 1
            }),
        };
        if !pane.is_tab_modified(index) || shown_elsewhere {
            self.close_view(view, window, cx);
            return Task::ready(true);
        }
        // Show the tab the question is about.
        self.update_pane(window, cx, |pane| pane.activate_tab(index));
        let pane = self.pane.read(cx);
        let title = pane.title(index).cloned().unwrap_or_default();

        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Do you want to save the changes you made to {title}?"),
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |workspace, cx| {
            // The index of the button, in the order given above.
            let save = match answer.await {
                Ok(0) => true,
                Ok(1) => false,
                _ => return false,
            };
            if save {
                let Ok(saving) = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.save_view(view, window, cx)
                }) else {
                    return false;
                };
                // Cancelled in the save dialog, or the file could not be written: the
                // changes are still only here, so the tab stays.
                if !saving.await {
                    return false;
                }
            }
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.close_view(view, window, cx)
                })
                .is_ok()
        })
    }

    /// Closes every tab that has unsaved changes, asking about each in turn. The answer is
    /// whether they are all closed; it stops at the first one the user keeps open.
    pub fn close_modified_tabs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let views = self.modified_views(cx);
        if views.is_empty() {
            return Task::ready(true);
        }
        cx.spawn_in(window, async move |workspace, cx| {
            for view in views {
                let Ok(closing) = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.close_tab_asking(view, window, cx)
                }) else {
                    return false;
                };
                if !closing.await {
                    return false;
                }
            }
            true
        })
    }

    /// The system asks this when the user closes the window. With unsaved changes the
    /// answer is no for now: the user is asked about them, and if none is left afterwards
    /// the window closes itself.
    pub(crate) fn window_should_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.modified_views(cx).is_empty() {
            self.stop_language_servers(cx);
            self.stop_debug_sessions(cx);
            self.forget_project_roots(cx);
            self.forget_test_roots(cx);
            self.forget_run_roots(cx);
            self.stop_runs(cx);
            self.close_decorated(cx);
            self.forget_made_edits();
            return true;
        }
        let closing = self.close_modified_tabs(window, cx);
        cx.spawn_in(window, async move |workspace, cx| {
            if closing.await {
                workspace
                    .update_in(cx, |workspace, window, cx| {
                        workspace.stop_language_servers(cx);
                        workspace.stop_debug_sessions(cx);
                        workspace.forget_project_roots(cx);
                        workspace.forget_test_roots(cx);
                        workspace.forget_run_roots(cx);
                        workspace.stop_runs(cx);
                        workspace.close_decorated(cx);
                        workspace.forget_made_edits();
                        window.remove_window();
                    })
                    .ok();
            }
        })
        .detach();
        false
    }

    /// Closes the tab showing `view`, whatever state it is in and without asking. A pane
    /// left without tabs goes away with it, unless it is the only one.
    pub fn close_view(&mut self, view: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.pane_of(view, cx) else {
            return;
        };
        self.activate_pane(&pane, cx);
        self.update_pane(window, cx, |pane| {
            if let Some(index) = pane.index_of(view) {
                pane.close_tab(index);
            }
        });
        self.remove_empty_pane(&pane, window, cx);
    }
}

/// Quits the application, unless the user decides to keep a tab with unsaved changes open
/// when asked about it. This is what a Quit command should call instead of `App::quit`.
pub fn quit(cx: &mut App) {
    let windows: Vec<_> = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<Workspace>())
        .collect();
    cx.spawn(async move |cx| {
        for window in &windows {
            let Ok(closing) = window.update(cx, |workspace, window, cx| {
                workspace.close_modified_tabs(window, cx)
            }) else {
                // The window is gone already.
                continue;
            };
            if !closing.await {
                return;
            }
        }
        // Only now that none of them stays.
        for window in windows {
            let _ = window.update(cx, |workspace, _, _| workspace.forget_made_edits());
        }
        cx.update(|cx| cx.quit()).ok();
    })
    .detach();
}
