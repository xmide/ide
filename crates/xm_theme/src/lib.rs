//! Colours and sizes of the user interface.
//!
//! A [`Theme`] gives a colour to every *token* in [`ThemeColors`]. A token names a role in the
//! interface ("status bar background", "muted text"), never a colour ("blue"), so views ask
//! for the role and any theme can answer.
//!
//! The application has one active theme, stored as a GPUI global. Views read it while
//! rendering with [`colors`]; changing it with [`set_theme`] redraws every window. What is kept
//! to be drawn later holds a [`Color`] instead, which names the role.
//!
//! The sizes that several parts of the window share are the theme's too ([`ThemeSizes`], read
//! with [`sizes`]).
//!
//! Two themes are built in. Others are read from TOML, with [`Theme::from_toml`].

mod builtin;
mod color;
mod controls;
mod file;
mod one_line;
mod popup;

use std::sync::Arc;

use gpui::{App, Global, Hsla, Pixels, SharedString, actions};
use xm_actions::{ActionRegistry, DuplicateActionId};
use xm_text::SyntaxKind;

pub use color::Color;
pub use controls::{CONTROL_RADIUS, button, field};
pub use one_line::OneLine;
pub use popup::{POPUP_BORDER, POPUP_PADDING, popup, popup_row, tooltip};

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

    /// The frame around the docks and the editor area: a gradient from the one, at the top
    /// left of the window, to the other.
    pub frame_start: Hsla,
    pub frame_end: Hsla,
    /// Text on the frame (title bar, rail, status bar), and less important text there.
    pub frame_text: Hsla,
    pub frame_text_muted: Hsla,
    /// Behind what is chosen on the frame, and behind a round button there.
    pub frame_selection_background: Hsla,
    pub frame_button_background: Hsla,
    /// The line around the surface that docks and editor area make on the frame.
    pub surface_border: Hsla,

    /// The side dock's. It lets the frame through: to be drawn over it.
    pub side_dock_background: Hsla,
    pub editor_background: Hsla,
    /// Code in the editor, where syntax highlighting gives it no other colour.
    pub editor_foreground: Hsla,
    pub editor_line_number: Hsla,
    /// The bar showing where typed text goes.
    pub editor_cursor: Hsla,
    /// Behind selected text.
    pub editor_selection: Hsla,
    /// The strip holding the tabs of a pane.
    pub tab_bar_background: Hsla,
    /// The bottom dock's, and the secondary side dock's.
    pub bottom_dock_background: Hsla,

    /// Surfaces floating above the window content, such as the command palette.
    pub elevated_background: Hsla,
    pub elevated_border: Hsla,
    /// The shadow around them.
    pub elevated_shadow: Hsla,
    /// Text fields, over any of the backgrounds.
    pub input_background: Hsla,
    /// The selected row of a list, over the background of the list.
    pub list_selection_background: Hsla,
    /// Push buttons.
    pub button_background: Hsla,
    pub button_foreground: Hsla,
    /// The stripe that marks how serious a notification is.
    pub notification_info: Hsla,
    pub notification_warning: Hsla,
    pub notification_error: Hsla,
    /// A breakpoint in the editor's gutter, and one that is not enabled.
    pub breakpoint: Hsla,
    pub breakpoint_disabled: Hsla,
    /// The mark of the line the program being debugged is stopped on.
    pub debug_stopped_line: Hsla,
    /// The mark of the line of the frame chosen in the call stack.
    pub debug_chosen_frame_line: Hsla,
    /// Behind the whole of each of those lines, over the background of the editor.
    pub debug_stopped_line_background: Hsla,
    pub debug_chosen_frame_line_background: Hsla,
    /// The mark of a test that passed, and of one that failed.
    pub test_passed: Hsla,
    pub test_failed: Hsla,
    /// Beside the lines of a file that are not as in its last version: those that were added,
    /// those that were changed, and where some were removed.
    pub added_lines: Hsla,
    pub changed_lines: Hsla,
    pub removed_lines: Hsla,
    /// The 16 colours programs in a terminal name: black, red, green, yellow, blue, magenta,
    /// cyan and white, then their bright forms in the same order.
    pub terminal_ansi: [Hsla; 16],

    /// Code in the editor, by what it is.
    pub syntax: SyntaxColors,
    /// Code in the editor, by what only a language server tells it is.
    pub semantic: SemanticColors,
}

/// The sizes that more than one part of the window needs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeSizes {
    /// Of the surface that docks and editor area make, and of what floats over the window.
    pub corner_radius: Pixels,
    /// Of the frame, at the right of that surface.
    pub surface_margin: Pixels,
    pub title_bar_height: Pixels,
    pub rail_width: Pixels,
    pub status_bar_height: Pixels,
    /// A row of a list, a tree or a table.
    pub row_height: Pixels,
}

