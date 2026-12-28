//! Closing tabs, the window and the application, without losing what was typed.

use std::cell::Cell;
use std::pin::pin;
use std::time::Duration;

use async_channel::Sender;
use futures::future::{Either, select};
use gpui::{App, Context, EntityId, Global, PromptLevel, Task, Window, WindowHandle};

use crate::Workspace;
use crate::closing_agents::{Closing, all_windows, ask_before_closing};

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
        let in_editors = self.editor_of(view, cx).is_some_and(|editor| {
            let document = editor.read(cx).document().clone();
            self.editors_of_document(&document, cx).len() > 1
        });
        // The tabs of a file with a text-backed custom editor all show the file's document.
        let shown_elsewhere = in_editors
            || self.open_files.iter().any(|file| {
                let views = file.views.iter();
                file.document.is_some()
                    && file.views.contains(&view)
                    && views
                        .filter(|other| self.pane_of(**other, cx).is_some())
                        .count()
                        > 1
            });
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
        let title = self.name_of_text(view, cx).unwrap_or_default();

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
        let (answer, over) = match elsewhere.flatten() {
            Some(answer) => (answer, its),
            None => (ask(window, cx), window.window_handle()),
        };
        // That window may be closed before the answer, by one to a question that was there first:
        // then macOS never gives this one.
        let (closed, is_closed) = async_channel::bounded(1);
        let watching = cx.on_window_closed(move |cx| {
            if !cx.windows().contains(&over) {
                let _ = closed.try_send(());
            }
        });
        cx.spawn_in(window, async move |workspace, cx| {
            // The index of the button, in the order given above.
            let closing = pin!(is_closed.recv());
            let answer = select(answer, closing).await;
            drop(watching);
            match answer {
                Either::Left((Ok(0), _)) => {}
                Either::Left((Ok(1), _)) => return true,
                Either::Left(_) => return false,
                // The tab went with the window, or is in another now with its changes.
                Either::Right(_) => {
                    let modified = workspace.read_with(cx, |it, cx| it.modified_views(cx));
                    return modified.is_ok_and(|modified| !modified.contains(&view));
                }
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
    /// first asked about every text with unsaved changes and about the agents at work, and
    /// nothing is closed if they cancel. What is open is remembered, to open it again with the folder.
    pub fn close_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() {
            return;
        }
        let asking = self.ask_before_closing(Closing::Folder, cx);
        cx.spawn_in(window, async move |workspace, cx| {
            if !asking.await {
                return;
            }
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.leave_folder(window, cx);
                for pane in workspace.all_panes() {
                    let pane = pane.read(cx);
                    let views: Vec<_> = pane.ids().collect();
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

    /// The system asks this when the user closes the window. With unsaved changes or agents at
    /// work the answer is no for now: the user is asked about them, and unless they cancel the
    /// window closes itself afterwards.
    pub(crate) fn window_should_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.asks_before_closing(cx) {
            self.end_work_of_window(window, cx);
            return true;
        }
        let asking = self.ask_before_closing(Closing::Window, cx);
        cx.spawn_in(window, async move |workspace, cx| {
            if asking.await {
                workspace
                    .update_in(cx, |workspace, window, cx| {
                        workspace.end_work_of_window(window, cx);
                        window.remove_window();
                    })
                    .ok();
            }
        })
        .detach();
        false
    }

    fn end_work_of_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_language_servers(cx);
        self.stop_debug_sessions(cx);
        self.end_agents(cx);
        self.forget_project_roots(cx);
        self.forget_repositories(cx);
        self.forget_test_roots(cx);
        self.forget_run_roots(cx);
        self.stop_runs(cx);
        self.close_decorated(cx);
        self.forget_made_edits();
        self.close_detached_windows(window, cx);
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

/// While the user is asked what would be lost if the application quits: who waits for the answer,
/// and the window where it is asked.
#[derive(Default)]
struct AskedToQuit {
    waiting: Vec<Sender<bool>>,
    window: Option<WindowHandle<Workspace>>,
}

impl Global for AskedToQuit {}

thread_local! {
    static IS_QUITTING: Cell<bool> = const { Cell::new(false) };
}

/// Whether the user was asked, and the application is about to end. It can be asked at any time,
/// also while the application is in the middle of something.
pub fn is_quitting() -> bool {
    IS_QUITTING.get()
}

/// Quits the application, unless the user cancels when asked about a tab with unsaved changes, or
/// about the agents at work in all windows: then every tab stays open. This is what a Quit command
/// should call instead of `App::quit`.
pub fn quit(cx: &mut App) {
    let asking = ask_before_quitting(cx);
    cx.spawn(async move |cx| {
        if asking.await {
            IS_QUITTING.set(true);
            cx.update(|cx| cx.quit()).ok();
            // With an alert open over a window macOS does not end it, and does not say so. The user
            // goes on then, and is to be asked again the next time.
            let clock = cx.background_executor().clone();
            clock.timer(Duration::from_secs(1)).await;
            IS_QUITTING.set(false);
        }
    })
    .detach();
}

/// Asks what [`quit`] asks. The answer is whether the application can end now. While it is asked
/// already nothing more is, and the answer is the same for all.
pub fn ask_before_quitting(cx: &mut App) -> Task<bool> {
    let (answer, answered) = async_channel::bounded(1);
    let is_asked = cx.has_global::<AskedToQuit>();
    let asked = cx.default_global::<AskedToQuit>();
    asked.waiting.push(answer);
    if is_asked {
        if let Some(window) = asked.window {
            cx.activate(true);
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
    } else {
        let asking = ask_before_closing(Closing::Application, None, cx);
        cx.spawn(async move |cx| {
            let can_end = asking.await;
            let _ = cx.update(|cx| {
                // Only now that none of them stays.
                for window in all_windows(cx).into_iter().filter(|_| can_end) {
                    let _ = window.update(cx, |workspace, _, _| workspace.forget_made_edits());
                }
                for it in cx.remove_global::<AskedToQuit>().waiting {
                    let _ = it.try_send(can_end);
                }
            });
        })
        .detach();
    }
    cx.spawn(async move |_| answered.recv().await.unwrap_or(false))
}

/// What [`ask_before_quitting`] asks is in this window. It may be behind another, also of another
/// application: it comes to the front.
pub(crate) fn asked_to_quit_in(its: WindowHandle<Workspace>, window: &Window, cx: &mut App) {
    if cx.has_global::<AskedToQuit>() {
        cx.global_mut::<AskedToQuit>().window = Some(its);
    }
    cx.activate(true);
    window.activate_window();
}
