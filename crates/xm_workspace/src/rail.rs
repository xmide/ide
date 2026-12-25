//! The rail, at the left of the window, on its frame (decision-39): the side panels, each
//! with its icon, its name and the count it has set, and at the bottom a button that
//! switches between light and dark. The panels that do not fit are in the menu of one more
//! entry, More.
//!
//! The setting `rail.labels` takes the names away: the rail is narrower, its entries are
//! lower, so more of them fit, and the name of a panel is said beside the pointer.

use gpui::{
    Action, AnyElement, App, Context, Div, FontWeight, Hsla, MouseButton, MouseDownEvent, Pixels,
    SharedString, Stateful, div, point, prelude::*, px,
};
use xm_icons::{Icon, icon};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};
use xm_theme::OneLine;
use xm_theme::{Appearance, ThemeColors, ToggleTheme};

use crate::activity_bar::PanelDock;
use crate::icon_button::Tooltip;
use crate::owner_icons::render_owner_icon;
use crate::rail_order::{DraggedPanel, in_order, is_built_in};
use crate::{ContextMenuItem, PanelIcon, SidePanel, Workspace};

const LABELS_KEY: &str = "rail.labels";

/// Of an entry with its name, and without.
const ENTRY_HEIGHT: Pixels = px(64.0);
const ICON_ENTRY_HEIGHT: Pixels = px(44.0);
/// Of the rail without names (decision-39). With them it is as wide as the theme says.
const ICON_RAIL_WIDTH: Pixels = px(52.0);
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

/// Registers the setting of the rail.
///
/// # Errors
/// If its key is taken.
pub fn register_rail_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: LABELS_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(true),
        description: "Whether the rail shows the name of each panel under its icon. Without \
                      the names the rail is narrower."
            .into(),
        per_language: false,
    })
}

/// How tall an entry is, with its name or without.
fn entry_height(labels: bool) -> Pixels {
    match labels {
        true => ENTRY_HEIGHT,
        false => ICON_ENTRY_HEIGHT,
    }
}

/// How tall `entries` are, each `entry` tall, with a divider or not.
fn entries_height(entries: usize, divider: bool, entry: Pixels) -> Pixels {
    let divider = match divider {
        true => DIVIDER_HEIGHT + DIVIDER_MARGIN * 2.0,
        false => px(0.0),
    };
    entry * entries as f32 + divider
}

