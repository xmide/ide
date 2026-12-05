//! Runs xmide plugins: WebAssembly components of the `xmide:plugin/plugin` world
//! (`xm_plugin_api/wit`), executed with wasmtime.
//!
//! A [`PluginHost`] loads a plugin folder into a [`Plugin`], whose exports the IDE calls. What
//! the plugin calls back (`log`, `show-message`, `update-view`) goes to the [`HostHandler`]
//! given at load time. A plugin is isolated: it gets an empty WASI context, so it has no files,
//! environment, arguments, network or standard streams.
//!
//! No GPUI here: calls are synchronous and the embedder chooses the thread.

use std::{
    fmt, fs,
    path::{Path, PathBuf},
};

use wasmtime::{
    Engine, Store,
    component::{Component, HasSelf, Linker, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
use xm_plugin_api::{MANIFEST_FILE, Manifest, ManifestError};

// Generated code: not ours to lint.
#[allow(clippy::all)]
mod bindings {
    wasmtime::component::bindgen!({
        world: "plugin",
        path: "../xm_plugin_api/wit",
    });
}

pub use bindings::xmide::plugin::host::{LogLevel, MessageLevel};

/// The types of a view's UI tree, its patches and its events, as the host sees them.
pub mod view {
    pub use super::bindings::xmide::plugin::view::{
        Event, InputChange, Node, NodeId, NodeKind, Patch, TextInput, Tree,
    };
}

/// Receives what a plugin asks of the IDE. One handler per loaded plugin; every call names the
/// plugin by its manifest id.
pub trait HostHandler: Send + 'static {
    /// A line for the IDE's log.
    fn log(&mut self, plugin_id: &str, level: LogLevel, message: &str);

    /// A short message to show to the user.
    fn show_message(&mut self, plugin_id: &str, level: MessageLevel, message: &str);

    /// Changes to the tree of one of the plugin's views.
    fn update_view(&mut self, plugin_id: &str, view_id: &str, patches: Vec<view::Patch>);
}

/// Why a plugin could not be loaded or a call to it failed.
#[derive(Debug)]
pub enum PluginError {
    /// The manifest is missing or cannot be read.
    ManifestUnreadable {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The manifest is not a valid `xmide-plugin.toml`.
    Manifest {
        path: PathBuf,
        source: ManifestError,
    },
    /// The entry file is missing, is not a component, or is not of the plugin world.
    Component { path: PathBuf, reason: String },
    /// The plugin's code failed while running (a panic, an out-of-bounds access...). The plugin
    /// is in an unknown state and must not be called again.
    Trap { plugin_id: String, reason: String },
    /// The command ran and reported an error: a message for the user.
    Command { plugin_id: String, message: String },
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ManifestUnreadable { path, source } => {
                write!(f, "cannot read {}: {source}", path.display())
            }
            Self::Manifest { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Component { path, reason } => {
                write!(
                    f,
                    "cannot load plugin component {}: {reason}",
                    path.display()
                )
            }
            Self::Trap { plugin_id, reason } => write!(f, "plugin {plugin_id} crashed: {reason}"),
            Self::Command { plugin_id, message } => write!(f, "{plugin_id}: {message}"),
        }
    }
}

impl std::error::Error for PluginError {}

/// What a plugin's instance can reach: its handler and an empty WASI context.
struct State {
    plugin_id: String,
    handler: Box<dyn HostHandler>,
    wasi: WasiCtx,
    table: ResourceTable,
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl bindings::xmide::plugin::view::Host for State {}

impl bindings::xmide::plugin::host::Host for State {
    fn log(&mut self, level: LogLevel, message: String) {
        self.handler.log(&self.plugin_id, level, &message);
    }

    fn show_message(&mut self, level: MessageLevel, message: String) {
        self.handler.show_message(&self.plugin_id, level, &message);
    }

    fn update_view(&mut self, view_id: String, patches: Vec<view::Patch>) {
        self.handler.update_view(&self.plugin_id, &view_id, patches);
    }
}

/// Loads plugins. Holds what they share (the compiler and the host functions), so create one
/// and keep it.
pub struct PluginHost {
    engine: Engine,
    linker: Linker<State>,
}

impl PluginHost {
    /// # Panics
    /// If the host functions cannot be registered, which would be a bug in this crate.
    #[must_use]
    pub fn new() -> Self {
        let engine = Engine::default();
        let mut linker = Linker::new(&engine);
        // Rust plugins use std, which imports WASI. What WASI can reach is decided by each
        // plugin's context (see `load`), not here.
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker).expect("WASI links");
        bindings::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            .expect("the host interface links");
        Self { engine, linker }
    }

    /// Loads the plugin in `folder`: reads its manifest, compiles its entry component and
    /// instantiates it. Does not call `activate`.
    ///
    /// # Errors
    /// See [`PluginError`]; load errors name the file that is wrong.
    pub fn load(
        &self,
        folder: &Path,
        handler: Box<dyn HostHandler>,
    ) -> Result<Plugin, PluginError> {
        let manifest_path = folder.join(MANIFEST_FILE);
        let text = fs::read_to_string(&manifest_path).map_err(|source| {
            PluginError::ManifestUnreadable {
                path: manifest_path.clone(),
                source,
            }
        })?;
        let manifest = Manifest::parse(&text).map_err(|source| PluginError::Manifest {
            path: manifest_path,
            source,
        })?;

        let entry = manifest.entry_path(folder);
        let component_error = |error: wasmtime::Error| PluginError::Component {
            path: entry.clone(),
            reason: format!("{error:#}"),
        };
        let component = Component::from_file(&self.engine, &entry).map_err(component_error)?;
        let state = State {
            plugin_id: manifest.id.clone(),
            handler,
            // Nothing granted: no preopened folders, environment, arguments, network or stdio.
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
        };
        let mut store = Store::new(&self.engine, state);
        let exports = bindings::Plugin::instantiate(&mut store, &component, &self.linker)
            .map_err(component_error)?;

        Ok(Plugin {
            manifest,
            store,
            exports,
        })
    }
}

impl Default for PluginHost {
    fn default() -> Self {
        Self::new()
    }
}

/// A loaded plugin: one instance of its component.
pub struct Plugin {
    manifest: Manifest,
    store: Store<State>,
    exports: bindings::Plugin,
}

impl Plugin {
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Calls the plugin's `activate`. Call it once, before anything else.
    ///
    /// # Errors
    /// [`PluginError::Trap`] if the plugin's code failed.
    pub fn activate(&mut self) -> Result<(), PluginError> {
        let result = self.exports.call_activate(&mut self.store);
        result.map_err(|error| self.trap(&error))
    }

    /// Runs one of the plugin's commands; `id` is the command id as written in the manifest.
    ///
    /// # Errors
    /// [`PluginError::Command`] if the command reported an error, [`PluginError::Trap`] if the
    /// plugin's code failed.
    pub fn run_command(&mut self, id: &str) -> Result<(), PluginError> {
        let result = self.exports.call_run_command(&mut self.store, id);
        result
            .map_err(|error| self.trap(&error))?
            .map_err(|message| PluginError::Command {
                plugin_id: self.manifest.id.clone(),
                message,
            })
    }

    fn trap(&self, error: &wasmtime::Error) -> PluginError {
        PluginError::Trap {
            plugin_id: self.manifest.id.clone(),
            reason: format!("{error:#}"),
        }
    }
}
