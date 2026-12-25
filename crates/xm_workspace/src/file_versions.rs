//! What a file is in a version that its provider of source control knows: the last one that
//! was committed, those that will be part of the next (decision-98). The provider names the
//! versions in what it says of a repository, and is asked for a file of one here.

use gpui::{App, Task};
use xm_project::{MAX_FILE_SIZE, OpenError, TextFile};
use xm_scm::{FileVersion, Repository, RepositoryId};

use crate::asked::ask_provider;
use crate::{SourceControl, SourceControlRequest};

/// Names what was asked, one time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VersionRequest(pub u64);

/// What a file is in a version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileContent {
    /// It is not in it: it was added after, or is deleted.
    Missing,
    Text(String),
    /// It is there and is not shown, for this reason: it is not text, or is too large.
    NotShown(String),
}

impl FileContent {
    /// What `bytes` are, as in the editor; `None` for a file that is not there.
    pub fn of(bytes: Option<Vec<u8>>) -> Self {
        let read = |bytes: Vec<u8>| match bytes.len() as u64 {
            size if size > MAX_FILE_SIZE => Err(OpenError::TooLarge {
                size,
                limit: MAX_FILE_SIZE,
            }),
            _ => TextFile::from_bytes(bytes),
        };
        match bytes.map(read) {
            None => Self::Missing,
            Some(Ok(file)) => Self::Text(file.text),
            Some(Err(error)) => Self::NotShown(error.to_string()),
        }
    }
}

/// What was read, or why it could not be.
pub(crate) type Read = Result<FileContent, String>;

/// A file in a version, to be read and to know when that is to be done again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileInVersion {
    repository: RepositoryId,
    version: String,
    /// From the folder of the repository, where the file is in that version.
    path: String,
    holds: Holds,
}

/// Tells whether a version may be other than when it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Holds {
    /// What the provider calls what it holds.
    Stamp(String),
    /// It has no name for that: how many times it said something of the repository.
    Revision(u64),
}

impl FileInVersion {
    pub(crate) fn new(repository: &Repository, version: &FileVersion, path: &str) -> Self {
        Self {
            repository: repository.id,
            version: version.id.clone(),
            path: path.to_owned(),
            holds: match &version.stamp {
                Some(stamp) => Holds::Stamp(stamp.clone()),
                None => Holds::Revision(repository.revision),
            },
        }
    }

    pub(crate) fn read(&self, cx: &mut App) -> Task<Read> {
        read_file_version(self.repository, &self.version, &self.path, cx)
    }
}

/// Asks the provider of a repository what the file at `path`, from the folder of the
/// repository and with `/`, is in the version it calls `version`: see
/// [`Repository::path_in`](xm_scm::Repository::path_in). There is always an answer, if only
/// that the provider takes too long.
pub fn read_file_version(
    repository: RepositoryId,
    version: &str,
    path: &str,
    cx: &mut App,
) -> Task<Read> {
    let asked = |request| SourceControlRequest::ReadVersion {
        request: VersionRequest(request),
        repository,
        version: version.into(),
        path: path.into(),
    };
    ask_provider(repository, |all| all.versions_asked.clone(), asked, cx)
}

/// `owner` says what a file it was asked for is, or why that is not known. Nothing happens for
/// what it was not asked, or has answered.
pub fn give_file_version(owner: &str, request: VersionRequest, content: Read, cx: &App) {
    if let Some(all) = cx.try_global::<SourceControl>() {
        let mut asked = all.versions_asked.borrow_mut();
        asked.answer(owner, request.0, content);
    }
}
