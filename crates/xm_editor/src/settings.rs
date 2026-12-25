//! Editor settings: what they are, their defaults, and their values in a window.
//!
//! The settings are registered with [`register_settings`]. An editor has the [`EditorOptions`]
//! of the project its window shows ([`set_window_project`]) and follows every change of them.
//! The constants are the defaults, and what is drawn at a fixed size is drawn with: text
//! fields, popups.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Duration;

use gpui::{App, Context, Global, Pixels, SharedString, Subscription, Window, WindowId, px};
use xm_settings::{
    FromValue, Kind, RegisterError, Setting, Settings, SettingsRegistry, Value as Set, language_key,
};
use xm_text::Indentation;

/// Font the code is drawn in. Must be monospace: the editor relies on every character having
/// the same width.
pub const FONT_FAMILY: &str = crate::platform::DEFAULT_MONOSPACE_FONT;

pub const FONT_SIZE: Pixels = px(13.0);

/// Height of one line of code. Fixed in pixels so the gutter and the text stay aligned.
pub const LINE_HEIGHT: Pixels = px(20.0);

/// How long the cursor stays visible, then hidden, while it blinks. Also how long it stays
/// solid after the last cursor movement before blinking starts again.
pub const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(500);

/// Number of columns between tab stops.
pub const TAB_SIZE: usize = 4;

/// The indentation of a text that does not tell its own.
pub const INDENTATION: Indentation = Indentation::Tab;

const FONT_FAMILY_KEY: &str = "editor.font_family";
const FONT_SIZE_KEY: &str = "editor.font_size";
/// Also for what is drawn with the font of the code but not in an editor.
pub const LINE_HEIGHT_KEY: &str = "editor.line_height";
const TAB_SIZE_KEY: &str = "editor.tab_size";
const INSERT_SPACES_KEY: &str = "editor.insert_spaces";
const AUTO_CLOSE_KEY: &str = "editor.auto_close";
const WORD_WRAP_KEY: &str = "editor.word_wrap";
const STICKY_SCROLL_KEY: &str = "editor.sticky_scroll";
const MINIMAP_KEY: &str = "editor.minimap";
const OCCURRENCES_HIGHLIGHT_KEY: &str = "editor.occurrences_highlight";
const INLAY_HINTS_KEY: &str = "editor.inlay_hints";
const SEMANTIC_HIGHLIGHTING_KEY: &str = "editor.semantic_highlighting";
const CODE_LENS_KEY: &str = "editor.code_lens";
/// Read by what saves the file: the editor only says that there is such a setting.
pub const FORMAT_ON_SAVE_KEY: &str = "editor.format_on_save";
const CURSOR_BLINK_KEY: &str = "editor.cursor_blink";
const CURSOR_BLINK_INTERVAL_KEY: &str = "editor.cursor_blink_interval";

