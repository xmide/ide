//! Taking the user's settings to another machine: Export Settings and Import Settings
//! (decision-90).
//!
//! The file is JSON, with the settings by their whole names, the key bindings as the user's
//! file has them, and which plugins are installed:
//!
//! ```json
//! {
//!   "xmide_settings": 1,
//!   "settings": { "editor.font_size": 14 },
//!   "keybindings": { "bind": [{ "keys": "cmd-d", "command": "workspace.save" }], "unbind": [] },
//!   "plugins": [{ "id": "xmide.rust", "name": "Rust", "version": "0.1.0" }]
//! }
//! ```
//!
//! What is imported is written in the user's own files, which keep their comments and what
//! the file does not speak of. A plugin cannot be installed from its name: those that are
//! missing are told.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    App, AppContext, Context, Global, PathPromptOptions, PromptLevel, SharedString, Window,
};
use serde_json::{Value as Json, json};
use xm_actions::{Binding, UserKeys, searched_keystrokes};
use xm_settings::{Settings, Value};

use crate::user_keys::{change_user_keys, parse_user_keys, read_user_keys};
use crate::user_keys_write::{Says, with_entries};
use crate::{Notification, NotificationLevel, Workspace, notify};

/// What the file has first, with the version of how it is written.
const MARK: &str = "xmide_settings";
const VERSION: u64 = 1;

/// The name the save dialog offers.
const FILE_NAME: &str = "xmide-settings.json";

/// A plugin that is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
}

type ListPlugins = Rc<dyn Fn(&App) -> Vec<InstalledPlugin>>;

/// Says which plugins are installed. A global that who runs them sets.
#[derive(Clone)]
pub struct InstalledPlugins(ListPlugins);

impl Global for InstalledPlugins {}

impl InstalledPlugins {
    pub fn new(list: impl Fn(&App) -> Vec<InstalledPlugin> + 'static) -> Self {
        Self(Rc::new(list))
    }

    fn now(cx: &App) -> Vec<InstalledPlugin> {
        let all = cx.try_global::<Self>().cloned();
        all.map(|all| all.0(cx)).unwrap_or_default()
    }
}

/// What a file has to import.
#[derive(Debug, Default)]
struct Import {
    settings: toml::Table,
    keys: UserKeys,
    plugins: Vec<InstalledPlugin>,
    /// What cannot be used of it.
    problems: Vec<String>,
}

/// The text of the file with everything the user has now.
///
/// # Errors
/// Which of their files cannot be read, and why.
fn exported(cx: &App) -> Result<String, String> {
    let settings = Settings::global(cx).ok_or("there are no settings")?;
    let settings = settings.read(cx).said_by_user();
    let settings = settings.map_err(|why| format!("the settings cannot be read: {why}"))?;
    let settings = settings.iter();
    let settings: serde_json::Map<_, _> = settings
        .map(|(key, value)| (key.to_string(), to_json(value)))
        .collect();
    let keys = read_user_keys(cx);
    let keys = keys.map_err(|why| format!("the key bindings cannot be read: {why}"))?;
    let entry = |parts: [(&str, Option<&SharedString>); 3]| {
        let said = parts.into_iter();
        let said = said.filter_map(|(name, text)| Some((name.to_owned(), json!(text?.as_ref()))));
        Json::Object(said.collect())
    };
    let bind = keys.bindings.iter().map(|it| {
        entry([
            ("keys", Some(&it.keystrokes)),
            ("command", Some(&it.action_id)),
            ("when", it.context.as_ref()),
        ])
    });
    let unbind = keys.unbindings.iter().map(|it| {
        entry([
            ("keys", it.keystrokes.as_ref()),
            ("command", it.action_id.as_ref()),
            ("when", it.context.as_ref()),
        ])
    });
    let (bind, unbind): (Vec<_>, Vec<_>) = (bind.collect(), unbind.collect());
    let plugins = InstalledPlugins::now(cx).into_iter();
    let plugin = |it: InstalledPlugin| json!({"id": it.id, "name": it.name, "version": it.version});
    let all = json!({
        MARK: VERSION,
        "settings": settings,
        "keybindings": {"bind": bind, "unbind": unbind},
        "plugins": plugins.map(plugin).collect::<Vec<_>>(),
    });
    let text = serde_json::to_string_pretty(&all).map_err(|error| error.to_string())?;
    Ok(text + "\n")
}

