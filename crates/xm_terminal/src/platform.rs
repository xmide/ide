//! The parts of the terminal that depend on the operating system, besides the
//! pseudo-terminal itself, which is the dependency's.

#[cfg(unix)]
use std::{fs::File, io::Read};

use alacritty_terminal::tty::Pty;

/// The program that was started in a terminal, for as long as nobody waited for it.
#[cfg(unix)]
pub struct Leader {
    /// Of the process. It leads a session of its own, and so a group that has its id: it is not
    /// started when it cannot.
    id: u32,
    /// What it writes. Without, it is not read while the program ends.
    output: Option<File>,
}

#[cfg(unix)]
impl Leader {
    pub fn of(pty: &Pty) -> Self {
        Self {
            id: pty.child().id(),
            output: pty.file().try_clone().ok(),
        }
    }

    /// Ends it with its group. There was nobody left if that says so.
    pub fn kill(self) {
        xm_process::kill_group(self.id);
    }

    /// Tells its group that the terminal is gone, which is SIGHUP, and ends it by force once the
    /// program has ended or `waits` says no. Nobody else may read the terminal any more. Whether
    /// the program ended by itself.
    pub fn hang_up(self, mut waits: impl FnMut() -> bool) -> bool {
        let mut said = [0; 4096];
        xm_process::hang_up_group(self.id, || {
            // One that says goodbye is held until that is read, and would not end. It is not waited
            // for here: the terminal was opened so.
            let mut output = self.output.as_ref();
            let mut reads = || {
                output
                    .as_mut()
                    .is_some_and(|it| matches!(it.read(&mut said), Ok(1..)))
            };
            while waits() {
                if !reads() {
                    return true;
                }
            }
            false
        })
    }
}

/// Here it is the end of its pseudoconsole that ends the program, and it comes when the terminal is
/// dropped: the system tells all that are on it (`CTRL_CLOSE_EVENT`), and ends those that go on. So
/// says its documentation; it was not tried yet.
#[cfg(windows)]
pub struct Leader;

#[cfg(windows)]
impl Leader {
    pub fn of(_pty: &Pty) -> Self {
        Self
    }

    pub fn kill(self) {}

    pub fn hang_up(self, _waits: impl FnMut() -> bool) -> bool {
        true
    }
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
