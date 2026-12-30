//! Running other programs: ending a process together with the processes it started, and
//! talking to one while it runs.
//!
//! For everything the IDE runs: language servers, debug adapters, the sidecars of plugins and
//! the user's own programs. How a process is ended depends on the operating system; nothing
//! outside this crate does. How many files this process may have open is asked for here too
//! ([`raise_open_files`]). A process is started after [`own_group`] or [`own_session`], asked to
//! end with [`interrupt_tree`] and ended with [`kill_tree`].
//!
//! Language servers, debug adapters and coding agents are talked to in different protocols, but
//! alike:
//!
//! - `program`: a program as a process with its input and output, started, watched and ended.
//! - `frame`: one message on the wire: a `Content-Length` header and a body, or a line.
//! - [`rpc`]: both directions of a conversation in JSON-RPC, for those that speak it.
//!
//! Two are for programs that start xmide itself, which is then not the IDE:
//!
//! - [`ask`]: what a process asks its user, as ssh does for a password.
//! - [`carry`]: the lines of an agent that uses the tools of xmide.
//!
//! Others are only asked something and are gone:
//!
//! - `brief`: a program that is run for what it prints, with limits.
//! - `search_path`: the `PATH` of the user's shell, which an app opened from the Dock does not
//!   have, and looking for a program in it.

pub mod ask;
mod brief;
pub mod carry;
mod ending;
mod frame;
mod platform;
mod program;
pub mod rpc;
mod rpc_message;
mod search_path;

pub use brief::{Ended, Patience, Printed, run_briefly, run_whole};
pub use ending::{QUIT_TIMEOUT, finish_ending, hold_ending};
pub use frame::{
    Error, Framing, MAX_BODY_SIZE, MAX_HEADER_SIZE, MAX_LINE_SIZE, read_frame, read_line,
    write_frame, write_line,
};
pub use program::{
    End, EndThere, Exit, LocalPrograms, Pipes, Program, Programs, STOP_TIMEOUT, StartError,
};
pub use search_path::{SearchPath, UserShell, find_program};

use std::process::{Child, Command};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Makes a process about to be started the leader of a process group of its own, so that it
/// and the processes it starts (a server's build tools, the program being debugged) can be
/// ended together with [`kill_tree`]. It can be interrupted, also if the IDE cannot be.
#[cfg(unix)]
pub fn own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
    before_exec(command, false);
}

/// As [`own_group`], and in a session of its own: it and those it starts have no terminal, also
/// if the IDE was started from one. To open `/dev/tty`, to ask where nobody sees it, fails.
#[cfg(unix)]
pub fn own_session(command: &mut Command) {
    // The leader of a session is that of a group too: `own_group` before it would make it fail.
    before_exec(command, true);
}

/// To be called before a library starts a program by itself. If it forks for that, the program
/// inherits nothing of this process but its input and output, as after [`own_group`].
pub fn before_fork() {
    platform::before_fork();
}

/// Has the process forked, which takes about a millisecond more than without it, and what the
/// IDE writes next in its memory is copied. With much memory and many threads that is far more,
/// and the window waits too: see [`platform::before_fork`].
///
/// The signals that ask a process to end are as by default in it. An IDE that was started with
/// `&` from a script, or with `nohup`, ignores some, and what it starts would too: a shell
/// cannot even trap one that was ignored when it began.
#[cfg(unix)]
fn before_exec(command: &mut Command, own_session: bool) {
    use std::os::unix::process::CommandExt;
    platform::before_fork();
    #[expect(
        unsafe_code,
        reason = "the closure runs between fork and exec, where only calls such as these are safe"
    )]
    unsafe {
        command.pre_exec(move || {
            if own_session {
                rustix::process::setsid()?;
            }
            for signal in [libc::SIGINT, libc::SIGQUIT, libc::SIGHUP] {
                libc::signal(signal, libc::SIG_DFL);
            }
            // None waits: the threads of macOS that work in the background hold SIGINT back.
            let mut none = std::mem::MaybeUninit::uninit();
            libc::sigemptyset(none.as_mut_ptr());
            libc::pthread_sigmask(libc::SIG_SETMASK, none.as_ptr(), std::ptr::null_mut());
            Ok(())
        });
    }
}

