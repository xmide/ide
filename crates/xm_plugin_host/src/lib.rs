//! Runs xmide plugins: WebAssembly components of the `xmide:plugin/plugin` world
//! (`xm_plugin_api/wit`), executed with wasmtime.
//!
//! A [`PluginHost`] loads a plugin folder into a [`Plugin`], whose exports the IDE calls. What
//! the plugin calls back (`log`, `show-message`, `update-view`) goes to the [`HostHandler`]
//! given at load time.
//!
//! A plugin is isolated. It gets an empty WASI context, so it has no files, environment,
//! arguments, network or standard streams, whatever capabilities its manifest declares:
//! capabilities only gate functions of the plugin API. Each call has a time budget and the
//! instance a memory cap ([`Limits`]); a plugin that crashes or overruns is marked failed and
//! not run again.
//!
//! No GPUI here. [`Plugin`] calls are synchronous; the IDE does not make them itself but starts
//! a [`PluginRuntime`], which owns every plugin on one background thread and reports what
//! happens there as [`PluginEvent`]s.
//!
//! [`Sidecars`] runs the processes plugins will ask the host for, and streams their output.

use std::{
    fmt, fs,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use wasmtime::{
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder, Trap,
    component::{Component, HasSelf, Linker, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};
use xm_plugin_api::{MANIFEST_FILE, Manifest, ManifestError};

mod platform;
mod runtime;
mod sidecar;

pub use runtime::{PLUGINS_DIR_VARIABLE, PluginEvent, PluginRuntime, discover, plugins_dir};
pub use sidecar::{OutputStream, SidecarError, SidecarEvent, SidecarId, SidecarSpec, Sidecars};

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

/// How often the clock that enforces [`Limits::call_timeout`] ticks: a call is interrupted at
/// most this long after its budget.
const TICK: Duration = Duration::from_millis(10);

/// What a plugin may use of the machine it runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// How long one call into the plugin may run. Time spent inside the host's own functions
    /// is not interrupted.
    pub call_timeout: Duration,
    /// The most memory, in bytes, the plugin's instance may hold.
    pub max_memory: usize,
}

impl Default for Limits {
    /// Five seconds per call and 256 MiB: generous for glue code, which is what a plugin is
    /// (heavy work belongs in sidecar processes).
    fn default() -> Self {
        Self {
            call_timeout: Duration::from_secs(5),
            max_memory: 256 * 1024 * 1024,
        }
    }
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
    /// The plugin's code failed while running: a panic, an out-of-bounds access, more memory
    /// than [`Limits::max_memory`]... The plugin is now failed.
    Trap { plugin_id: String, reason: String },
    /// A call ran longer than [`Limits::call_timeout`] and was interrupted. The plugin is now
    /// failed.
    Timeout { plugin_id: String, budget: Duration },
    /// The plugin failed earlier (`reason` says how) and was not run. Load it again to use it.
    Failed { plugin_id: String, reason: String },
    /// The command ran and reported an error: a message for the user.
    Command { plugin_id: String, message: String },
    /// A view the plugin's manifest does not declare was asked for. The plugin was not
    /// called and stays usable.
    UnknownView { plugin_id: String, view_id: String },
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
            Self::Timeout { plugin_id, budget } => {
                write!(
                    f,
                    "plugin {plugin_id} did not answer within {budget:?} and was stopped"
                )
            }
            Self::Failed { plugin_id, reason } => {
                write!(
                    f,
                    "plugin {plugin_id} is stopped because it failed earlier: {reason}"
                )
            }
            Self::Command { plugin_id, message } => write!(f, "{plugin_id}: {message}"),
            Self::UnknownView { plugin_id, view_id } => {
                write!(f, "plugin {plugin_id} declares no view {view_id}")
            }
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
    limits: StoreLimits,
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
    limits: Limits,
}

impl PluginHost {
    /// A host with the default [`Limits`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(Limits::default())
    }

    /// # Panics
    /// If the engine cannot be configured or the host functions registered, which would be a
    /// bug in this crate.
    #[must_use]
    pub fn with_limits(limits: Limits) -> Self {
        let mut config = Config::new();
        config.epoch_interruption(true);
        let engine = Engine::new(&config).expect("the engine configuration is valid");

        // The clock behind `Limits::call_timeout`: running plugin code checks the engine's
        // epoch and stops once it passes the deadline set before the call. The thread ends when
        // the host and its plugins are gone.
        let clock = engine.weak();
        thread::Builder::new()
            .name("xm-plugin-clock".into())
            .spawn(move || {
                while let Some(engine) = clock.upgrade() {
                    engine.increment_epoch();
                    drop(engine);
                    thread::sleep(TICK);
                }
            })
            .expect("the plugin clock thread starts");

        let mut linker = Linker::new(&engine);
        // Rust plugins use std, which imports WASI. What WASI can reach is decided by each
        // plugin's context (see `load`), not here.
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker).expect("WASI links");
        bindings::Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)
            .expect("the host interface links");
        Self {
            engine,
            linker,
            limits,
        }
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
            // The manifest's capabilities do not change this: they gate functions of the plugin
            // API, never direct access to the machine.
            wasi: WasiCtxBuilder::new().build(),
            table: ResourceTable::new(),
            limits: StoreLimitsBuilder::new()
                .memory_size(self.limits.max_memory)
                .trap_on_grow_failure(true)
                .build(),
        };
        let mut store = Store::new(&self.engine, state);
        store.limiter(|state| &mut state.limits);
        let budget = self.limits.call_timeout;
        store.set_epoch_deadline(ticks(budget));
        let exports = bindings::Plugin::instantiate(&mut store, &component, &self.linker)
            .map_err(component_error)?;

        Ok(Plugin {
            manifest,
            store,
            exports,
            budget,
            failure: None,
        })
    }
}

