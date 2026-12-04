//! The plugin-facing API of xmide: what a plugin declares about itself, and (later) the WIT
//! interfaces it implements and the Rust SDK to write one.
//!
//! Every plugin is a folder with an `xmide-plugin.toml` [`Manifest`] next to its WebAssembly
//! component. See `backlog/decisions` for the format and the rules for changing it.

mod manifest;

pub use manifest::{
    API_VERSION, Capability, CommandContribution, MANIFEST_FILE, Manifest, ManifestError,
    ViewContribution, ViewLocation,
};