/// Asks a process started after [`own_group`], and those it started that are still in its
/// group, to end, as Ctrl-C does in a terminal: it can write what it has first, or go on.
/// Returns at once. The process must not have been waited for, as with [`kill_tree`].
#[cfg(unix)]
pub fn interrupt_tree(child: &Child) {
    use rustix::process::{Pid, Signal, kill_process_group};
    let group = i32::try_from(child.id()).ok().and_then(Pid::from_raw);
    if let Some(group) = group {
        // Fails only if it has just ended by itself.
        let _ = kill_process_group(group, Signal::INT);
    }
}

/// Ends a process started after [`own_group`] and the processes it started, except those
/// that left its group. The process must not have been waited for: until then its id, which
/// is also its group's, cannot have been given to another.
///
/// Returns when they have ended, which takes some milliseconds, or after [`KILL_TIMEOUT`] and
/// [`KILL_LOOKS`] looks, whichever is later: on a very busy computer that can be seconds. On
/// Linux, at once.
///
/// None goes on because another ended before it. One that is just being started may still do
/// something before it is found, on macOS: nothing tells of it before it is there.
#[cfg(unix)]
pub fn kill_tree(child: &mut Child) {
    if !kill_group(child.id()) {
        // Fails only if it has just ended by itself.
        let _ = child.kill();
    }
}

/// [`kill_tree`] for a process that somebody else started and waits for, as the one in a
/// terminal: `leader` is its id. It must lead a group of its own, and not have been waited for,
/// or this ends what has nothing to do with it. Whether there was something to end.
#[cfg(unix)]
pub fn kill_group(leader: u32) -> bool {
    kill_group_held(leader, || {})
}

/// [`kill_group`] with the same `leader`, which has a moment to end first. The group is told that
/// its terminal is gone, as the system tells it when that is closed: a program can write what it has
/// then. What is left is ended by force once the leader has ended, or does not have to be waited for:
/// `waits` says no, or the IDE has waited long enough to quit. Whether it ended by itself.
///
/// A leader that does nothing about the signal is gone at once. It can be no more than a script, or
/// a program that runs itself once more, and the one that has something to write is another in the
/// group. So then the others have the same time.
#[cfg(unix)]
pub fn hang_up_group(leader: u32, mut waits: impl FnMut() -> bool) -> bool {
    use rustix::process::{Pid, Signal, kill_process_group};
    let group = i32::try_from(leader).ok().and_then(Pid::from_raw);
    // One that is stopped does not hear it until it goes on.
    for signal in [Signal::HUP, Signal::CONT] {
        // Fails only if it has just ended.
        let _ = group.map(|it| kill_process_group(it, signal));
    }
    let goes_on = || match end_of(leader) {
        None => true,
        Some(signal) => {
            signal == Some(Signal::HUP.as_raw()) && platform::runs_in_group_of_ended(leader)
        }
    };
    while goes_on() && waits() && !ending::is_over() {
        std::thread::sleep(program::EXIT_POLL);
    }
    let by_itself = !goes_on();
    kill_group(leader);
    by_itself
}

