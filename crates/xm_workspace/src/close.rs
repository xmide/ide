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
    pub(crate) fn close_tab_asking(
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
        let pane = self.area.pane.read(cx);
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
        let asking = self.ask_to_save(view, window, cx);
        cx.spawn_in(window, async move |workspace, cx| {
            asking.await
                && workspace
                    .update_in(cx, |workspace, window, cx| {
                        workspace.close_view(view, window, cx)
                    })
                    .is_ok()
        })
    }

    /// Asks whether to save the changes of the tab showing `view`, which is shown, and does.
    /// The answer is whether they can be let go now: `false` if the user cancelled or the
    /// save did not work.
    fn ask_to_save(
        &mut self,
        view: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let Some(pane) = self.pane_of(view, cx) else {
            return Task::ready(true);
        };
        self.activate_pane(&pane, cx);
        // Show the tab the question is about.
        self.update_pane(window, cx, |pane| pane.activate_view(view));
        let title = self.area.pane.read(cx).active_title().cloned();
        let title = title.unwrap_or_default();

        let message = format!("Do you want to save the changes you made to {title}?");
        let ask = move |window: &mut Window, cx: &mut App| {
            window.prompt(
                PromptLevel::Warning,
                &message,
                Some("Your changes will be lost if you don't save them."),
                &["Save", "Don't Save", "Cancel"],
                cx,
            )
        };
        // In the window the tab is in, which may be another than the one that asks: the
        // main window closing asks about the tabs of the windows detached from it.
        let its = self.area.window;
        let elsewhere = (its != window.window_handle())
            .then(|| its.update(cx, |_, window, cx| ask.clone()(window, cx)).ok());
        self.asked_in = Some(its);
        let answer = match elsewhere.flatten() {
            Some(answer) => answer,
            None => ask(window, cx),
        };
        cx.spawn_in(window, async move |workspace, cx| {
            // The index of the button, in the order given above.
            match answer.await {
                Ok(0) => {}
                Ok(1) => return true,
                _ => return false,
            }
            let saving = workspace.update_in(cx, |workspace, window, cx| {
                workspace.save_view(view, window, cx)
            });
            // Cancelled in the save dialog, or the file could not be written: the changes
            // are still only here.
            match saving {
                Ok(saving) => saving.await,
                Err(_) => false,
            }
        })
    }

    /// Close Folder: the window is left as a new one, without a folder or tabs. The user is
    /// first asked about every text with unsaved changes, and nothing is closed if they
    /// cancel. What is open is remembered, to open it again with the folder.
    pub fn close_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() {
            return;
        }
        let asking = self.ask_about_changes(window, cx);
        cx.spawn_in(window, async move |workspace, cx| {
            if !asking.await {
                return;
            }
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.leave_folder(window, cx);
                for pane in workspace.all_panes() {
                    let pane = pane.read(cx);
                    let views = (0..pane.tab_count()).filter_map(|index| pane.view(index));
                    let views: Vec<_> = views.map(|view| view.entity_id()).collect();
                    for view in views {
                        workspace.close_view(view, window, cx);
                    }
                }
                workspace.forget_closed_tabs(cx);
                workspace.sync_decorators(cx);
                // Nothing of what is closed can be undone.
                workspace.forget_made_edits();
            });
        })
        .detach();
    }

    /// Close Window: as its red button does, in the main window or in a detached one.
    pub(crate) fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let its = window.window_handle();
        let detached = self.areas().any(|area| area.detached && area.window == its);
        let closes = match detached {
            true => self.detached_window_should_close(window, cx),
            false => self.window_should_close(window, cx),
        };
        if closes {
            window.remove_window();
        }
    }

    /// Asks about every text with unsaved changes, in turn. The answer is whether what they
    /// are in can be closed; it stops at the first one the user cancels. No tab is closed,
    /// so all of them stay if the user cancels, and stay in the folder's session if not.
    pub fn ask_about_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        if self.modified_views(cx).is_empty() {
            return Task::ready(true);
        }
        cx.spawn_in(window, async move |workspace, cx| {
            // What the user lets go stays modified. A text in two tabs is asked about once.
            let mut asked = Vec::new();
            loop {
                // Looked for again each time: other changes can be made meanwhile.
                let next = workspace.update_in(cx, |workspace, window, cx| {
                    let views = workspace.modified_views(cx).into_iter();
                    let mut texts = views.map(|view| (view, workspace.view_document(view, cx)));
                    let (view, document) = texts.find(|(view, document)| {
                        !asked.iter().any(|(asked, of)| {
                            asked == view || (document.is_some() && of == document)
                        })
                    })?;
                    asked.push((view, document));
                    Some((view, workspace.ask_to_save(view, window, cx)))
                });
                let (view, asking) = match next {
                    Ok(Some(next)) => next,
                    Ok(None) => return true,
                    Err(_) => return false,
                };
                if !asking.await {
                    return false;
                }
                // One that was saved is asked about again if it is changed after that.
                let modified = workspace.read_with(cx, |it, cx| it.modified_views(cx));
                if modified.is_ok_and(|modified| !modified.contains(&view)) {
                    asked.pop();
                }
            }
        })
    }

    /// The system asks this when the user closes the window. With unsaved changes the
    /// answer is no for now: the user is asked about them, and unless they cancel the window
    /// closes itself afterwards.
    pub(crate) fn window_should_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.modified_views(cx).is_empty() {
            self.stop_language_servers(cx);
            self.stop_debug_sessions(cx);
            self.forget_project_roots(cx);
            self.forget_repositories(cx);
            self.forget_test_roots(cx);
            self.forget_run_roots(cx);
            self.stop_runs(cx);
            self.close_decorated(cx);
            self.forget_made_edits();
            self.close_detached_windows(window, cx);
            return true;
        }
        let asking = self.ask_about_changes(window, cx);
        cx.spawn_in(window, async move |workspace, cx| {
            if asking.await {
                workspace
                    .update_in(cx, |workspace, window, cx| {
                        workspace.stop_language_servers(cx);
                        workspace.stop_debug_sessions(cx);
                        workspace.forget_project_roots(cx);
                        workspace.forget_repositories(cx);
                        workspace.forget_test_roots(cx);
                        workspace.forget_run_roots(cx);
                        workspace.stop_runs(cx);
                        workspace.close_decorated(cx);
                        workspace.forget_made_edits();
                        workspace.close_detached_windows(window, cx);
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

/// Quits the application, unless the user cancels when asked about a tab with unsaved
/// changes: then every tab stays open. This is what a Quit command should call instead of
/// `App::quit`.
pub fn quit(cx: &mut App) {
    let windows: Vec<_> = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<Workspace>())
        .collect();
    cx.spawn(async move |cx| {
        for window in &windows {
            let Ok(asking) = window.update(cx, |workspace, window, cx| {
                // The question may be in a window that is behind another.
                if !workspace.modified_views(cx).is_empty() {
                    window.activate_window();
                }
                workspace.ask_about_changes(window, cx)
            }) else {
                // The window is gone already.
                continue;
            };
            if !asking.await {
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
