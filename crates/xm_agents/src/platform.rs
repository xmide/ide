//! What depends on the operating system in reading and writing the files of an agent.

use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io;
use std::path::{Component, Path};

#[cfg(unix)]
use rustix::fs::{AtFlags, Mode, OFlags, fsync, mkdirat, open, openat, renameat, statat, unlinkat};
#[cfg(any(target_os = "macos", target_os = "linux"))]
use rustix::fs::{RenameFlags, renameat_with};
#[cfg(unix)]
use rustix::io::Errno;

/// A folder that was opened, so that what is done in it is done there also when something else
/// gets its name meanwhile. Nothing in it is reached through a link.
#[cfg(unix)]
pub(crate) struct Folder(std::os::fd::OwnedFd);

#[cfg(unix)]
impl Folder {
    /// The folder at `inside` in `from`, if there is no link on the way from one to the other: what
    /// was looked at may have become one since. Those that are not there are made if `make`.
    pub(crate) fn open(from: &Path, inside: &Path, make: bool) -> io::Result<Self> {
        let flags = Self::FLAGS | OFlags::DIRECTORY;
        let mut at = open(from, flags, Mode::empty())?;
        for name in inside.components() {
            let Component::Normal(name) = name else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            let mut next = openat(&at, name, flags, Mode::empty());
            if make && next.as_ref().is_err_and(|it| *it == Errno::NOENT) {
                match mkdirat(&at, name, Mode::from_raw_mode(0o777)) {
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(error) => return Err(error.into()),
                }
                next = openat(&at, name, flags, Mode::empty());
            }
            at = next?;
        }
        Ok(Self(at))
    }

    const FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::CLOEXEC)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::NONBLOCK);

    /// Opens a file of it to read. Something else, as a pipe, is opened without waiting for it, to
    /// be seen by who asked.
    pub(crate) fn file(&self, name: &OsStr) -> io::Result<File> {
        Ok(openat(&self.0, name, Self::FLAGS, Mode::empty())?.into())
    }

    /// Whether the user may write in a file of it. Another could take its place all the same.
    pub(crate) fn check_writable(&self, name: &OsStr) -> io::Result<()> {
        let flags = Self::FLAGS.difference(OFlags::RDONLY) | OFlags::WRONLY;
        openat(&self.0, name, flags, Mode::empty())?;
        Ok(())
    }

    /// Makes a file, where there is nothing.
    pub(crate) fn make(&self, name: &OsStr) -> io::Result<File> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        Ok(openat(&self.0, name, flags, Mode::from_raw_mode(0o666))?.into())
    }

    /// Gives a file the name of another one, which goes.
    pub(crate) fn replace(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        renameat(&self.0, from, &self.0, to)?;
        self.sync();
        Ok(())
    }

    /// Gives a file another name, if nothing has it: the disk says so in the same moment, by its
    /// own idea of which names are the same.
    ///
    /// # Errors
    /// [`io::ErrorKind::AlreadyExists`] if something has the name.
    pub(crate) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let about = |name| statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW);
        let its = about(from)?;
        let is_same = about(to).is_ok_and(|it| (it.st_dev, it.st_ino) == (its.st_dev, its.st_ino));
        if is_same && its.st_nlink == 1 {
            // It is found by both, as with other capitals on a disk that does not mind them.
            return self.replace(from, to);
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let done = renameat_with(&self.0, from, &self.0, to, RenameFlags::NOREPLACE);
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let done = Err(Errno::NOSYS);
        self.or_claim(done, from, to)
    }

    /// What is done after a rename in one step, which not every disk can, as those that other
    /// systems read too. There an empty file takes the name first, and then the other its place.
    fn or_claim(&self, done: rustix::io::Result<()>, from: &OsStr, to: &OsStr) -> io::Result<()> {
        if !matches!(done, Err(Errno::INVAL | Errno::NOTSUP | Errno::NOSYS)) {
            done?;
            self.sync();
            return Ok(());
        }
        self.make(to)?;
        self.replace(from, to).inspect_err(|_| {
            let _ = self.remove(to);
        })
    }

    /// Removes a file or a link, and never a folder or what a link leads to.
    pub(crate) fn remove(&self, name: &OsStr) -> io::Result<()> {
        unlinkat(&self.0, name, AtFlags::empty())?;
        self.sync();
        Ok(())
    }

    /// Has the names on the disk, as far as it can: what was done is done.
    fn sync(&self) {
        let _ = fsync(&self.0);
    }
}

