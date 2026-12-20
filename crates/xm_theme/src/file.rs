//! A theme written as TOML. It says whether it is dark or light, and gives colours by the
//! names of the tokens of [`ThemeColors`]; those it does not give are the ones of the
//! built-in theme of its appearance:
//!
//! ```toml
//! appearance = "dark"
//!
//! [colors]
//! accent = "#88c0d0"
//! # With how much of it is seen over what is behind.
//! input_background = "#0000003d"
//!
//! [syntax]
//! keyword = "#81a1c1"
//! ```

use gpui::{Hsla, Rgba, SharedString};

use crate::{Appearance, SyntaxColors, Theme, ThemeColors};

/// The colours of a struct by the names of its fields. One that is missing here does not
/// compile.
macro_rules! by_name {
    ($type:ident, $of:expr, [$($field:ident),* $(,)?] $(, $other:ident)*) => {{
        let $type { $($field,)* $($other: _,)* } = $of;
        vec![$((stringify!($field).trim_end_matches('_'), $field)),*]
    }};
}

impl ThemeColors {
    /// Every token with one colour, but for those of the syntax.
    fn by_name(&mut self) -> Vec<(&'static str, &mut Hsla)> {
        by_name!(
            ThemeColors,
            self,
            [
                text,
                text_muted,
                border,
                accent,
                frame_start,
                frame_end,
                frame_text,
                frame_text_muted,
                frame_selection_background,
                frame_button_background,
                surface_border,
                side_dock_background,
                editor_background,
                editor_foreground,
                editor_line_number,
                editor_cursor,
                editor_selection,
                tab_bar_background,
                bottom_dock_background,
                elevated_background,
                elevated_border,
                elevated_shadow,
                input_background,
                list_selection_background,
                button_background,
                button_foreground,
                notification_info,
                notification_warning,
                notification_error,
                breakpoint,
                breakpoint_disabled,
                debug_stopped_line,
                debug_chosen_frame_line,
                test_passed,
                test_failed,
            ],
            terminal_ansi,
            syntax
        )
    }
}

impl SyntaxColors {
    fn by_name(&mut self) -> Vec<(&'static str, &mut Hsla)> {
        by_name!(
            SyntaxColors,
            self,
            [
                comment,
                keyword,
                string,
                number,
                constant,
                type_,
                function,
                variable,
                property,
                operator,
                punctuation,
                attribute,
            ]
        )
    }
}

/// The tokens of `[colors]` in the file [`Theme::to_toml`] writes, in groups, each with what it
/// is for. A token that is in none goes last, under "Others".
const GROUPS: &[(&str, &[&str])] = &[
    (
        "Text, lines, and what stands out",
        &["text", "text_muted", "border", "accent"],
    ),
    (
        "The frame, a gradient from the top left to the bottom right, and what is on it",
        &[
            "frame_start",
            "frame_end",
            "frame_text",
            "frame_text_muted",
            "frame_selection_background",
            "frame_button_background",
            "surface_border",
        ],
    ),
    (
        "The docks and the editor. The side dock's lets the frame through",
        &[
            "side_dock_background",
            "editor_background",
            "editor_foreground",
            "editor_line_number",
            "editor_cursor",
            "editor_selection",
            "tab_bar_background",
            "bottom_dock_background",
        ],
    ),
    (
        "What floats over the window, fields, lists and buttons",
        &[
            "elevated_background",
            "elevated_border",
            "elevated_shadow",
            "input_background",
            "list_selection_background",
            "button_background",
            "button_foreground",
        ],
    ),
    (
        "Messages, by how serious they are",
        &[
            "notification_info",
            "notification_warning",
            "notification_error",
        ],
    ),
    (
        "Debugging and tests",
        &[
            "breakpoint",
            "breakpoint_disabled",
            "debug_stopped_line",
            "debug_chosen_frame_line",
            "test_passed",
            "test_failed",
        ],
    ),
];

/// A colour as a file writes it: `#rrggbb`, or `#rrggbbaa` if it lets what is behind through.
fn hex(color: Hsla) -> String {
    let Rgba { r, g, b, a } = color.to_rgb();
    let byte = |part: f32| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
    let rgb = format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b));
    match byte(a) {
        255 => rgb,
        alpha => format!("{rgb}{alpha:02x}"),
    }
}

