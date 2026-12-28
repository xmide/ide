//! The side of [`carry`](super) that an agent starts: a program that only carries lines.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::Path;

use super::{KEY, SOCKET, WORD};

/// If this program was started to carry lines: does so until its input or the xmide it speaks with
/// ends, and gives the code to end with. `None` if it was not: the program is then the IDE. With
/// only a part of what it needs, or a word that is not right, it is not, and ends at once.
///
/// To be called first thing in `main`.
pub fn run() -> Option<i32> {
    let word = std::env::args_os().nth(1);
    let is_word = word.as_deref() == Some(OsStr::new(WORD));
    match (is_word, std::env::var_os(SOCKET), std::env::var_os(KEY)) {
        (false, None, None) => None,
        (true, Some(socket), Some(key)) => {
            match carry(Path::new(&socket), key.to_str().unwrap_or_default()) {
                Ok(()) => Some(0),
                Err(error) => Some(fail(&format!("no tools for the agent: {error}"))),
            }
        }
        _ => Some(fail(&format!(
            "not started as the IDE: {WORD}, {SOCKET} and {KEY} are for what an agent starts, all \
             three"
        ))),
    }
}

/// Says why on the output for errors, which is not for the protocol: an agent keeps it in its log,
/// and a user who has such a variable by accident sees it. Never a secret.
fn fail(why: &str) -> i32 {
    // Nobody may read it.
    let _ = writeln!(io::stderr(), "xmide: {why}");
    1
}

/// Not done on this system yet: there is no door.
#[cfg(not(unix))]
fn carry(_socket: &Path, _key: &str) -> io::Result<()> {
    Err(super::door::unsupported())
}

#[cfg(unix)]
use unix::carry;

#[cfg(unix)]
mod unix {
    use std::net::Shutdown;
    use std::os::fd::AsFd;
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::time::{Duration, Instant};
    use std::{io, thread};

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::{Errno, read, write};

    use crate::carry::KEY_LENGTH;

    /// How long it goes on once one side has ended, for what is still on its way.
    const LAST: Duration = Duration::from_millis(500);

    /// How often it looks anew who has ended while one side has something that is not taken. On
    /// macOS the end of a side that still has something to read wakes nobody who waits already.
    const LOOK: Duration = Duration::from_millis(200);

    /// How often it looks in that time, when nothing moves: the side that has ended is said to be
    /// ready each time.
    const POLL: Duration = Duration::from_millis(5);

    /// How much is written at once. The system says that there is room for as much, so no write
    /// waits.
    const PIECE: usize = 512;

    /// Carries what comes on the input to the door at `socket`, and back to the output. An error if
    /// it was not the input that ended first.
    ///
    /// All sides are waited for at once, so that a slow one does not hide that another has ended.
    /// What one does not take is not read from the other: little is held here.
    pub fn carry(socket: &Path, key: &str) -> io::Result<()> {
        let door = UnixStream::connect(socket)?;
        let (input, output) = (io::stdin(), io::stdout());
        let (input, output) = (input.as_fd(), output.as_fd());
        // What was read from one side and not yet written to the other.
        let (mut up, mut down) = (Vec::new(), Vec::new());
        let mut chunk = vec![0; 64 * 1024];
        // The door was given the secret: if it is not right, the door closes.
        let mut has_asked = false;
        let (mut reads_input, mut input_ended) = (true, false);
        let mut last: Option<Instant> = None;
        while last.is_none_or(|it| Instant::now() < it) {
            let wanted = |is_wanted, flags| if is_wanted { flags } else { PollFlags::empty() };
            let wants_input = has_asked && reads_input && up.is_empty();
            let wants_door = !has_asked || down.is_empty();
            let of_input = PollFlags::HUP | wanted(wants_input, PollFlags::IN);
            let of_door = PollFlags::HUP
                | wanted(wants_door, PollFlags::IN)
                | wanted(!up.is_empty(), PollFlags::OUT);
            let of_output = wanted(has_asked && !down.is_empty(), PollFlags::OUT);
            let mut sides = [
                PollFd::new(&input, of_input),
                PollFd::new(&door, of_door),
                PollFd::new(&output, of_output),
            ];
            let is_idle = has_asked && up.is_empty() && down.is_empty();
            let left = match last {
                Some(last) => Some(last.saturating_duration_since(Instant::now())),
                None => (!is_idle).then_some(LOOK),
            };
            let left = left.and_then(|it| Timespec::try_from(it).ok());
            match poll(&mut sides, left.as_ref()) {
                Ok(_) | Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
            let [input_is, door_is, output_is] = sides.map(|it| it.revents());
            // Nobody reads it any more. Linux says so also when nothing is asked of it.
            if output_is.intersects(PollFlags::HUP | PollFlags::ERR) {
                return Err(io::ErrorKind::BrokenPipe.into());
            }

            let mut moved = false;
            // Also if it is said to be in no order: to read then says what it is.
            if wants_input && !input_is.is_empty() {
                match done(read(input, &mut chunk))? {
                    Some(0) => {
                        reads_input = false;
                        // The door may still answer what it has.
                        let _ = door.shutdown(Shutdown::Write);
                    }
                    size => moved |= take(&mut up, &chunk, size),
                }
            }
            if wants_door && door_is.intersects(!PollFlags::OUT) {
                let room = if has_asked {
                    chunk.len()
                } else {
                    KEY_LENGTH - down.len()
                };
                match done(read(&door, &mut chunk[..room]))? {
                    Some(0) => break,
                    size => moved |= take(&mut down, &chunk, size),
                }
                if !has_asked && down.len() == KEY_LENGTH {
                    up.append(&mut down);
                    up.extend_from_slice(key.as_bytes());
                    has_asked = true;
                }
            }
            for (held, side, has_room) in [
                (&mut up, door.as_fd(), door_is.contains(PollFlags::OUT)),
                (&mut down, output, !output_is.is_empty()),
            ] {
                let piece = held.len().min(PIECE);
                if has_room && let Some(size) = done(write(side, &held[..piece]))? {
                    held.drain(..size);
                    moved = true;
                }
            }
            input_ended |= !reads_input || input_is.contains(PollFlags::HUP);
            if input_ended || door_is.contains(PollFlags::HUP) {
                last.get_or_insert_with(|| Instant::now() + LAST);
                if !moved {
                    thread::sleep(POLL);
                }
            }
        }
        match input_ended {
            true => Ok(()),
            false => Err(io::Error::other("xmide closed the connection")),
        }
    }

    /// Keeps what was read. Whether it was something.
    fn take(held: &mut Vec<u8>, chunk: &[u8], size: Option<usize>) -> bool {
        held.extend_from_slice(&chunk[..size.unwrap_or(0)]);
        size.is_some()
    }

    /// `None` if it was not the moment for it.
    fn done(result: rustix::io::Result<usize>) -> io::Result<Option<usize>> {
        match result {
            Ok(size) => Ok(Some(size)),
            Err(Errno::INTR | Errno::AGAIN) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}
