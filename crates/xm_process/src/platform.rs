//! What depends on the operating system in finding and starting programs: the user's shell, what
//! a program is on disk, what is done before a fork, and who is at the other end of a socket.

#[cfg(unix)]
pub(crate) mod caller;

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

/// Whether another process of the group of `leader` runs, which has ended and was not waited for.
#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn runs_in_group_of_ended(leader: u32) -> bool {
    use rustix::process::{Pid, test_kill_process_group};
    let group = i32::try_from(leader).ok().and_then(Pid::from_raw);
    // It is refused if there are only those that have ended.
    group.is_some_and(|it| test_kill_process_group(it).is_ok())
}

/// The same. Linux does not refuse it, so all are looked at.
#[cfg(target_os = "linux")]
pub(crate) fn runs_in_group_of_ended(leader: u32) -> bool {
    let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let mut all = all.filter_map(|it| std::fs::read_to_string(it.path().join("stat")).ok());
    all.any(|stat| is_running_in(&stat, leader))
}

/// By what `/proc/<id>/stat` says: the id, the name in brackets, the state, the parent, the group.
#[cfg(any(target_os = "linux", test))]
fn is_running_in(stat: &str, group: u32) -> bool {
    let mut after_name = stat.rsplit(')').next().unwrap_or("").split_whitespace();
    let runs = after_name.next().is_some_and(|it| !matches!(it, "Z" | "X"));
    runs && after_name.nth(1).and_then(|it| it.parse().ok()) == Some(group)
}

/// To be called before this process forks, for two things that macOS leaves to us.
///
/// Each fork of macOS runs a function of its library `notify` in the new process, before anything
/// of ours. When another thread is just then using that library for the first time, as the watcher
/// of a folder does through the log of the system, the new process finds it half prepared, by a
/// thread that it does not have, and is killed (`os_once_t is corrupt`). This uses it, or waits
/// for the thread that does, and once prepared it stays so. It takes a microsecond or two the
/// first time, and next to nothing after.
///
/// And the first time it has each process that is forked from then on begin with [`keep_files`].
/// macOS marks a pipe, a socket or a terminal as not to be inherited only after it was made (Linux
/// does both at once, also for the terminals of our dependency). A program that another thread
/// starts in between has it open too, and as long as that one lives the pipe has no end: who reads
/// to it, as `Command::output` does, never comes back.
///
/// Safe by it is what is forked, whoever does it:
/// - what is started after `own_group` or `own_session`: agents, language servers, debug adapters,
///   sidecars, what the user runs, and what `run_briefly` runs;
/// - the terminals, whose library forks.
///
/// What else is started goes by `posix_spawn`, which runs nothing of ours, and may still inherit:
/// - `ssh`, of which some live on, closes first of all what it got. One in the `PATH` that is a
///   script and starts the real one without `exec` does not;
/// - `docker` holds it until its command ends: a moment, but longer for the list of a large
///   folder, and without end if what it talks to does not answer. So does `open` of GPUI, for a
///   moment.
///
/// Until then who waits for that pipe waits. That may be a start after `own_group` too, and so the
/// window: the standard library waits for the end of a pipe to know whether the program runs.
///
/// Something else that lives on needs `own_group` or `own_session`. All could be forked, but that
/// is dear: with 2 GB of memory in use and 40 threads at work it held the others for a tenth of a
/// second (decision-144). TASK-784 is to have the system start them with nothing inherited, in
/// place of the forks of `own_group` and `own_session`.
#[cfg(target_os = "macos")]
pub(crate) fn before_fork() {
    #[expect(unsafe_code, reason = "declared as in notify.h of macOS")]
    unsafe extern "C" {
        /// Whether something was asked for with this number. It asks no other process.
        safe fn notify_is_valid_token(token: libc::c_int) -> bool;
    }
    // The answer is of no interest.
    notify_is_valid_token(0);

    static HANDLER: std::sync::Once = std::sync::Once::new();
    HANDLER.call_once(|| {
        #[expect(
            unsafe_code,
            reason = "`keep_files` does only what is safe after a fork"
        )]
        // It fails only without memory. Then it is as without it.
        unsafe {
            libc::pthread_atfork(None, None, Some(keep_files));
        }
    });
}

