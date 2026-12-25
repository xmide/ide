//! The user's own key bindings: `keybindings.toml`, beside their settings file.
//!
//! ```toml
//! [[bind]]
//! keys = "cmd-k cmd-d"                    # one key press, or several one after another
//! command = "workspace.start_debugging"
//! when = "Editor"                         # optional: only with the keyboard in an editor
//!
//! [[unbind]]                              # by its keys, its command or both
//! keys = "cmd-j"
//! when = "Editor"                         # optional: only the one there, or "everywhere"
//! ```
//!
//! They are laid over the keys of the application and of its plugins (see `Keymap` in
//! `xm_actions`). The file is read over and over, as the settings are, so a change works at
//! once. What is wrong in it is told, with the entry, and the entries that are right work.

use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext, Context, Global, SharedString, Task, Window, prelude::*};
use xm_actions::{ActionRegistry, Binding, Keymap, Unbinding, UserKeys, check_keystrokes};
use xm_settings::READ_INTERVAL;

use crate::user_run_configurations::ensure_file;
use crate::{Notification, NotificationLevel, Workspace, notify};

/// The name of the file, beside the user's settings file.
pub const USER_KEYS_FILE: &str = "keybindings.toml";

/// What a new file has.
pub const USER_KEYS_EXAMPLE: &str = r#"# Your own keys. They win over the ones xmide and its plugins have, and work as soon as
# this file is saved.
#
# Keys are written cmd, ctrl, alt, shift and a key, joined by "-"; with a space between
# them, they are pressed one after another: "cmd-k cmd-s", "ctrl-space", "shift-f5".
# "when" is optional and says where the keys work: "Editor" (wherever text is written),
# "FindBar > Editor" (the fields of the find bar) or "Explorer".
#
# [[bind]]
# keys = "cmd-k cmd-d"
# command = "workspace.start_debugging"
# when = "Editor"
#
# To take a key away from a command, say the keys, the command, or both; and "when" to
# take away only the one of a place, or the one that is for "everywhere".
#
# [[unbind]]
# keys = "cmd-j"
"#;

/// The keys `text`, the file, gives and takes away, and what is wrong in it: each entry that
/// cannot be used, counted from 1.
///
/// # Errors
/// If it is not TOML.
pub fn parse_user_keys(text: &str) -> Result<(UserKeys, Vec<String>), String> {
    let file: toml::Table = text
        .parse()
        .map_err(|error: toml::de::Error| error.message().to_owned())?;
    let (mut keys, mut problems) = (UserKeys::default(), Vec::new());
    for (name, value) in &file {
        if name != "bind" && name != "unbind" {
            problems.push(format!(
                "\"{name}\" is not known: write [[bind]] or [[unbind]]"
            ));
            continue;
        }
        let toml::Value::Array(entries) = value else {
            problems.push(format!("\"{name}\" is not a list: write [[{name}]]"));
            continue;
        };
        for (index, entry) in entries.iter().enumerate() {
            let read = match name.as_str() {
                "bind" => read_binding(entry).map(|it| keys.bindings.push(it)),
                _ => read_unbinding(entry).map(|it| keys.unbindings.push(it)),
            };
            if let Err(problem) = read {
                problems.push(format!("{name} {}: {problem}", index + 1));
            }
        }
    }
    Ok((keys, problems))
}

pub(crate) fn read_binding(entry: &toml::Value) -> Result<Binding, String> {
    let missing = |key: &str| format!("it has no \"{key}\"");
    only(entry, &["keys", "command", "when"])?;
    let binding = Binding {
        keystrokes: text(entry, "keys")?.ok_or_else(|| missing("keys"))?,
        action_id: text(entry, "command")?.ok_or_else(|| missing("command"))?,
        context: text(entry, "when")?,
    };
    binding.check().map_err(|error| error.to_string())?;
    Ok(binding)
}

pub(crate) fn read_unbinding(entry: &toml::Value) -> Result<Unbinding, String> {
    only(entry, &["keys", "command", "when"])?;
    let unbinding = Unbinding {
        keystrokes: text(entry, "keys")?,
        action_id: text(entry, "command")?,
        context: text(entry, "when")?,
    };
    match &unbinding.keystrokes {
        Some(keys) => check_keystrokes(keys).map_err(|error| error.to_string())?,
        None if unbinding.action_id.is_none() => {
            return Err("it has neither \"keys\" nor \"command\"".to_owned());
        }
        None => {}
    }
    Ok(unbinding)
}

