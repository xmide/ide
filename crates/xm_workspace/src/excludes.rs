//! What the user leaves out of the project by settings, beyond what ignore files say:
//! `files.exclude` for Go to File and Find in Files, `search.exclude` for Find in Files only.
//! Patterns are written as in a `.gitignore`, from the root of the project.
//!
//! Active plugins add their own ([`PluginExcludes`], decision-67). They come before the user's,
//! so a pattern of the user's starting with `!` brings back what a plugin left out.

use std::collections::BTreeMap;
use std::path::Path;

use gpui::{App, Context, Global};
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

/// What the active plugins leave out, by plugin: as `files.exclude`, and as `search.exclude`.
/// A global: what leaves files out observes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginExcludes(BTreeMap<String, (Vec<String>, Vec<String>)>);

impl Global for PluginExcludes {}

impl PluginExcludes {
    /// Leaves out from now on what `owner` names, in place of what it named before: `files`
    /// everywhere, `search` in Find in Files only.
    pub fn register(owner: &str, files: Vec<String>, search: Vec<String>, cx: &mut App) {
        Self::change(cx, |all| {
            all.0.insert(owner.to_owned(), (files, search));
        });
    }

    /// No longer leaves out what `owner` named.
    pub fn unregister(owner: &str, cx: &mut App) {
        Self::change(cx, |all| {
            all.0.remove(owner);
        });
    }

    /// What `owner` leaves out: as `files.exclude`, and as `search.exclude`.
    pub fn of_owner(&self, owner: &str) -> Option<(&[String], &[String])> {
        let (files, search) = self.0.get(owner)?;
        Some((files, search))
    }

    /// Sets the global only when it changes, so that observers are told only then.
    fn change(cx: &mut App, change: impl FnOnce(&mut Self)) {
        let mut now = cx.try_global::<Self>().cloned().unwrap_or_default();
        change(&mut now);
        if cx.try_global::<Self>() != Some(&now) {
            cx.set_global(now);
        }
    }

    /// The patterns that go with the setting `key`.
    fn of<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a String> {
        self.0.values().flat_map(move |(files, search)| match key {
            FILES_EXCLUDE_KEY => files.iter(),
            _ => search.iter(),
        })
    }
}

/// The patterns of the settings `keys`, in the project in `project` or the user's, each after
/// those the active plugins give it.
pub(crate) fn excludes(keys: &[&str], project: Option<&Path>, cx: &App) -> Vec<String> {
    let plugins = cx.try_global::<PluginExcludes>();
    let settings = Settings::global(cx);
    let settings = settings.as_ref().map(|settings| settings.read(cx));
    let mut patterns = Vec::new();
    for key in keys {
        patterns.extend(
            plugins
                .into_iter()
                .flat_map(|plugins| plugins.of(key))
                .cloned(),
        );
        let user = settings.and_then(|settings| settings.get::<Vec<String>>(key, project));
        patterns.extend(user.unwrap_or_default());
    }
    patterns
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

    /// The index of the open folder follows `files.exclude` from now on, and what the active
    /// plugins leave out.
    pub(crate) fn keep_file_excludes(cx: &mut Context<Self>) {
        // A plugin came or went: the Explorer, which reads the workspace, draws again too.
        cx.observe_global::<PluginExcludes>(|workspace, cx| {
            if let Some(index) = &workspace.file_index {
                index.set_excludes(workspace.file_excludes(cx));
            }
            cx.notify();
        })
        .detach();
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
