//! The parts of the editor that depend on the operating system.

/// A monospace font that ships with the system.
#[cfg(target_os = "macos")]
pub(crate) const DEFAULT_MONOSPACE_FONT: &str = "Menlo";
#[cfg(target_os = "windows")]
pub(crate) const DEFAULT_MONOSPACE_FONT: &str = "Consolas";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) const DEFAULT_MONOSPACE_FONT: &str = "DejaVu Sans Mono";