/// Which of `count` panels the rail has room for in `height`, by their place: all of them,
/// or the first ones that fit with More after them. The active one is always there: it takes
/// the place of the last one if it would not be. Those before `built_in` are the IDE's, with
/// a divider after them if there are others. Each entry is `entry` tall.
fn panels_that_fit(
    count: usize,
    built_in: usize,
    active: Option<usize>,
    height: Pixels,
    entry: Pixels,
) -> Vec<usize> {
    let entries_height = |entries, divider| entries_height(entries, divider, entry);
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
    /// The rail follows its setting from now on.
    pub(crate) fn keep_rail_setting(cx: &mut Context<Self>) {
        if let Some(settings) = Settings::global(cx) {
            cx.subscribe(&settings, |_, _, event, cx| {
                if crate::excludes::changes(event, &[LABELS_KEY]) {
                    cx.notify();
                }
            })
            .detach();
        }
    }

    /// Whether the entries of the rail have their names under them.
    fn rail_has_labels(&self, cx: &App) -> bool {
        let project = self.settings_project.as_deref();
        let settings = Settings::global(cx);
        let wanted =
            settings.and_then(|settings| settings.read(cx).get::<bool>(LABELS_KEY, project));
        wanted != Some(false)
    }

    /// How wide the rail is: what comes after it starts there.
    pub(crate) fn rail_width(&self, cx: &App) -> Pixels {
        match self.rail_has_labels(cx) {
            true => xm_theme::sizes(cx).rail_width,
            false => ICON_RAIL_WIDTH,
        }
    }

    /// What the rail of a window this tall has: the IDE's panels on it, those of plugins on
    /// it, and those under More. Each in the order the user gave them, or else as they were
    /// registered.
    pub(crate) fn rail_panels(&self, window_height: Pixels, cx: &App) -> [Vec<SidePanel>; 3] {
        let sizes = xm_theme::sizes(cx);
        let (built_in, of_plugins): (Vec<SidePanel>, Vec<SidePanel>) =
            in_order(self.panels_here(PanelDock::Side, cx), cx)
                .into_iter()
                .partition(is_built_in);
        let (over, under) = BUTTON_MARGINS;
        let around = sizes.title_bar_height + sizes.status_bar_height + TOP_PADDING;
        let room = window_height - around - over - BUTTON_SIZE - under;
        let built_in_count = built_in.len();
        let panels: Vec<SidePanel> = built_in.into_iter().chain(of_plugins).collect();
        let active = self.active_panel.as_ref();
        let active = panels.iter().position(|panel| Some(&panel.id) == active);
        let entry = entry_height(self.rail_has_labels(cx));
        let shown = panels_that_fit(panels.len(), built_in_count, active, room, entry);
        let (mut built_in, mut of_plugins, mut hidden) = (Vec::new(), Vec::new(), Vec::new());
        for (place, panel) in panels.into_iter().enumerate() {
            match (shown.contains(&place), place < built_in_count) {
                (false, _) => hidden.push(panel),
                (true, true) => built_in.push(panel),
                (true, false) => of_plugins.push(panel),
            }
        }
        [built_in, of_plugins, hidden]
    }

    /// The rail of a window this tall.
    pub(crate) fn render_rail(&self, window_height: Pixels, cx: &mut Context<Self>) -> Div {
        let theme = xm_theme::theme(cx);
        let (colors, sizes) = (theme.colors, theme.sizes);
        let other_theme = match theme.appearance {
            Appearance::Dark => Icon::Sun,
            Appearance::Light => Icon::Moon,
        };
        let labels = self.rail_has_labels(cx);
        let width = self.rail_width(cx);
        let entry = entry_height(labels);
        let (over, under) = BUTTON_MARGINS;
        let [built_in, of_plugins, hidden] = self.rail_panels(window_height, cx);
        let shown = built_in.len() + of_plugins.len();
        let mut entries = |panels: Vec<SidePanel>| -> Vec<Stateful<Div>> {
            let entries = panels.into_iter();
            entries
                .map(|panel| self.render_rail_entry(panel, cx))
                .collect()
        };
        let (built_in, of_plugins) = (entries(built_in), entries(of_plugins));
        let has_divider = !built_in.is_empty() && !of_plugins.is_empty();
        let more = (!hidden.is_empty()).then(|| {
            let over = entries_height(shown, has_divider, entry);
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
            .w(width)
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
        let menu_at = point(self.rail_width(cx) + px(4.0), top);
        let picture = PanelIcon::Drawing(Icon::Ellipsis);
        let labels = self.rail_has_labels(cx);
        rail_entry("more", "More".into(), &picture, None, (is_open, labels), cx).on_mouse_down(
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
                    let show = ShowSidePanel { id: id.clone() };
                    ContextMenuItem::new(panel.title.clone(), show).of_panel(
                        id,
                        panel.icon.clone(),
                        from,
                    )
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
    fn render_rail_entry(&self, panel: SidePanel, cx: &mut Context<Self>) -> Stateful<Div> {
        // It looks active only while its panel is actually on screen.
        let is_active = self.is_panel_on_screen(&panel.id);
        let SidePanel {
            id,
            title,
            icon,
            badge,
            ..
        } = panel;
        let badge = self.panel_badge(&id, badge, cx);
        let labels = self.rail_has_labels(cx);
        let dragged = DraggedPanel {
            id: id.clone(),
            title: title.clone(),
            icon: icon.clone(),
        };
        let colors = xm_theme::colors(cx);
        let (target, shown) = (id.clone(), id.clone());
        rail_entry(&id, title, &icon, badge, (is_active, labels), cx)
            // Once the button is let go, and not if the entry was dragged meanwhile.
            .on_click(cx.listener(move |this, _, _window, cx| this.select_panel(&shown, cx)))
            // To another place of its group: see `rail_order.rs`.
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .drag_over::<DraggedPanel>(move |style, _, _, _| {
                style.bg(colors.frame_selection_background)
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedPanel, _, cx| {
                this.move_rail_panel(&dragged.id, &target, cx)
            }))
    }
}

/// An icon, with its badge, over a name; or, without `labels`, the icon alone, which says
/// the name beside the pointer.
fn rail_entry(
    id: &str,
    title: SharedString,
    picture: &PanelIcon,
    badge: Option<usize>,
    (is_active, labels): (bool, bool),
    cx: &App,
) -> Stateful<Div> {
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
        let badge = render_badge(number, &colors)
            .debug_selector(|| count)
            .absolute()
            .top(px(-4.0));
        match labels {
            true => badge.left(px(23.0)),
            // The narrow rail ends close to the icon: however wide, it stays inside.
            false => badge.right(px(-6.0)),
        }
    });
    let picture = render_panel_icon(picture, ICON_SIZE, color, cx);
    let picture = div().debug_selector(|| image).child(picture);
    let name = labels.then(|| {
        div()
            .debug_selector(|| label)
            .max_w_full()
            .px(px(3.0))
            .one_line()
            .font_weight(weight)
            .child(title.clone())
    });
    div()
        .id(SharedString::from(entry.clone()))
        .debug_selector(|| entry)
        .w_full()
        .h(entry_height(labels))
        .when(!labels, |this| {
            this.tooltip(move |_, cx| cx.new(|_| Tooltip(title.clone())).into())
        })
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
        .children(name)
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
        let shown = |active, height| panels_that_fit(7, 4, active, height, ENTRY_HEIGHT);
        let entries_height = |entries, divider| entries_height(entries, divider, ENTRY_HEIGHT);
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
        assert_eq!(panels_that_fit(1, 1, None, px(0.0), ENTRY_HEIGHT), [0]);
        assert!(panels_that_fit(0, 0, None, px(0.0), ENTRY_HEIGHT).is_empty());
        // Lower entries: more of them in the same height.
        let lower = panels_that_fit(7, 4, None, all - px(1.0), ICON_ENTRY_HEIGHT);
        assert_eq!(lower, [0, 1, 2, 3, 4, 5, 6]);
    }
}
