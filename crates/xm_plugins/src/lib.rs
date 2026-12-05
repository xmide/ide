//! The installed plugins, as the IDE's UI thread sees them.
//!
//! [`init`] starts the plugin thread (`xm_plugin_host::PluginRuntime`) and returns at once:
//! plugins are loaded and activated in the background, and everything that happens there
//! arrives here as messages, applied to the [`Plugins`] global on the UI thread. No plugin
//! code ever runs on the UI thread.
//!
//! A plugin's commands become actions named `<plugin id>.<command id>`: they are listed in the
//! command palette, get their default key if it is free, and run on the plugin thread. What
//! a plugin has to tell the user (`show-message`, a command that failed) is a notification.

use std::path::PathBuf;

use gpui::{Action, App, BorrowAppContext, Global};
use xm_actions::{ActionRegistry, Keymap};
use xm_plugin_api::Manifest;
use xm_plugin_host::{MessageLevel, PluginEvent, PluginRuntime};
use xm_workspace::{Notification, NotificationLevel};

/// Runs a command of a plugin. One value per contributed command is registered in the
/// [`ActionRegistry`] under `<plugin id>.<command id>`.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = plugins, no_json)]
pub struct RunPluginCommand {
    pub plugin_id: String,
    /// The command id as written in the plugin's manifest.
    pub command_id: String,
}

/// A plugin that is loaded and activated.
#[derive(Clone, Debug)]
pub struct ActivePlugin {
    pub manifest: Manifest,
    pub folder: PathBuf,
}

/// A plugin folder that could not be loaded or activated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginProblem {
    pub folder: PathBuf,
    pub error: String,
}

/// The state of the installed plugins. A global: `cx.global::<Plugins>()`.
#[derive(Default)]
pub struct Plugins {
    /// `None` when there is no plugins folder on this system or the plugin thread did not
    /// start.
    runtime: Option<PluginRuntime>,
    active: Vec<ActivePlugin>,
    problems: Vec<PluginProblem>,
    ready: bool,
}

impl Global for Plugins {}

impl Plugins {
    /// The plugins that are running, in the order they were activated.
    #[must_use]
    pub fn active(&self) -> &[ActivePlugin] {
        &self.active
    }

    /// The plugin folders that are not running, each with the reason.
    #[must_use]
    pub fn problems(&self) -> &[PluginProblem] {
        &self.problems
    }

    /// Whether every plugin found at startup is now in [`active`](Self::active) or in
    /// [`problems`](Self::problems).
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// Asks a plugin to run one of its commands, on the plugin thread. Returns at once; an
    /// error is reported when the command ends.
    pub fn run_command(&self, plugin_id: &str, command_id: &str) {
        if let Some(runtime) = &self.runtime {
            runtime.run_command(plugin_id, command_id);
        }
    }

    /// The name a plugin shows to the user: its manifest name, or its id if it is not running.
    fn display_name(&self, plugin_id: &str) -> String {
        let plugin = self
            .active
            .iter()
            .find(|plugin| plugin.manifest.id == plugin_id);
        plugin.map_or_else(
            || plugin_id.to_owned(),
            |plugin| plugin.manifest.name.clone(),
        )
    }

