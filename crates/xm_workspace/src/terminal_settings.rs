//! The settings of the terminal: its font, which is the editor's where they say nothing.

use gpui::{App, Pixels, SharedString, WindowId, px};
use xm_editor::EditorOptions;
use xm_editor::settings::{LINE_HEIGHT_KEY, line_height, window_project};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};

const FONT_FAMILY_KEY: &str = "terminal.font_family";
const FONT_SIZE_KEY: &str = "terminal.font_size";
const TERMINAL_LINE_HEIGHT_KEY: &str = "terminal.line_height";

/// The smallest letters, as in the editor.
const LEAST_FONT_SIZE: f32 = 6.0;

/// Adds the terminal's settings to the registry.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_terminal_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    let number = |max| Kind::Number { min: 0.0, max };
    let settings = [
        (
            FONT_FAMILY_KEY,
            Kind::Text,
            Value::Text(String::new()),
            "The font of the terminal. It must be monospace. Empty, it is the editor's.",
        ),
        (
            FONT_SIZE_KEY,
            number(72.0),
            Value::Number(0.0),
            "The size of the text of the terminal, in pixels, and no less than 6. With 0 it is \
             the editor's.",
        ),
        (
            TERMINAL_LINE_HEIGHT_KEY,
            number(200.0),
            Value::Number(0.0),
            "The height of a line of the terminal, in pixels, and no less than the size of its \
             font. With 0 it is as the editor's setting says.",
        ),
    ];
    for (key, kind, default, description) in settings {
        registry.register(Setting {
            key: key.into(),
            kind,
            default,
            description: description.into(),
            per_language: false,
        })?;
    }
    Ok(())
}

/// What the terminals of a window are drawn with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TerminalFont {
    pub family: SharedString,
    pub size: Pixels,
    pub line_height: Pixels,
}

impl TerminalFont {
    pub fn of_window(window: WindowId, cx: &App) -> Self {
        let editor = EditorOptions::of_window(window, None, cx);
        let mut font = Self {
            family: editor.font_family,
            size: editor.font_size,
            line_height: editor.line_height,
        };
        let Some(settings) = Settings::global(cx) else {
            return font;
        };
        let (settings, project) = (settings.read(cx), window_project(window, cx));
        let number = |key| {
            let set = settings.get::<f64>(key, project.as_deref());
            set.map(|set| set as f32).filter(|set| *set > 0.0)
        };
        let family = settings.get::<String>(FONT_FAMILY_KEY, project.as_deref());
        if let Some(family) = family.filter(|family| !family.trim().is_empty()) {
            font.family = family.into();
        }
        if let Some(size) = number(FONT_SIZE_KEY) {
            font.size = px(size.max(LEAST_FONT_SIZE));
        }
        // A height the editor has in proportion to its letters is so to these.
        let height = number(TERMINAL_LINE_HEIGHT_KEY).or_else(|| number(LINE_HEIGHT_KEY));
        font.line_height = line_height(font.size, height.unwrap_or(0.0));
        font
    }
}
