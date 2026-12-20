//! What the user leaves out of the project by settings, beyond what ignore files say:
//! `files.exclude` for Go to File and Find in Files, `search.exclude` for Find in Files only.
//! Patterns are written as in a `.gitignore`, from the root of the project.

use std::path::Path;

use gpui::{App, Context};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsEvent, SettingsRegistry, Value};

use crate::Workspace;

pub(crate) const FILES_EXCLUDE_KEY: &str = "files.exclude";
pub(crate) const SEARCH_EXCLUDE_KEY: &str = "search.exclude";

/// Adds the settings of what is left out to the registry.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_exclude_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    let settings = [
        (
            FILES_EXCLUDE_KEY,
            "Files and folders left out of Go to File and Find in Files, as if an ignore file \
             named them: patterns as in a .gitignore, such as node_modules/, dist or *.min.js. \
             A pattern starting with ! brings back what another left out.",
        ),
        (
            SEARCH_EXCLUDE_KEY,
            "Files and folders left out of Find in Files only, besides files.exclude: patterns \
             as in a .gitignore.",
        ),
    ];
    for (key, description) in settings {
        registry.register(Setting {
            key: key.into(),
            kind: Kind::List,
            default: Value::List(Vec::new()),
            description: description.into(),
            per_language: false,
        })?;
    }
    Ok(())
}

/// The patterns of the settings `keys`, in the project in `project` or the user's.
pub(crate) fn excludes(keys: &[&str], project: Option<&Path>, cx: &App) -> Vec<String> {
    let Some(settings) = Settings::global(cx) else {
        return Vec::new();
    };
    let settings = settings.read(cx);
    let lists = keys
        .iter()
        .filter_map(|key| settings.get::<Vec<String>>(key, project));
    lists.flatten().collect()
}

/// Whether `event` changes what is left out by one of `keys`.
pub(crate) fn changes(event: &SettingsEvent, keys: &[&str]) -> bool {
    let SettingsEvent::Changed { keys: changed, .. } = event else {
        return false;
    };
    changed.iter().any(|key| keys.contains(&key.as_ref()))
}

impl Workspace {
    /// What `files.exclude` leaves out in the open folder.
    pub(crate) fn file_excludes(&self, cx: &App) -> Vec<String> {
        excludes(&[FILES_EXCLUDE_KEY], self.settings_project.as_deref(), cx)
    }

    /// The index of the open folder follows `files.exclude` from now on.
    pub(crate) fn keep_file_excludes(cx: &mut Context<Self>) {
        let Some(settings) = Settings::global(cx) else {
            return;
        };
        cx.subscribe(&settings, |workspace, _, event, cx| {
            if changes(event, &[FILES_EXCLUDE_KEY])
                && let Some(index) = &workspace.file_index
            {
                index.set_excludes(workspace.file_excludes(cx));
            }
        })
        .detach();
    }
}