impl Theme {
    /// The theme as a file to change by hand: every colour, in groups, with comments. The name
    /// is the one of the file; the comment at the top says which theme it was made from.
    /// [`Self::from_toml`] reads it back as the same theme.
    pub fn to_toml(&self) -> String {
        let appearance = match self.appearance {
            Appearance::Dark => "dark",
            Appearance::Light => "light",
        };
        let mut text = format!(
            "# A colour theme of xmide, called as this file, made from \"{}\". Colours are\n\
             # \"#rrggbb\", or \"#rrggbbaa\" with how much of it is seen over what is behind.\n\
             # What is taken out is as in the built-in {appearance} theme.\n\n\
             appearance = \"{appearance}\"\n\n[colors]\n",
            self.name
        );
        let mut colors = self.colors;
        let mut left: Vec<_> = colors.by_name().into_iter().map(|(n, c)| (n, *c)).collect();
        let write = |text: &mut String, left: &mut Vec<_>, comment: &str, names: &[&str]| {
            text.push_str(&format!("\n# {comment}.\n"));
            for name in names {
                if let Some(at) = left.iter().position(|(it, _)| it == name) {
                    let (name, color) = left.remove(at);
                    text.push_str(&format!("{name} = \"{}\"\n", hex(color)));
                }
            }
        };
        for (comment, names) in GROUPS {
            write(&mut text, &mut left, comment, names);
        }
        let others: Vec<_> = left.iter().map(|(name, _)| *name).collect();
        if !others.is_empty() {
            write(&mut text, &mut left, "Others", &others);
        }
        text.push_str(
            "\n# The 16 colours programs in a terminal name: black, red, green, yellow, blue,\n\
             # magenta, cyan and white, then their bright forms in the same order.\n\
             terminal_ansi = [\n",
        );
        for row in self.colors.terminal_ansi.chunks(4) {
            let row: Vec<_> = row.iter().map(|it| format!("\"{}\"", hex(*it))).collect();
            text.push_str(&format!("    {},\n", row.join(", ")));
        }
        text.push_str("]\n\n# Code in the editor, by what it is.\n[syntax]\n");
        let mut syntax = self.colors.syntax;
        for (name, color) in syntax.by_name() {
            text.push_str(&format!("{name} = \"{}\"\n", hex(*color)));
        }
        text
    }

    /// The theme `text` describes, called `name`, and what is wrong in it: as if it were not
    /// written.
    ///
    /// # Errors
    /// Why it is no theme, for the user.
    pub fn from_toml(
        name: impl Into<SharedString>,
        text: &str,
    ) -> Result<(Self, Vec<String>), String> {
        let file: toml::Table = toml::from_str(text).map_err(|error: toml::de::Error| {
            let before = error.span().and_then(|span| text.get(..span.start));
            let line = before.map_or(1, |before| before.matches('\n').count() + 1);
            format!("line {line}: {}", error.message())
        })?;
        let mut theme = match file.get("appearance").and_then(toml::Value::as_str) {
            Some("dark") => Self::dark(),
            Some("light") => Self::light(),
            _ => return Err("'appearance' must be \"dark\" or \"light\"".into()),
        };
        theme.name = name.into();

        let mut problems = Vec::new();
        for (key, value) in &file {
            match (key.as_str(), value) {
                ("appearance", _) => {}
                ("colors", toml::Value::Table(group)) => {
                    let mut group = group.clone();
                    if let Some(ansi) = group.remove("terminal_ansi") {
                        match sixteen(&ansi) {
                            Some(ansi) => theme.colors.terminal_ansi = ansi,
                            None => problems.push(
                                "'colors.terminal_ansi' is ignored: expected a list of 16 colours"
                                    .into(),
                            ),
                        }
                    }
                    take(key, &group, theme.colors.by_name(), &mut problems);
                }
                ("syntax", toml::Value::Table(group)) => {
                    take(key, group, theme.colors.syntax.by_name(), &mut problems);
                }
                _ => problems.push(format!("'{key}' is ignored: a theme has no such thing")),
            }
        }
        Ok((theme, problems))
    }
}

