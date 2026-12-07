//! The parts of the plugin host that depend on the operating system.

use std::{
    env,
    path::PathBuf,
    process::{Child, Command},
};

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

/// Makes a process about to be started the leader of a process group of its own, so that it
/// and the processes it starts can be ended together with [`kill_tree`].
#[cfg(unix)]
pub(crate) fn own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

/// Ends a process started after [`own_group`] and the processes it started, except those
/// that left its group. The process must not have been waited for: until then its id, which
/// is also its group's, cannot have been given to another.
#[cfg(unix)]
pub(crate) fn kill_tree(child: &mut Child) {
    use rustix::process::{Pid, Signal, kill_process_group};
    let group = i32::try_from(child.id()).ok().and_then(Pid::from_raw);
    let killed = group.is_some_and(|group| kill_process_group(group, Signal::KILL).is_ok());
    if !killed {
        // Fails only if it has just ended by itself.
        let _ = child.kill();
    }
}

/// Not done on this system yet: the processes a sidecar starts are not tied to it.
#[cfg(not(unix))]
pub(crate) fn own_group(_command: &mut Command) {}

/// Ends a process. Not done on this system yet: the processes it started go on.
#[cfg(not(unix))]
pub(crate) fn kill_tree(child: &mut Child) {
    // Fails only if it has just ended by itself.
    let _ = child.kill();
}
