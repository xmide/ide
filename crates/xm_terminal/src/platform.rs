//! The parts of the terminal that depend on the operating system, besides the
//! pseudo-terminal itself, which is the dependency's.

use alacritty_terminal::tty::Pty;

/// The program that was started in `pty`, by its id. It leads a session of its own, and so a
/// group that has its id: it is not started when it cannot.
#[cfg(unix)]
pub fn leader(pty: &Pty) -> Option<u32> {
    Some(pty.child().id())
}

/// Not done on this system yet: the program is ended as any other.
#[cfg(windows)]
pub fn leader(_pty: &Pty) -> Option<u32> {
    None
}

/// Ends the group of a [`leader`] that was not waited for yet.
pub fn kill_group(leader: u32) {
    // There was nobody left if it says so.
    xm_process::kill_group(leader);
}

/// The program and arguments of the user's own shell, started the way a terminal does.
#[cfg(unix)]
pub fn user_shell() -> (String, Vec<String>) {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty());
    // A login shell, as terminals start on macOS: it reads the user's profile, where PATH
    // is usually set.
    (
        shell.unwrap_or_else(|| "/bin/sh".to_owned()),
        vec!["-l".to_owned()],
    )
}

#[cfg(windows)]
pub fn user_shell() -> (String, Vec<String>) {
    let shell = std::env::var("COMSPEC")
        .ok()
        .filter(|shell| !shell.is_empty());
    (shell.unwrap_or_else(|| "cmd.exe".to_owned()), Vec::new())
}