/// In a process that was just forked: marks all its files but the first three as not to be
/// inherited by the program that it will run.
///
/// They are not closed: the standard library and that of the terminal still use some. Both say
/// after this which are the first three, and what is given on purpose, with `pre_exec`, can still
/// be. Nothing is, today.
///
/// Only calls of the system are safe here: no memory may be asked for, and no lock waited for.
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "they take numbers, and one that is no file is refused"
)]
extern "C" fn keep_files() {
    unsafe {
        let error = *libc::__error();
        // Without room for a list it says how much one would take, which is a little more than up
        // to the last file that is open. The limit of files may be far more.
        let (own, list) = (libc::getpid(), libc::PROC_PIDLISTFDS);
        let room = libc::proc_pidinfo(own, list, 0, std::ptr::null_mut(), 0);
        let last = match usize::try_from(room) {
            Ok(room @ 1..) => (room / size_of::<libc::proc_fdinfo>()) as libc::c_int,
            _ => libc::getdtablesize(),
        };
        for file in 3..last {
            libc::fcntl(file, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        *libc::__error() = error;
    }
}

/// Nothing is known to be needed on other systems.
#[cfg(not(target_os = "macos"))]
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
    #[test]
    fn who_runs_in_a_group_is_read_whatever_its_name_is() {
        use super::is_running_in;
        assert!(is_running_in("12 (a) R 1 9 (b)) S 7 40 40 0 -1", 40));
        assert!(!is_running_in("12 (sh) S 7 41 40 0 -1", 40));
        assert!(!is_running_in("40 (sh) Z 7 40 40 0 -1", 40));
        assert!(!is_running_in("", 40));
    }

    use std::fs::File;
    use std::io::ErrorKind;
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::Barrier;
    use std::time::{Duration, Instant};

    use rustix::io::{FdFlags, fcntl_dupfd_cloexec, fcntl_setfd};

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

    /// Which of `files` a shell has that is started with `own`: what it was given and is open.
    fn inherited(files: &[i32], own: impl Fn(&mut Command)) -> Vec<i32> {
        let script = "for it in \"$@\"; do [ -e /dev/fd/$it ] && echo $it; done; exit 0";
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", script, "sh"]);
        shell.args(files.iter().map(ToString::to_string));
        own(&mut shell);
        let output = shell.stdin(Stdio::null()).output().unwrap();
        let printed = String::from_utf8(output.stdout).unwrap();
        printed.lines().map(|it| it.parse().unwrap()).collect()
    }

    /// As one is for a moment after it was made.
    fn unmark(file: impl AsFd) -> i32 {
        fcntl_setfd(&file, FdFlags::empty()).unwrap();
        file.as_fd().as_raw_fd()
    }

    #[test]
    fn what_is_forked_inherits_nothing_that_is_not_marked_yet() {
        crate::raise_open_files();
        let (reader, writer) = std::io::pipe().unwrap();
        let (socket, _other) = UnixStream::pair().unwrap();
        let terminal = File::open("/dev/ptmx").unwrap();
        // One with a high number, and none between.
        let far = fcntl_dupfd_cloexec(&reader, 2000).unwrap();
        let files = [
            unmark(&reader),
            unmark(&writer),
            unmark(&socket),
            unmark(&terminal),
            unmark(&far),
        ];
        assert!(files[4] >= 2000);
        // `posix_spawn`, which runs nothing of ours: this is the fault.
        assert_eq!(inherited(&files, |_| {}), files);
        assert!(inherited(&files, crate::own_group).is_empty());
        assert!(inherited(&files, crate::own_session).is_empty());
        // What is not there is still said, by the pipe of the standard library.
        let mut none = Command::new("/no/such/program");
        crate::own_group(&mut none);
        assert_eq!(none.spawn().unwrap_err().kind(), ErrorKind::NotFound);
    }

    #[test]
    fn what_is_given_on_purpose_is_still_inherited() {
        let (reader, _writer) = std::io::pipe().unwrap();
        let given = reader.as_raw_fd();
        let give = |command: &mut Command| {
            crate::own_group(command);
            #[expect(unsafe_code, reason = "it makes one call of the system")]
            unsafe {
                command.pre_exec(move || {
                    libc::fcntl(given, libc::F_SETFD, 0);
                    Ok(())
                });
            }
        };
        assert_eq!(inherited(&[given], give), [given]);
        // As is our own output, with one that is told nothing of it.
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", "[ -e /dev/fd/1 ] && [ -e /dev/fd/2 ]"]);
        crate::own_group(&mut shell);
        assert!(shell.status().unwrap().success());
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
