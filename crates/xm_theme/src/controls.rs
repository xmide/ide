//! How buttons and text fields look (decision-39), in the IDE's own views and in those of
//! plugins. Who draws one adds what is in it and what it does.

use gpui::{App, Div, FontWeight, Pixels, Styled, div, px};

/// Of buttons and fields, and of a row to choose.
pub const CONTROL_RADIUS: Pixels = px(7.0);

/// How tall buttons and fields are: side by side they line up.
const CONTROL_HEIGHT: Pixels = px(28.0);

/// A push button, for its label: the `main` one is in the accent colour, any other quiet.
#[must_use]
pub fn button(main: bool, cx: &App) -> Div {
    let colors = crate::colors(cx);
    let (background, text) = match main {
        true => (colors.button_background, colors.button_foreground),
        false => (colors.list_selection_background, colors.text),
    };
    div()
        .h(CONTROL_HEIGHT)
        .flex_none()
        .px(px(12.0))
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .rounded(CONTROL_RADIUS)
        .cursor_pointer()
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(background)
        .text_color(text)
}

/// The box of a text field, which can be over any background, for its editor.
#[must_use]
pub fn field(cx: &App) -> Div {
    let colors = crate::colors(cx);
    div()
        .h(CONTROL_HEIGHT)
        .flex_none()
        .px(px(8.0))
        .flex()
        .items_center()
        .rounded(CONTROL_RADIUS)
        .border_1()
        .border_color(colors.surface_border)
        .bg(colors.input_background)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Theme, set_theme};

    #[gpui::test]
    fn controls_have_the_colours_of_the_theme(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            for theme in [Theme::dark(), Theme::light()] {
                let colors = theme.colors;
                set_theme(theme, cx);
                // Only the main button is in the accent colour.
                for (main, background) in [
                    (true, colors.button_background),
                    (false, colors.list_selection_background),
                ] {
                    let mut button = button(main, cx);
                    assert_eq!(button.style().background, Some(background.into()));
                }
                let mut field = field(cx);
                let style = field.style();
                assert_eq!(style.background, Some(colors.input_background.into()));
                assert_eq!(style.border_color, Some(colors.surface_border));
            }
        });
    }
}