/// [`kill_group`], where `held` is what may hold this thread once the group was killed: a busy
/// computer does, and nothing says for how long.
#[cfg(unix)]
fn kill_group_held(leader: u32, held: impl FnOnce()) -> bool {
    use rustix::process::{Pid, Signal, kill_process_group};
    // Never 0, which would be the group of the IDE.
    let group = i32::try_from(leader).ok().and_then(Pid::from_raw);
    let send = |signal| group.is_some_and(|group| kill_process_group(group, signal).is_ok());
    // The signal reaches one after the other, on macOS the last to be started first. A shell
    // could see the program it waits for end, or the pipe it reads, and take the next step of
    // its script before it is killed itself. So they are all stopped first, and one that is
    // stopped does nothing more. One that leaves the group between the two stays stopped: a
    // moment of a microsecond.
    send(Signal::STOP);
    if !send(Signal::KILL) {
        return false;
    }
    // Linux does not start a process for one that is being killed. macOS may: the new one
    // is not reached by the signal and goes on by itself. So the group is killed until nobody
    // in it runs, which is when macOS refuses. Linux never does, for a process not yet waited
    // for.
    if cfg!(not(target_os = "linux")) {
        let killed = Instant::now();
        held();
        let mut looks = 0;
        // Not by the clock alone: if this thread was held for all that time, nobody has looked.
        while killed.elapsed() < KILL_TIMEOUT || looks < KILL_LOOKS {
            // Without a pause at first, which is when a new one comes up: in a millisecond it
            // would do much. But it may also not be in the group yet when the one that started
            // it has ended, so only what is said after a pause is the end.
            let pause = killed.elapsed() > KILL_POLL;
            if pause {
                looks += 1;
                std::thread::sleep(KILL_POLL);
            }
            if !send(Signal::KILL) && pause {
                break;
            }
        }
    }
    true
}

/// Whether a process ended. It is not waited for, so that [`kill_tree`] still finds those it
/// started.
#[cfg(unix)]
fn has_ended(child: &mut Child) -> bool {
    end_of(child.id()).is_some()
}

/// How a process ended that somebody waits for later: with which signal, if it was one. `None` if
/// it goes on.
#[cfg(unix)]
fn end_of(id: u32) -> Option<Option<i32>> {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let id = i32::try_from(id).ok().and_then(Pid::from_raw);
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    // What the system does not know (any more) ended too.
    match id.map(|id| waitid(WaitId::Pid(id), options)) {
        Some(Ok(None)) => None,
        Some(Ok(Some(status))) => Some(status.terminating_signal()),
        _ => Some(None),
    }
}

/// How long [`kill_tree`] waits at most for processes that take their time to end.
#[cfg(unix)]
const KILL_TIMEOUT: Duration = Duration::from_millis(500);

/// How often it looks whether they have.
#[cfg(unix)]
const KILL_POLL: Duration = Duration::from_millis(1);

/// How many times it looks at least before it gives up.
#[cfg(unix)]
const KILL_LOOKS: u32 = 100;

/// A name no other program of this IDE has, for the file that says where one runs.
pub fn token() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let nanos = now.map_or(0, |now| now.as_nanos());
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}-{nanos}-{next}", std::process::id())
}

/// Whether `name` can be the name of a variable in a shell.
pub fn is_variable(name: &str) -> bool {
    let mut letters = name.chars();
    let first = letters
        .next()
        .is_some_and(|it| it.is_ascii_alphabetic() || it == '_');
    first && letters.all(|it| it.is_ascii_alphanumeric() || it == '_')
}

/// The open files [`raise_open_files`] asks for: what the manual of macOS says to ask for
/// where the limit has no end (`OPEN_MAX`). The system would give more. It is enough to watch
/// some 850 folders, and few enough to be passed on to other programs.
#[cfg(target_os = "macos")]
const OPEN_FILES: u64 = 10_240;

/// Lets this process have [`OPEN_FILES`] files open, or as many as it may if those are fewer,
/// and returns how many that is; `None` if there is no limit, or it is not known. To be
/// called at the start: an app opened from the Dock may have 256, and how many folders can be
/// watched on macOS is a part of it.
///
/// The programs started later have the same limit. One that uses `select`, which knows 1024
/// files, and has more open than that would fail in another way than before; those that go
/// through all they may have are quick with these. To give them back the lower limit would
/// need code run in each between fork and exec.
#[cfg(target_os = "macos")]
pub fn raise_open_files() -> Option<u64> {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let has = getrlimit(Resource::Nofile);
    let most = has.maximum.map_or(OPEN_FILES, |most| most.min(OPEN_FILES));
    if has.current.is_some_and(|now| now < most) {
        let wanted = Rlimit {
            current: Some(most),
            maximum: has.maximum,
        };
        // Refused, it goes on with what it has.
        let _ = setrlimit(Resource::Nofile, wanted);
    }
    getrlimit(Resource::Nofile).current
}