/// Not as sure on this system: a link that is put there in this very moment is followed.
#[cfg(not(unix))]
pub(crate) struct Folder(std::path::PathBuf);

#[cfg(not(unix))]
impl Folder {
    pub(crate) fn open(from: &Path, inside: &Path, make: bool) -> io::Result<Self> {
        let mut at = from.to_path_buf();
        for name in inside.components() {
            let Component::Normal(name) = name else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            at.push(name);
            if make && at.symlink_metadata().is_err() {
                std::fs::create_dir(&at)?;
            }
        }
        match at.canonicalize()? == at {
            true => Ok(Self(at)),
            false => Err(io::ErrorKind::InvalidInput.into()),
        }
    }

    fn plain(&self, name: &OsStr) -> io::Result<std::path::PathBuf> {
        let path = self.0.join(name);
        match path.symlink_metadata()?.is_file() {
            true => Ok(path),
            false => Err(io::ErrorKind::InvalidInput.into()),
        }
    }

    pub(crate) fn file(&self, name: &OsStr) -> io::Result<File> {
        File::open(self.plain(name)?)
    }

    pub(crate) fn check_writable(&self, name: &OsStr) -> io::Result<()> {
        let file = File::options().write(true).open(self.plain(name)?);
        file.map(drop)
    }

    pub(crate) fn make(&self, name: &OsStr) -> io::Result<File> {
        File::create_new(self.0.join(name))
    }

    pub(crate) fn replace(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        std::fs::rename(self.0.join(from), self.0.join(to))
    }

    pub(crate) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let (old, new) = (self.0.join(from), self.0.join(to));
        if new
            .canonicalize()
            .is_ok_and(|it| old.canonicalize().is_ok_and(|its| it == its))
        {
            return self.replace(from, to);
        }
        self.make(to)?;
        self.replace(from, to).inspect_err(|_| {
            let _ = self.remove(to);
        })
    }

    pub(crate) fn remove(&self, name: &OsStr) -> io::Result<()> {
        std::fs::remove_file(self.0.join(name))
    }
}

/// Opens the file that is at `inside` in `folder` to read it ([`Folder::file`]), if there is no
/// link on the way from one to the other.
pub(crate) fn open_in(folder: &Path, inside: &Path) -> io::Result<File> {
    match (inside.parent(), inside.file_name()) {
        (Some(way), Some(name)) => Folder::open(folder, way, false)?.file(name),
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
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

    /// On a disk that cannot do it in one step.
    #[test]
    fn a_name_is_taken_first_and_never_from_another() {
        let folder = std::env::temp_dir().join(format!("xm-claim-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a"), "a").unwrap();
        fs::write(folder.join("b"), "b").unwrap();
        let its = Folder::open(&folder.canonicalize().unwrap(), Path::new(""), false).unwrap();
        let claim =
            |from: &str, to: &str| its.or_claim(Err(Errno::NOTSUP), from.as_ref(), to.as_ref());
        let taken = claim("a", "b").unwrap_err();
        assert_eq!(taken.kind(), io::ErrorKind::AlreadyExists);
        assert!(claim("none", "c").is_err() && !folder.join("c").exists());
        claim("a", "c").unwrap();
        assert!(!folder.join("a").exists());
        let read = |name| fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!((read("b"), read("c")), ("b".into(), "a".into()));
        // Any other error is one, and a second name of the same file is a name that is taken.
        let other = its.or_claim(Err(Errno::ACCESS), "c".as_ref(), "d".as_ref());
        assert!(other.is_err() && !folder.join("d").exists());
        fs::hard_link(folder.join("c"), folder.join("d")).unwrap();
        let taken = its.rename("c".as_ref(), "d".as_ref()).unwrap_err();
        assert_eq!(taken.kind(), io::ErrorKind::AlreadyExists);
        fs::remove_dir_all(&folder).unwrap();
    }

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
