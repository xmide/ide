//! The rail, at the left of the window, on its frame (decision-39): the side panels, each
//! with its icon, its name and the count it has set, and at the bottom a button that
//! switches between light and dark. The panels that do not fit are in the menu of one more
//! entry, More.

use gpui::{
    Action, AnyElement, App, Context, Div, FontWeight, Hsla, MouseButton, MouseDownEvent, Pixels,
    SharedString, div, point, prelude::*, px,
};
use xm_icons::{Icon, icon};
use xm_theme::{Appearance, ThemeColors, ToggleTheme};

use crate::owner_icons::render_owner_icon;
use crate::{ContextMenuItem, PanelIcon, SidePanel, SidePanelRegistry, Workspace};

const ENTRY_HEIGHT: Pixels = px(64.0);
const ICON_SIZE: Pixels = px(22.0);
/// Of a round button at the bottom.
const BUTTON_SIZE: Pixels = px(36.0);
/// Over and under that button.
const BUTTON_MARGINS: (Pixels, Pixels) = (px(10.0), px(8.0));
/// Over the first entry.
const TOP_PADDING: Pixels = px(4.0);
/// Of the line between the IDE's panels and those of plugins, and over and under it.
const DIVIDER_HEIGHT: Pixels = px(1.0);
const DIVIDER_MARGIN: Pixels = px(7.0);

/// Shows a panel of the side dock: what a row of More does.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = workspace, no_json)]
pub(crate) struct ShowSidePanel {
    pub(crate) id: SharedString,
}

/// How tall `entries` are, with a divider or not.
fn entries_height(entries: usize, divider: bool) -> Pixels {
    let divider = match divider {
        true => DIVIDER_HEIGHT + DIVIDER_MARGIN * 2.0,
        false => px(0.0),
    };
    ENTRY_HEIGHT * entries as f32 + divider
}

/// Which of `count` panels the rail has room for in `height`, by their place: all of them,
/// or the first ones that fit with More after them. The active one is always there: it takes
/// the place of the last one if it would not be. Those before `built_in` are the IDE's, with
/// a divider after them if there are others.
fn panels_that_fit(
    count: usize,
    built_in: usize,
    active: Option<usize>,
    height: Pixels,
) -> Vec<usize> {
    let has_divider = |shown: &[usize]| {
        shown.iter().any(|&place| place < built_in) && shown.iter().any(|&place| place >= built_in)
    };
    let all: Vec<usize> = (0..count).collect();
    if entries_height(count, has_divider(&all)) <= height {
        return all;
    }
    let first = |shown: usize| match active {
        Some(active) if active >= shown => (0..shown - 1).chain([active]).collect(),
        _ => (0..shown).collect::<Vec<_>>(),
    };
    let fits = |shown: &Vec<usize>| entries_height(shown.len() + 1, has_divider(shown)) <= height;
    // In a window too low for even two entries, one panel is there all the same.
    let fitting = (1..count).rev().map(first).find(fits);
    fitting.unwrap_or_else(|| first(count.min(1)))
}

