//! What depends on the operating system in finding and starting programs: the user's shell, what
//! a program is on disk, and what is done before a fork.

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

/// To be called before this process forks.
///
/// Each fork of macOS runs a function of its library `notify` in the new process, before anything
/// of ours. When another thread is just then using that library for the first time, as the watcher
/// of a folder does through the log of the system, the new process finds it half prepared, by a
/// thread that it does not have, and is killed (`os_once_t is corrupt`). This uses it, or waits
/// for the thread that does, and once prepared it stays so. It takes a microsecond or two the
/// first time, and next to nothing after.
///
/// What else forks in the IDE is a terminal, in the dependency that starts it. It asks for the
/// name of the user first, which uses that library too.
#[cfg(target_os = "macos")]
pub(crate) fn before_fork() {
    #[expect(unsafe_code, reason = "declared as in notify.h of macOS")]
    unsafe extern "C" {
        /// Whether something was asked for with this number. It asks no other process.
        safe fn notify_is_valid_token(token: libc::c_int) -> bool;
    }
    // The answer is of no interest.
    notify_is_valid_token(0);
}

/// Nothing is known to be needed on other systems.
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) fn before_fork() {}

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

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::process::{Command, Stdio};
    use std::sync::Barrier;
    use std::time::{Duration, Instant};

    /// Set in the processes the test starts: how many microseconds the other thread waits.
    const LATER: &str = "XM_TEST_FIRST_USE_LATER";

    /// What the log of the system asks for when it is first used.
    fn use_notify() {
        #[expect(unsafe_code, reason = "declared as in notify.h of macOS")]
        unsafe extern "C" {
            fn notify_register_check(name: *const libc::c_char, token: *mut libc::c_int) -> u32;
        }
        let mut token = 0;
        #[expect(unsafe_code, reason = "both are there until it returns")]
        unsafe {
            notify_register_check(c"xmide.test".as_ptr(), &raw mut token);
        }
    }

    #[test]
    fn a_program_runs_also_if_the_system_is_used_for_the_first_time_as_it_starts() {
        if let Ok(later) = std::env::var(LATER) {
            let later = Duration::from_micros(later.parse().unwrap());
            let both = Barrier::new(2);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    both.wait();
                    let since = Instant::now();
                    while since.elapsed() < later {
                        std::hint::spin_loop();
                    }
                    use_notify();
                });
                both.wait();
                let mut command = Command::new("/usr/bin/true");
                crate::own_session(&mut command);
                let status = command.status().unwrap();
                assert!(status.success(), "{status}");
            });
            return;
        }
        // The first time of a process is only once, so each try is a process. Without
        // `before_fork` many of them fail.
        for later in 0..60 {
            let mut again = Command::new(std::env::current_exe().unwrap());
            again.args(["--exact", "--nocapture"]).arg(concat!(
                "platform::tests::",
                "a_program_runs_also_if_the_system_is_used_for_the_first_time_as_it_starts"
            ));
            again.env(LATER, (later * 5).to_string());
            let output = again.stdin(Stdio::null()).output().unwrap();
            let said = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{later}: {said}");
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        }
    }
}
