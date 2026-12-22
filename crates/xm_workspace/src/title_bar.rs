//! The title bar, drawn by xmide instead of the system so that it follows the theme.
//!
//! The window is opened with a transparent native title bar ([`title_bar_options`]): the
//! system still draws the window buttons, but the strip itself is ours. In it are a
//! field that opens the command palette, and buttons for the docks at the
//! sides; and the project switcher while the side panel, where it belongs, is hidden. The
//! window is moved by the rest of it.

use gpui::{
    Context, Div, MouseButton, MouseDownEvent, Pixels, SharedString, Stateful, TitlebarOptions,
    Window, WindowControlArea, div, point, prelude::*, px,
};
use xm_actions::{Keymap, display_keystrokes};
use xm_icons::{Icon, icon};
use xm_theme::OneLine;

use crate::{Workspace, platform};

const FIELD_HEIGHT: Pixels = px(30.0);
/// The field has this width in a window with room for it.
const FIELD_WIDTH: Pixels = px(620.0);
/// What is left at each side of the field at least: the window buttons, and the buttons of
/// the docks.
const SIDE_WIDTH: Pixels = px(120.0);
/// The same where the title bar has the main menu button and the window's buttons.
const SIDE_WIDTH_WITH_CONTROLS: Pixels = px(196.0);
const BUTTON_SIZE: Pixels = px(28.0);

/// How the binary must open a window for [`Workspace`] to draw its title bar.
pub fn title_bar_options(title: impl Into<SharedString>) -> TitlebarOptions {
    TitlebarOptions {
        title: Some(title.into()),
        appears_transparent: true,
        // Centre the macOS window buttons vertically in our strip.
        traffic_light_position: Some(point(px(14.0), px(15.0))),
    }
}

/// How wide the search field is, in the middle of a window this wide, whose title bar has
/// its `own_controls` or not: see [`platform::OWN_TITLE_CONTROLS`].
pub(crate) fn search_field_width(window: Pixels, own_controls: bool) -> Pixels {
    let side = match own_controls {
        true => SIDE_WIDTH_WITH_CONTROLS,
        false => SIDE_WIDTH,
    };
    FIELD_WIDTH.min(window - side * 2.0)
}

/// Where the search field starts, from the top of the window.
pub(crate) fn search_field_top(title_bar_height: Pixels) -> Pixels {
    (title_bar_height - FIELD_HEIGHT) / 2.0
}

impl Workspace {
    pub(crate) fn render_title_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        // As wide at both sides of the field, which is then in the middle.
        let available = window.viewport_size().width;
        let own_controls = self.own_title_controls;
        let field = search_field_width(available, own_controls);
        let side = (available - field) / 2.0;
        // Full screen, the system takes its buttons away.
        let buttons = match window.is_fullscreen() || own_controls {
            true => px(0.0),
            false => platform::WINDOW_BUTTONS_WIDTH,
        };
        let start = buttons + px(8.0);
        let menu = own_controls.then(|| self.render_main_menu_button(cx));
        let menu_width = match own_controls {
            true => crate::main_menu::MENU_BUTTON_WIDTH,
            false => px(0.0),
        };
        // The side panel has the project switcher while it is on screen.
        let under = point(start + menu_width, px(38.0));
        let switcher =
            (!self.side_dock.is_visible()).then(|| self.render_project_switcher(under, cx));
        // The secondary side dock is there only while something has a panel in it.
        let secondary = self.active_secondary_panel().is_some().then(|| {
            let shown = self.is_secondary_dock_shown();
            let toggle = Self::toggle_secondary_side_dock;
            self.render_dock_button("title-secondary-dock", Icon::PanelRight, shown, toggle, cx)
        });
        let side_shown = self.side_dock.is_visible();
        let toggle = Self::toggle_side_dock;

        div()
            .h(xm_theme::sizes(cx).title_bar_height)
            .flex_none()
            .flex()
            .items_center()
            .text_color(colors.frame_text)
            // Lets the platform treat the strip as the place to grab the window by.
            .window_control_area(WindowControlArea::Drag)
            // What is in it and takes the press does not let it come here.
            .on_mouse_down(MouseButton::Left, |event: &MouseDownEvent, window, _cx| {
                if event.click_count == 2 {
                    // What the system does on a title bar double click (zoom or minimise, by
                    // user preference on macOS).
                    window.titlebar_double_click();
                } else {
                    platform::start_window_move(window);
                }
            })
            .child(
                div()
                    .w(side)
                    .flex_none()
                    .pl(start)
                    .pr_2()
                    .flex()
                    .items_center()
                    .children(menu)
                    .children(switcher)
                    // Beside the field.
                    .child(div().flex_1())
                    .child(self.render_place_button(true, cx))
                    .child(self.render_place_button(false, cx)),
            )
            .child(self.render_search_field(field, cx))
            .child(
                div()
                    .w(side)
                    .flex_none()
                    .pr(px(14.0))
                    .flex()
                    .justify_end()
                    .gap_1()
                    .child(self.render_dock_button(
                        "title-side-dock",
                        Icon::PanelLeft,
                        side_shown,
                        toggle,
                        cx,
                    ))
                    .children(secondary)
                    .children(own_controls.then(|| self.render_window_buttons(cx))),
            )
    }

    /// Looks like a text field, and opens the search for everything in its place.
    fn render_search_field(&self, width: Pixels, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let shortcut = cx
            .try_global::<Keymap>()
            .and_then(|keymap| keymap.keystrokes_for("workspace.search_everywhere"))
            .map(|keys| SharedString::from(display_keystrokes(keys)));
        div()
            .debug_selector(|| "title-search".into())
            .w(width)
            .h(FIELD_HEIGHT)
            .flex_none()
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(9.0))
            .rounded(px(8.0))
            .bg(colors.frame_selection_background)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.toggle_search_everywhere(window, cx);
                    cx.stop_propagation();
                    // The popup keeps the keyboard.
                    window.prevent_default();
                }),
            )
            .child(icon(Icon::Search, px(16.0), colors.frame_text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .one_line()
                    .child("Search files, commands and symbols"),
            )
            .children(shortcut.map(|keys| {
                div()
                    .debug_selector(|| "title-search-keys".into())
                    .flex_none()
                    .text_xs()
                    .child(keys)
            }))
    }

    /// A button that shows and hides a dock; dimmed while it is hidden.
    fn render_dock_button(
        &self,
        id: &'static str,
        drawing: Icon,
        shown: bool,
        toggle: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let color = match shown {
            true => colors.frame_text,
            false => colors.frame_text_muted,
        };
        div()
            .id(id)
            .debug_selector(|| id.into())
            .size(BUTTON_SIZE)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .cursor_pointer()
            .hover(|style| style.bg(colors.frame_button_background))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    toggle(this, cx);
                    cx.stop_propagation();
                    // The keyboard stays where it was.
                    window.prevent_default();
                }),
            )
            .child(icon(drawing, px(18.0), color))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_field_gives_way_in_a_narrow_window() {
        assert_eq!(search_field_width(px(1400.0), false), FIELD_WIDTH);
        assert_eq!(search_field_width(px(480.0), false), px(240.0));
        // More of it, for the buttons of the window.
        assert_eq!(search_field_width(px(1400.0), true), FIELD_WIDTH);
        assert_eq!(search_field_width(px(592.0), true), px(200.0));
    }
}