/// One colour per [`SyntaxKind`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyntaxColors {
    pub comment: Hsla,
    pub keyword: Hsla,
    pub string: Hsla,
    pub number: Hsla,
    pub constant: Hsla,
    pub type_: Hsla,
    pub function: Hsla,
    pub variable: Hsla,
    pub property: Hsla,
    pub operator: Hsla,
    pub punctuation: Hsla,
    pub attribute: Hsla,
}

impl SyntaxColors {
    pub fn color(&self, kind: SyntaxKind) -> Hsla {
        match kind {
            SyntaxKind::Comment => self.comment,
            SyntaxKind::Keyword => self.keyword,
            SyntaxKind::String => self.string,
            SyntaxKind::Number => self.number,
            SyntaxKind::Constant => self.constant,
            SyntaxKind::Type => self.type_,
            SyntaxKind::Function => self.function,
            SyntaxKind::Variable => self.variable,
            SyntaxKind::Property => self.property,
            SyntaxKind::Operator => self.operator,
            SyntaxKind::Punctuation => self.punctuation,
            SyntaxKind::Attribute => self.attribute,
        }
    }
}

/// What a language server tells a word of code is, that its syntax alone does not: each
/// may have a colour of its own in a theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemanticKind {
    /// A variable that is a parameter of the function it is in.
    Parameter,
    /// A module, a package, a namespace.
    Namespace,
    /// Something that is written like a function, and expanded where it is used.
    Macro,
    /// A type that is a parameter of a generic one.
    TypeParameter,
    /// A variable that cannot be given another value.
    ReadonlyVariable,
}

impl SemanticKind {
    pub const ALL: [SemanticKind; 5] = [
        Self::Parameter,
        Self::Namespace,
        Self::Macro,
        Self::TypeParameter,
        Self::ReadonlyVariable,
    ];

    /// What it is for the syntax: the colour it has in a theme that gives it none.
    #[must_use]
    pub fn syntax(self) -> SyntaxKind {
        match self {
            Self::Parameter | Self::ReadonlyVariable => SyntaxKind::Variable,
            Self::Namespace | Self::TypeParameter => SyntaxKind::Type,
            Self::Macro => SyntaxKind::Function,
        }
    }
}

/// One colour per [`SemanticKind`], for a theme that gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SemanticColors {
    pub parameter: Option<Hsla>,
    pub namespace: Option<Hsla>,
    pub macro_: Option<Hsla>,
    pub type_parameter: Option<Hsla>,
    pub readonly_variable: Option<Hsla>,
}

impl SemanticColors {
    pub fn color(&self, kind: SemanticKind) -> Option<Hsla> {
        match kind {
            SemanticKind::Parameter => self.parameter,
            SemanticKind::Namespace => self.namespace,
            SemanticKind::Macro => self.macro_,
            SemanticKind::TypeParameter => self.type_parameter,
            SemanticKind::ReadonlyVariable => self.readonly_variable,
        }
    }
}