/// Adds the editor's settings to the registry.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    let number = |min, max| Kind::Number { min, max };
    let integer = |min, max| Kind::Integer { min, max };
    let blink_interval = CURSOR_BLINK_INTERVAL.as_millis() as i64;
    let settings = [
        (
            FONT_FAMILY_KEY,
            Kind::Text,
            Set::Text(FONT_FAMILY.into()),
            "The font of the code. It must be monospace.",
        ),
        (
            FONT_SIZE_KEY,
            number(6.0, 72.0),
            Set::Number(f32::from(FONT_SIZE).into()),
            "The size of the code, in pixels.",
        ),
        (
            LINE_HEIGHT_KEY,
            number(0.0, 200.0),
            Set::Number(0.0),
            "The height of a line of code, in pixels, and no less than the size of the font. \
             With 0 it follows the size of the font.",
        ),
        (
            TAB_SIZE_KEY,
            integer(1, 16),
            Set::Integer(TAB_SIZE as i64),
            "How many columns there are between tab stops, and how many spaces a level of \
             indentation is where spaces are inserted.",
        ),
        (
            INSERT_SPACES_KEY,
            Kind::Bool,
            Set::Bool(INDENTATION != Indentation::Tab),
            "Whether the tab key inserts spaces or a tab character. A file that is indented \
             already goes on as it is, unless this is set for its language.",
        ),
        (
            AUTO_CLOSE_KEY,
            Kind::Bool,
            Set::Bool(true),
            "Whether an opening bracket or quote brings its closing one, or goes around what is \
             selected, and backspace takes both of an empty pair.",
        ),
        (
            WORD_WRAP_KEY,
            Kind::Bool,
            Set::Bool(false),
            "Whether a line too long for the editor goes on in the rows below it, or is \
             scrolled to. Toggle Word Wrap changes it for one editor.",
        ),
        (
            STICKY_SCROLL_KEY,
            Kind::Bool,
            Set::Bool(true),
            "Whether the lines that open the blocks around the text in sight stay at the top \
             of the editor while it is scrolled. Toggle Sticky Scroll changes it for one editor.",
        ),
        (
            MINIMAP_KEY,
            Kind::Bool,
            Set::Bool(true),
            "Whether the text is also drawn small at the right of the editor, to see the \
             whole file and scroll through it. Toggle Minimap changes it for one editor.",
        ),
        (
            OCCURRENCES_HIGHLIGHT_KEY,
            Kind::Bool,
            Set::Bool(true),
            "Whether the other uses in the file of the symbol the cursor is on are marked, \
             where a language server finds them.",
        ),
        (
            INLAY_HINTS_KEY,
            Kind::Bool,
            Set::Bool(true),
            "Whether what a language server would add to the lines is shown in them, such as \
             the types of variables and the names of the parameters of calls.",
        ),
        (
            SEMANTIC_HIGHLIGHTING_KEY,
            Kind::Bool,
            Set::Bool(true),
            "Whether what a language server knows of each word, such as that a name is a \
             type or a function, colours it over the colours of the syntax.",
        ),
        (
            CODE_LENS_KEY,
            Kind::Bool,
            Set::Bool(true),
            "Whether what a language server says above lines is shown there, such as how \
             many times a function is used: a click on it runs what it offers.",
        ),
        (
            FORMAT_ON_SAVE_KEY,
            Kind::Bool,
            Set::Bool(false),
            "Whether a file is formatted by its language server before it is saved. A server \
             that does not answer in a moment does not keep the file from being saved.",
        ),
        (
            CURSOR_BLINK_KEY,
            Kind::Bool,
            Set::Bool(true),
            "Whether the cursor blinks.",
        ),
        (
            CURSOR_BLINK_INTERVAL_KEY,
            integer(100, 5000),
            Set::Integer(blink_interval),
            "How long the cursor is shown, and then hidden, while it blinks, in milliseconds.",
        ),
    ];
    for (key, kind, default, description) in settings {
        registry.register(Setting {
            key: key.into(),
            kind,
            default,
            description: description.into(),
            per_language: [
                TAB_SIZE_KEY,
                INSERT_SPACES_KEY,
                AUTO_CLOSE_KEY,
                WORD_WRAP_KEY,
                STICKY_SCROLL_KEY,
                MINIMAP_KEY,
                OCCURRENCES_HIGHLIGHT_KEY,
                INLAY_HINTS_KEY,
                SEMANTIC_HIGHLIGHTING_KEY,
                CODE_LENS_KEY,
                FORMAT_ON_SAVE_KEY,
            ]
            .contains(&key),
        })?;
    }
    Ok(())
}

/// What an editor is drawn with and how it behaves, from the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorOptions {
    pub font_family: SharedString,
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub tab_size: usize,
    /// The indentation of a text that does not tell its own.
    pub indentation: Indentation,
    /// Whether it is also that of a text that does: the settings say it for its language.
    pub indentation_is_set: bool,
    /// Whether brackets and quotes are typed in pairs. See `auto_close.rs`.
    pub auto_close: bool,
    /// Whether long lines go on in the rows below. See `wrap.rs`.
    pub word_wrap: bool,
    /// Whether the lines that open the blocks around the text in sight stay at the top.
    pub sticky_scroll: bool,
    /// Whether the text is also drawn small at the right of the editor.
    pub minimap: bool,
    /// Whether the uses of the symbol at the cursor are marked. The editor only carries
    /// it: whoever knows the uses reads it.
    pub occurrences_highlight: bool,
    /// Whether the hints of language servers are shown inside the lines. The editor only
    /// carries it too.
    pub inlay_hints: bool,
    /// Whether the semantic tokens of language servers colour the text. The editor only
    /// carries it too.
    pub semantic_highlighting: bool,
    /// Whether the code lenses of language servers are shown above lines. The editor only
    /// carries it too.
    pub code_lens: bool,
    /// Whether the cursor blinks, and how long each half of it takes.
    pub cursor_blink: bool,
    pub cursor_blink_interval: Duration,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            font_family: FONT_FAMILY.into(),
            font_size: FONT_SIZE,
            line_height: LINE_HEIGHT,
            tab_size: TAB_SIZE,
            indentation: INDENTATION,
            indentation_is_set: false,
            auto_close: true,
            word_wrap: false,
            sticky_scroll: true,
            minimap: true,
            occurrences_highlight: true,
            inlay_hints: true,
            semantic_highlighting: true,
            code_lens: true,
            cursor_blink: true,
            cursor_blink_interval: CURSOR_BLINK_INTERVAL,
        }
    }
}

