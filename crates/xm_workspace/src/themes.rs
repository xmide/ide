//! The colour themes of the user: the files of a folder, as `xm_theme` reads them, each called
//! as its file. The settings say which dark theme and which light one the user wants, and
//! which of the two is in use. The files are read over and over, as those of the settings are,
//! so a change is seen while it is made.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gpui::{App, AppContext, Context, Entity, Global, Subscription, Task};
use xm_settings::{
    Kind, READ_INTERVAL, RegisterError, Setting, Settings, SettingsEvent, SettingsRegistry, Value,
};
use xm_theme::{ActiveTheme, Appearance, Theme, ToggleTheme, set_theme, theme};

use crate::theme_choices::{ChooseTheme, ThemeChoices, write_choice};
use crate::{Notification, NotificationLevel, notify};

pub(crate) const APPEARANCE_KEY: &str = "theme.appearance";
pub(crate) const DARK_KEY: &str = "theme.dark";
pub(crate) const LIGHT_KEY: &str = "theme.light";
pub(crate) const ICONS_KEY: &str = "theme.icons";
pub(crate) const ICONS_FIRST_KEY: &str = "theme.icons_first";

/// What `theme.icons_first` can be: the first is its default.
const ICONS_FIRST: [&str; 2] = ["theme", "plugins"];

/// Whether the pictures plugins give the files of their languages go before those of the
/// icon theme, as the user's settings say.
pub(crate) fn plugin_icons_first(cx: &App) -> bool {
    let settings = Settings::global(cx);
    let first = settings.and_then(|all| all.read(cx).get::<String>(ICONS_FIRST_KEY, None));
    first.as_deref() == Some(ICONS_FIRST[1])
}

/// What the settings call the built-in set of file icons.
pub(crate) const BUILT_IN_ICONS: &str = "xmide Icons";

/// The name of each appearance in the settings and in the themes.
fn name_of(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::Dark => "dark",
        Appearance::Light => "light",
    }
}

fn built_in(appearance: Appearance) -> Theme {
    match appearance {
        Appearance::Dark => Theme::dark(),
        Appearance::Light => Theme::light(),
    }
}

