//! Who is at the other end of a socket of this machine, and under which process that one is. The
//! system says both; nothing here asks the process.

#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::io;
use std::os::unix::net::UnixStream;

/// A process. With when it started, as its number is given again to another once it is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Process {
    pub id: u32,
    parent: u32,
    started: Moment,
}

/// When something was, by the clock with which the system says when a process started. Only for
/// comparing.
pub(crate) type Moment = u64;

/// How far up a process is looked for. Nobody has as many above.
const MOST_ABOVE: usize = 100;

pub(crate) use system::{now, process};

/// The process that uses the other end of `stream`, if it is one that had started at `known`.
///
/// `known` is a moment since which the other side has shown that it is alive, by an answer that it
/// could not have had before. Without it a process could connect and end, and its number go to one
/// that is allowed. That one started later than `known`, so it is not taken for the other.
///
/// Of macOS it is the one that used it last, also if another made the connection. Of Linux it is
/// the one that connected, and since 6.5 it is known whether that one is still there. Before 6.5
/// its number may have gone to another between its connecting and `known`, which is some
/// milliseconds.
pub(crate) fn caller(stream: &UnixStream, known: Moment) -> Option<Process> {
    let (id, is_there) = system::peer(stream)?;
    let caller = process(id)?;
    (caller.started <= known && is_there()).then_some(caller)
}

impl Process {
    /// Whether it is `other` or was started by it, or by one that was, and so on. All between them
    /// have to be there still: what is left by its parent is of nobody any more.
    pub fn is_under(self, other: &Self) -> bool {
        let mut child = self;
        for _ in 0..MOST_ABOVE {
            if child.is(other) {
                return true;
            }
            let parent = process(child.parent);
            // A process that ends leaves its children to another before its number is free. So if
            // the child still has the same parent after that was looked at, it was that one.
            match process(child.id) {
                Some(again) if !again.is(&child) => return false,
                Some(again) if again.parent != child.parent => child = again,
                Some(_) => match parent {
                    Some(parent) => child = parent,
                    None => return false,
                },
                None => return false,
            }
        }
        false
    }

    fn is(&self, other: &Self) -> bool {
        (self.id, self.started) == (other.id, other.started)
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::mem::MaybeUninit;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{Moment, Process};

    pub(crate) fn process(id: u32) -> Option<Process> {
        let id = i32::try_from(id).ok()?;
        let mut about = MaybeUninit::<libc::proc_bsdinfo>::uninit();
        let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
        #[expect(
            unsafe_code,
            reason = "it is told the size, and is read only if all of it was written"
        )]
        let about = unsafe {
            let kind = libc::PROC_PIDTBSDINFO;
            let written = libc::proc_pidinfo(id, kind, 0, about.as_mut_ptr().cast(), size);
            (written == size).then(|| about.assume_init())
        }?;
        Some(Process {
            id: about.pbi_pid,
            parent: about.pbi_ppid,
            started: about.pbi_start_tvsec * 1_000_000 + about.pbi_start_tvusec,
        })
    }

    pub(crate) fn now() -> Moment {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        now.map_or(0, |it| it.as_micros() as Moment)
    }

    pub(super) fn peer(stream: &UnixStream) -> Option<(u32, impl Fn() -> bool)> {
        let id = super::option(stream.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID);
        let id: libc::pid_t = id.ok()?;
        Some((u32::try_from(id).ok()?, || true))
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::fs;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::net::UnixStream;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    use super::{Moment, Process};

    /// As in asm-generic/socket.h, since Linux 6.5.
    const SO_PEERPIDFD: libc::c_int = 77;

    pub(crate) fn process(id: u32) -> Option<Process> {
        let about = fs::read_to_string(format!("/proc/{id}/stat")).ok()?;
        // Its name comes before, in brackets, and can have any character.
        let (_, about) = about.rsplit_once(')')?;
        let mut about = about.split_ascii_whitespace();
        let parent = about.nth(1)?.parse().ok()?;
        let started = about.nth(17)?.parse().ok()?;
        Some(Process {
            id,
            parent,
            started,
        })
    }

    /// In hundredths of a second since the machine started, as in `stat`.
    pub(crate) fn now() -> Moment {
        let uptime = fs::read_to_string("/proc/uptime").unwrap_or_default();
        let uptime = uptime.split_whitespace().next().unwrap_or_default();
        uptime.replace('.', "").parse().unwrap_or(0)
    }

    pub(super) fn peer(stream: &UnixStream) -> Option<(u32, impl Fn() -> bool)> {
        let of = stream.as_raw_fd();
        let id: libc::ucred = super::option(of, libc::SOL_SOCKET, libc::SO_PEERCRED).ok()?;
        let itself: Option<libc::c_int> = match super::option(of, libc::SOL_SOCKET, SO_PEERPIDFD) {
            Ok(itself) => Some(itself),
            // The system is older than that.
            Err(error) if error.raw_os_error() == Some(libc::ENOPROTOOPT) => None,
            // It is gone already, and its number may be of another.
            Err(_) => return None,
        };
        #[expect(unsafe_code, reason = "the system just made it for us")]
        let itself = itself.map(|it| unsafe { OwnedFd::from_raw_fd(it) });
        let is_there = move || {
            itself.as_ref().is_none_or(|it| {
                // It can be read once the process has ended.
                let mut its = [PollFd::new(it, PollFlags::IN)];
                poll(&mut its, Some(&Timespec::default())) == Ok(0)
            })
        };
        Some((u32::try_from(id.pid).ok()?, is_there))
    }
}

/// An option of a socket, whose type has to be the one that the system writes for it.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn option<T: Copy>(of: libc::c_int, level: libc::c_int, name: libc::c_int) -> io::Result<T> {
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut size = size_of::<T>() as libc::socklen_t;
    #[expect(
        unsafe_code,
        reason = "it is told the size, and is read only if all of it was written"
    )]
    unsafe {
        let done = libc::getsockopt(of, level, name, value.as_mut_ptr().cast(), &raw mut size);
        match done == 0 && size as usize == size_of::<T>() {
            true => Ok(value.assume_init()),
            false => Err(io::Error::last_os_error()),
        }
    }
}

/// Not known on this system: nobody is let in.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod system {
    use std::os::unix::net::UnixStream;

    use super::{Moment, Process};

    pub(crate) fn process(_id: u32) -> Option<Process> {
        None
    }

    pub(crate) fn now() -> Moment {
        0
    }

    pub(super) fn peer(_stream: &UnixStream) -> Option<(u32, fn() -> bool)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn a_process_is_under_those_that_started_it_and_no_other() {
        let own = process(std::process::id()).unwrap();
        let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
        let its = process(child.id()).unwrap();
        assert!(its.is_under(&own) && its.is_under(&its));
        assert!(!own.is_under(&its));
        // One that had the same number before.
        let before = Process {
            started: own.started - 1,
            ..own
        };
        assert!(!its.is_under(&before) && !own.is_under(&before));
        let its_before = Process {
            started: its.started - 1,
            ..its
        };
        assert!(!its_before.is_under(&own));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!its.is_under(&own), "it is gone");
    }

    #[test]
    fn a_caller_that_started_later_than_it_was_heard_is_another_one() {
        let (one, _other) = UnixStream::pair().unwrap();
        let own = process(std::process::id()).unwrap();
        assert!(own.started <= now());
        assert_eq!(caller(&one, now()), Some(own));
        assert_eq!(caller(&one, own.started), Some(own));
        assert_eq!(caller(&one, own.started - 1), None);
    }
}
