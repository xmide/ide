//! The installed plugins, as the IDE's UI thread sees them.
//!
//! [`init`] starts the plugin thread (`xm_plugin_host::PluginRuntime`) and returns at once:
//! plugins are loaded and activated in the background, and everything that happens there
//! arrives here as messages, applied to the [`Plugins`] global on the UI thread. No plugin
//! code ever runs on the UI thread.

use std::path::PathBuf;

use gpui::{App, BorrowAppContext, Global};
use xm_plugin_api::Manifest;
use xm_plugin_host::{PluginEvent, PluginRuntime};
use xm_workspace::{Notification, NotificationLevel};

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

    /// Applies one message from the plugin thread.
    fn apply(&mut self, event: PluginEvent, cx: &mut App) {
        match event {
            PluginEvent::Activated { manifest, folder } => {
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
            } => eprintln!("xmide: [{plugin_id}] message ({level:?}): {message}"),
            PluginEvent::CommandFinished {
                plugin_id,
                command_id,
                result,
            } => {
                if let Err(error) = result {
                    eprintln!("xmide: [{plugin_id}] command {command_id} failed: {error}");
                }
            }
            // Nothing renders plugin views yet (TASK-17).
            PluginEvent::ViewUpdate { .. } => {}
        }
    }
}

/// Sets the [`Plugins`] global and starts loading the plugins of the user's plugins folder in
/// the background.
pub fn init(cx: &mut App) {
    let (sender, events) = async_channel::unbounded();
    let runtime = xm_plugin_host::plugins_dir().and_then(|folder| {
        // The receiver lives as long as the application, so sending only fails at exit.
        let on_event = move |event| drop(sender.send_blocking(event));
        PluginRuntime::start(folder, on_event)
            .inspect_err(|error| eprintln!("xmide: cannot start the plugin thread: {error}"))
            .ok()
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
