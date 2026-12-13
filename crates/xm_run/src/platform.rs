//! The parts of running a program that depend on the operating system.
//!
//! The same two functions as in `xm_plugin_host`, `xm_lsp` and `xm_dap`, which run other
//! processes (sharing them is TASK-68).

use std::process::{Child, Command};

/// Makes a process about to be started the leader of a process group of its own, so that it
/// and the processes it starts (a build tool's compiler, a script's commands) can be ended
/// together with [`kill_tree`].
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

/// Not done on this system yet: the processes a program starts are not tied to it.
#[cfg(not(unix))]
pub(crate) fn own_group(_command: &mut Command) {}

/// Ends a process. Not done on this system yet: the processes it started go on.
#[cfg(not(unix))]
pub(crate) fn kill_tree(child: &mut Child) {
    // Fails only if it has just ended by itself.
    let _ = child.kill();
}
