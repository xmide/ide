//! The guest side: what a plugin crate uses to implement the `plugin` world of `wit/`.
//!
//! A plugin is a `cdylib` crate built for `wasm32-wasip2`. It implements [`Plugin`] on a type
//! and exports it once with [`export_plugin!`](crate::export_plugin):
//!
//! ```ignore
//! use xm_plugin_api::guest::{self, MessageLevel, Plugin};
//!
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn activate() {}
//!
//!     fn run_command(id: String) -> Result<(), String> {
//!         guest::show_message(MessageLevel::Info, &format!("ran {id}"));
//!         Ok(())
//!     }
//! }
//!
//! xm_plugin_api::export_plugin!(Hello);
//! ```

// Generated code: not ours to lint, and its exports need `unsafe`.
#[doc(hidden)]
#[allow(unsafe_code, clippy::all)]
pub mod bindings {
    wit_bindgen::generate!({
        world: "plugin",
        path: "wit",
        pub_export_macro: true,
        export_macro_name: "export_plugin",
        default_bindings_module: "xm_plugin_api::guest::bindings",
    });
}

/// What a plugin implements: the exports of the `plugin` world.
pub use bindings::Guest as Plugin;
/// The functions the IDE gives to every plugin: the `host` interface.
pub use bindings::xmide::plugin::host::{LogLevel, MessageLevel, log, show_message};