/// Adds the settings of the themes to the registry.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_theme_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    let names = [Appearance::Dark, Appearance::Light].map(name_of);
    let settings = [
        (
            APPEARANCE_KEY,
            Kind::Choice(names.map(Into::into).to_vec()),
            Value::Text(names[0].into()),
            "Whether the dark or the light theme is in use. The themes are the same in every \
             window: what a project says of them does not count.",
        ),
        (
            DARK_KEY,
            Kind::Text,
            Value::Text(Theme::dark().name.into()),
            "The dark theme: the built-in one, or the name of a file of the folder themes, \
             beside the user's settings file, without its .toml.",
        ),
        (
            LIGHT_KEY,
            Kind::Text,
            Value::Text(Theme::light().name.into()),
            "The light theme, named in the same way.",
        ),
        (
            ICONS_KEY,
            Kind::Text,
            Value::Text(BUILT_IN_ICONS.into()),
            "The icons of files: the built-in ones, or the name of a folder of the folder \
             icon-themes, beside the user's settings file.",
        ),
        (
            ICONS_FIRST_KEY,
            Kind::Choice(ICONS_FIRST.map(Into::into).to_vec()),
            Value::Text(ICONS_FIRST[0].into()),
            "Which icon a file has when both the icon theme and a plugin have one for it: \
             the theme's, or the plugin's. The built-in ones come after both.",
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

/// A file with a theme.
struct File {
    /// What it says, or why it cannot be read.
    text: Result<String, String>,
    /// The last theme that could be read from it: it is not TOML at every moment while it is
    /// written by hand.
    theme: Option<Theme>,
}

struct Themes {
    /// Where the files are.
    folder: Option<PathBuf>,
    /// The files, by the name of their themes.
    files: BTreeMap<String, File>,
    /// What was told last of the theme the settings name, to tell it once.
    told: Option<String>,
    _settings: Subscription,
    _active: Subscription,
    _reading: Task<()>,
}

struct GlobalThemes(Entity<Themes>);

/// The folder of the user's colour themes, if they have one.
pub(crate) fn themes_folder(cx: &App) -> Option<PathBuf> {
    cx.try_global::<GlobalThemes>()?.0.read(cx).folder.clone()
}

/// Reads the themes again now, not when it is the time for it.
pub(crate) fn reload_themes(cx: &mut App) {
    let Some(themes) = cx.try_global::<GlobalThemes>().map(|it| it.0.clone()) else {
        return;
    };
    let folder = themes.read(cx).folder.clone();
    let read = folder.as_deref().map(read_folder).unwrap_or_default();
    themes.update(cx, |themes, cx| themes.take(read, cx));
}

impl Global for GlobalThemes {}

/// Takes the theme the settings say, from now on, with the themes there are in `folder`. Call
/// it after the settings and `xm_theme` are there.
pub fn init_themes(folder: Option<PathBuf>, cx: &mut App) {
    let Some(settings) = Settings::global(cx) else {
        return;
    };
    let themes = cx.new(|cx| Themes {
        folder: folder.clone(),
        files: BTreeMap::new(),
        told: None,
        _settings: cx.subscribe(&settings, |themes: &mut Themes, _, event, cx| {
            if matches!(event, SettingsEvent::Changed { project: None, .. }) {
                themes.apply(cx);
            }
        }),
        // Also when it is not by the settings.
        _active: cx.observe_global::<ActiveTheme>(|themes: &mut Themes, cx| themes.list(cx)),
        _reading: match folder.clone() {
            Some(folder) => cx.spawn(async move |themes, cx| {
                loop {
                    cx.background_executor().timer(READ_INTERVAL).await;
                    let folder = folder.clone();
                    let read = cx.background_spawn(async move { read_folder(&folder) });
                    let read = read.await;
                    if themes.update(cx, |it, cx| it.take(read, cx)).is_err() {
                        return;
                    }
                }
            }),
            None => Task::ready(()),
        },
    });
    // Not by the task: the first window is drawn with the user's theme.
    themes.update(cx, |themes, cx| {
        themes.take(folder.as_deref().map(read_folder).unwrap_or_default(), cx);
        themes.apply(cx);
        themes.list(cx);
    });
    let files = themes.clone();
    cx.on_action(move |ChooseTheme(name), cx| {
        let mut built_in = [Theme::dark(), Theme::light()].into_iter();
        let chosen = built_in.find(|theme| theme.name == *name);
        let chosen = chosen.or_else(|| {
            let mut of_user = files.read(cx).themes();
            of_user.find(|theme| theme.name == *name).cloned()
        });
        let Some(chosen) = chosen else {
            return;
        };
        let key = match chosen.appearance {
            Appearance::Dark => DARK_KEY,
            Appearance::Light => LIGHT_KEY,
        };
        let appearance = name_of(chosen.appearance);
        write_choice(&[(key, name), (APPEARANCE_KEY, appearance)], cx);
    });
    cx.set_global(GlobalThemes(themes));

    // Goes before the one of `xm_theme`, which is left with it where it cannot be written.
    cx.on_action(move |_: &ToggleTheme, cx| {
        let next = match theme(cx).appearance {
            Appearance::Dark => Appearance::Light,
            Appearance::Light => Appearance::Dark,
        };
        let value = Value::Text(name_of(next).into());
        let set = settings.update(cx, |it, cx| it.set(APPEARANCE_KEY, Some(&value), None, cx));
        if let Err(reason) = set {
            tell(format!("The theme will not be kept: {reason}."), cx);
            cx.propagate();
        }
    });
}

/// The text of each theme in `folder`, by name.
#[allow(
    clippy::disallowed_methods,
    reason = "the user's themes are files of the IDE, on this machine"
)]
fn read_folder(folder: &Path) -> BTreeMap<String, Result<String, String>> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let files = entries.map(|entry| entry.path());
    let files = files.filter(|file| file.extension().is_some_and(|it| it == "toml"));
    files
        .filter_map(|file| {
            let name = file.file_stem()?.to_str()?.to_owned();
            let text = std::fs::read_to_string(&file).map_err(|error| error.to_string());
            Some((name, text))
        })
        .collect()
}