/// Puts the colours of the group `name` of a file in their places.
fn take(
    name: &str,
    group: &toml::Table,
    mut places: Vec<(&'static str, &mut Hsla)>,
    problems: &mut Vec<String>,
) {
    for (key, value) in group {
        let place = places.iter_mut().find(|(place, _)| place == key);
        let reason = match (place, color(value)) {
            (Some((_, place)), Some(color)) => {
                **place = color;
                continue;
            }
            (None, _) => "a theme has no such colour".into(),
            (_, None) => {
                format!("expected a colour as \"#rrggbb\" or \"#rrggbbaa\", found {value}")
            }
        };
        problems.push(format!("'{name}.{key}' is ignored: {reason}"));
    }
}

fn color(value: &toml::Value) -> Option<Hsla> {
    let text = value.as_str()?;
    let digits = text.strip_prefix('#')?;
    // Others GPUI cuts where it may be inside a character.
    let is_hex = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
    is_hex.then(|| Rgba::try_from(text).ok().map(Into::into))?
}

fn sixteen(value: &toml::Value) -> Option<[Hsla; 16]> {
    let colors: Option<Vec<Hsla>> = value.as_array()?.iter().map(color).collect();
    colors?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use gpui::{rgb, rgba};

    use super::*;

    #[test]
    fn a_theme_gives_colours_over_the_built_in_one_of_its_appearance() {
        let ansi: Vec<_> = (0..16).map(|it| format!("\"#0000{it:02x}\"")).collect();
        let text = format!(
            "appearance = 'light'\n[colors]\naccent = '#88c0d0'\ninput_background = '#0000003d'\n\
             terminal_ansi = [{}]\n[syntax]\ntype = '#123456'\n",
            ansi.join(", ")
        );
        let (theme, problems) = Theme::from_toml("Ocean", &text).unwrap();
        assert_eq!(problems, Vec::<String>::new());
        let mut expected = Theme::light();
        expected.name = "Ocean".into();
        expected.colors.accent = rgb(0x88c0d0).into();
        expected.colors.input_background = rgba(0x0000003d).into();
        expected.colors.terminal_ansi = std::array::from_fn(|it| rgb(it as u32).into());
        expected.colors.syntax.type_ = rgb(0x123456).into();
        assert_eq!(theme, expected);
    }

    #[test]
    fn a_theme_is_written_whole_in_groups_and_read_back_the_same() {
        for mut theme in [Theme::dark(), Theme::light()] {
            let text = theme.to_toml();
            assert!(
                !text.contains("# Others"),
                "every token is in a group:\n{text}"
            );
            assert!(text.contains("# Messages, by how serious they are.\nnotification_info = "));
            let (read, problems) = Theme::from_toml(theme.name.clone(), &text).unwrap();
            assert_eq!(problems, Vec::<String>::new());
            // As colours of eight bits, which is what a file has.
            assert_eq!(read.to_toml(), text);
            let (mut colors, mut read) = (theme.colors, read.colors);
            let named = colors.by_name().into_iter().zip(read.by_name());
            for ((name, color), (_, back)) in named {
                assert_eq!(hex(*color), hex(*back), "{name}");
            }
            theme.colors.accent = rgba(0x11223380).into();
            assert!(theme.to_toml().contains("accent = \"#11223380\"\n"));
        }
    }

    #[test]
    fn what_is_wrong_is_told_and_the_rest_counts() {
        let text = "appearance = 'dark'\nsize = 3\n[colors]\naccent = 'pink'\nborder = '#é12'\n\
                    text = 7\ncolour = '#ffffff'\nterminal_ansi = ['#000000']\n\
                    editor_cursor = '#00ff00'\n[syntax]\nkeywords = '#ffffff'\n";
        let (theme, mut problems) = Theme::from_toml("", text).unwrap();
        let mut expected = Theme::dark();
        expected.name = "".into();
        expected.colors.editor_cursor = rgb(0x00ff00).into();
        assert_eq!(theme, expected);
        problems.sort();
        let wrong = [
            "'colors.accent' is ignored: expected a colour",
            "'colors.border' is ignored: expected a colour",
            "'colors.colour' is ignored: a theme has no such colour",
            "'colors.terminal_ansi' is ignored: expected a list of 16",
            "'colors.text' is ignored: expected a colour",
            "'size' is ignored",
            "'syntax.keywords' is ignored: a theme has no such colour",
        ];
        assert_eq!(problems.len(), wrong.len(), "{problems:#?}");
        for (problem, start) in problems.iter().zip(wrong) {
            assert!(problem.starts_with(start), "{problem}");
        }

        let error = |text| Theme::from_toml("", text).unwrap_err();
        assert!(error("[colors]").contains("'appearance' must be"));
        assert!(error("appearance = 'dark'\n[colors").starts_with("line 2: "));
    }
}
