//! The parts of running a debug adapter that depend on the operating system.
//!
//! The same two functions as in `xm_lsp` and `xm_plugin_host`, which run language servers and
//! the plugins' other processes.

use std::process::{Child, Command};

/// Makes a process about to be started the leader of a process group of its own, so that it
/// and the processes it starts (the program being debugged, its helpers) can be ended together
/// with [`kill_tree`].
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

/// Not done on this system yet: the processes an adapter starts are not tied to it.
#[cfg(not(unix))]
pub(crate) fn own_group(_command: &mut Command) {}

/// Ends a process. Not done on this system yet: the processes it started go on.
#[cfg(not(unix))]
pub(crate) fn kill_tree(child: &mut Child) {
    // Fails only if it has just ended by itself.
    let _ = child.kill();
}
