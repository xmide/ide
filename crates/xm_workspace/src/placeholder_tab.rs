//! What an untitled tab shows until the editor exists: its own title, centred.

use gpui::{Context, SharedString, Window, div, prelude::*};

pub(crate) struct PlaceholderTab {
    pub(crate) title: SharedString,
}

impl Render for PlaceholderTab {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(self.title.clone())
    }
}
