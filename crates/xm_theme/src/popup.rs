//! How what floats over the window looks (decision-39): menus, lists to choose from, hover,
//! notifications, tooltips. Who draws one adds its place, its size and what is in it.

use gpui::{App, BoxShadow, Div, Pixels, Styled, div, point, prelude::*, px};

/// What a popup with rows leaves around them.
pub const POPUP_PADDING: Pixels = px(6.0);
/// The line around a popup.
pub const POPUP_BORDER: Pixels = px(1.0);
/// Of a row in a popup, and of the buttons and fields in it.
pub const POPUP_ROW_RADIUS: Pixels = px(7.0);

/// The surface of a popup: background, border, corners and shadow.
#[must_use]
pub fn popup(cx: &App) -> Div {
    let (colors, sizes) = (crate::colors(cx), crate::sizes(cx));
    div()
        .rounded(sizes.corner_radius)
        .border(POPUP_BORDER)
        .border_color(colors.elevated_border)
        .bg(colors.elevated_background)
        .text_color(colors.text)
        .shadow(vec![BoxShadow {
            color: colors.elevated_shadow,
            offset: point(px(0.0), px(18.0)),
            blur_radius: px(50.0),
            spread_radius: px(0.0),
        }])
}

/// A row to choose in a popup, inside [`POPUP_PADDING`]: `chosen` is the one Enter takes.
#[must_use]
pub fn popup_row(chosen: bool, cx: &App) -> Div {
    let colors = crate::colors(cx);
    div()
        .px(px(10.0))
        .flex()
        .items_center()
        .whitespace_nowrap()
        .rounded(POPUP_ROW_RADIUS)
        .cursor_pointer()
        .when(chosen, |row| row.bg(colors.list_selection_background))
}

/// A few words by the pointer: a popup with smaller corners.
#[must_use]
pub fn tooltip(cx: &App) -> Div {
    popup(cx).px_2().py_0p5().rounded(POPUP_ROW_RADIUS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Theme, set_theme};

    #[gpui::test]
    fn popups_have_the_colours_of_the_theme_and_only_the_chosen_row_stands_out(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            crate::init(cx);
            for theme in [Theme::dark(), Theme::light()] {
                let colors = theme.colors;
                set_theme(theme, cx);
                for mut surface in [popup(cx), tooltip(cx)] {
                    let style = surface.style();
                    assert_eq!(style.background, Some(colors.elevated_background.into()));
                    assert_eq!(style.border_color, Some(colors.elevated_border));
                    let shadows = style.box_shadow.as_ref().unwrap();
                    assert_eq!(shadows[0].color, colors.elevated_shadow);
                }
                let chosen = Some(colors.list_selection_background.into());
                assert_eq!(popup_row(true, cx).style().background, chosen);
                assert_eq!(popup_row(false, cx).style().background, None);
            }
        });
    }
}
