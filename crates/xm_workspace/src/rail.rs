//! The rail, at the left of the window, on its frame (decision-39): the side panels, each
//! with its icon, its name and the count it has set, and at the bottom a button that
//! switches between light and dark.

use gpui::{Context, Div, FontWeight, MouseButton, MouseDownEvent, Pixels, div, prelude::*, px};
use xm_icons::{Icon, icon};
use xm_theme::{Appearance, ThemeColors, ToggleTheme};

use crate::owner_icons::render_owner_icon;
use crate::{PanelIcon, SidePanel, SidePanelRegistry, Workspace};

const ENTRY_HEIGHT: Pixels = px(64.0);
const ICON_SIZE: Pixels = px(22.0);
/// Of a round button at the bottom.
const BUTTON_SIZE: Pixels = px(36.0);

/// How a badge says a count: there is room for two digits.
fn badge_text(count: usize) -> String {
    match count {
        0..=99 => count.to_string(),
        _ => "99+".into(),
    }
}

/// A count on a panel's icon or tab.
pub(crate) fn render_badge(count: usize, colors: &ThemeColors) -> Div {
    div()
        .flex_none()
        .min_w(px(18.0))
        .h(px(17.0))
        .px(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(colors.button_background)
        .text_color(colors.button_foreground)
        .text_size(px(11.0))
        .line_height(px(13.0))
        .font_weight(FontWeight::BOLD)
        .child(badge_text(count))
}

impl Workspace {
    pub(crate) fn render_rail(&self, cx: &mut Context<Self>) -> Div {
        let theme = xm_theme::theme(cx);
        let (colors, width) = (theme.colors, theme.sizes.rail_width);
        let other_theme = match theme.appearance {
            Appearance::Dark => Icon::Sun,
            Appearance::Light => Icon::Moon,
        };
        // Each in the order they were registered.
        let (built_in, of_plugins): (Vec<SidePanel>, Vec<SidePanel>) = cx
            .try_global::<SidePanelRegistry>()
            .into_iter()
            .flat_map(|registry| registry.iter().cloned())
            .partition(|panel| matches!(panel.icon, PanelIcon::Drawing(_)));
        let divider = (!built_in.is_empty() && !of_plugins.is_empty()).then(|| {
            div()
                .debug_selector(|| "rail-divider".into())
                .flex_none()
                .w(px(30.0))
                .h(px(1.0))
                .my(px(7.0))
                .bg(colors.surface_border)
        });
        let built_in: Vec<Div> = built_in
            .into_iter()
            .map(|panel| self.render_rail_entry(panel, cx))
            .collect();
        let of_plugins: Vec<Div> = of_plugins
            .into_iter()
            .map(|panel| self.render_rail_entry(panel, cx))
            .collect();

        let theme_button = div()
            .debug_selector(|| "rail-theme".into())
            .size(BUTTON_SIZE)
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .bg(colors.frame_button_background)
            .hover(|style| style.bg(colors.frame_selection_background))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.dispatch_action(Box::new(ToggleTheme), cx);
            })
            .child(icon(other_theme, px(18.0), colors.frame_text));

        div()
            .w(width)
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .child(
                // When they do not fit, the last ones are cut, and not the button.
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pt(px(4.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .overflow_hidden()
                    .children(built_in)
                    .children(divider)
                    .children(of_plugins),
            )
            .child(
                div()
                    .flex_none()
                    .pt(px(10.0))
                    .pb(px(8.0))
                    .child(theme_button),
            )
    }

    /// A panel's icon, with its badge, over its name. A click selects the panel.
    fn render_rail_entry(&self, panel: SidePanel, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        // It looks active only while its panel is actually on screen.
        let is_active = self.is_panel_on_screen(&panel.id);
        let (color, weight) = match is_active {
            true => (colors.frame_text, FontWeight::BOLD),
            false => (colors.frame_text_muted, FontWeight::MEDIUM),
        };
        let selector = |what: &str| format!("rail-{what}-{}", panel.id);
        let (entry, picture, label, badge) = (
            selector("entry"),
            selector("icon"),
            selector("label"),
            selector("badge"),
        );
        let badge = panel.badge.map(|count| {
            render_badge(count, &colors)
                .debug_selector(|| badge)
                .absolute()
                .top(px(-4.0))
                .left(px(23.0))
        });
        let picture = div().debug_selector(|| picture).child(match panel.icon {
            PanelIcon::Drawing(drawing) => icon(drawing, ICON_SIZE, color)
                .group_hover("rail-entry", |style| style.text_color(colors.frame_text))
                .into_any_element(),
            PanelIcon::Owner { id, name } => {
                render_owner_icon(&id, &name, ICON_SIZE, color, cx).into_any_element()
            }
        });
        div()
            .debug_selector(|| entry)
            .w_full()
            .h(ENTRY_HEIGHT)
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(1.0))
            .cursor_pointer()
            .text_size(px(11.0))
            .line_height(px(13.0))
            .text_color(color)
            // The icon lights up with the pointer anywhere on the entry.
            .group("rail-entry")
            .hover(|style| style.text_color(colors.frame_text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                    this.select_panel(&panel.id, cx)
                }),
            )
            .child(
                div()
                    .relative()
                    .w(px(38.0))
                    .h(px(32.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.0))
                    .when(is_active, |this| this.bg(colors.frame_selection_background))
                    .child(picture)
                    .children(badge),
            )
            .child(
                div()
                    .debug_selector(|| label)
                    .max_w_full()
                    .px(px(3.0))
                    .truncate()
                    .font_weight(weight)
                    .child(panel.title),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_badge_has_at_most_two_digits() {
        assert_eq!(badge_text(1), "1");
        assert_eq!(badge_text(99), "99");
        assert_eq!(badge_text(100), "99+");
    }
}