impl EditorOptions {
    /// The options of the code editors of a window for a text in `language`, if it is in one
    /// that is known: the defaults where there are no settings.
    pub fn of_window(window: WindowId, language: Option<&str>, cx: &App) -> Self {
        let Some(settings) = Settings::global(cx) else {
            return Self::default();
        };
        let project = window_project(window, cx);
        let values = Values {
            settings: settings.read(cx),
            project: project.as_deref(),
            language,
        };

        let font_size = values.get(FONT_SIZE_KEY, f64::from(f32::from(FONT_SIZE))) as f32;
        let line_height = line_height(px(font_size), values.get(LINE_HEIGHT_KEY, 0.0) as f32);
        let tab_size = values.get(TAB_SIZE_KEY, TAB_SIZE as i64) as usize;
        let interval = CURSOR_BLINK_INTERVAL.as_millis() as i64;
        let interval = values.get(CURSOR_BLINK_INTERVAL_KEY, interval) as u64;
        Self {
            font_family: values.get(FONT_FAMILY_KEY, FONT_FAMILY.to_owned()).into(),
            font_size: px(font_size),
            line_height,
            tab_size,
            indentation: match values.get(INSERT_SPACES_KEY, INDENTATION != Indentation::Tab) {
                true => Indentation::Spaces(tab_size),
                false => Indentation::Tab,
            },
            indentation_is_set: values.of_language(INSERT_SPACES_KEY).is_some(),
            auto_close: values.get(AUTO_CLOSE_KEY, true),
            word_wrap: values.get(WORD_WRAP_KEY, false),
            sticky_scroll: values.get(STICKY_SCROLL_KEY, true),
            minimap: values.get(MINIMAP_KEY, true),
            occurrences_highlight: values.get(OCCURRENCES_HIGHLIGHT_KEY, true),
            inlay_hints: values.get(INLAY_HINTS_KEY, true),
            semantic_highlighting: values.get(SEMANTIC_HIGHLIGHTING_KEY, true),
            code_lens: values.get(CODE_LENS_KEY, true),
            cursor_blink: values.get(CURSOR_BLINK_KEY, true),
            cursor_blink_interval: Duration::from_millis(interval),
        }
    }

    /// The same for a text field: as tall as the rows and boxes fields are in, whatever the
    /// size of the code. Only its cursor is as the settings say.
    pub(crate) fn of_field(self) -> Self {
        Self {
            cursor_blink: self.cursor_blink,
            cursor_blink_interval: self.cursor_blink_interval,
            ..Self::default()
        }
    }

    /// The same for a field of several lines.
    pub(crate) fn of_box(self) -> Self {
        Self {
            auto_close: false,
            ..self.of_field()
        }
    }
}

/// Has the texts in `language` indented this way, with tabs `tab_size` columns wide if it is
/// with tabs: in the settings of the project of `window` if they say something of it for the
/// language, as those go first, or else in the user's.
///
/// # Errors
/// Why it could not be written, for the user.
pub fn set_language_indentation(
    language: &str,
    indentation: Indentation,
    tab_size: usize,
    window: &Window,
    cx: &mut App,
) -> Result<(), String> {
    let settings = Settings::global(cx).ok_or("there are no settings")?;
    let (inserts_spaces, size) = match indentation {
        Indentation::Tab => (false, tab_size),
        Indentation::Spaces(count) => (true, count),
    };
    let size = i64::try_from(size).map_err(|error| error.to_string())?;
    // The size first: alone, it does not go before what a text tells.
    let values = [
        (TAB_SIZE_KEY, Set::Integer(size)),
        (INSERT_SPACES_KEY, Set::Bool(inserts_spaces)),
    ];
    let values = values.map(|(key, value)| (language_key(language, key), value));

    let window = window.window_handle().window_id();
    let project = window_project(window, cx);
    settings.update(cx, |settings, cx| {
        let is_set = |project: &Arc<Path>| {
            let mut keys = values.iter().map(|(key, _)| key);
            keys.any(|key| settings.set_in(key, Some(project)).is_some())
        };
        let project = project.filter(is_set);
        let mut values = values.iter();
        values.try_for_each(|(key, value)| settings.set(key, Some(value), project.as_deref(), cx))
    })
}