/// The text of `key` in an entry, if it has one that is not empty.
fn text(entry: &toml::Value, key: &str) -> Result<Option<SharedString>, String> {
    match entry.get(key) {
        Some(toml::Value::String(text)) if text.trim().is_empty() => Ok(None),
        Some(toml::Value::String(text)) => Ok(Some(text.trim().to_owned().into())),
        Some(_) => Err(format!("\"{key}\" is not a text")),
        None => Ok(None),
    }
}

/// Whether an entry says nothing but `known`: a word written wrong would do nothing.
fn only(entry: &toml::Value, known: &[&str]) -> Result<(), String> {
    let said = entry.as_table().into_iter().flat_map(toml::Table::keys);
    match said.into_iter().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(format!("\"{key}\" is not known")),
        None => Ok(()),
    }
}

/// The user's file of keys, as last read.
struct UserKeysFile {
    file: PathBuf,
    text: Result<String, String>,
    _reading: Task<()>,
}

impl Global for UserKeysFile {}

/// Takes the keys of the user from `file` from now on. Call it after the global
/// `ActionRegistry` and `Keymap` are there.
pub fn init_user_keys(file: Option<PathBuf>, cx: &mut App) {
    let Some(file) = file else {
        return;
    };
    let again = file.clone();
    let reading = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(READ_INTERVAL).await;
            let file = again.clone();
            let read = cx.background_spawn(async move { read_here(&file) }).await;
            if cx.update(|cx| take(read, true, cx)).is_err() {
                return;
            }
        }
    });
    let read = read_here(&file);
    cx.set_global(UserKeysFile {
        file,
        text: Ok(String::new()),
        _reading: reading,
    });
    take(read, false, cx);
}

/// Takes what the file has now, if it changed, and tells what is wrong in it: with
/// `commands`, also those that nobody has. Not as the IDE starts: the plugins are not
/// loaded yet.
fn take(read: Result<String, String>, commands: bool, cx: &mut App) {
    let known = cx.global_mut::<UserKeysFile>();
    if known.text == read {
        return;
    }
    known.text.clone_from(&read);
    let (keys, mut problems) = match read.and_then(|text| parse_user_keys(&text)) {
        Ok(read) => read,
        // It is not TOML at every moment while it is written by hand: what it said stays.
        Err(reason) => return tell(&[format!("it cannot be read: {reason}")], cx),
    };
    let set = cx.update_global::<ActionRegistry, _>(|registry, cx| {
        let bound = keys.bindings.iter().map(|it| &it.action_id);
        let named = bound.chain(
            keys.unbindings
                .iter()
                .filter_map(|it| it.action_id.as_ref()),
        );
        let missing = named.filter(|id| commands && registry.get(id).is_none());
        problems.extend(missing.map(|id| format!("there is no command \"{id}\"")));
        cx.update_global::<Keymap, _>(|keymap, cx| keymap.set_user_keys(keys, registry, cx))
    });
    problems.extend(set.err().map(|error| error.to_string()));
    if !problems.is_empty() {
        tell(&problems, cx);
    }
}

/// What the user's file says now.
///
/// # Errors
/// Why it cannot be read, for the user.
pub(crate) fn read_user_keys(cx: &App) -> Result<UserKeys, String> {
    let known = cx.try_global::<UserKeysFile>();
    let file = &known.ok_or("there is no file for them")?.file;
    parse_user_keys(&read_here(file)?).map(|(keys, _)| keys)
}

/// Writes in the user's file what `change` makes of its text, and applies it.
///
/// # Errors
/// Why it could not be done, for the user. Nothing changes then.
pub(crate) fn change_user_keys(
    change: impl FnOnce(&str) -> Result<String, String>,
    cx: &mut App,
) -> Result<(), String> {
    let known = cx.try_global::<UserKeysFile>();
    let file = known.ok_or("there is no file for it")?.file.clone();
    // As it is now, which may not have been read yet.
    let text = change(&read_here(&file)?)?;
    // What is added may not fit how the rest is written: `bind = [...]`.
    parse_user_keys(&text).map_err(|_| "the file cannot have it as it is written".to_owned())?;
    write_here(&file, &text).map_err(|error| format!("the file could not be written: {error}"))?;
    take(Ok(text), true, cx);
    Ok(())
}