    /// Applies one message from the plugin thread.
    fn apply(&mut self, event: PluginEvent, cx: &mut App) {
        match event {
            PluginEvent::Activated { manifest, folder } => {
                register_commands(&manifest, cx);
                self.active.push(ActivePlugin { manifest, folder });
            }
            PluginEvent::Problem { folder, error } => {
                eprintln!("xmide: plugin in {} not started: {error}", folder.display());
                let text = format!(
                    "The plugin in {} was not started: {error}",
                    folder.display()
                );
                let notification = Notification::new(NotificationLevel::Error, "Plugins", text);
                xm_workspace::notify(notification, cx);
                self.problems.push(PluginProblem { folder, error });
            }
            PluginEvent::Ready => self.ready = true,
            PluginEvent::Log {
                plugin_id,
                level,
                message,
            } => eprintln!("xmide: [{plugin_id}] {level:?}: {message}"),
            PluginEvent::Message {
                plugin_id,
                level,
                message,
            } => {
                let level = match level {
                    MessageLevel::Info => NotificationLevel::Info,
                    MessageLevel::Warning => NotificationLevel::Warning,
                    MessageLevel::Error => NotificationLevel::Error,
                };
                let source = self.display_name(&plugin_id);
                xm_workspace::notify(Notification::new(level, source, message), cx);
            }
            PluginEvent::CommandFinished {
                plugin_id,
                command_id,
                result,
            } => {
                // The error says which it was: the command's own message, or that the plugin
                // crashed or was stopped.
                if let Err(error) = result {
                    eprintln!("xmide: [{plugin_id}] command {command_id} failed: {error}");
                    let source = self.display_name(&plugin_id);
                    let notification = Notification::new(NotificationLevel::Error, source, error);
                    xm_workspace::notify(notification, cx);
                }
            }
            PluginEvent::ViewEventFailed {
                plugin_id,
                view_id,
                error,
            } => {
                eprintln!("xmide: [{plugin_id}] view {view_id} failed: {error}");
                let source = self.display_name(&plugin_id);
                let notification = Notification::new(NotificationLevel::Error, source, error);
                xm_workspace::notify(notification, cx);
            }
            // Nothing shows plugin views yet (TASK-17.4).
            PluginEvent::ViewUpdate { .. } | PluginEvent::ViewRendered { .. } => {}
        }
    }
}

/// Makes the commands of a plugin that was just activated into actions: registered under
/// `<plugin id>.<command id>` with their title, so the command palette lists them, and bound
/// to their default key when it is valid and free. A command that cannot be registered or a
/// key that cannot be bound is reported to the user; the plugin stays active.
fn register_commands(manifest: &Manifest, cx: &mut App) {
    let warn = |text: String, cx: &mut App| {
        eprintln!("xmide: [{}] {text}", manifest.id);
        let notification =
            Notification::new(NotificationLevel::Warning, manifest.name.clone(), text);
        xm_workspace::notify(notification, cx);
    };
    for command in &manifest.commands {
        let action_id = format!("{}.{}", manifest.id, command.id);
        let action = RunPluginCommand {
            plugin_id: manifest.id.clone(),
            command_id: command.id.clone(),
        };
        let registered = cx.update_global::<ActionRegistry, _>(|registry, _| {
            registry.register(action_id.clone(), command.title.clone(), action.clone())
        });
        if let Err(error) = registered {
            warn(
                format!("The command \"{}\" was not added: {error}.", command.title),
                cx,
            );
            continue;
        }
        let Some(key) = &command.key else { continue };
        let bound = cx.update_global::<Keymap, _>(|keymap, cx| {
            keymap.bind_unused(key.clone(), action_id, Box::new(action), cx)
        });
        if let Err(error) = bound {
            let title = &command.title;
            warn(format!("The key for \"{title}\" was not set: {error}."), cx);
        }
    }
}

