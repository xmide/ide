//! Installing a plugin from a folder and reloading the plugins, while the IDE runs.

use std::{
    fs,
    path::{Path, PathBuf},
};

use gpui::{App, AppContext, PathPromptOptions, Task, actions};
use xm_actions::{ActionRegistry, DuplicateActionId};
use xm_plugin_api::{MANIFEST_FILE, Manifest};
use xm_workspace::{Notification, NotificationLevel};

use crate::Plugins;

actions!(
    plugins,
    [
        /// Asks for a plugin folder, installs it and starts it.
        InstallFromFolder,
        /// Stops every plugin and starts it again from its folder.
        ReloadPlugins,
    ]
);

/// Adds the actions of this crate to the registry, so they are in the command palette.
///
/// # Errors
/// If one of the ids is already registered.
pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), DuplicateActionId> {
    registry.register(
        "plugins.install_from_folder",
        "Plugins: Install from Folder...",
        InstallFromFolder,
    )?;
    registry.register("plugins.reload", "Plugins: Reload Plugins", ReloadPlugins)
}

/// What the two actions do. Called once, by `init_in`.
pub(crate) fn handle_actions(cx: &mut App) {
    cx.on_action(|_: &InstallFromFolder, cx| {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Install".into()),
        });
        cx.spawn(async move |cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            if let Ok(installing) = cx.update(|cx| install_from_folder(folder, cx)) {
                installing.await;
            }
        })
        .detach();
    });
    cx.on_action(|_: &ReloadPlugins, cx| reload(cx));
}

fn tell(level: NotificationLevel, text: String, cx: &mut App) {
    xm_workspace::notify(Notification::new(level, "Plugins", text), cx);
}

/// Installs the plugin of `source` and starts it, in place of the one with the same id if it
/// is running: its manifest and its component are copied into the plugins folder, under the
/// plugin's id. A folder that does not hold a plugin is refused with a notification, and so
/// is one whose plugin then fails to start. The task ends when the files are in place; the
/// plugin is started in the background.
pub fn install_from_folder(source: PathBuf, cx: &mut App) -> Task<()> {
    let plugins = cx.global::<Plugins>();
    let Some(plugins_dir) = plugins
        .plugins_dir
        .clone()
        .filter(|_| plugins.runtime.is_some())
    else {
        let text = "There is no plugins folder on this system to install into.";
        tell(NotificationLevel::Error, text.into(), cx);
        return Task::ready(());
    };
    let running: Vec<(String, PathBuf)> = plugins
        .active
        .iter()
        .map(|plugin| (plugin.manifest.id.clone(), plugin.folder.clone()))
        .collect();
    let copying = cx.background_spawn(async move { copy_plugin(&source, &plugins_dir, &running) });
    cx.spawn(async move |cx| {
        let copied = copying.await;
        let _ = cx.update(|cx| match copied {
            Ok((manifest, folder)) => {
                let plugins = cx.global_mut::<Plugins>();
                plugins.problems.retain(|problem| problem.folder != folder);
                if let Some(runtime) = &plugins.runtime {
                    // Nothing happens if it is not running.
                    runtime.unload(&manifest.id);
                    runtime.load(folder);
                }
                let text = format!("Installed {} {}.", manifest.name, manifest.version);
                tell(NotificationLevel::Info, text, cx);
            }
            Err(error) => tell(NotificationLevel::Error, error, cx),
        });
    })
}