/// The height of a line of letters of `font_size`, as a setting says it: no less than the
/// letters, and with 0 in proportion to them.
pub fn line_height(font_size: Pixels, set: f32) -> Pixels {
    match set {
        0.0 => (font_size * (LINE_HEIGHT / FONT_SIZE)).round(),
        height => px(height).max(font_size),
    }
}

/// The settings of a project, or of no project, for a text in a language.
struct Values<'a> {
    settings: &'a Settings,
    project: Option<&'a Path>,
    language: Option<&'a str>,
}

impl Values<'_> {
    /// The value the language has for itself.
    fn of_language(&self, key: &str) -> Option<&Set> {
        self.settings
            .value_for_language(key, self.language?, self.project)
    }

    fn get<T: FromValue>(&self, key: &str, default: T) -> T {
        let own = self.of_language(key).and_then(T::from_value);
        own.or_else(|| self.settings.get(key, self.project))
            .unwrap_or(default)
    }
}

/// The folder of the project each window shows.
#[derive(Default)]
struct WindowProjects(HashMap<WindowId, Weak<Path>>);

impl Global for WindowProjects {}

/// Says which project `window` shows, as [`Settings::open_project`] gave it: its editors
/// have the settings of that project from now on, for as long as it is kept.
pub fn set_window_project(window: &Window, project: Option<&Arc<Path>>, cx: &mut App) {
    let projects = &mut cx.default_global::<WindowProjects>().0;
    projects.retain(|_, project| project.strong_count() > 0);
    let window = window.window_handle().window_id();
    match project {
        Some(project) => projects.insert(window, Arc::downgrade(project)),
        None => projects.remove(&window),
    };
}

/// The project `window` shows, as [`set_window_project`] was told.
pub fn window_project(window: WindowId, cx: &App) -> Option<Arc<Path>> {
    cx.try_global::<WindowProjects>()?.0.get(&window)?.upgrade()
}

