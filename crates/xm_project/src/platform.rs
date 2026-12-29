//! The parts of the project crate that depend on the operating system.

use std::fs::{File, Metadata};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
#[cfg(unix)]
use std::time::UNIX_EPOCH;
use std::{env, io};

/// The folder where this user's applications keep their data, as the system defines it.
#[cfg(target_os = "macos")]
pub fn user_data_dir() -> Option<PathBuf> {
    Some(env::home_dir()?.join("Library").join("Application Support"))
}

/// The folder where this user's applications keep their data, as the system defines it.
#[cfg(target_os = "windows")]
pub fn user_data_dir() -> Option<PathBuf> {
    env::var_os("APPDATA").map(PathBuf::from)
}

/// The folder where this user's applications keep their data: the XDG data folder.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn user_data_dir() -> Option<PathBuf> {
    match env::var_os("XDG_DATA_HOME") {
        Some(folder) if !folder.is_empty() => Some(PathBuf::from(folder)),
        _ => Some(env::home_dir()?.join(".local").join("share")),
    }
}

/// The folders where the system puts the disks that are connected, each in one of its own.
#[cfg(target_os = "macos")]
pub(crate) const DISKS: &[&str] = &["/Volumes"];

/// The folders where the system puts the disks that are connected, each in one of its own.
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) const DISKS: &[&str] = &["/media", "/mnt"];

/// The folders where the system puts the disks that are connected: none, each has a letter.
#[cfg(not(unix))]
pub(crate) const DISKS: &[&str] = &[];

/// Makes a folder, and those it is in, that only the user can look in, if it is not there.
#[cfg(unix)]
pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700).create(path)
}

/// Makes a folder that only the user can look in, from the moment it is there. Fails if
/// anything is there, also a link.
#[cfg(unix)]
pub(crate) fn make_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

/// Makes a folder where nothing is. In the folder of a user's data only they can look.
#[cfg(not(unix))]
pub(crate) fn make_private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir(path)
}

/// Makes a folder, and those it is in, if it is not there. In the folder of a user's data
/// only they can look.
#[cfg(not(unix))]
pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

/// Writes a file that only the user can read. One that is there already keeps who can.
#[cfg(unix)]
pub(crate) fn write_private(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    let options = options.write(true).create(true).truncate(true).mode(0o600);
    options.open(path)?.write_all(text.as_bytes())
}

/// Writes a file. In the folder of a user's data only they can read it.
#[cfg(not(unix))]
pub(crate) fn write_private(path: &Path, text: &str) -> io::Result<()> {
    std::fs::write(path, text)
}

/// What something is and who may use it, in the numbers of POSIX.
#[cfg(unix)]
pub(crate) fn mode_of(about: &Metadata) -> u32 {
    std::os::unix::fs::MetadataExt::mode(about)
}

/// What something is, in the numbers of POSIX: a folder or a file, as this system has nothing
/// else in a folder.
#[cfg(not(unix))]
pub(crate) fn mode_of(about: &Metadata) -> u32 {
    if about.is_dir() { 0o040_000 } else { 0o100_000 }
}

/// Opens a file to read. Something else, as a pipe, is opened without waiting for who writes in
/// it, to be seen by who asked.
#[cfg(unix)]
pub(crate) fn open_at_once(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    Ok(open(path, flags, Mode::empty())?.into())
}

/// Opens a file to read.
#[cfg(not(unix))]
pub(crate) fn open_at_once(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// Has what [`open_at_once`] opened wait for its disk, as any file does.
#[cfg(unix)]
pub(crate) fn let_wait(file: &File) -> io::Result<()> {
    Ok(rustix::fs::fcntl_setfl(file, rustix::fs::OFlags::empty())?)
}

/// It waits already.
#[cfg(not(unix))]
pub(crate) fn let_wait(_: &File) -> io::Result<()> {
    Ok(())
}

/// Whether a file was written, or put in its place, since then. The system keeps when it was last
/// changed in any way, which who gives it an older time does not hide, as `cp -p` and `tar` do.
#[cfg(unix)]
pub(crate) fn is_changed_since(about: &Metadata, since: SystemTime) -> bool {
    use std::os::unix::fs::MetadataExt;
    let since = since.duration_since(UNIX_EPOCH).unwrap_or_default();
    let since = (since.as_secs() as i64, i64::from(since.subsec_nanos()));
    (about.ctime(), about.ctime_nsec()) >= since
}

/// Whether a file was written since then, by the time it has: one that is given an older time
/// was not.
#[cfg(not(unix))]
pub(crate) fn is_changed_since(about: &Metadata, since: SystemTime) -> bool {
    about.modified().is_ok_and(|it| it >= since)
}

/// Whether [`move_to_trash`] can work on this system.
pub fn has_trash() -> bool {
    cfg!(target_os = "macos")
}

/// Moves the file or directory at `path` to the system's Trash, from where the user can put
/// it back.
#[cfg(target_os = "macos")]
pub fn move_to_trash(path: &Path) -> io::Result<()> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let Some(path) = path.to_str() else {
        let message = "The path is not valid UTF-8.";
        return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|error| io::Error::other(error.localizedDescription().to_string()))
}

/// Moves the file or directory at `path` to the system's Trash. Not done yet on this system.
#[cfg(not(target_os = "macos"))]
pub fn move_to_trash(_path: &Path) -> io::Result<()> {
    let message = "Moving to the Trash is not supported on this system yet.";
    Err(io::Error::new(io::ErrorKind::Unsupported, message))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Puts a file in the user's real Trash, so it is not run with the others:
    /// `cargo test -p xm_project -- --ignored`.
    #[test]
    #[ignore]
    fn a_file_moved_to_the_trash_is_gone_from_its_folder() {
        let folder = std::env::temp_dir().join(format!("xmide-trash-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("xmide-trash-test.txt");
        std::fs::write(&file, "bye").unwrap();
        move_to_trash(&file).unwrap();
        assert!(!file.exists());
        assert!(move_to_trash(&file).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