pub(crate) fn tell(problems: &[String], cx: &mut App) {
    let text = format!("{USER_KEYS_FILE}: {}", problems.join("\n"));
    let level = NotificationLevel::Warning;
    notify(Notification::new(level, "Key bindings", text), cx);
}

/// What the file has, nothing if it is not there, or why it cannot be read.
#[allow(
    clippy::disallowed_methods,
    reason = "a file of the user beside their settings, on this machine whatever the window works on"
)]
fn read_here(file: &Path) -> Result<String, String> {
    match std::fs::read_to_string(file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        read => read.map_err(|error| error.to_string()),
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "as what is read: a file of the user, on this machine"
)]
fn write_here(file: &Path, text: &str) -> std::io::Result<()> {
    file.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    std::fs::write(file, text)
}

impl Workspace {
    /// Preferences: Open Key Bindings File. Made first, with an example, if there is none.
    pub fn open_user_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = cx.try_global::<UserKeysFile>().map(|it| it.file.clone()) else {
            return;
        };
        match ensure_file(&file, USER_KEYS_EXAMPLE) {
            Ok(()) => self.open_local_file(&file, window, cx),
            Err(error) => tell(&[format!("it could not be written: {error}")], cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_gives_its_keys_and_says_what_is_wrong_in_it() {
        let text = r#"
            [[bind]]
            keys = "cmd-k cmd-d"
            command = "workspace.start_debugging"
            when = "Editor"
            [[bind]]
            keys = "cmd+d"
            command = "a.b"
            [[bind]]
            keys = "cmd-d"
            [[bind]]
            keys = "cmd-d"
            command = "a.b"
            where = "Editor"
            [[bind]]
            keys = "cmd-d"
            command = "a.b"
            when = "Editor &&"
            [[bind]]
            keys = 3
            command = "a.b"
            [[unbind]]
            keys = "cmd-j"
            when = "everywhere"
            [[unbind]]
            command = "a.b"
            [[unbind]]
            [other]
        "#;
        let (keys, mut problems) = parse_user_keys(text).unwrap();
        let expected = UserKeys {
            bindings: vec![Binding {
                keystrokes: "cmd-k cmd-d".into(),
                action_id: "workspace.start_debugging".into(),
                context: Some("Editor".into()),
            }],
            unbindings: vec![
                Unbinding {
                    keystrokes: Some("cmd-j".into()),
                    action_id: None,
                    context: Some("everywhere".into()),
                },
                Unbinding {
                    keystrokes: None,
                    action_id: Some("a.b".into()),
                    context: None,
                },
            ],
        };
        assert_eq!(keys, expected);
        problems.sort();
        let wrong = [
            "\"other\" is not known: write [[bind]] or [[unbind]]",
            "bind 2: `cmd+d` is not a valid keystroke",
            "bind 3: it has no \"command\"",
            "bind 4: \"where\" is not known",
            "bind 5: `Editor &&` is not a valid key context",
            "bind 6: \"keys\" is not a text",
            "unbind 3: it has neither \"keys\" nor \"command\"",
        ];
        assert_eq!(problems, wrong);

        assert!(parse_user_keys("[[bind").is_err());
        // The example says nothing as it is written, and is right without the marks.
        let nothing = Ok((UserKeys::default(), Vec::new()));
        assert_eq!(parse_user_keys(USER_KEYS_EXAMPLE), nothing);
        let lines = USER_KEYS_EXAMPLE.lines();
        let code = lines.filter_map(|line| line.strip_prefix("# "));
        let code = code.filter(|line| line.starts_with("[[") || line.contains(" = "));
        let (keys, problems) = parse_user_keys(&code.collect::<Vec<_>>().join("\n")).unwrap();
        assert_eq!((keys.bindings.len(), keys.unbindings.len()), (1, 1));
        assert_eq!(problems, [""; 0]);
    }
}
