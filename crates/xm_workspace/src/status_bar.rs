//! The status bar: the registered items, drawn at the bottom of the window.

use gpui::{Context, Div, SharedString, div, prelude::*};

use crate::{STATUS_BAR_HEIGHT, StatusAlignment, StatusBarRegistry, Workspace};

impl Workspace {
    /// Registered items: left ones from the left edge, right ones up to the right edge.
    pub(crate) fn render_status_bar(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let side = |alignment| {
            let items: Vec<SharedString> = cx
                .try_global::<StatusBarRegistry>()
                .map(|registry| {
                    registry
                        .aligned(alignment)
                        .map(|item| item.text.clone())
                        .collect()
                })
                .unwrap_or_default();
            div().flex().items_center().gap_4().children(items)
        };
        // The problems the language servers of this window found, after the items on the left.
        let problems = self.problems_status();
        // And what is being debugged from it.
        let debugging = self.debug_status();

        div()
            .h(STATUS_BAR_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .overflow_hidden()
            .text_xs()
            .bg(colors.status_bar_background)
            .text_color(colors.status_bar_text)
            .child(
                side(StatusAlignment::Left)
                    .children(problems)
                    .children(debugging),
            )
            .child(side(StatusAlignment::Right))
    }
}
