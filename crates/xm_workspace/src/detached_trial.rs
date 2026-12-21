//! TRIAL for TASK-28.4, not to be kept: a window that draws a pane of another window's
//! Workspace.

use gpui::{Context, Entity, Window, div, prelude::*};

use crate::{Pane, Save, Workspace};

pub struct DetachedTrial {
    pub workspace: Entity<Workspace>,
    pub pane: Entity<Pane>,
    /// Whether Save is handed to the Workspace by this window's root.
    pub forward: bool,
}

impl Render for DetachedTrial {
    fn render(&mut self, _: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.workspace.clone();
        div()
            .size_full()
            .when(self.forward, |root| {
                root.on_action(move |_: &Save, window, cx| {
                    workspace.update(cx, |workspace, cx| workspace.save_active_tab(window, cx))
                })
            })
            .child(self.pane.clone())
    }
}

impl Workspace {
    /// Takes `pane` out of what this window draws; it is still one of its panes.
    pub fn detach_for_trial(&mut self, pane: &Entity<Pane>, cx: &mut Context<Self>) {
        self.area.group.remove(pane.entity_id());
        cx.notify();
    }
}
