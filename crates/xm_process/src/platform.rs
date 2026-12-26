//! What depends on the operating system in finding programs: the user's shell, and what a
//! program is on disk.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

/// The program of the user's shell, the one terminals start: what `SHELL` says, which macOS
/// sets for an app opened from the Dock too.
#[cfg(unix)]
pub(crate) fn user_shell() -> Option<OsString> {
    let set = std::env::var_os("SHELL").filter(|shell| !shell.is_empty());
    Some(set.unwrap_or_else(|| "/bin/sh".into()))
}

/// `shell` as a login shell that runs `line`, one that every shell understands, and reads
/// first what it reads in a terminal: also, if it is `interactive`, the file where most tools
/// add themselves to the `PATH` (`.zshrc`).
#[cfg(unix)]
pub(crate) fn login_shell(shell: &OsStr, line: &str, interactive: bool) -> Command {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(shell);
    let name = Path::new(shell).file_name().unwrap_or(shell);
    if name == "csh" || name == "tcsh" {
        // They take `-l` only alone, and this in its place, as `login` starts them.
        let mut login = OsString::from("-");
        login.push(name);
        command.arg0(login);
    } else {
        command.arg("-l");
    }
    if interactive {
        command.arg("-i");
    }
    command.args(["-c", line]);
    command
}

/// Whether there is a program at `path` that this user can be expected to run.
#[cfg(unix)]
pub(crate) fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|it| it.is_file() && it.permissions().mode() & 0o111 != 0)
}

/// A text the system gave as bytes.
#[cfg(unix)]
pub(crate) fn os_string(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStrExt;
    OsStr::from_bytes(bytes).to_owned()
}

/// Not done on this system yet: programs are looked for in the `PATH` of the IDE.
#[cfg(not(unix))]
pub(crate) fn user_shell() -> Option<OsString> {
    None
}

/// See [`user_shell`]: there is none to start.
#[cfg(not(unix))]
pub(crate) fn login_shell(shell: &OsStr, line: &str, _interactive: bool) -> Command {
    let mut command = Command::new(shell);
    command.arg(line);
    command
}

/// A text the system gave as bytes.
#[cfg(not(unix))]
pub(crate) fn os_string(bytes: &[u8]) -> OsString {
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// Not done on this system yet: programs that are named without their extension are not found.
#[cfg(not(unix))]
pub(crate) fn is_program(path: &Path) -> bool {
    path.is_file()
}
