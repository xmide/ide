//! The files of a machine: this one, or one a window is connected to (decision-54).
//!
//! What shows a project asks its [`Files`] and never the disk, so that the project can be
//! on another machine. A path is a path of that machine.
//!
//! An answer is a future and can take as long as a network does. Nothing is asked before it
//! is polled, and it is polled away from the UI thread: the local disk does its work on the
//! thread that polls.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use crate::file::{self, encode};
use crate::{FileFormat, FileStamp, MAX_FILE_SIZE, OpenError, TextFile};

/// An answer of [`Files`] that is on its way.
pub type FileTask<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// What a directory has by one name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// As the directory spells it. Parts that are not valid Unicode are replaced.
    pub name: String,
    /// A directory, or a link to one. A link that leads nowhere is not.
    pub is_directory: bool,
}

/// A directory as it is at one moment: what the folder of a [`Files`] answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Its path with links and `..` resolved: two paths that give the same one are the same
    /// directory.
    pub real_path: PathBuf,
    /// Directories first, then by name without regard to case.
    pub entries: Vec<Listed>,
}

/// Where what is deleted goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delete {
    /// To the Trash of the machine, from where the user can put it back.
    ToTrash,
    /// Nowhere: it cannot be put back.
    ForGood,
}

/// The files of a machine.
pub trait Files: Send + Sync {
    /// What is in a directory, in no order. Only this directory, not the ones inside it.
    fn list(&self, path: &Path) -> FileTask<io::Result<Vec<Listed>>>;

    /// The path with links and `..` resolved. Fails if nothing is there.
    fn real_path(&self, path: &Path) -> FileTask<io::Result<PathBuf>>;

    /// What a file has. One with more than `limit` bytes is refused without being read.
    fn read(&self, path: &Path, limit: u64) -> FileTask<Result<Vec<u8>, OpenError>>;

    /// Replaces what a file has, or makes the file.
    fn write(&self, path: &Path, bytes: Vec<u8>) -> FileTask<io::Result<()>>;

    /// How a file looks now. `None` if there is no such file, or it cannot be looked at.
    fn stamp(&self, path: &Path) -> FileTask<Option<FileStamp>>;

    /// Makes an empty file, or a directory, in a directory that is there. Fails with
    /// [`io::ErrorKind::AlreadyExists`] if something is at `path`, which is left as it is.
    fn create(&self, path: &Path, directory: bool) -> FileTask<io::Result<()>>;

    /// Makes a directory where only the user can look, whatever is put in it: before anything
    /// can be, or it fails ([`not_private`]) and there is none. Fails as [`Self::create`]
    /// does if something is at `path`, whoever made it.
    fn create_private(&self, path: &Path) -> FileTask<io::Result<()>>;

    /// Gives the file or directory at `from` the path `to`. Never replaces: fails with
    /// [`io::ErrorKind::AlreadyExists`] if something else is at `to`. A change of case only
    /// is not a clash where the machine finds the file itself by its new name.
    fn rename(&self, from: &Path, to: &Path) -> FileTask<io::Result<()>>;

    /// Deletes the file at `path`, or the directory with everything in it.
    /// [`Delete::ToTrash`] fails where [`Self::has_trash`] says there is none.
    fn delete(&self, path: &Path, how: Delete) -> FileTask<io::Result<()>>;

    /// Deletes the directory at `path` if nothing is in it. Else it fails, and what is in it
    /// stays, also what got there while this was asked: the machine itself looks and deletes
    /// in one.
    fn delete_empty(&self, path: &Path) -> FileTask<io::Result<()>>;

    /// A folder of the machine of these files, outside any project, where what an edit
    /// deletes or writes over is held while that can be undone: each thing in a folder of
    /// its own there, made with [`Self::create_private`] and named by [`holding_name`], as
    /// others may look in this one. It need not be there yet.
    fn holding_folder(&self) -> PathBuf;

    /// Whether what is deleted can go to a Trash. Where it cannot, whoever deletes asks
    /// the user first, saying that it is for good.
    fn has_trash(&self) -> bool {
        false
    }

    /// Whether the answers take so little that waiting a moment for one is better than
    /// showing that it is on its way.
    fn is_quick(&self) -> bool {
        false
    }

