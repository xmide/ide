//! Installing a plugin from a folder and reloading the plugins, while the IDE runs.

use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
};

use gpui::{
    App, AppContext, AsyncApp, BorrowAppContext, PathPromptOptions, PromptLevel, Task, Window,
    actions,
};
use xm_actions::{ActionRegistry, DuplicateActionId};
use xm_plugin_api::{Capability, MANIFEST_FILE, Manifest};
use xm_workspace::{InstalledPlugin, Notification, NotificationLevel};

use crate::{ActivePlugin, Plugins};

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
/// is one whose plugin then fails to start. The user is asked first if it declares
/// capabilities they have not allowed it (decision-80); if they refuse, nothing changes. The
/// task ends when the files are in place; the plugin is started in the background.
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
    let running = plugins.active.clone();
    let checking = cx.background_spawn(async move { check_plugin(source, &plugins_dir, &running) });
    cx.spawn(async move |cx| {
        let copied = match checking.await {
            Ok(checked) => match allowed(&checked, cx).await {
                Ok(true) => {
                    cx.background_spawn(async move { copy_plugin(checked) })
                        .await
                }
                Ok(false) => return,
                Err(reason) => Err(not_installed(&checked.source, &reason)),
            },
            Err(error) => Err(error),
        };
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

/// The plugins in the plugins folder, also those that are not running, by id.
pub(crate) fn installed(cx: &App) -> Vec<InstalledPlugin> {
    let folder = cx.global::<Plugins>().plugins_dir.as_ref();
    let folders = folder.and_then(|folder| fs::read_dir(folder).ok());
    let manifest = |folder: fs::DirEntry| {
        let text = fs::read_to_string(folder.path().join(MANIFEST_FILE)).ok()?;
        Manifest::parse(&text).ok()
    };
    let manifests = folders.into_iter().flatten().flatten().filter_map(manifest);
    let mut all: Vec<_> = manifests
        .map(|it| InstalledPlugin {
            id: it.id.to_string(),
            name: it.name.to_string(),
            version: it.version.to_string(),
        })
        .collect();
    all.sort_by(|a, b| a.id.cmp(&b.id));
    all.dedup_by(|a, b| a.id == b.id);
    all
}

/// A plugin that can be installed, and what the user has to say first.
struct CheckedPlugin {
    source: PathBuf,
    manifest: Manifest,
    /// The text of the manifest: what is installed is what the user was asked about, also
    /// if the file has changed by then.
    manifest_text: String,
    /// Where it is installed.
    folder: PathBuf,
    /// Whether it takes the place of one that is installed.
    is_update: bool,
    /// The capabilities it declares that the one installed does not.
    asks_for: Vec<Capability>,
}

fn not_installed(source: &Path, reason: &str) -> String {
    format!("{} was not installed: {reason}", source.display())
}

/// Checks that `source` holds a plugin, and finds where it is installed: the folder the
/// plugin with that id runs from, or `<plugins_dir>/<plugin id>`. Changes nothing.
fn check_plugin(
    source: PathBuf,
    plugins_dir: &Path,
    running: &[ActivePlugin],
) -> Result<CheckedPlugin, String> {
    let not_installed = |reason: String| not_installed(&source, &reason);
    let manifest_text = fs::read_to_string(source.join(MANIFEST_FILE))
        .map_err(|error| not_installed(format!("cannot read {MANIFEST_FILE}: {error}")))?;
    let manifest =
        Manifest::parse(&manifest_text).map_err(|error| not_installed(error.to_string()))?;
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
    if let Some(file) = manifest.files().find(|file| !source.join(file).is_file()) {
        let reason = format!("its file {} does not exist", file.display());
        return Err(not_installed(reason));
    }

    // What the user allowed is what the installed manifest declares: nothing else keeps it.
    let runs = running.iter().find(|it| it.manifest.id == manifest.id);
    let folder = runs.map_or_else(|| plugins_dir.join(&manifest.id), |it| it.folder.clone());
    let installed = runs.map(|it| it.manifest.clone()).or_else(|| {
        let text = fs::read_to_string(folder.join(MANIFEST_FILE)).ok()?;
        Manifest::parse(&text).ok()
    });
    let allowed = installed.as_ref().map_or(&[][..], |it| &it.capabilities);
    let mut asks_for = manifest.capabilities.clone();
    asks_for.retain(|capability| !allowed.contains(capability));
    Ok(CheckedPlugin {
        is_update: installed.is_some(),
        source,
        manifest,
        manifest_text,
        folder,
        asks_for,
    })
}

/// What a capability lets the plugin of `manifest` do, for the user.
fn in_words(capability: Capability, manifest: &Manifest) -> Cow<'static, str> {
    let words = match capability {
        Capability::Fs => "Read and change files outside the folders you open",
        Capability::Process => "Run programs, which can do all that you can on this computer",
        Capability::Network => "Use the network",
        Capability::Text => {
            let given = "Be given the text of the files you write in, to suggest what comes next";
            let has = |capability| manifest.capabilities.contains(&capability);
            let also = match (has(Capability::Process), has(Capability::Network)) {
                (true, true) => "runs programs and uses the network",
                (true, false) => "runs programs",
                (false, true) => "uses the network",
                (false, false) => return given.into(),
            };
            return format!("{given}. It also {also}, so it can send that text elsewhere").into();
        }
    };
    words.into()
}

/// The name of a plugin as it is put in the question: on one line and not long, so that a name
/// cannot pass for the rest of it.
fn in_question(name: &str) -> String {
    const MAX_LENGTH: usize = 60;
    let line = name.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(MAX_LENGTH) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

/// Asks the user to allow what the plugin asks for, if anything: whether it is installed.
///
/// # Errors
/// If there is no window to ask in.
async fn allowed(plugin: &CheckedPlugin, cx: &mut AsyncApp) -> Result<bool, String> {
    if plugin.asks_for.is_empty() {
        return Ok(true);
    }
    let id = &plugin.manifest.id;
    let name = in_question(&plugin.manifest.name);
    let (message, what, button) = match plugin.is_update {
        true => (format!("Update '{name}'?"), "now also asks to", "Update"),
        false => (format!("Install '{name}'?"), "asks to", "Install"),
    };
    let mut asks_for = plugin.asks_for.clone();
    // Allowed before, but what is new can send it.
    let can_send = |it: &Capability| matches!(it, Capability::Process | Capability::Network);
    let has_text = plugin.manifest.capabilities.contains(&Capability::Text);
    if has_text && asks_for.iter().any(can_send) && !asks_for.contains(&Capability::Text) {
        asks_for.push(Capability::Text);
    }
    let asked: Vec<_> = asks_for
        .iter()
        .map(|it| in_words(*it, &plugin.manifest))
        .collect();
    let detail = format!("The plugin {id} {what}:\n\n• {}", asked.join("\n• "));
    let answer = cx
        .update(|cx| {
            let window = cx
                .active_window()
                .or_else(|| cx.windows().into_iter().next())?;
            let ask = |_, window: &mut Window, cx: &mut App| {
                let buttons = [button, "Cancel"];
                window.prompt(PromptLevel::Warning, &message, Some(&detail), &buttons, cx)
            };
            window.update(cx, ask).ok()
        })
        .ok()
        .flatten()
        .ok_or("there is no window to ask in whether it may do what it asks for")?;
    // The index of the button, in the order given above.
    Ok(answer.await == Ok(0))
}

/// Copies the plugin where it is installed. Only the manifest and the files it names are
/// copied (the component, the icons, the grammars and their queries): a plugin's folder is
/// often its whole crate, build folder included.
fn copy_plugin(plugin: CheckedPlugin) -> Result<(Manifest, PathBuf), String> {
    let CheckedPlugin {
        source,
        manifest,
        manifest_text,
        folder,
        ..
    } = plugin;
    // Already where it runs from (a plugins folder set up for development): nothing to copy.
    let in_place = fs::canonicalize(&folder)
        .is_ok_and(|folder| fs::canonicalize(&source).ok() == Some(folder));
    if !in_place {
        let copy = || -> std::io::Result<()> {
            for file in manifest.entry.iter().chain(manifest.files()) {
                let copy = folder.join(file);
                fs::create_dir_all(copy.parent().unwrap_or(&folder))?;
                fs::copy(source.join(file), copy)?;
            }
            fs::create_dir_all(&folder)?;
            fs::write(folder.join(MANIFEST_FILE), manifest_text)
        };
        copy().map_err(|error| {
            let reason = format!("cannot write to {}: {error}", folder.display());
            not_installed(&source, &reason)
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
        runtime.load(folder.clone());
        plugins.reloading.push(folder);
    }
    cx.update_global::<Plugins, _>(|plugins, cx| plugins.tell_loading(cx));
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
        let check = || check_plugin(source.clone(), &plugins, &[]);
        let refused = check().err().unwrap();
        assert!(
            refused.ends_with("its file queries/highlights.scm does not exist"),
            "{refused}"
        );
        assert!(!plugins.exists());

        fs::write(source.join("queries/highlights.scm"), "query").unwrap();
        let (manifest, folder) = copy_plugin(check().unwrap()).unwrap();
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

    #[test]
    fn the_name_of_a_plugin_cannot_pass_for_the_question() {
        assert_eq!(in_question("WebAssembly Tools"), "WebAssembly Tools");
        assert_eq!(in_question("Tools'?\n\nIt is  safe"), "Tools'? It is safe");
        let long = in_question(&"é".repeat(61));
        assert_eq!(long, format!("{}…", "é".repeat(60)));
    }

    #[test]
    fn who_is_given_text_is_said_with_what_can_send_it() {
        let words = |capabilities: &str| {
            let manifest = format!(
                "id = \"acme.tools\"\nname = \"Tools\"\nversion = \"0.1.0\"\n\
                 api_version = \"0.1\"\ncapabilities = [\"text\"{capabilities}]\n"
            );
            in_words(Capability::Text, &Manifest::parse(&manifest).unwrap()).into_owned()
        };
        assert!(words("").ends_with("to suggest what comes next"));
        assert!(words(", \"fs\"").ends_with("to suggest what comes next"));
        for (capabilities, also) in [
            (", \"process\"", "runs programs"),
            (", \"network\"", "uses the network"),
            (
                ", \"process\", \"network\"",
                "runs programs and uses the network",
            ),
        ] {
            let end = format!(". It also {also}, so it can send that text elsewhere");
            assert!(words(capabilities).ends_with(&end), "{capabilities}");
        }
    }

    #[test]
    fn a_plugin_asks_only_for_what_the_installed_one_does_not_declare() {
        let root = std::env::temp_dir().join(format!("xmide-asks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (source, plugins) = (root.join("source"), root.join("plugins"));
        fs::create_dir_all(&source).unwrap();
        let check = |capabilities: &str, running: &[ActivePlugin]| {
            let manifest = format!(
                "id = \"acme.tools\"\nname = \"Tools\"\nversion = \"0.1.0\"\n\
                 api_version = \"0.1\"\ncapabilities = [{capabilities}]\n"
            );
            fs::write(source.join(MANIFEST_FILE), manifest).unwrap();
            check_plugin(source.clone(), &plugins, running).unwrap()
        };
        let asked = |plugin: &CheckedPlugin| (plugin.is_update, plugin.asks_for.clone());

        assert_eq!(asked(&check("", &[])), (false, vec![]));
        let first = check("\"process\"", &[]);
        assert_eq!(asked(&first), (false, vec![Capability::Process]));

        // What is copied is what was asked about, not what the file says by then.
        check("\"process\", \"fs\"", &[]);
        let (manifest, folder) = copy_plugin(first).unwrap();
        let again = check("\"process\"", &[]);
        assert_eq!(asked(&again), (true, vec![]));
        let more = check("\"process\", \"network\"", &[]);
        assert_eq!(asked(&more), (true, vec![Capability::Network]));

        // While it runs, what counts is what it was started with, wherever its folder is.
        fs::remove_dir_all(&plugins).unwrap();
        let running = [ActivePlugin { manifest, folder }];
        assert_eq!(asked(&check("\"process\"", &running)), (true, vec![]));
        fs::remove_dir_all(&root).unwrap();
    }
}
