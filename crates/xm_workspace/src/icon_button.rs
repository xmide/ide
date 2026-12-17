//! A button that is an icon, and what it does said in a few words beside the pointer.

use gpui::{Context, Div, Hsla, Pixels, SharedString, Stateful, Window, div, prelude::*, px};
use xm_icons::{Icon, icon};

/// A square button of side `size`. Tests find it as `id`. What a click does is added by
/// whoever draws it, and the colour behind it under the pointer.
pub(crate) fn icon_button(
    id: SharedString,
    title: SharedString,
    (size, drawing, icon_size): (Pixels, Icon, Pixels),
    color: Hsla,
) -> Stateful<Div> {
    let selector = id.to_string();
    div()
        .id(id)
        .debug_selector(|| selector)
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .tooltip(move |_, cx| cx.new(|_| Tooltip(title.clone())).into())
        .child(icon(drawing, icon_size, color))
}

/// A few words beside the pointer.
struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        div()
            .debug_selector(|| "tooltip".into())
            .px_2()
            .py_0p5()
            .rounded_sm()
            .border_1()
            .border_color(colors.elevated_border)
            .bg(colors.elevated_background)
            .text_color(colors.text)
            .text_xs()
            .child(self.0.clone())
    }
}