/// Left as it is: on Linux it does not limit what can be watched.
#[cfg(not(target_os = "macos"))]
pub fn raise_open_files() -> Option<u64> {
    None
}

/// Not done on this system yet: the processes it starts are not tied to it.
#[cfg(not(unix))]
pub fn own_group(_command: &mut Command) {}

/// Not done on this system yet, as [`own_group`].
#[cfg(not(unix))]
pub fn own_session(_command: &mut Command) {}

/// Not done on this system yet: the process goes on until it is ended with [`kill_tree`].
#[cfg(not(unix))]
pub fn interrupt_tree(_child: &Child) {}

/// Whether a process ended. To ask does not take anything from it here.
#[cfg(not(unix))]
fn has_ended(child: &mut Child) -> bool {
    !matches!(child.try_wait(), Ok(None))
}

/// Ends a process. Not done on this system yet: the processes it started go on.
#[cfg(not(unix))]
pub fn kill_tree(child: &mut Child) {
    // Fails only if it has just ended by itself.
    let _ = child.kill();
}

/// Not done on this system yet.
#[cfg(not(unix))]
pub fn kill_group(_leader: u32) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    #[test]
    fn the_processes_it_started_end_with_it() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30 & echo started; wait"]);
        own_group(&mut command);
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        assert_eq!(line, "started\n");

        let killed = Instant::now();
        kill_tree(&mut child);
        // `sleep` has the same output: it only closes once both have ended.
        output.read_to_string(&mut line).unwrap();
        assert!(killed.elapsed() < Duration::from_secs(20));
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn it_leads_a_group_or_a_session_of_its_own() {
        use rustix::process::{Pid, getpgid, getsid};
        for (own, session) in [(own_group as fn(&mut _), false), (own_session, true)] {
            // It has started when `spawn` returns, and waits to be told something.
            let mut command = Command::new("cat");
            own(command.stdin(Stdio::piped()));
            let mut child = command.spawn().unwrap();
            let id = Pid::from_raw(child.id() as i32);
            assert_eq!(getpgid(id).ok(), id);
            let its = getsid(id).ok();
            let expected = if session { id } else { getsid(None).ok() };
            kill_tree(&mut child);
            child.wait().unwrap();
            assert_eq!(its, expected);
        }
    }

    #[test]
    fn it_and_those_it_started_are_asked_to_end_and_can_do_something_first() {
        let mut command = Command::new("sh");
        // The one it starts says so too, and is in its group. The `sleep` outlives it a little.
        // If the signal were ignored when the shells begin, they could not trap it and this
        // would wait for the `sleep`.
        let one = "trap 'echo one; exit 0' INT; sleep 5 >/dev/null 2>&1 & echo ready; wait";
        let script = format!("trap 'wait; echo both; exit 3' INT; sh -c \"{one}\"");
        command.args(["-c", &script]);
        own_group(&mut command);
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        interrupt_tree(&child);
        output.read_to_string(&mut line).unwrap();
        assert_eq!(line, "ready\none\nboth\n");
        assert_eq!(child.wait().unwrap().code(), Some(3));
    }

    #[test]
    fn it_has_the_signals_that_ask_it_to_end_as_by_default() {
        for own in [own_group, own_session] {
            let mut command = Command::new("sh");
            let script = "for it in INT QUIT HUP; do trap \"echo $it\" $it; kill -$it $$; done";
            command.args(["-c", script]);
            own(&mut command);
            let output = command.output().unwrap();
            assert_eq!(String::from_utf8_lossy(&output.stdout), "INT\nQUIT\nHUP\n");
        }
    }

    #[test]
    fn it_can_be_interrupted_also_if_this_thread_holds_that_back() {
        #[expect(
            unsafe_code,
            reason = "only of this thread, which a test has to itself"
        )]
        unsafe {
            let mut held = std::mem::MaybeUninit::uninit();
            libc::sigemptyset(held.as_mut_ptr());
            libc::sigaddset(held.as_mut_ptr(), libc::SIGINT);
            libc::pthread_sigmask(libc::SIG_BLOCK, held.as_ptr(), std::ptr::null_mut());
        }
        let mut command = Command::new("sh");
        command.args(["-c", "kill -INT $$; echo it goes on"]);
        own_group(&mut command);
        assert_eq!(command.output().unwrap().stdout, b"");
    }

    #[test]
    fn it_can_be_interrupted_also_if_this_process_ignores_it() {
        // The two tests above, in a process that was started so.
        let mut command = Command::new("sh");
        command.args(["-c", "trap '' INT QUIT HUP; exec \"$0\" --exact \"$@\""]);
        command.arg(std::env::current_exe().unwrap()).args([
            "tests::it_has_the_signals_that_ask_it_to_end_as_by_default",
            "tests::it_and_those_it_started_are_asked_to_end_and_can_do_something_first",
        ]);
        let output = command.output().unwrap();
        let printed = String::from_utf8_lossy(&output.stdout);
        assert!(printed.contains("2 passed"), "{printed}");
    }

    #[test]
    fn nothing_is_done_because_another_of_them_ended_first() {
        // Forty shells, and then what each waits for: macOS kills all of those before it comes
        // to the shells. A shell that sees its own end says so, and goes on with its script.
        let script = "exec 2>&1; i=0; while [ $i -lt 40 ]; do \
                      (sleep 0.2; sleep 30; echo late) & i=$((i+1)); done; \
                      sleep 0.4; echo started; wait";
        let stop_some = || {
            for _ in 0..4 {
                let mut command = Command::new("sh");
                command.args(["-c", script]);
                own_group(&mut command);
                let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
                let mut output = BufReader::new(child.stdout.take().unwrap());
                let mut line = String::new();
                output.read_line(&mut line).unwrap();
                kill_tree(&mut child);
                output.read_to_string(&mut line).unwrap();
                assert_eq!(line, "started\n");
                child.wait().unwrap();
            }
        };
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(stop_some);
            }
        });
    }

    #[test]
    fn a_process_that_is_just_being_started_ends_too() {
        // In the moments after it has written its line, the shell starts `sleep`. A single
        // kill misses it there in up to four of ten times on macOS.
        for moment in 0..150 {
            let mut command = Command::new("sh");
            command.args(["-c", "echo started; sleep 30; echo late"]);
            own_group(&mut command);
            let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
            let mut output = BufReader::new(child.stdout.take().unwrap());
            let mut line = String::new();
            output.read_line(&mut line).unwrap();

            // Not a sleep, which takes longer than it is told.
            let written = Instant::now();
            while written.elapsed() < Duration::from_micros(2 * moment) {
                std::hint::spin_loop();
            }
            let killed = Instant::now();
            kill_tree(&mut child);
            output.read_to_string(&mut line).unwrap();
            assert!(killed.elapsed() < Duration::from_secs(20), "one was left");
            assert_eq!(line, "started\n");
            child.wait().unwrap();
        }
    }

    #[test]
    fn it_ends_too_if_the_computer_is_too_busy_to_look_in_time() {
        // As above, but this thread goes on only when all the time for it is over.
        let start_and_kill = |moment: u64| {
            let mut command = Command::new("sh");
            command.args(["-c", "echo started; sleep 30; echo late"]);
            own_group(&mut command);
            let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
            let mut output = BufReader::new(child.stdout.take().unwrap());
            let mut line = String::new();
            output.read_line(&mut line).unwrap();
            let written = Instant::now();
            while written.elapsed() < Duration::from_micros(2 * moment) {
                std::hint::spin_loop();
            }
            let killed = Instant::now();
            assert!(kill_group_held(child.id(), || {
                std::thread::sleep(KILL_TIMEOUT + KILL_POLL);
            }));
            output.read_to_string(&mut line).unwrap();
            assert!(killed.elapsed() < Duration::from_secs(20), "one was left");
            assert_eq!(line, "started\n");
            child.wait().unwrap();
        };
        std::thread::scope(|scope| {
            for first in 0..16 {
                scope.spawn(move || (0..5).for_each(|it| start_and_kill(first + 16 * it)));
            }
        });
    }
}