    /// Whether these are the files of this machine: a path of theirs is a path here.
    fn is_local(&self) -> bool {
        false
    }
}

/// A folder of another machine, for whoever reads a whole project of it without being its
/// window: how the folder is reached changes as its window connects again.
pub trait FolderElsewhere: Send + Sync {
    /// The files of that machine. `None` while it is not reached.
    fn files(&self) -> Option<std::sync::Arc<dyn Files>>;

    /// The files under `root`, a folder there, that git does not ignore: paths from it,
    /// with `/` between folders, sorted. Or why they were not listed.
    fn list(&self, root: &Path) -> Result<Vec<String>, String>;

    /// Where programs are started on that machine. `None` while it is not reached, or
    /// if nothing can be run there.
    fn programs(&self) -> Option<std::sync::Arc<dyn xm_process::Programs>> {
        None
    }
}

/// How the folders are named where the files of a machine hold what edits delete.
const HOLDING_PREFIX: &str = "xmide-kept-";

/// A name for a folder to hold something in, another each time. That others may guess it does
/// no harm: a folder that is there already is never used.
pub fn holding_name() -> String {
    format!("{HOLDING_PREFIX}{}", xm_process::token())
}

/// Whether [`holding_name`] gave this name: by it what is held is known. The user's own
/// folders are not named so.
pub fn is_holding_name(name: &str) -> bool {
    let is_number = |it: &str| !it.is_empty() && it.bytes().all(|it| it.is_ascii_digit());
    let token = name.strip_prefix(HOLDING_PREFIX);
    token.is_some_and(|it| it.split('-').count() == 3 && it.split('-').all(is_number))
}

/// The error of [`Files::create_private`] where a machine makes no such folder.
pub fn not_private() -> io::Error {
    let message = "What is deleted is held for undo in a folder that only you can read, \
                   which the other machine does not allow.";
    io::Error::new(io::ErrorKind::Unsupported, message)
}

impl dyn Files {
    /// A directory in the order a file tree shows it, and where it really is.
    pub fn folder(&self, path: &Path) -> FileTask<io::Result<Folder>> {
        let both = futures::future::join(self.real_path(path), self.list(path));
        Box::pin(async move {
            // Asked at once: on another machine each is a trip there and back.
            let (real_path, entries) = both.await;
            let (real_path, mut entries) = (real_path?, entries?);
            // The exact name comes last so that `a` and `A` always end up in the same order.
            entries.sort_by_cached_key(|entry| {
                (
                    !entry.is_directory,
                    entry.name.to_lowercase(),
                    entry.name.clone(),
                )
            });
            Ok(Folder { real_path, entries })
        })
    }

    /// Reads a file to show in an editor. Files over [`MAX_FILE_SIZE`] and files that are
    /// not UTF-8 are refused.
    pub fn read_text(&self, path: &Path) -> FileTask<Result<TextFile, OpenError>> {
        let read = self.read(path, MAX_FILE_SIZE);
        Box::pin(async move { TextFile::from_bytes(read.await?) })
    }

    /// The text of a small file of a project, as one of settings: `None` if it is not there.
    /// One with more than such a one can have (`read_whole`) is refused. If it did not
    /// come ([`OpenError::did_not_come`]) nothing is known of it.
    pub fn read_small(&self, path: &Path) -> FileTask<Result<Option<String>, OpenError>> {
        let read = self.read(path, file::MAX_SMALL);
        Box::pin(async move {
            match read.await {
                Ok(bytes) => Ok(Some(TextFile::from_bytes(bytes)?.text)),
                Err(OpenError::Io(why)) if is_not_there(why.kind()) => Ok(None),
                Err(why) => Err(why),
            }
        })
    }

    /// Writes `text` to a file as `format` says, replacing what it had. Every line break is
    /// written as its line ending, whichever way it is in `text`.
    pub fn write_text(
        &self,
        path: &Path,
        text: &str,
        format: FileFormat,
    ) -> FileTask<io::Result<()>> {
        self.write(path, encode(text, format).into_bytes())
    }
}

