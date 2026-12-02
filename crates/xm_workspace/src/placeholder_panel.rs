//! A side panel with nothing in it yet: it shows its name.

use gpui::{AnyView, App, Context, SharedString, WeakEntity, Window, div, prelude::*};

use crate::Workspace;

/// Stands in for a panel that has not been written.
pub struct PlaceholderPanel {
    title: SharedString,
}

impl PlaceholderPanel {
    /// What to give [`SidePanelRegistry::register`](crate::SidePanelRegistry::register) for
    /// a panel that only shows `title`.
    pub fn build(
        title: impl Into<SharedString>,
    ) -> impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static {
        let title = title.into();
        move |_workspace, _window, cx| {
            let title = title.clone();
            cx.new(|_| PlaceholderPanel { title }).into()
        }
    }
}

impl Render for PlaceholderPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(self.title.clone())
    }
}
