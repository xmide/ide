//! How tabs look, the same in the panes and in the docks (decision-39): titles in a row, the
//! active one in bold with a line under it. What a tab shows besides its title, and what a
//! click does, is added by who draws it.

use gpui::{Div, FontWeight, Hsla, Pixels, div, prelude::*, px};
use xm_theme::ThemeColors;

pub(crate) const EDITOR_TABS_HEIGHT: Pixels = px(42.0);
pub(crate) const DOCK_TABS_HEIGHT: Pixels = px(36.0);

const UNDERLINE: Pixels = px(2.0);

/// Which tab of a strip this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabState {
    Active,
    /// The active tab of a pane that is not the one in use: its line is not in the accent
    /// colour, which says where a file would open.
    ActiveElsewhere,
    Inactive,
}

/// The strip the tabs are in. Tabs that do not fit are cut off.
pub(crate) fn tab_strip(height: Pixels, colors: &ThemeColors) -> Div {
    div()
        .h(height)
        .flex_none()
        .flex()
        .items_center()
        .overflow_hidden()
        .px(px(14.0))
        .border_b_1()
        .border_color(colors.border)
}

/// A tab, for its title and what goes beside it. Tests find it as `selector`, and its line
/// as `<selector>-underline`.
pub(crate) fn tab(selector: String, state: TabState, colors: &ThemeColors) -> Div {
    let line: Option<Hsla> = match state {
        TabState::Active => Some(colors.accent),
        TabState::ActiveElsewhere => Some(colors.text_muted),
        TabState::Inactive => None,
    };
    let underline = line.map(|color| {
        let selector = format!("{selector}-underline");
        div()
            .debug_selector(|| selector)
            .absolute()
            .bottom_0()
            .left_0()
            .w_full()
            .h(UNDERLINE)
            .bg(color)
    });
    div()
        .debug_selector(|| selector)
        .relative()
        .h_full()
        .flex_none()
        .px(px(4.0))
        // The title is in the middle of what the line leaves.
        .pb(UNDERLINE)
        .flex()
        .items_center()
        .gap(px(7.0))
        .whitespace_nowrap()
        .cursor_pointer()
        .map(|tab| match state {
            TabState::Inactive => tab
                .text_color(colors.text_muted)
                .hover(|style| style.text_color(colors.text)),
            _ => tab.font_weight(FontWeight::SEMIBOLD),
        })
        .children(underline)
}