fn is_not_there(why: io::ErrorKind) -> bool {
    matches!(why, io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// Takes what is at `from` to `to`, where there is nothing: also to another disk, which a
/// rename cannot do.
///
/// # Errors
/// If it cannot be moved; what was copied is then removed.
pub fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            if let Err(error) = copy(from, to) {
                let _ = remove(to);
                return Err(error);
            }
            remove(from)
        }
        done => done,
    }
}

pub(crate) fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let about = from.symlink_metadata()?;
    let kind = about.file_type();
    if kind.is_symlink() {
        return Err(io::Error::other("a link cannot be taken to another disk"));
    }
    if !kind.is_dir() {
        // The copy of a pipe would wait for somebody who writes in it.
        file::check_is_file(crate::platform::mode_of(&about))?;
        return fs::copy(from, to).map(drop);
    }
    // With the permissions it had only once all is in it: they may be narrow.
    crate::platform::make_private_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    fs::set_permissions(to, from.metadata()?.permissions())
}

fn remove(path: &Path) -> io::Result<()> {
    match path.symlink_metadata()?.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    }
}

/// The files of this machine.
pub struct LocalFiles;

impl Files for LocalFiles {
    fn list(&self, path: &Path) -> FileTask<io::Result<Vec<Listed>>> {
        let path = path.to_path_buf();
        Box::pin(async move {
            // An entry that vanished or cannot be looked at is left out; the rest of the
            // directory is still worth showing.
            let entries = fs::read_dir(path)?.filter_map(Result::ok);
            let listed = entries.map(|entry| Listed {
                name: entry.file_name().to_string_lossy().into_owned(),
                // `metadata` follows links, so a link to a directory is a directory. It
                // fails for a link that leads nowhere or to itself: that is shown as a file.
                is_directory: fs::metadata(entry.path()).is_ok_and(|it| it.is_dir()),
            });
            Ok(listed.collect())
        })
    }

    fn real_path(&self, path: &Path) -> FileTask<io::Result<PathBuf>> {
        let path = path.to_path_buf();
        Box::pin(async move { fs::canonicalize(path) })
    }

    fn read(&self, path: &Path, limit: u64) -> FileTask<Result<Vec<u8>, OpenError>> {
        let path = path.to_path_buf();
        Box::pin(async move { file::read_bytes(&path, limit) })
    }

    fn write(&self, path: &Path, bytes: Vec<u8>) -> FileTask<io::Result<()>> {
        let path = path.to_path_buf();
        Box::pin(async move { fs::write(path, bytes) })
    }

    fn stamp(&self, path: &Path) -> FileTask<Option<FileStamp>> {
        let path = path.to_path_buf();
        Box::pin(async move { file::file_stamp(path) })
    }

    fn create(&self, path: &Path, directory: bool) -> FileTask<io::Result<()>> {
        let path = path.to_path_buf();
        Box::pin(async move {
            match directory {
                true => fs::create_dir(path),
                false => fs::File::create_new(path).map(drop),
            }
        })
    }

    fn create_private(&self, path: &Path) -> FileTask<io::Result<()>> {
        let path = path.to_path_buf();
        Box::pin(async move { crate::platform::make_private_dir(&path) })
    }

