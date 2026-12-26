//! What an xmide that crashed, or was ended by force, left in the folder of the sockets: the
//! ssh that keeps each of its connections goes on by itself, connected to the machine.
//!
//! Beside the socket of a connection is a file that the xmide that made it holds locked. The
//! system lets go of it when that process ends, however it ends. So a lock that can be had is
//! of an xmide that does not run any more, whoever has its process id now.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::Ssh;

/// The end of the name of those files.
const LOCK: &str = "lock";

/// How long an ssh whose xmide ended while it connected may still take to make its socket.
const CONNECTING: Duration = Duration::from_secs(10 * 60);

/// Says that the connection with a socket is of this process. Deleted when it is dropped.
pub(crate) struct Owned {
    path: PathBuf,
    /// Locked while it is open.
    _file: File,
}

impl Owned {
    /// To be made before the socket is.
    pub(crate) fn new(socket: &Path) -> io::Result<Self> {
        // It has its name once it is locked, so nobody finds it free before that.
        let new = socket.with_extension("new");
        let file = File::create(&new)?;
        // Where files cannot be locked nobody else gets the lock either: nothing is closed.
        let _ = file.lock();
        let path = socket.with_extension(LOCK);
        fs::rename(&new, &path)?;
        Ok(Self { path, _file: file })
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Closes the connections of every xmide that does not run any more, and removes their
/// sockets. Those of one that runs, this one or another, are left alone.
pub fn close_left(ssh: &Ssh) {
    // There may be no folder: nothing was ever connected to. And one that is somewhere else,
    // behind a link that another user could make, is not ours to delete in.
    if !fs::symlink_metadata(&ssh.sockets).is_ok_and(|it| it.is_dir()) {
        return;
    }
    let files = fs::read_dir(&ssh.sockets).into_iter().flatten().flatten();
    for path in files.map(|file| file.path()) {
        if path.extension().is_none_or(|it| it != LOCK) {
            continue;
        }
        let Ok(file) = File::options().write(true).open(&path) else {
            continue;
        };
        if file.try_lock().is_err() {
            continue;
        }
        let socket = path.with_extension("");
        if !socket.exists() {
            // Its xmide ended while ssh connected, which may still come to have a socket.
            let made = file.metadata().and_then(|it| it.modified());
            let age = made.ok().and_then(|made| made.elapsed().ok());
            if age.is_none_or(|age| age < CONNECTING) {
                continue;
            }
        }
        // The name of the machine is not used, nor is the configuration of the user, which
        // could run something: the socket is said.
        let asked = Command::new(&ssh.program)
            .args(["-F", "/dev/null", "-S"])
            .arg(&socket)
            .args(["-O", "exit", "--", "left"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        // Without an ssh to ask, the socket is the only way to that connection: for later.
        if asked.is_ok() {
            // Refused, there is nobody behind the socket.
            let _ = fs::remove_file(&socket);
            let _ = fs::remove_file(socket.with_extension("ask"));
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
#[path = "left_tests.rs"]
mod tests;
