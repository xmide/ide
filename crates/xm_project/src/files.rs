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

    /// Whether the answers take so little that waiting a moment for one is better than
    /// showing that it is on its way.
    fn is_quick(&self) -> bool {
        false
    }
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

    fn is_quick(&self) -> bool {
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
}
