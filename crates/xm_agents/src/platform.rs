//! What depends on the operating system in reading the files of an agent.

use std::fs::{File, Metadata};
use std::io;
use std::path::{Component, Path};

/// Opens the file that is at `inside` in `folder` to read it, if there is no link on the way
/// from one to the other: what was looked at may have become one since. Something else than a
/// file, as a pipe, is opened without waiting for it, to be seen by who asked.
#[cfg(unix)]
pub(crate) fn open_in(folder: &Path, inside: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open, openat};

    let file = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let on_the_way = file | OFlags::DIRECTORY;
    let mut at = open(folder, on_the_way, Mode::empty())?;
    let mut names = inside.components().peekable();
    while let Some(name) = names.next() {
        let Component::Normal(name) = name else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let flags = if names.peek().is_some() {
            on_the_way
        } else {
            file
        };
        at = openat(&at, name, flags, Mode::empty())?;
    }
    Ok(at.into())
}

/// Not as sure on this system: a link that is put there in this very moment is followed.
#[cfg(not(unix))]
pub(crate) fn open_in(folder: &Path, inside: &Path) -> io::Result<File> {
    let path = folder.join(inside);
    if path.canonicalize()? != path
        || inside
            .components()
            .any(|it| !matches!(it, Component::Normal(_)))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    File::open(path)
}

/// When something of a file last changed, by the clock of the system: unlike the time it was
/// written, no program can set it.
#[cfg(unix)]
pub(crate) fn changed(about: &Metadata) -> Option<(i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    Some((about.ctime(), about.ctime_nsec()))
}

/// Not known on this system.
#[cfg(not(unix))]
pub(crate) fn changed(_: &Metadata) -> Option<(i64, i64)> {
    None
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::io::Read;
    use std::os::unix::fs::symlink;

    use super::*;

    /// As when it became one after it was looked at.
    #[test]
    fn a_link_on_the_way_is_not_followed_and_a_pipe_not_waited_for() {
        let folder = std::env::temp_dir().join(format!("xm-open-in-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("in/deep")).unwrap();
        fs::create_dir_all(folder.join("out")).unwrap();
        fs::write(folder.join("in/deep/a"), "in").unwrap();
        fs::write(folder.join("out/a"), "out").unwrap();
        symlink("../out", folder.join("in/link")).unwrap();
        symlink("../../out/a", folder.join("in/deep/link")).unwrap();
        symlink("in", folder.join("other")).unwrap();
        let mut pipe = std::process::Command::new("mkfifo");
        pipe.arg(folder.join("in/pipe"));
        assert!(pipe.status().unwrap().success());

        let open = |inside: &str| open_in(&folder.join("in"), Path::new(inside));
        let mut text = String::new();
        open("deep/a").unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "in");
        for inside in ["link/a", "deep/link", "../out/a", "/out/a", "none"] {
            assert!(open(inside).is_err(), "{inside}");
        }
        assert!(open_in(&folder.join("other"), Path::new("deep/a")).is_err());
        assert!(!open("pipe").unwrap().metadata().unwrap().is_file());
        fs::remove_dir_all(&folder).unwrap();
    }
}
