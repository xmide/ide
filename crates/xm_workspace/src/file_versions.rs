//! What a file is in a version that its provider of source control knows: the last one that
//! was committed, those that will be part of the next (decision-98). The provider names the
//! versions in what it says of a repository, and is asked for a file of one here.

use std::time::Duration;

use async_channel::Sender;
use futures::future::{Either, select};
use gpui::{App, AppContext, Task};
use xm_project::{MAX_FILE_SIZE, OpenError, TextFile};
use xm_scm::{FileVersion, Repository, RepositoryId};

use crate::{SourceControl, SourceControlRequest};

/// How long a provider has to answer. It may have to reach another machine.
const PATIENCE: Duration = Duration::from_secs(60);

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

struct Asked {
    request: VersionRequest,
    owner: String,
    answer: Sender<Read>,
}

/// What was asked of the providers and is not answered. Whoever looks at [`SourceControl`] is
/// not told when this changes: it may be what asks.
#[derive(Default)]
pub(crate) struct VersionsAsked {
    all: Vec<Asked>,
    last: u64,
}

impl VersionsAsked {
    /// Whoever waits for one of `owner` is told that it is gone, by the end of the channel.
    pub(crate) fn forget_owner(&mut self, owner: &str) {
        self.all.retain(|it| it.owner != owner);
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
    let found = cx.try_global::<SourceControl>().and_then(|all| {
        let owner = all.repositories().get(repository)?.owner.clone();
        let ask = all.asker_of(repository)?;
        Some((owner, ask, all.versions_asked.clone()))
    });
    let Some((owner, ask, versions_asked)) = found else {
        return Task::ready(Err("The repository is not open any more".into()));
    };
    let (answer, answered) = async_channel::bounded(1);
    let request = {
        let mut asked = versions_asked.borrow_mut();
        // Nobody waits for these any more.
        asked.all.retain(|it| !it.answer.is_closed());
        asked.last += 1;
        let request = VersionRequest(asked.last);
        asked.all.push(Asked {
            request,
            owner: owner.to_string(),
            answer,
        });
        request
    };
    let asked = SourceControlRequest::ReadVersion {
        request,
        repository,
        version: version.into(),
        path: path.into(),
    };
    ask(asked, cx);
    let late = cx.background_executor().timer(PATIENCE);
    cx.background_spawn(async move {
        match select(std::pin::pin!(answered.recv()), late).await {
            Either::Left((Ok(answer), _)) => answer,
            Either::Left((Err(_), _)) => {
                Err("The plugin that knows it is not running any more".into())
            }
            Either::Right(_) => Err("The plugin takes too long to say it".into()),
        }
    })
}

/// `owner` says what a file it was asked for is, or why that is not known. Nothing happens for
/// what it was not asked, or has answered.
pub fn give_file_version(
    owner: &str,
    request: VersionRequest,
    content: Result<FileContent, String>,
    cx: &App,
) {
    let Some(all) = cx.try_global::<SourceControl>() else {
        return;
    };
    let asked = &mut all.versions_asked.borrow_mut().all;
    let mut its = asked.iter();
    if let Some(at) = its.position(|it| it.request == request && it.owner == owner) {
        // Nobody may be waiting any more.
        let _ = asked.remove(at).answer.try_send(content);
    }
}