/// Checks that `source` holds a plugin and copies it where it is installed: the folder the
/// plugin with that id runs from, or `<plugins_dir>/<plugin id>`. Only the manifest and the
/// files it names are copied (the component, the icons, the grammars and their queries): a
/// plugin's folder is often its whole crate, build folder included.
fn copy_plugin(
    source: &Path,
    plugins_dir: &Path,
    running: &[(String, PathBuf)],
) -> Result<(Manifest, PathBuf), String> {
    let not_installed =
        |reason: String| format!("{} was not installed: {reason}", source.display());
    let manifest_file = source.join(MANIFEST_FILE);
    let text = fs::read_to_string(&manifest_file)
        .map_err(|error| not_installed(format!("cannot read {MANIFEST_FILE}: {error}")))?;
    let manifest = Manifest::parse(&text).map_err(|error| not_installed(error.to_string()))?;
    if let Some(entry) = manifest
        .entry
        .as_ref()
        .filter(|it| !source.join(it).is_file())
    {
        let reason = format!(
            "its component {} does not exist (has the plugin been built?)",
            entry.display()
        );
        return Err(not_installed(reason));
    }

    // What the manifest names besides the component: icons, grammars and their queries.
    let files = || manifest.entry.iter().chain(manifest.files());
    if let Some(file) = manifest.files().find(|file| !source.join(file).is_file()) {
        let reason = format!("its file {} does not exist", file.display());
        return Err(not_installed(reason));
    }

    let installed = running.iter().find(|(id, _)| *id == manifest.id);
    let folder = installed.map_or_else(
        || plugins_dir.join(&manifest.id),
        |(_, folder)| folder.clone(),
    );
    // Already where it runs from (a plugins folder set up for development): nothing to copy.
    let in_place =
        fs::canonicalize(&folder).is_ok_and(|folder| fs::canonicalize(source).ok() == Some(folder));
    if !in_place {
        let copy = || -> std::io::Result<()> {
            for file in files() {
                let copy = folder.join(file);
                fs::create_dir_all(copy.parent().unwrap_or(&folder))?;
                fs::copy(source.join(file), copy)?;
            }
            fs::copy(&manifest_file, folder.join(MANIFEST_FILE))?;
            Ok(())
        };
        copy().map_err(|error| {
            not_installed(format!("cannot write to {}: {error}", folder.display()))
        })?;
    }
    Ok((manifest, folder))
}

/// Stops every running plugin and starts it again from its folder, so a component that was
/// rebuilt runs without restarting the IDE. Folders that had a problem, and folders new in
/// the plugins folder, are tried too.
pub fn reload(cx: &mut App) {
    let plugins = cx.global_mut::<Plugins>();
    let (Some(runtime), Some(plugins_dir)) = (&plugins.runtime, &plugins.plugins_dir) else {
        tell(
            NotificationLevel::Info,
            "There are no plugins to reload.".into(),
            cx,
        );
        return;
    };
    let mut folders = Vec::new();
    for plugin in &plugins.active {
        runtime.unload(&plugin.manifest.id);
        folders.push(plugin.folder.clone());
    }
    let others = plugins.problems.drain(..).map(|problem| problem.folder);
    for folder in others.chain(xm_plugin_host::discover(plugins_dir)) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    let count = folders.len();
    for folder in folders {
        runtime.load(folder);
    }
    let text = match count {
        0 => "There are no plugins to reload.".to_owned(),
        1 => "Reloading 1 plugin.".to_owned(),
        _ => format!("Reloading {count} plugins."),
    };
    tell(NotificationLevel::Info, text, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_that_is_only_files_is_copied_with_its_grammars() {
        let root = std::env::temp_dir().join(format!("xmide-install-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (source, plugins) = (root.join("source"), root.join("plugins"));
        fs::create_dir_all(source.join("queries")).unwrap();
        let manifest = r#"
id = "acme.toml"
name = "TOML"
version = "0.1.0"
api_version = "0.1"

[[contributes.languages]]
id = "toml"
patterns = ["*.toml"]
grammar = "toml.wasm"
highlights = "queries/highlights.scm"
"#;
        fs::write(source.join(MANIFEST_FILE), manifest).unwrap();
        fs::write(source.join("toml.wasm"), "grammar").unwrap();
        fs::write(source.join("notes.txt"), "not named").unwrap();

        // A file the manifest names is missing: said, and nothing is installed.
        let refused = copy_plugin(&source, &plugins, &[]).unwrap_err();
        assert!(
            refused.ends_with("its file queries/highlights.scm does not exist"),
            "{refused}"
        );
        assert!(!plugins.exists());

        fs::write(source.join("queries/highlights.scm"), "query").unwrap();
        let (manifest, folder) = copy_plugin(&source, &plugins, &[]).unwrap();
        assert_eq!(
            (manifest.id.as_str(), &folder),
            ("acme.toml", &plugins.join("acme.toml"))
        );
        let read = |file: &str| fs::read_to_string(folder.join(file)).ok();
        assert_eq!(read("toml.wasm").as_deref(), Some("grammar"));
        assert_eq!(read("queries/highlights.scm").as_deref(), Some("query"));
        assert!(folder.join(MANIFEST_FILE).is_file());
        assert_eq!(read("notes.txt"), None);
        fs::remove_dir_all(&root).unwrap();
    }
}
