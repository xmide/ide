//! The parts of the connections that depend on the operating system.

use std::io;
use std::path::Path;

/// The longest path a socket can have, in bytes: the smallest limit of the systems we run
/// on (macOS allows 103, Linux 107).
pub const LONGEST_SOCKET_PATH: usize = 103;

/// Makes the folder at `path`, with those above it, for this user alone: nobody else can
/// reach the sockets in it. One that is there is made private again.
#[cfg(unix)]
pub fn private_folder(path: &Path) -> io::Result<()> {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
}

/// ssh cannot share a connection on this system (decision-54): there is nothing to make.
#[cfg(not(unix))]
pub fn private_folder(_path: &Path) -> io::Result<()> {
    let message = "Connections over SSH are not supported on this system yet.";
    Err(io::Error::new(io::ErrorKind::Unsupported, message))
}
