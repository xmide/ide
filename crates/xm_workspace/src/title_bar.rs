//! The title bar, drawn by xmide instead of the system so that it follows the theme.
//!
//! The window is opened with a transparent native title bar ([`title_bar_options`]): the
//! system still draws the window buttons and still moves the window when this area is
//! dragged, but the strip itself is ours.

use gpui::{
    ClickEvent, Context, Pixels, SharedString, Stateful, TitlebarOptions, WindowControlArea, div,
    point, prelude::*, px,
};

use crate::Workspace;

pub(crate) const TITLE_BAR_HEIGHT: Pixels = px(30.0);

/// How the binary must open a window for [`Workspace`] to draw its title bar.
pub fn title_bar_options(title: impl Into<SharedString>) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: true,
        // Centre the macOS window buttons vertically in our strip.
        traffic_light_position: Some(point(px(10.0), px(9.0))),
    }
}

impl Workspace {
    pub(crate) fn render_title_bar(&self, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let colors = xm_theme::colors(cx);
        div()
            .id("title-bar")
            .h(TITLE_BAR_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .bg(colors.title_bar_background)
            .text_color(colors.text_muted)
            // Lets the platform treat the strip as the place to grab the window by.
            .window_control_area(WindowControlArea::Drag)
            // What the system does on a title bar double click (zoom or minimise, by user
            // preference on macOS).
            .on_click(|event: &ClickEvent, window, _cx| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
            // The name of the open folder, as in VS Code; the application's without one.
            .child(SharedString::from(
                self.project_name().unwrap_or("xmide").to_string(),
            ))
    }
}