fn to_json(value: &Value) -> Json {
    match value {
        Value::Bool(it) => json!(it),
        Value::Integer(it) => json!(it),
        Value::Number(it) => json!(it),
        Value::Text(it) => json!(it),
        Value::List(it) => json!(it),
        Value::Map(all) => {
            let all = all.iter().map(|(name, it)| (name.clone(), to_json(it)));
            Json::Object(all.collect())
        }
    }
}

/// What `text`, a file that was exported, has. What a part of it is not there says nothing.
///
/// # Errors
/// Why it is not such a file, for the user.
fn read_import(text: &str) -> Result<Import, String> {
    let file: Json =
        serde_json::from_str(text).map_err(|error| format!("it is not JSON: {error}"))?;
    match file.get(MARK).and_then(Json::as_u64) {
        Some(VERSION) => {}
        Some(_) => return Err("it was made by a newer version of xmide".into()),
        None => return Err("it was not made by Export Settings".into()),
    }
    let mut problems = Vec::new();
    // Each by itself: one that TOML cannot have, as `null`, says nothing of the others.
    let mut table = |part: &str| {
        let part = file.get(part).and_then(Json::as_object);
        let mut table = toml::Table::new();
        for (name, value) in part.into_iter().flatten() {
            match toml::Value::try_from(value) {
                Ok(value) => drop(table.insert(name.clone(), value)),
                Err(error) => problems.push(format!("{name}: {error}")),
            }
        }
        table
    };
    let (settings, keys) = (table("settings"), table("keybindings"));
    // The keys are read as their file is.
    let keys = toml::to_string(&keys).map_err(|error| error.to_string())?;
    let (keys, wrong) = parse_user_keys(&keys)?;
    problems.extend(wrong);
    let plugins = file.get("plugins").and_then(Json::as_array);
    let plugin = |it: &Json| {
        let text = |name: &str| it.get(name).and_then(Json::as_str).map(str::to_owned);
        let id = text("id")?;
        Some(InstalledPlugin {
            name: text("name").unwrap_or_else(|| id.clone()),
            version: text("version").unwrap_or_default(),
            id,
        })
    };
    Ok(Import {
        settings,
        keys,
        plugins: plugins.into_iter().flatten().filter_map(plugin).collect(),
        problems,
    })
}

/// Writes what `import` has in the user's files, and says what became of it: what was done,
/// and then what was not, if there is something.
///
/// # Errors
/// Why nothing was written.
fn take_import(import: Import, cx: &mut App) -> Result<(String, Vec<String>), String> {
    let settings = Settings::global(cx).ok_or("there are no settings")?;
    let taken = settings.update(cx, |settings, cx| settings.set_all(&import.settings, cx));
    let (settings, wrong) = taken.map_err(|why| format!("the settings: {why}"))?;
    let wrong = wrong.into_iter();
    let wrong = wrong.map(|it| format!("{}: {}", it.key.unwrap_or_default(), it.reason));
    let mut not_done: Vec<String> = wrong.collect();

    not_done.extend(import.problems);
    let keys = add_keys(import.keys, cx).unwrap_or_else(|why| {
        not_done.push(format!("The key bindings: {why}."));
        0
    });

    let here = InstalledPlugins::now(cx);
    let is_here = |plugin: &InstalledPlugin| here.iter().any(|it| it.id == plugin.id);
    let missing = import.plugins.iter().filter(|it| !is_here(it));
    let missing: Vec<_> = missing
        .map(|it| format!("{} {}", it.name, it.version).trim().to_owned())
        .collect();
    if !missing.is_empty() {
        not_done.push(format!("Not installed here: {}", missing.join(", ")));
    }
    let done = format!(
        "Imported {} and {}.",
        count(settings, "setting"),
        count(keys, "key binding")
    );
    Ok((done, not_done))
}