/// Calls `changed` whenever the settings change, or the project a window shows: what a window
/// is drawn with may be another now.
pub fn observe_settings<T: 'static>(
    cx: &mut Context<T>,
    changed: fn(&mut T, &mut Context<T>),
) -> [Option<Subscription>; 2] {
    let settings = Settings::global(cx);
    let settings = settings.map(|it| cx.subscribe(&it, move |this, _, _, cx| changed(this, cx)));
    [settings, Some(cx.observe_global::<WindowProjects>(changed))]
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui::{AppContext, Entity, TestAppContext, VisualContext, VisualTestContext};
    use xm_settings::{PROJECT_FILE, READ_INTERVAL};

    use super::*;
    use crate::Editor;
    use crate::editor::tests::{click_in_the_editor, open_editor};

    /// A folder with the user's settings in it, deleted with it. It is a project too.
    struct Files(PathBuf);

    impl Files {
        /// Makes the folder, and the application's settings from it.
        fn new(name: &str, cx: &mut TestAppContext) -> Self {
            let name = format!("xm_editor-{name}-{}", std::process::id());
            let files = Self(std::env::temp_dir().join(name));
            std::fs::create_dir_all(files.0.join(".xmide")).unwrap();
            let mut registry = SettingsRegistry::default();
            register_settings(&mut registry).unwrap();
            cx.update(|cx| Settings::init(registry, Some(files.0.join("user.toml")), cx));
            files
        }

        /// Writes a file and waits for its settings to be read and the editors drawn.
        fn write(&self, file: &str, text: &str, cx: &mut VisualTestContext) {
            std::fs::write(self.0.join(file), text).unwrap();
            cx.executor().advance_clock(READ_INTERVAL);
            cx.run_until_parked();
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn options(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> EditorOptions {
        editor.read_with(cx, |editor, _| editor.options().clone())
    }

    #[gpui::test]
    fn without_a_value_in_a_file_the_options_are_the_constants(cx: &mut TestAppContext) {
        let _files = Files::new("defaults", cx);
        let (editor, cx) = open_editor("", cx);
        assert_eq!(options(&editor, cx), EditorOptions::default());
    }

    #[gpui::test]
    fn open_editors_follow_the_settings(cx: &mut TestAppContext) {
        let files = Files::new("follow", cx);
        let (editor, cx) = open_editor(&"\tline\n".repeat(200), cx);
        let field = cx.update(|window, cx| cx.new(|cx| Editor::single_line(window, cx)));
        editor.update(cx, |editor, cx| {
            editor.scroll.y = 50.0 * f32::from(LINE_HEIGHT);
            cx.notify();
        });
        cx.run_until_parked();
        let drawn = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |it, _| (it.char_width, it.visible_lines()))
        };
        let (width, lines) = drawn(cx);
        assert_eq!(lines.start, 50);

        let text = "[editor]\nfont_family = 'Courier'\nfont_size = 26\ntab_size = 2\n";
        files.write("user.toml", text, cx);
        let now = options(&editor, cx);
        assert_eq!(
            (now.font_family.as_ref(), now.font_size),
            ("Courier", px(26.0))
        );
        assert_eq!((now.line_height, now.tab_size), (px(40.0), 2));
        // Larger letters, half the lines, and the same one at the top.
        let (larger, fewer) = drawn(cx);
        assert_eq!(larger, width * 2.0);
        assert_eq!((fewer.start, fewer.len() < lines.len()), (50, true));
        assert_eq!(options(&field, cx), EditorOptions::default());

        // A line is never lower than its letters.
        files.write(
            "user.toml",
            "editor = { font_size = 26, line_height = 10 }",
            cx,
        );
        assert_eq!(options(&editor, cx).line_height, px(26.0));
        files.write("user.toml", "editor.line_height = 30", cx);
        assert_eq!(options(&editor, cx).line_height, px(30.0));
        files.write("user.toml", "", cx);
        assert_eq!(options(&editor, cx), EditorOptions::default());
    }

    #[gpui::test]
    fn the_tab_key_inserts_what_the_settings_say_unless_the_text_tells(cx: &mut TestAppContext) {
        let files = Files::new("tab", cx);
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let text = |cx: &mut VisualTestContext| editor.read_with(cx, |it, _| it.buffer().text());
        cx.simulate_keystrokes("tab");
        assert_eq!(text(cx), "\t");
        cx.simulate_keystrokes("backspace");

        files.write(
            "user.toml",
            "editor = { insert_spaces = true, tab_size = 3 }",
            cx,
        );
        cx.simulate_keystrokes("tab");
        assert_eq!(text(cx), "   ");
        cx.simulate_keystrokes("cmd-a backspace");

        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| document.reload("a\n\tb\n", cx));
        let told = document.read_with(cx, |document, _| document.indentation());
        assert_eq!(told, Indentation::Tab);
    }

    #[gpui::test]
    fn a_language_has_its_own_indentation_which_goes_before_what_the_text_tells(
        cx: &mut TestAppContext,
    ) {
        let files = Files::new("language", cx);
        let (editor, cx) = open_editor("a\n  b\n\tc\n", cx);
        click_in_the_editor(cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let state = |cx: &mut VisualTestContext| {
            let tab_size = options(&editor, cx).tab_size;
            (tab_size, document.read_with(cx, |it, _| it.indentation()))
        };
        let language = |id: &str, cx: &mut VisualTestContext| {
            document.update(cx, |it, cx| it.set_language(Some(id.into()), cx));
            cx.run_until_parked();
        };
        let text = "[languages.rust.editor]\ntab_size = 8\ninsert_spaces = true\n\
                    [languages.go.editor]\ntab_size = 3\n";
        files.write("user.toml", text, cx);
        assert_eq!(state(cx), (4, Indentation::Spaces(2)));
        language("rust", cx);
        assert_eq!(state(cx), (8, Indentation::Spaces(8)));
        // Only how wide a tab is: the text tells the rest.
        language("go", cx);
        assert_eq!(state(cx), (3, Indentation::Spaces(2)));
        language("c", cx);
        assert_eq!(state(cx), (4, Indentation::Spaces(2)));

        // An editor opened on it later has them too, and they are followed.
        language("rust", cx);
        let other = cx.update(|window, cx| {
            let document = document.clone();
            cx.new(|cx| Editor::for_document(document, window, cx))
        });
        assert_eq!(options(&other, cx).tab_size, 8);
        files.write(
            "user.toml",
            "languages.rust.editor.insert_spaces = false",
            cx,
        );
        assert_eq!(state(cx), (4, Indentation::Tab));
        assert_eq!(options(&other, cx), options(&editor, cx));
        let text = editor.read_with(cx, |editor, _| editor.buffer().text());
        assert_eq!(text, "a\n  b\n\tc\n", "what is written stays");
        cx.simulate_keystrokes("cmd-a right tab");
        let text = editor.read_with(cx, |editor, _| editor.buffer().text());
        assert_eq!(text, "a\n  b\n\tc\n\t");
    }

    #[gpui::test]
    fn pairs_can_be_turned_off_for_all_or_for_a_language(cx: &mut TestAppContext) {
        let files = Files::new("pairs", cx);
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |it, cx| it.set_language(Some("rust".into()), cx));
        let mut typed = |settings: &str| {
            files.write("user.toml", settings, cx);
            cx.simulate_keystrokes("cmd-a backspace");
            cx.simulate_input("(");
            editor.read_with(cx, |editor, _| editor.buffer().text())
        };
        assert_eq!(typed(""), "()");
        assert_eq!(typed("languages.rust.editor.auto_close = false"), "(");
        assert_eq!(typed("languages.c.editor.auto_close = false"), "()");
        assert_eq!(typed("editor.auto_close = false"), "(");
    }

    #[gpui::test]
    fn lines_are_wrapped_where_the_settings_say_or_the_editor_was_told(cx: &mut TestAppContext) {
        let files = Files::new("wrap", cx);
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |it, cx| it.set_language(Some("markdown".into()), cx));
        let wraps = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.wraps());
        assert!(!wraps(cx));
        files.write(
            "user.toml",
            "languages.markdown.editor.word_wrap = true",
            cx,
        );
        assert!(wraps(cx));
        files.write("user.toml", "languages.rust.editor.word_wrap = true", cx);
        assert!(!wraps(cx));
        files.write("user.toml", "editor.word_wrap = true", cx);
        assert!(wraps(cx));
        // What the editor was told goes before the settings, whatever they say later.
        cx.simulate_keystrokes("alt-z");
        assert!(!wraps(cx));
        files.write("user.toml", "", cx);
        files.write("user.toml", "editor.word_wrap = true", cx);
        assert!(!wraps(cx));
        // A text field never wraps.
        let field = cx.update(|window, cx| cx.new(|cx| Editor::single_line(window, cx)));
        assert!(!field.read_with(cx, |field, _| field.wraps()));
    }

    #[gpui::test]
    fn the_cursor_blinks_as_the_settings_say(cx: &mut TestAppContext) {
        let files = Files::new("blink", cx);
        let (editor, cx) = open_editor("text", cx);
        click_in_the_editor(cx);
        // Moving the cursor starts the timer: the window of a test is not active, and tells
        // no editor that it has the focus.
        cx.simulate_keystrokes("right");
        let hidden_after = |time: u64, cx: &mut VisualTestContext| {
            cx.executor().advance_clock(Duration::from_millis(time));
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.cursor_is_hidden())
        };
        files.write("user.toml", "editor.cursor_blink_interval = 2000", cx);
        assert!(!hidden_after(1900, cx));
        assert!(hidden_after(200, cx));
        // Hidden when the setting changes: it must not stay so.
        files.write("user.toml", "editor.cursor_blink = false", cx);
        for _ in 0..5 {
            assert!(!hidden_after(500, cx));
        }
    }

    #[gpui::test]
    fn the_editors_of_a_window_have_the_settings_of_its_project(cx: &mut TestAppContext) {
        let files = Files::new("project", cx);
        let (editor, cx) = open_editor("", cx);
        files.write("user.toml", "editor.tab_size = 2", cx);
        files.write(PROJECT_FILE, "editor.tab_size = 8", cx);
        let size = |cx: &mut VisualTestContext| options(&editor, cx).tab_size;
        assert_eq!(size(cx), 2);

        let settings = cx.update(|_, cx| Settings::global(cx)).unwrap();
        let project = settings.update(cx, |it, cx| it.open_project(&files.0, cx));
        cx.update(|window, cx| set_window_project(window, Some(&project), cx));
        cx.run_until_parked();
        assert_eq!(size(cx), 8);
        files.write(PROJECT_FILE, "editor.tab_size = 6", cx);
        assert_eq!(size(cx), 6);

        // Another window has no project.
        let window = cx.cx.add_empty_window().window_handle();
        let other = window.update(cx, |_, window, cx| {
            cx.new(|cx| Editor::new("".into(), window, cx))
        });
        assert_eq!(options(&other.unwrap(), cx).tab_size, 2);

        cx.update(|window, cx| set_window_project(window, None, cx));
        cx.run_until_parked();
        assert_eq!(size(cx), 2);
    }
}
