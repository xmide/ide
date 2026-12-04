//! The plugin-facing API of xmide: what a plugin declares about itself, the WIT interfaces it
//! implements, and (later) the Rust SDK to write one.
//!
//! Every plugin is a folder with an `xmide-plugin.toml` [`Manifest`] next to its WebAssembly
//! component, which implements the `plugin` world of the WIT package in this crate's `wit/`
//! folder. See `backlog/decisions` for both and the rules for changing them.

mod manifest;

pub use manifest::{
    API_VERSION, Capability, CommandContribution, MANIFEST_FILE, Manifest, ManifestError,
    ViewContribution, ViewLocation,
};