/// Adds `keys` to the user's file, after what it has, so that they win. Those that work there
/// already are not written again. Returns how many were.
fn add_keys(keys: UserKeys, cx: &mut App) -> Result<usize, String> {
    let had = read_user_keys(cx)?;
    // Of those for the same keys in the same place, the last is the one that works.
    let same = |a: &Binding, b: &Binding| {
        let keys = |it: &Binding| searched_keystrokes(&it.keystrokes);
        a.context == b.context && keys(a) == keys(b)
    };
    let works = |all: &[Binding], it: &Binding| {
        let last = all.iter().rfind(|other| same(other, it));
        last == Some(it)
    };
    let mut bindings: Vec<Binding> = Vec::new();
    for it in &keys.bindings {
        let is_new = works(&keys.bindings, it) && !works(&had.bindings, it);
        if is_new && !bindings.contains(it) {
            bindings.push(it.clone());
        }
    }
    let unbindings = keys.unbindings.into_iter();
    let unbindings = unbindings.filter(|it| !had.unbindings.contains(it));
    let bindings = bindings.into_iter().map(Says::Bind);
    let added: Vec<Says> = unbindings.map(Says::Unbind).chain(bindings).collect();
    if !added.is_empty() {
        change_user_keys(|text| with_entries(text, |_| false, &added), cx)?;
    }
    Ok(added.len())
}

fn count(number: usize, what: &str) -> String {
    match number {
        1 => format!("1 {what}"),
        _ => format!("{number} {what}s"),
    }
}

fn tell(level: NotificationLevel, text: String, cx: &mut App) {
    notify(Notification::new(level, "Settings", text), cx);
}

impl Workspace {
    /// Preferences: Export Settings. Asks where, and writes the file.
    pub(crate) fn export_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = match exported(cx) {
            Ok(text) => text,
            Err(why) => {
                return tell(
                    NotificationLevel::Error,
                    format!("Not exported: {why}."),
                    cx,
                );
            }
        };
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let answer = cx.prompt_for_new_path(&home, Some(FILE_NAME));
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(path))) = answer.await else {
                return;
            };
            let file = path.clone();
            let written = cx.background_spawn(async move { write_here(&file, &text) });
            let written = written.await;
            let _ = cx.update(|_, cx| match written {
                Ok(()) => {
                    let text = format!("Exported to {}.", path.display());
                    tell(NotificationLevel::Info, text, cx);
                }
                Err(error) => {
                    let text = format!("{} could not be written: {error}", path.display());
                    tell(NotificationLevel::Error, text, cx);
                }
            });
        })
        .detach();
    }

    /// Preferences: Import Settings. Asks for the file, says what it has, and takes it if the
    /// user says so.
    pub(crate) fn import_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            if let Some(path) = paths.into_iter().next() {
                let _ = this.update_in(cx, |this, window, cx| this.import_from(path, window, cx));
            }
        })
        .detach();
    }

    /// The same with the file at `path`.
    pub(crate) fn import_from(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |_, cx| {
            let file = path.clone();
            let read = cx.background_spawn(async move { read_here(&file) }).await;
            let import = match read.and_then(|text| read_import(&text)) {
                Ok(import) => import,
                Err(why) => {
                    let text = format!("{} cannot be imported: {why}.", path.display());
                    let _ = cx.update(|_, cx| tell(NotificationLevel::Error, text, cx));
                    return;
                }
            };
            let detail = "They are written in your settings and key bindings files. A setting \
                          that yours has too takes the new value; the rest stays as it is.";
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            let question = format!("Import the settings of {name}?");
            let answer = cx.update(|window, cx| {
                let level = PromptLevel::Info;
                window.prompt(level, &question, Some(detail), &["Import", "Cancel"], cx)
            });
            let Ok(answer) = answer else { return };
            if answer.await != Ok(0) {
                return;
            }
            let _ = cx.update(|_, cx| match take_import(import, cx) {
                Ok((done, not_done)) if not_done.is_empty() => {
                    tell(NotificationLevel::Info, done, cx)
                }
                Ok((done, not_done)) => {
                    let text = format!("{done}\n{}", not_done.join("\n"));
                    tell(NotificationLevel::Warning, text, cx);
                }
                Err(why) => tell(
                    NotificationLevel::Error,
                    format!("Not imported: {why}."),
                    cx,
                ),
            });
        })
        .detach();
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "a file the user chose on this machine, whatever the window works on"
)]
fn read_here(file: &Path) -> Result<String, String> {
    std::fs::read_to_string(file).map_err(|error| error.to_string())
}

#[allow(
    clippy::disallowed_methods,
    reason = "a file the user chose on this machine, whatever the window works on"
)]
fn write_here(file: &Path, text: &str) -> std::io::Result<()> {
    std::fs::write(file, text)
}
