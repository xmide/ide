//! Colours of the user interface.
//!
//! A [`Theme`] gives a colour to every *token* in [`ThemeColors`]. A token names a role in the
//! interface ("status bar background", "muted text"), never a colour ("blue"), so views ask
//! for the role and any theme can answer.
//!
//! The application has one active theme, stored as a GPUI global. Views read it while
//! rendering with [`colors`]; changing it with [`set_theme`] redraws every window.
//!
//! Only the two built-in themes exist for now. Loading and creating user themes comes later.

mod builtin;

use std::sync::Arc;

use gpui::{App, Global, Hsla, SharedString, actions};
use xm_actions::{ActionRegistry, DuplicateActionId};

actions!(theme, [ToggleTheme]);

/// Whether a theme is light or dark overall.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Dark,
    Light,
}

/// One colour per role in the interface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeColors {
    /// Default text.
    pub text: Hsla,
    /// Less important text: placeholders, key binding hints.
    pub text_muted: Hsla,
    /// Lines between regions, such as the dock resize handles at rest.
    pub border: Hsla,
    /// Highlight for the thing being interacted with, such as a resize handle being dragged.
    pub accent: Hsla,

    pub title_bar_background: Hsla,
    pub activity_bar_background: Hsla,
    pub side_dock_background: Hsla,
    pub editor_background: Hsla,
    /// Code in the editor, where syntax highlighting gives it no other colour.
    pub editor_foreground: Hsla,
    pub editor_line_number: Hsla,
    /// The bar showing where typed text goes.
    pub editor_cursor: Hsla,
    /// Behind selected text.
    pub editor_selection: Hsla,
    /// The strip holding the tabs, and the tabs that are not active.
    pub tab_bar_background: Hsla,
    pub tab_active_background: Hsla,
    pub bottom_dock_background: Hsla,
    pub status_bar_background: Hsla,
    pub status_bar_text: Hsla,

    /// Surfaces floating above the window content, such as the command palette.
    pub elevated_background: Hsla,
    pub elevated_border: Hsla,
    /// Text fields.
    pub input_background: Hsla,
    /// The selected row of a list.
    pub list_selection_background: Hsla,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: SharedString,
    pub appearance: Appearance,
    pub colors: ThemeColors,
}

/// The theme in use, as a GPUI global.
struct ActiveTheme(Arc<Theme>);

impl Global for ActiveTheme {}

/// Makes the built-in dark theme active and handles [`ToggleTheme`]. Call once at startup,
/// before any window is opened.
pub fn init(cx: &mut App) {
    cx.set_global(ActiveTheme(Arc::new(Theme::dark())));
    cx.on_action(|_: &ToggleTheme, cx| {
        let next = match theme(cx).appearance {
            Appearance::Dark => Theme::light(),
            Appearance::Light => Theme::dark(),
        };
        set_theme(next, cx);
    });
}

/// Adds the theme actions to the registry, under their stable ids.
pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), DuplicateActionId> {
    registry.register("theme.toggle", "Toggle Light/Dark Theme", ToggleTheme)
}

/// The active theme. Panics if [`init`] was not called.
pub fn theme(cx: &App) -> &Arc<Theme> {
    &cx.global::<ActiveTheme>().0
}

/// The colours of the active theme, copied so they can be used freely while building
/// elements. Panics if [`init`] was not called.
pub fn colors(cx: &App) -> ThemeColors {
    theme(cx).colors
}

/// Changes the active theme and redraws every window with it.
pub fn set_theme(theme: Theme, cx: &mut App) {
    cx.set_global(ActiveTheme(Arc::new(theme)));
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn built_in_themes_are_distinct() {
        let (dark, light) = (Theme::dark(), Theme::light());
        assert_eq!(dark.appearance, Appearance::Dark);
        assert_eq!(light.appearance, Appearance::Light);
        assert_ne!(dark.name, light.name);
        assert_ne!(dark.colors, light.colors);
    }

    #[test]
    fn text_is_readable_on_its_background() {
        // A coarse check that nobody swaps two tokens: dark themes have light text on a
        // dark editor, light themes the opposite. `l` is lightness, from 0 to 1.
        let dark = Theme::dark().colors;
        assert!(dark.text.l > dark.editor_background.l + 0.4);
        let light = Theme::light().colors;
        assert!(light.text.l + 0.4 < light.editor_background.l);
    }

    #[gpui::test]
    fn toggle_action_switches_between_dark_and_light(cx: &mut TestAppContext) {
        cx.update(init);
        cx.update(|cx| assert_eq!(theme(cx).appearance, Appearance::Dark));

        cx.update(|cx| cx.dispatch_action(&ToggleTheme));
        cx.update(|cx| {
            assert_eq!(theme(cx).appearance, Appearance::Light);
            assert_eq!(colors(cx), Theme::light().colors);
        });

        cx.update(|cx| cx.dispatch_action(&ToggleTheme));
        cx.update(|cx| assert_eq!(theme(cx).appearance, Appearance::Dark));
    }
}
