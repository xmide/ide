//! The parts of the plugin host that depend on the operating system.

use std::{env, path::PathBuf};

/// The folder where this user's applications keep their data, as the system defines it.
#[cfg(target_os = "macos")]
pub fn user_data_dir() -> Option<PathBuf> {
    Some(env::home_dir()?.join("Library").join("Application Support"))
}

/// The folder where this user's applications keep their data, as the system defines it.
#[cfg(target_os = "windows")]
pub fn user_data_dir() -> Option<PathBuf> {
    env::var_os("APPDATA").map(PathBuf::from)
}

/// The folder where this user's applications keep their data: the XDG data folder.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn user_data_dir() -> Option<PathBuf> {
    match env::var_os("XDG_DATA_HOME") {
        Some(folder) if !folder.is_empty() => Some(PathBuf::from(folder)),
        _ => Some(env::home_dir()?.join(".local").join("share")),
    }
}