impl Themes {
    /// Takes what the files of the folder have now, and tells what is wrong in those that
    /// changed.
    fn take(&mut self, read: BTreeMap<String, Result<String, String>>, cx: &mut Context<Self>) {
        let before = self.files.len();
        self.files.retain(|name, _| read.contains_key(name));
        let mut changed = self.files.len() != before;
        let mut problems = Vec::new();
        for (name, text) in read {
            let known = self.files.get_mut(&name);
            if known.as_ref().is_some_and(|known| known.text == text) {
                continue;
            }
            changed = true;
            let is_built_in = [Theme::dark(), Theme::light()]
                .iter()
                .any(|it| it.name.as_ref() == name);
            let parsed = match &text {
                _ if is_built_in => Err("a built-in theme has this name".into()),
                Ok(text) => Theme::from_toml(name.clone(), text),
                Err(reason) => Err(reason.clone()),
            };
            let theme = match parsed {
                Ok((theme, wrong)) => {
                    problems.extend(wrong.iter().map(|wrong| format!("{name}.toml: {wrong}")));
                    Some(theme)
                }
                Err(reason) => {
                    problems.push(format!("{name}.toml cannot be read: {reason}"));
                    known.and_then(|known| known.theme.take())
                }
            };
            self.files.insert(name, File { text, theme });
        }
        if !problems.is_empty() {
            tell(problems.join("\n"), cx);
        }
        if changed {
            self.apply(cx);
            self.list(cx);
        }
    }

    /// The themes that could be read, by name.
    fn themes(&self) -> impl Iterator<Item = &Theme> {
        self.files.values().filter_map(|file| file.theme.as_ref())
    }

    /// Says which themes there are and which is in use, for the user to choose.
    fn list(&mut self, cx: &mut Context<Self>) {
        let of_user = self.themes().map(|theme| theme.name.clone()).collect();
        let in_use = theme(cx).name.clone();
        ThemeChoices::update(cx, |choices| {
            choices.colors.built_in = vec![Theme::dark().name, Theme::light().name];
            choices.colors.of_user = of_user;
            choices.colors.in_use = in_use;
        });
    }

    /// Puts in use the theme the settings say, or the built-in one if it cannot be.
    fn apply(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = Settings::global(cx) else {
            return;
        };
        let text = |key| settings.read(cx).get::<String>(key, None);
        let (appearance, key) = match text(APPEARANCE_KEY).as_deref() {
            Some("light") => (Appearance::Light, LIGHT_KEY),
            _ => (Appearance::Dark, DARK_KEY),
        };
        let mut chosen = built_in(appearance);
        let mut problem = None;
        if let Some(name) = text(key).filter(|name| *name != chosen.name.as_ref()) {
            let wanted = name_of(appearance);
            match self.files.get(&name).map(|file| &file.theme) {
                Some(Some(theme)) if theme.appearance == appearance => chosen = theme.clone(),
                Some(Some(_)) => problem = Some(format!("\"{name}\" is not a {wanted} theme.")),
                // Told when the file was read.
                Some(None) => {}
                None => problem = Some(format!("There is no {wanted} theme \"{name}\".")),
            }
        }
        if self.told != problem {
            self.told.clone_from(&problem);
            if let Some(problem) = problem {
                tell(format!("{problem} The built-in one is in use."), cx);
            }
        }
        if **theme(cx) != chosen {
            set_theme(chosen, cx);
        }
    }
}

pub(crate) fn tell(text: String, cx: &mut App) {
    notify(
        Notification::new(NotificationLevel::Warning, "Themes", text),
        cx,
    );
}
