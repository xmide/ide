//! Closing tabs, without losing what was typed in them.

use gpui::{Context, EntityId, PromptLevel, Window};
use xm_editor::Editor;

use crate::Workspace;

impl Workspace {
    /// Closes the active tab, asking first if it has unsaved changes.
    pub fn request_close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self
            .pane
            .read(cx)
            .active_view()
            .map(|view| view.entity_id());
        if let Some(view) = active {
            self.request_close(view, window, cx);
        }
    }

    /// Closes the tab showing `view` (`entity.entity_id()`). If its editor has unsaved
    /// changes the user is asked what to do with them: save them and close, close without
    /// saving, or not close after all.
    pub fn request_close(&mut self, view: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane.read(cx);
        let Some(index) = pane.index_of(view) else {
            return;
        };
        if !pane.is_tab_modified(index) {
            self.close_view(view, window, cx);
            return;
        }
        // Show the tab the question is about.
        self.update_pane(window, cx, |pane| pane.activate_tab(index));
        let pane = self.pane.read(cx);
        let title = pane.title(index).cloned().unwrap_or_default();
        let editor = pane
            .active_view()
            .and_then(|view| view.clone().downcast::<Editor>().ok());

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
                _ => return,
            };
            if let Some(editor) = editor.filter(|_| save) {
                let Ok(saving) = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.save_editor(&editor, window, cx)
                }) else {
                    return;
                };
                // Cancelled in the save dialog, or the file could not be written: the
                // changes are still only here, so the tab stays.
                if !saving.await {
                    return;
                }
            }
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.close_view(view, window, cx)
                })
                .ok();
        })
        .detach();
    }

    /// Closes the tab showing `view`, whatever state it is in.
    fn close_view(&mut self, view: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.update_pane(window, cx, |pane| {
            if let Some(index) = pane.index_of(view) {
                pane.close_tab(index);
            }
        });
    }
}