    fn rename(&self, from: &Path, to: &Path) -> FileTask<io::Result<()>> {
        let (from, to) = (from.to_path_buf(), to.to_path_buf());
        Box::pin(async move {
            // The same file under two spellings, as a change of case is on a file system
            // that ignores it: not a clash. A link is never the file it leads to.
            let is_link = |path: &Path| path.symlink_metadata().is_ok_and(|it| it.is_symlink());
            let same = || {
                !is_link(&from)
                    && !is_link(&to)
                    && fs::canonicalize(&from).ok() == fs::canonicalize(&to).ok()
            };
            // `fs::rename` replaces a file that is there: never do that.
            if to.symlink_metadata().is_ok() && !same() {
                let message = format!("there is something at {} already", to.display());
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, message));
            }
            relocate(&from, &to)
        })
    }

    fn delete(&self, path: &Path, how: Delete) -> FileTask<io::Result<()>> {
        let path = path.to_path_buf();
        Box::pin(async move {
            match how {
                Delete::ToTrash => crate::move_to_trash(&path),
                // A link to a directory is a link: what it leads to stays.
                Delete::ForGood if path.symlink_metadata()?.is_dir() => fs::remove_dir_all(path),
                Delete::ForGood => fs::remove_file(path),
            }
        })
    }

    fn delete_empty(&self, path: &Path) -> FileTask<io::Result<()>> {
        let path = path.to_path_buf();
        Box::pin(async move { fs::remove_dir(path) })
    }

    fn holding_folder(&self) -> PathBuf {
        std::env::temp_dir()
    }

    fn has_trash(&self) -> bool {
        crate::has_trash()
    }

    fn is_quick(&self) -> bool {
        true
    }

    fn is_local(&self) -> bool {
        true
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::task::{Context, Poll, Waker};

    use super::*;
    use crate::LineEnding;

    /// The answer of the local files, which have it the first time they are asked.
    pub(crate) fn now<T>(mut task: FileTask<T>) -> T {
        match task.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(answer) => answer,
            Poll::Pending => panic!("the local files answer at once"),
        }
    }

    #[test]
    fn the_local_files_are_those_of_the_disk() {
        let files: Arc<dyn Files> = Arc::new(LocalFiles);
        let path = std::env::temp_dir().join(format!("xm_project-files-{}", std::process::id()));
        assert_eq!(now(files.stamp(&path)), None);
        assert!(matches!(now(files.read_text(&path)), Err(OpenError::Io(_))));

        let format = FileFormat {
            line_ending: LineEnding::CrLf,
            byte_order_mark: true,
        };
        // Nothing is written before the answer is asked for.
        let write = files.write_text(&path, "one\ntwo\n", format);
        assert!(!path.exists());
        now(write).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            "\u{feff}one\r\ntwo\r\n".as_bytes()
        );
        assert!(matches!(now(files.read_small(&path)), Ok(Some(_))));
        // Not there, also under what is no folder.
        for missing in [path.with_extension("none"), path.join("none")] {
            assert!(matches!(now(files.read_small(&missing)), Ok(None)));
        }
        let folder = now(files.read_small(path.parent().unwrap()));
        assert!(folder.is_err_and(|why| !why.did_not_come()));
        let lost = OpenError::Io(io::ErrorKind::TimedOut.into());
        assert!(lost.did_not_come());
        let large = path.with_extension("large");
        fs::write(&large, "#".repeat(file::MAX_SMALL as usize + 1)).unwrap();
        let refused = now(files.read_small(&large));
        assert!(matches!(refused, Err(OpenError::TooLarge { .. })));
        fs::remove_file(&large).unwrap();
        let read = now(files.read_text(&path)).unwrap();
        assert_eq!(
            (read.text.as_str(), read.format),
            ("one\r\ntwo\r\n", format)
        );
        assert_eq!(now(files.stamp(&path)), file::file_stamp(&path));
        assert!(matches!(
            now(files.read(&path, 3)),
            Err(OpenError::TooLarge { limit: 3, .. })
        ));
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_local_files_create_rename_and_delete_without_replacing_what_is_there() {
        let files: Arc<dyn Files> = Arc::new(LocalFiles);
        let root = std::env::temp_dir().join(format!("xm_project-ops-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let at = |name: &str| root.join(name);
        let kind = |result: io::Result<()>| result.map_err(|error| error.kind());
        let taken = Err(io::ErrorKind::AlreadyExists);

        // Nothing is made before the answer is asked for.
        let create = files.create(&at("a.txt"), false);
        assert!(!at("a.txt").exists());
        now(create).unwrap();
        now(files.create(&at("dir"), true)).unwrap();
        assert!(at("a.txt").is_file() && at("dir").is_dir());
        // Not over what is there, of either kind, and not in a directory that is not.
        fs::write(at("a.txt"), "kept").unwrap();
        assert_eq!(kind(now(files.create(&at("a.txt"), false))), taken);
        assert_eq!(kind(now(files.create(&at("a.txt"), true))), taken);
        assert_eq!(kind(now(files.create(&at("dir"), false))), taken);
        assert!(now(files.create(&at("none/b.txt"), false)).is_err());

        // A rename never replaces, a file or a directory; a change of case is no clash.
        now(files.create(&at("b.txt"), false)).unwrap();
        assert_eq!(kind(now(files.rename(&at("b.txt"), &at("a.txt")))), taken);
        assert_eq!(kind(now(files.rename(&at("b.txt"), &at("dir")))), taken);
        assert_eq!(fs::read_to_string(at("a.txt")).unwrap(), "kept");
        now(files.rename(&at("b.txt"), &at("B.txt"))).unwrap();
        #[cfg(unix)]
        {
            // A link to the file is something else that is there.
            std::os::unix::fs::symlink(at("B.txt"), at("link")).unwrap();
            assert_eq!(kind(now(files.rename(&at("B.txt"), &at("link")))), taken);
            assert_eq!(kind(now(files.rename(&at("link"), &at("B.txt")))), taken);
            fs::remove_file(at("link")).unwrap();
        }
        now(files.rename(&at("B.txt"), &at("dir/c.txt"))).unwrap();
        assert!(at("dir/c.txt").is_file() && !at("b.txt").exists());
        assert!(now(files.rename(&at("gone"), &at("d.txt"))).is_err());

        // Only an empty one, which a file is not.
        assert!(now(files.delete_empty(&at("dir"))).is_err());
        assert!(now(files.delete_empty(&at("a.txt"))).is_err());
        assert!(at("dir/c.txt").is_file() && at("a.txt").is_file());
        now(files.create(&at("empty"), true)).unwrap();
        now(files.delete_empty(&at("empty"))).unwrap();
        assert!(!at("empty").exists());

        // For good: a file, and a directory with what is in it.
        now(files.delete(&at("a.txt"), Delete::ForGood)).unwrap();
        now(files.delete(&at("dir"), Delete::ForGood)).unwrap();
        assert!(!at("a.txt").exists() && !at("dir").exists());
        assert!(now(files.delete(&at("a.txt"), Delete::ForGood)).is_err());
        assert_eq!(files.has_trash(), cfg!(target_os = "macos"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_name_to_hold_something_is_another_each_time_and_known() {
        let (one, other) = (holding_name(), holding_name());
        assert_ne!(one, other);
        assert!(is_holding_name(&one) && is_holding_name(&other));
        // Those of the user, and those that ended in the number of a program.
        for name in [
            "xmide-kept-",
            "xmide-kept-a-b-c",
            "xmide-kept-4711",
            "1-2-3",
        ] {
            assert!(!is_holding_name(name), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_private_folder_is_only_for_its_user_and_never_one_that_is_there() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = std::env::temp_dir().join(format!("xm_project-private-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("open")).unwrap();
        let at = |name: &str| root.join(name);
        now(LocalFiles.create_private(&at("held"))).unwrap();
        let mode = |name: &str| fs::metadata(at(name)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode("held"), 0o700);

        symlink(at("open"), at("link")).unwrap();
        symlink(at("nowhere"), at("broken")).unwrap();
        for name in ["held", "open", "link", "broken"] {
            let made = now(LocalFiles.create_private(&at(name)));
            let kind = made.unwrap_err().kind();
            assert_eq!(kind, io::ErrorKind::AlreadyExists, "{name}");
        }
        assert!(mode("open") != 0o700 && !at("nowhere").exists());

        // Copied to another disk, a folder has the permissions it had, wide or narrow.
        for wanted in [0o750, 0o500] {
            fs::set_permissions(at("open"), fs::Permissions::from_mode(wanted)).unwrap();
            super::copy(&at("open"), &at("copy")).unwrap();
            assert_eq!(mode("copy"), wanted);
            super::remove(&at("copy")).unwrap();
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_is_copied_whole_as_for_another_disk() {
        let root = std::env::temp_dir().join(format!("xmide-copy-{}", std::process::id()));
        let (from, to) = (root.join("from"), root.join("to"));
        fs::create_dir_all(from.join("inside")).unwrap();
        fs::write(from.join("inside/file"), [0, 159, 146]).unwrap();
        super::copy(&from, &to).unwrap();
        assert_eq!(fs::read(to.join("inside/file")).unwrap(), [0, 159, 146]);
        super::remove(&root).unwrap();
        assert!(!root.exists());
    }
}
