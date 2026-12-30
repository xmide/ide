//! A button that is an icon, and what it does said in a few words beside the pointer.

use gpui::{App, Context, Div, Hsla, Pixels, SharedString, Stateful, Window, div, prelude::*, px};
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

/// The side of a button of a row.
const ROW_BUTTON: Pixels = px(20.0);

/// A small button at the end of a row of a panel, as those that run and debug what the row
/// is about.
pub(crate) fn row_button(id: String, title: String, drawing: Icon, cx: &App) -> Stateful<Div> {
    let colors = xm_theme::colors(cx);
    let drawn = (ROW_BUTTON, drawing, px(14.0));
    icon_button(id.into(), title.into(), drawn, colors.text_muted)
        .cursor_pointer()
        .hover(move |button| button.bg(colors.border))
}

/// As [`row_button`], with a sign in place of an icon, where the set has none for it.
pub(crate) fn sign_row_button(
    id: String,
    title: String,
    sign: &'static str,
    cx: &App,
) -> Stateful<Div> {
    let colors = xm_theme::colors(cx);
    let (selector, title) = (id.clone(), SharedString::from(title));
    div()
        .id(SharedString::from(id))
        .debug_selector(|| selector)
        .size(ROW_BUTTON)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .text_xs()
        .text_color(colors.text_muted)
        .cursor_pointer()
        .hover(move |button| button.bg(colors.border))
        .tooltip(move |_, cx| cx.new(|_| Tooltip(title.clone())).into())
        .child(sign)
}

/// The place of a button a row does not have, so that those of the rows are one under the
/// other.
pub(crate) fn no_row_button() -> Div {
    div().size(ROW_BUTTON).flex_none()
}

/// A few words beside the pointer.
pub(crate) struct Tooltip(pub(crate) SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.0.clone();
        // Tests find it, and what it says.
        let says = div().debug_selector(|| format!("tooltip: {title}"));
        xm_theme::tooltip(cx)
            .debug_selector(|| "tooltip".into())
            // A long one goes on in the next line, and not out of the window.
            .max_w(gpui::px(600.0))
            .text_xs()
            .child(says.child(title.clone()))
    }
}