/// Sets the [`Plugins`] global and starts loading the plugins of the user's plugins folder in
/// the background. The [`ActionRegistry`] and [`Keymap`] globals must be set before.
pub fn init(cx: &mut App) {
    let (sender, events) = async_channel::unbounded();
    let runtime = xm_plugin_host::plugins_dir().and_then(|folder| {
        // The receiver lives as long as the application, so sending only fails at exit.
        let on_event = move |event| drop(sender.send_blocking(event));
        PluginRuntime::start(folder, on_event)
            .inspect_err(|error| eprintln!("xmide: cannot start the plugin thread: {error}"))
            .ok()
    });
    // A plugin command, from the palette or its key: handed to the plugin thread.
    cx.on_action(|action: &RunPluginCommand, cx| {
        cx.global::<Plugins>()
            .run_command(&action.plugin_id, &action.command_id);
    });
    cx.set_global(Plugins {
        // Without a runtime nothing will ever be reported: there is nothing to wait for.
        ready: runtime.is_none(),
        runtime,
        ..Plugins::default()
    });

    cx.spawn(async move |cx| {
        while let Ok(event) = events.recv().await {
            let applied = cx.update(|cx| {
                cx.update_global::<Plugins, _>(|plugins, cx| plugins.apply(event, cx));
            });
            if applied.is_err() {
                break;
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, actions};
    use xm_workspace::NotificationCenter;

    use super::*;

    actions!(plugins_test, [Core]);

    const MANIFEST: &str = r#"
        id = "acme.hello"
        name = "Hello"
        version = "1.0.0"
        api_version = "0.1"
        entry = "hello.wasm"

        [[contributes.commands]]
        id = "greet"
        title = "Hello: Greet"
        key = "cmd-alt-g"

        [[contributes.commands]]
        id = "taken"
        title = "Hello: Taken"
        key = "cmd-b"

        [[contributes.commands]]
        id = "odd"
        title = "Hello: Odd"
        key = "cmd-nope-g"
    "#;

    fn apply(event: PluginEvent, cx: &mut TestAppContext) {
        cx.update(|cx| cx.update_global::<Plugins, _>(|plugins, cx| plugins.apply(event, cx)));
    }

    /// The notifications on screen, as `level source: text`.
    fn notifications(cx: &mut TestAppContext) -> Vec<String> {
        cx.update(|cx| {
            let center = NotificationCenter::global(cx);
            let center = center.read(cx);
            let line = |(_, shown): (u64, &Notification)| {
                format!("{:?} {}: {}", shown.level, shown.source, shown.text)
            };
            center.shown().map(line).collect()
        })
    }

    #[gpui::test]
    fn commands_become_actions_and_messages_become_notifications(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let mut registry = ActionRegistry::new();
            registry.register("core.thing", "Core Thing", Core).unwrap();
            let keymap = Keymap::new().bind("cmd-b", "core.thing");
            keymap.install(&registry, cx).unwrap();
            cx.set_global(registry);
            cx.set_global(keymap);
            cx.set_global(Plugins::default());
        });

        let manifest = Manifest::parse(MANIFEST).unwrap();
        let folder = PathBuf::from("/plugins/hello");
        apply(PluginEvent::Activated { manifest, folder }, cx);

        // Every command is an action with its title; the free key is bound, the others are
        // reported and their commands kept.
        cx.update(|cx| {
            let registry = cx.global::<ActionRegistry>();
            let entry = registry
                .get("acme.hello.greet")
                .expect("the command is an action");
            assert_eq!(entry.title().as_ref(), "Hello: Greet");
            let action = entry.build();
            let action = action.as_any().downcast_ref::<RunPluginCommand>().unwrap();
            assert_eq!(
                (action.plugin_id.as_str(), action.command_id.as_str()),
                ("acme.hello", "greet")
            );
            assert!(registry.get("acme.hello.taken").is_some());
            assert!(registry.get("acme.hello.odd").is_some());

            let keymap = cx.global::<Keymap>();
            assert_eq!(
                keymap.keystrokes_for("acme.hello.greet"),
                Some(&"cmd-alt-g".into())
            );
            assert_eq!(keymap.keystrokes_for("acme.hello.taken"), None);
            assert_eq!(keymap.keystrokes_for("core.thing"), Some(&"cmd-b".into()));
            assert_eq!(cx.global::<Plugins>().active().len(), 1);
        });
        assert_eq!(
            notifications(cx),
            [
                "Warning Hello: The key for \"Hello: Taken\" was not set: `cmd-b` is already used by `core.thing`.",
                "Warning Hello: The key for \"Hello: Odd\" was not set: `cmd-nope-g` is not a valid keystroke.",
            ]
        );

        // What the plugin says, and a command that fails, are shown under the plugin's name.
        let plugin_id = || "acme.hello".to_owned();
        let message = PluginEvent::Message {
            plugin_id: plugin_id(),
            level: MessageLevel::Warning,
            message: "Careful".into(),
        };
        apply(message, cx);
        for result in [
            Ok(()),
            Err("plugin acme.hello crashed: unreachable".to_owned()),
        ] {
            let finished = PluginEvent::CommandFinished {
                plugin_id: plugin_id(),
                command_id: "greet".into(),
                result,
            };
            apply(finished, cx);
        }
        assert_eq!(
            notifications(cx)[2..],
            [
                "Warning Hello: Careful",
                "Error Hello: plugin acme.hello crashed: unreachable",
            ]
        );
    }
}