impl Default for PluginHost {
    fn default() -> Self {
        Self::new()
    }
}

/// The epoch deadline for a time budget: its ticks, rounded up, plus the tick in progress.
fn ticks(budget: Duration) -> u64 {
    u64::try_from(budget.as_nanos().div_ceil(TICK.as_nanos())).unwrap_or(u64::MAX - 1) + 1
}

/// A loaded plugin: one instance of its component.
pub struct Plugin {
    manifest: Manifest,
    store: Store<State>,
    exports: bindings::Plugin,
    budget: Duration,
    /// Why the plugin is no longer run, once a call crashed or overran.
    failure: Option<String>,
}

impl Plugin {
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Whether a call crashed or overran. A failed plugin is not run again: every call returns
    /// [`PluginError::Failed`].
    #[must_use]
    pub fn is_failed(&self) -> bool {
        self.failure.is_some()
    }

    /// Calls the plugin's `activate`. Call it once, before anything else.
    ///
    /// # Errors
    /// [`PluginError::Trap`], [`PluginError::Timeout`] or [`PluginError::Failed`].
    pub fn activate(&mut self) -> Result<(), PluginError> {
        self.call(|exports, store| exports.call_activate(store))
    }

    /// Runs one of the plugin's commands; `id` is the command id as written in the manifest.
    ///
    /// # Errors
    /// [`PluginError::Command`] if the command reported an error (the plugin stays usable);
    /// [`PluginError::Trap`], [`PluginError::Timeout`] or [`PluginError::Failed`] otherwise.
    pub fn run_command(&mut self, id: &str) -> Result<(), PluginError> {
        self.call(|exports, store| exports.call_run_command(store, id))?
            .map_err(|message| PluginError::Command {
                plugin_id: self.manifest.id.clone(),
                message,
            })
    }

    /// Asks the plugin for the whole tree of one of its views, as it starts being shown;
    /// `view_id` is the view id as written in the manifest. Later changes arrive through the
    /// handler's [`HostHandler::update_view`].
    ///
    /// # Errors
    /// [`PluginError::UnknownView`] for a view the manifest does not declare (the plugin is
    /// not called); [`PluginError::Trap`], [`PluginError::Timeout`] or
    /// [`PluginError::Failed`] otherwise.
    pub fn render_view(&mut self, view_id: &str) -> Result<view::Tree, PluginError> {
        self.check_view(view_id)?;
        self.call(|exports, store| exports.call_render_view(store, view_id))
    }

    /// Tells the plugin what the user did in one of its views. What it changes in the view
    /// arrives through the handler's [`HostHandler::update_view`], during this call or later.
    ///
    /// # Errors
    /// As [`Plugin::render_view`].
    pub fn handle_event(&mut self, view_id: &str, event: &view::Event) -> Result<(), PluginError> {
        self.check_view(view_id)?;
        self.call(|exports, store| exports.call_handle_event(store, view_id, event))
    }

    /// Refuses a view the manifest does not declare: the plugin only has to answer for its
    /// own.
    fn check_view(&self, view_id: &str) -> Result<(), PluginError> {
        match self.manifest.views.iter().any(|view| view.id == view_id) {
            true => Ok(()),
            false => Err(PluginError::UnknownView {
                plugin_id: self.manifest.id.clone(),
                view_id: view_id.into(),
            }),
        }
    }

    /// Runs one call into the plugin within the time budget, unless it already failed, and
    /// marks it failed if the call crashes or overruns.
    fn call<T>(
        &mut self,
        call: impl FnOnce(&bindings::Plugin, &mut Store<State>) -> wasmtime::Result<T>,
    ) -> Result<T, PluginError> {
        let plugin_id = self.manifest.id.clone();
        if let Some(reason) = &self.failure {
            return Err(PluginError::Failed {
                plugin_id,
                reason: reason.clone(),
            });
        }

        self.store.set_epoch_deadline(ticks(self.budget));
        call(&self.exports, &mut self.store).map_err(|error| {
            let error = if error.downcast_ref::<Trap>() == Some(&Trap::Interrupt) {
                PluginError::Timeout {
                    plugin_id,
                    budget: self.budget,
                }
            } else {
                // The cause alone: the full chain carries a WebAssembly backtrace, which is
                // of no use to the user this is shown to.
                PluginError::Trap {
                    plugin_id,
                    reason: error.root_cause().to_string(),
                }
            };
            self.failure = Some(error.to_string());
            error
        })
    }
}
