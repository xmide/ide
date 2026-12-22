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
use std::path::Path;
use std::pin::Pin;

use crate::file::{self, encode};
use crate::{FileFormat, FileStamp, MAX_FILE_SIZE, OpenError, TextFile};

/// An answer of [`Files`] that is on its way.
pub type FileTask<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// The files of a machine.
pub trait Files: Send + Sync {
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
mod tests {
    use std::sync::Arc;
    use std::task::{Context, Poll, Waker};

    use super::*;
    use crate::LineEnding;

    /// The answer of the local files, which have it the first time they are asked.
    fn now<T>(mut task: FileTask<T>) -> T {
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