/// The icon of a panel in a square of `size`. In an entry of the rail it lights up with the
/// pointer anywhere on the entry.
pub(crate) fn render_panel_icon(
    panel: &PanelIcon,
    size: Pixels,
    color: Hsla,
    cx: &App,
) -> AnyElement {
    let lit = xm_theme::colors(cx).frame_text;
    match panel {
        PanelIcon::Drawing(drawing) => icon(*drawing, size, color)
            .group_hover("rail-entry", |style| style.text_color(lit))
            .into_any_element(),
        PanelIcon::Owner { id, name } => {
            render_owner_icon(id, name, size, color, cx).into_any_element()
        }
    }
}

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
    /// The rail of a window this tall.
    pub(crate) fn render_rail(&self, window_height: Pixels, cx: &mut Context<Self>) -> Div {
        let theme = xm_theme::theme(cx);
        let (colors, sizes) = (theme.colors, theme.sizes);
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
        let (over, under) = BUTTON_MARGINS;
        let around = sizes.title_bar_height + sizes.status_bar_height + TOP_PADDING;
        let room = window_height - around - over - BUTTON_SIZE - under;
        let built_in_count = built_in.len();
        let panels: Vec<SidePanel> = built_in.into_iter().chain(of_plugins).collect();
        let active = self.active_panel.as_ref();
        let active = panels.iter().position(|panel| Some(&panel.id) == active);
        let shown = panels_that_fit(panels.len(), built_in_count, active, room);
        let (mut built_in, mut of_plugins, mut hidden) = (Vec::new(), Vec::new(), Vec::new());
        for (place, panel) in panels.into_iter().enumerate() {
            match (shown.contains(&place), place < built_in_count) {
                (false, _) => hidden.push(panel),
                (true, true) => built_in.push(self.render_rail_entry(panel, cx)),
                (true, false) => of_plugins.push(self.render_rail_entry(panel, cx)),
            }
        }
        let has_divider = !built_in.is_empty() && !of_plugins.is_empty();
        let more = (!hidden.is_empty()).then(|| {
            let over = entries_height(shown.len(), has_divider);
            self.render_more(hidden, sizes.title_bar_height + TOP_PADDING + over, cx)
        });
        let divider = has_divider.then(|| {
            div()
                .debug_selector(|| "rail-divider".into())
                .flex_none()
                .w(px(30.0))
                .h(DIVIDER_HEIGHT)
                .my(DIVIDER_MARGIN)
                .bg(colors.surface_border)
        });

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
            .w(sizes.rail_width)
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .child(
                // In a window too low for them, the entries are cut, and not the button.
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .debug_selector(|| "rail-entries".into())
                    .pt(TOP_PADDING)
                    .flex()
                    .flex_col()
                    .items_center()
                    .overflow_hidden()
                    .children(built_in)
                    .children(divider)
                    .children(of_plugins)
                    .children(more),
            )
            .child(div().flex_none().pt(over).pb(under).child(theme_button))
    }

    /// The entry after the panels that fit, with the others in a menu beside it: `top` is
    /// where it starts in the window.
    fn render_more(
        &self,
        hidden: Vec<SidePanel>,
        top: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_open = self.is_more_open();
        let menu_at = point(xm_theme::sizes(cx).rail_width + px(4.0), top);
        let picture = PanelIcon::Drawing(Icon::Ellipsis);
        rail_entry("more", "More".into(), &picture, None, is_open, cx).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                // The menu has the keyboard: the press does not give it to the workspace.
                cx.stop_propagation();
                window.prevent_default();
                // This press closes the menu, as any outside it.
                if this.is_more_open() {
                    return;
                }
                let items = hidden.iter().map(|panel| {
                    let from = match &panel.icon {
                        PanelIcon::Owner { name, .. } => name.clone(),
                        PanelIcon::Drawing(_) => SharedString::default(),
                    };
                    let id = panel.id.clone();
                    ContextMenuItem::new(panel.title.clone(), ShowSidePanel { id })
                        .with_icon(panel.icon.clone(), from)
                });
                this.open_header_menu(items.collect(), menu_at, window, cx);
                this.more_menu = this.header_menu.as_ref().map(|(menu, _)| menu.entity_id());
            }),
        )
    }

    fn is_more_open(&self) -> bool {
        let open = self.header_menu.as_ref().map(|(menu, _)| menu.entity_id());
        open.is_some() && open == self.more_menu
    }

    /// The entry of a panel. A click selects the panel.
    fn render_rail_entry(&self, panel: SidePanel, cx: &mut Context<Self>) -> Div {
        // It looks active only while its panel is actually on screen.
        let is_active = self.is_panel_on_screen(&panel.id);
        let SidePanel {
            id,
            title,
            icon,
            badge,
            ..
        } = panel;
        rail_entry(&id, title, &icon, badge, is_active, cx).on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseDownEvent, _window, cx| this.select_panel(&id, cx)),
        )
    }
}

/// An icon, with its badge, over a name.
fn rail_entry(
    id: &str,
    title: SharedString,
    picture: &PanelIcon,
    badge: Option<usize>,
    is_active: bool,
    cx: &App,
) -> Div {
    let colors = xm_theme::colors(cx);
    let (color, weight) = match is_active {
        true => (colors.frame_text, FontWeight::BOLD),
        false => (colors.frame_text_muted, FontWeight::MEDIUM),
    };
    let selector = |what: &str| format!("rail-{what}-{id}");
    let (entry, image, label, count) = (
        selector("entry"),
        selector("icon"),
        selector("label"),
        selector("badge"),
    );
    let badge = badge.map(|number| {
        render_badge(number, &colors)
            .debug_selector(|| count)
            .absolute()
            .top(px(-4.0))
            .left(px(23.0))
    });
    let picture = render_panel_icon(picture, ICON_SIZE, color, cx);
    let picture = div().debug_selector(|| image).child(picture);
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
                .child(title),
        )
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

    #[test]
    fn the_panels_that_do_not_fit_are_the_last_ones_but_never_the_active_one() {
        // Four of the IDE's and three of plugins.
        let shown = |active, height| panels_that_fit(7, 4, active, height);
        let all = entries_height(7, true);
        assert_eq!(shown(Some(6), all), [0, 1, 2, 3, 4, 5, 6]);
        // One pixel less, and there has to be room for More too.
        assert_eq!(shown(Some(0), all - px(1.0)), [0, 1, 2, 3, 4]);
        assert_eq!(shown(Some(6), all - px(1.0)), [0, 1, 2, 3, 6]);
        // Without any of a plugin there is no divider, which leaves room for one more.
        let four_and_more = entries_height(5, false);
        assert_eq!(shown(None, four_and_more), [0, 1, 2, 3]);
        assert_eq!(shown(Some(5), four_and_more), [0, 1, 5]);
        // However low the window is, the active one is there.
        assert_eq!(shown(Some(5), entries_height(2, false)), [5]);
        assert_eq!(shown(Some(5), px(0.0)), [5]);
        assert_eq!(shown(None, px(0.0)), [0]);
        assert_eq!(panels_that_fit(1, 1, None, px(0.0)), [0]);
        assert!(panels_that_fit(0, 0, None, px(0.0)).is_empty());
    }
}