impl ThemeColors {
    /// The colour of code that is of `kind`: the one the theme gives it, or the one of what
    /// it is for the syntax.
    #[must_use]
    pub fn semantic_color(&self, kind: SemanticKind) -> Hsla {
        let given = self.semantic.color(kind);
        given.unwrap_or_else(|| self.syntax.color(kind.syntax()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: SharedString,
    pub appearance: Appearance,
    pub colors: ThemeColors,
    pub sizes: ThemeSizes,
}

/// The theme in use, as a GPUI global: what has to know when it changes observes it.
pub struct ActiveTheme(Arc<Theme>);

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

/// The sizes of the active theme. Panics if [`init`] was not called.
pub fn sizes(cx: &App) -> ThemeSizes {
    theme(cx).sizes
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

    /// How far apart two colours are in luminance, as WCAG counts it: from 1 to 21.
    fn contrast(one: Hsla, other: Hsla) -> f32 {
        let luminance = |color: Hsla| {
            let color = color.to_rgb();
            let linear = |part: f32| match part <= 0.04045 {
                true => part / 12.92,
                false => ((part + 0.055) / 1.055).powf(2.4),
            };
            0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
        };
        let (one, other) = (luminance(one) + 0.05, luminance(other) + 0.05);
        one.max(other) / one.min(other)
    }

    #[test]
    fn text_is_readable_on_its_background() {
        assert!((contrast(gpui::black(), gpui::white()) - 21.0).abs() < 0.01);
        for theme in [Theme::dark(), Theme::light()] {
            let colors = theme.colors;
            let frame = [colors.frame_start, colors.frame_end];
            // What lets its background through is seen over it.
            let side = frame.map(|frame| frame.blend(colors.side_dock_background));
            let lists = [
                side[0],
                side[1],
                colors.bottom_dock_background,
                colors.elevated_background,
            ];
            let over = |color: Hsla| lists.map(|list| list.blend(color));
            let (selected, inputs) = (
                over(colors.list_selection_background),
                over(colors.input_background),
            );
            let (text, muted) = (colors.text, colors.text_muted);
            let editor = colors.editor_background;
            let mut pairs = vec![
                ("button", colors.button_foreground, colors.button_background),
                ("tick", colors.button_foreground, colors.accent),
                ("code", colors.editor_foreground, editor),
                (
                    "selected code",
                    colors.editor_foreground,
                    colors.editor_selection,
                ),
                ("line number", colors.editor_line_number, editor),
                ("tab", text, colors.tab_bar_background),
                ("other tab", muted, colors.tab_bar_background),
            ];
            // Code where the program is stopped, whatever it is. Comments, muted as they are,
            // are allowed less.
            for behind in [
                colors.debug_stopped_line_background,
                colors.debug_chosen_frame_line_background,
            ] {
                let back = editor.blend(behind);
                let (mut syntax, mut semantic) = (colors.syntax, colors.semantic);
                let kinds = syntax.by_name().into_iter().map(|(name, it)| (name, *it));
                let told = semantic.by_name().into_iter();
                let told = told.filter_map(|(name, it)| Some((name, (*it)?)));
                pairs.extend([
                    ("code", colors.editor_foreground, back),
                    ("a hint", muted, back),
                ]);
                for (name, color) in kinds.chain(told) {
                    match name {
                        "comment" => assert!(contrast(color, back) > 3.5, "{}", theme.name),
                        _ => pairs.push((name, color, back)),
                    }
                }
            }
            for back in lists.into_iter().chain(selected).chain(inputs) {
                pairs.extend([("text", text, back), ("muted text", muted, back)]);
            }
            for back in frame {
                pairs.push(("frame text", colors.frame_text, back));
                let chosen = back.blend(colors.frame_selection_background);
                pairs.push(("chosen on the frame", colors.frame_text, chosen));
                let button = back.blend(colors.frame_button_background);
                pairs.push(("button on the frame", colors.frame_text, button));
                pairs.push(("muted frame text", colors.frame_text_muted, back));
            }
            for back in lists {
                pairs.extend([
                    ("accent", colors.accent, back),
                    ("info", colors.notification_info, back),
                    ("warning", colors.notification_warning, back),
                    ("error", colors.notification_error, back),
                    ("passed", colors.test_passed, back),
                    ("failed", colors.test_failed, back),
                    ("name of a variable", colors.syntax.attribute, back),
                    ("text of a variable", colors.syntax.string, back),
                    ("number of a variable", colors.syntax.number, back),
                    ("word of a variable", colors.syntax.keyword, back),
                ]);
            }
            for kind in SyntaxKind::ALL {
                pairs.push(("syntax", colors.syntax.color(kind), editor));
            }
            for kind in SemanticKind::ALL {
                let given = colors.semantic.color(kind);
                let given = given.unwrap_or_else(|| panic!("{} gives {kind:?}", theme.name));
                // A colour of its own, or it would not be worth giving.
                assert_ne!(given, colors.syntax.color(kind.syntax()), "{kind:?}");
                pairs.push(("semantic", given, editor));
            }
            let poor = |(what, text, back): &(&str, Hsla, Hsla)| {
                let contrast = contrast(*text, *back);
                (contrast < 4.5).then(|| format!("{what} on {:?}: {contrast:.2}", back.to_rgb()))
            };
            let poor: Vec<_> = pairs.iter().filter_map(poor).collect();
            assert!(poor.is_empty(), "{}: {poor:#?}", theme.name);
        }
    }

    #[test]
    fn the_main_kinds_of_code_stand_out_in_both_themes() {
        for colors in [Theme::dark().colors, Theme::light().colors] {
            let syntax = colors.syntax;
            let main = [
                syntax.comment,
                syntax.keyword,
                syntax.string,
                syntax.number,
                syntax.type_,
                syntax.function,
            ];
            for (index, color) in main.iter().enumerate() {
                assert_ne!(*color, colors.editor_foreground);
                assert!(!main[..index].contains(color), "two kinds share a colour");
            }
            // Every kind has a colour that can be told from the background.
            for kind in SyntaxKind::ALL {
                assert_ne!(syntax.color(kind), colors.editor_background);
            }
        }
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
