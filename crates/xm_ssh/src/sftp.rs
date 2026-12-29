//! The files of another machine, over SFTP.
//!
//! [`SftpFiles::open`] starts an `ssh -s sftp` through a [`Connection`], so it does not
//! authenticate, and speaks SFTP over its pipes with the crate russh-sftp (decision-54).
//! Every request has a number and the answers come as they are ready, so many are on their
//! way at once: asking for a hundred folders together costs little more than asking for
//! one. A round trip is what costs.
//!
//! russh-sftp needs tokio. Its runtime is here and nowhere else: an answer of [`Files`] is
//! a future that anything can poll.
//!
//! Saving a file writes another beside it, which then takes its place: the file is the old
//! one or the new one, whenever the connection is lost. See [`save`] for where that cannot
//! be.

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::future::join_all;
use russh_sftp::client::error::Error;
use russh_sftp::client::{Config, SftpSession};
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::runtime::Runtime;
use xm_project::{
    Delete, FileStamp, FileTask, Files, Listed, OpenError, check_is_file, not_private,
};

use crate::Connection;

/// How long an answer may take, in seconds. A request that has none by then ends with an
/// error, as when the other machine is not there any more.
const ANSWER_WITHIN: u64 = 15;

/// The files of the machine of a [`Connection`].
pub struct SftpFiles {
    session: Arc<SftpSession>,
    /// Runs the session and the ssh under it. `None` only while it is being dropped.
    runtime: Option<Runtime>,
    /// Where what edits delete is held on that machine.
    holding: PathBuf,
}

impl SftpFiles {
    /// Starts SFTP on the connection, and waits until the other machine answers. Fails
    /// where SFTP is not allowed, or the connection is closed.
    pub fn open(connection: &Connection) -> io::Result<Self> {
        let runtime = runtime()?;
        let mut ssh = tokio::process::Command::from(connection.ssh(&["-s"]));
        ssh.arg("sftp");
        ssh.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // The session has its pipes: when it goes, ssh ends.
        ssh.kill_on_drop(true);
        let session = runtime.block_on(async {
            let mut ssh = ssh.spawn()?;
            let pipes = (ssh.stdout.take(), ssh.stdin.take(), ssh.stderr.take());
            let (Some(output), Some(input), Some(mut said)) = pipes else {
                return Err(io::Error::other("ssh has no pipes"));
            };
            // ssh is ended when it is dropped, which is when the task that waits for it
            // is: with the runtime.
            tokio::spawn(async move { ssh.wait().await });
            match session(tokio::io::join(output, input), ANSWER_WITHIN).await {
                Ok(session) => Ok(session),
                Err(error) => {
                    // Why, in the words of ssh if it has any: through a connection that
                    // is there it says nothing when the server has no SFTP.
                    let mut words = Vec::new();
                    let read = said.read_to_end(&mut words);
                    let _ = tokio::time::timeout(Duration::from_secs(1), read).await;
                    let words = String::from_utf8_lossy(&words);
                    let message = match words.trim() {
                        "" => format!("SFTP did not start on the other machine ({error})."),
                        words => words.to_owned(),
                    };
                    Err(io::Error::new(error.kind(), message))
                }
            }
        })?;
        let holding = runtime.block_on(holding_folder(&session));
        Ok(Self {
            session: Arc::new(session),
            runtime: Some(runtime),
            holding,
        })
    }

    /// SFTP over a stream that is already there, an answer taking `answer_within` seconds
    /// at most.
    #[cfg(test)]
    pub(crate) fn over<S>(stream: S, answer_within: u64) -> io::Result<Self>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let runtime = runtime()?;
        let session = runtime.block_on(session(stream, answer_within))?;
        let holding = runtime.block_on(holding_folder(&session));
        Ok(Self {
            session: Arc::new(session),
            runtime: Some(runtime),
            holding,
        })
    }

    /// An answer of the files: `ask` runs on the runtime, once the answer is polled, and
    /// goes on there if nobody waits for it any more.
    fn ask<T, F>(
        &self,
        ask: impl FnOnce(Arc<SftpSession>) -> F + Send + 'static,
    ) -> FileTask<io::Result<T>>
    where
        T: Send + 'static,
        F: Future<Output = io::Result<T>> + Send + 'static,
    {
        let session = self.session.clone();
        let runtime = self.runtime.as_ref().map(|it| it.handle().clone());
        Box::pin(async move {
            let Some(runtime) = runtime else {
                return Err(io::Error::other("the files were closed"));
            };
            match runtime.spawn(ask(session)).await {
                Ok(answer) => answer,
                Err(ended) => Err(io::Error::other(ended)),
            }
        })
    }
}

impl Drop for SftpFiles {
    fn drop(&mut self) {
        // Not waited for: this may be the UI thread.
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

/// One thread is enough: what takes time is the other machine.
/// Where what edits delete is held: under the user's folder there, which is more often
/// on the disk of their projects than `/tmp` is, and SFTP moves nothing to another disk.
async fn holding_folder(session: &SftpSession) -> PathBuf {
    let home = session.canonicalize(".").await;
    home.map_or_else(|_| "/tmp".into(), |home| Path::new(&home).join(".cache"))
}

fn runtime() -> io::Result<Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("xm_ssh sftp")
        .enable_all()
        .build()
}

async fn session<S>(stream: S, answer_within: u64) -> io::Result<SftpSession>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let config = Config {
        request_timeout_secs: answer_within,
        ..Config::default()
    };
    SftpSession::new_with_config(stream, config)
        .await
        .map_err(io_error)
}

/// A path as SFTP takes it. One that is not Unicode has its odd parts replaced, and then
/// names nothing that is there.
fn sent(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// What SFTP answered as the error the system would give for a file of the disk.
fn io_error(error: Error) -> io::Error {
    let kind = match &error {
        Error::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => io::ErrorKind::NotFound,
            StatusCode::PermissionDenied => io::ErrorKind::PermissionDenied,
            StatusCode::NoConnection | StatusCode::ConnectionLost => {
                io::ErrorKind::ConnectionAborted
            }
            StatusCode::OpUnsupported => io::ErrorKind::Unsupported,
            _ => io::ErrorKind::Other,
        },
        Error::Timeout => io::ErrorKind::TimedOut,
        _ => io::ErrorKind::Other,
    };
    let message = match error {
        Error::Timeout => "The other machine did not answer in time.".to_owned(),
        // The server's own words, when it has them.
        Error::Status(status) if !status.error_message.is_empty() => status.error_message,
        error => error.to_string(),
    };
    io::Error::new(kind, message)
}

/// Whether something is at `path`, a link that leads nowhere included.
async fn is_there(session: &SftpSession, path: &str) -> bool {
    session.symlink_metadata(path).await.is_ok()
}

/// A name for a file beside `path` that nothing else has: it starts with a dot, so that it
/// is not seen while it is there.
fn beside(path: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let (folder, name) = path.rsplit_once('/').unwrap_or((".", path));
    let moment = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |it| it.subsec_nanos());
    let unique = format!(
        "{:x}{:x}{:x}",
        std::process::id(),
        moment,
        NEXT.fetch_add(1, Relaxed)
    );
    format!("{folder}/.{name}.xmide-{unique}")
}

/// Replaces what the file at `path` has with `bytes`, or makes the file.
///
/// The bytes go to a new file beside it, with its permissions, which then takes its place
/// in one step (`posix-rename`, an extension of OpenSSH): whenever the connection is lost,
/// the file is whole, the old one or the new one. A link is followed, and stays a link.
///
/// Where that cannot be, it is done as near as can be:
/// - A server without the extension has the old file removed and then the new one named:
///   between the two there is no file by that name, and the new one is beside it.
/// - Where no file can be made in the folder, or the new one would be of another owner or
///   group than the old, the file is written where it is. Only then can it be left half
///   written.
async fn save(session: &SftpSession, path: String, bytes: Vec<u8>) -> io::Result<()> {
    // What a link leads to. A file that is not there yet is made where it was asked.
    let target = session.canonicalize(path.as_str()).await.unwrap_or(path);
    let old = session.metadata(target.as_str()).await.ok();
    let in_place = async || -> io::Result<()> {
        session
            .write(target.as_str(), &bytes)
            .await
            .map_err(io_error)
    };
    let Some(old) = old else {
        return in_place().await;
    };
    let new = beside(&target);
    let permissions = FileAttributes {
        permissions: old.permissions,
        ..FileAttributes::empty()
    };
    let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
    let made = session.open_with_flags_and_attributes(new.as_str(), flags, permissions.clone());
    let Ok(mut file) = made.await else {
        return in_place().await;
    };
    let written = async {
        let mine = file.metadata().await.map_err(io_error)?;
        if (mine.uid, mine.gid) != (old.uid, old.gid) {
            return Ok(false);
        }
        file.write_all(&bytes).await?;
        // Not what the user's mask leaves of them.
        file.set_metadata(permissions).await.map_err(io_error)?;
        file.sync_all().await.map_err(io_error)?;
        file.close().await?;
        Ok(true)
    };
    match written.await {
        Ok(true) => replace(session, new, &target).await,
        Ok(false) => {
            let _ = session.remove_file(new).await;
            in_place().await
        }
        Err(error) => {
            let _ = session.remove_file(new).await;
            Err(error)
        }
    }
}

/// Puts the file at `new` in the place of the one at `target`. If it cannot, `new` is
/// removed, unless it is all there is left of the file.
async fn replace(session: &SftpSession, new: String, target: &str) -> io::Result<()> {
    let removed = match session.posix_rename(new.as_str(), target).await {
        Ok(true) => return Ok(()),
        // The rename of the protocol does not replace.
        Ok(false) => session.remove_file(target).await,
        Err(error) => Err(error),
    };
    if let Err(error) = removed {
        let _ = session.remove_file(new).await;
        return Err(io_error(error));
    }
    session.rename(new.as_str(), target).await.map_err(|error| {
        let error = io_error(error);
        let message = format!("{error}; what was to be saved is at {new}");
        io::Error::new(error.kind(), message)
    })
}

/// Deletes the directory at `path` with everything in it: its files first, level by
/// level, each level at once, and then the directories from the deepest up.
async fn remove_folder(session: &SftpSession, path: String) -> io::Result<()> {
    let (mut folders, mut level) = (Vec::new(), vec![path]);
    while !level.is_empty() {
        let listed = join_all(level.iter().map(|folder| session.read_dir(folder.as_str()))).await;
        let mut inside = Vec::new();
        for entries in listed {
            for entry in entries.map_err(io_error)? {
                // A link to a directory is a link: what it leads to stays.
                match entry.file_type().is_dir() {
                    true => inside.push(entry.path()),
                    false => session.remove_file(entry.path()).await.map_err(io_error)?,
                }
            }
        }
        folders.push(std::mem::replace(&mut level, inside));
    }
    for level in folders.into_iter().rev() {
        let removed = join_all(level.into_iter().map(|folder| session.remove_dir(folder))).await;
        removed
            .into_iter()
            .collect::<Result<Vec<()>, Error>>()
            .map_err(io_error)?;
    }
    Ok(())
}

impl Files for SftpFiles {
    fn list(&self, path: &Path) -> FileTask<io::Result<Vec<Listed>>> {
        let path = sent(path);
        self.ask(async move |session| {
            let entries: Vec<_> = session.read_dir(path).await.map_err(io_error)?.collect();
            // What a link leads to is asked, for all of them at once: a link to a
            // directory is a directory, one that leads nowhere is a file.
            let kinds = entries.iter().map(|entry| {
                let (kind, session) = (entry.file_type(), &session);
                let path = entry.path();
                async move {
                    match kind.is_symlink() {
                        true => session.metadata(path).await.is_ok_and(|it| it.is_dir()),
                        false => kind.is_dir(),
                    }
                }
            });
            let kinds = join_all(kinds).await;
            let listed = entries
                .iter()
                .zip(kinds)
                .map(|(entry, is_directory)| Listed {
                    name: entry.file_name(),
                    is_directory,
                });
            Ok(listed.collect())
        })
    }

    fn real_path(&self, path: &Path) -> FileTask<io::Result<PathBuf>> {
        let path = sent(path);
        self.ask(async move |session| {
            // The server says a path also for a last name that is not there.
            let there = session.metadata(path.as_str());
            let (real, there) = futures::join!(session.canonicalize(path.as_str()), there);
            there.map_err(io_error)?;
            Ok(PathBuf::from(real.map_err(io_error)?))
        })
    }

    fn read(&self, path: &Path, limit: u64) -> FileTask<Result<Vec<u8>, OpenError>> {
        let path = sent(path);
        let read = self.ask(async move |session| {
            // The size is asked first, so that a huge file is never brought.
            let about = session.metadata(path.as_str()).await.map_err(io_error)?;
            // The server would wait for who writes in a pipe, and all that is asked with it.
            about.permissions.map_or(Ok(()), check_is_file)?;
            let size = about.len();
            if size > limit {
                return Ok(Err(size));
            }
            Ok(Ok(session.read(path).await.map_err(io_error)?))
        });
        Box::pin(async move {
            match read.await {
                Ok(Ok(bytes)) => Ok(bytes),
                Ok(Err(size)) => Err(OpenError::TooLarge { size, limit }),
                Err(error) => Err(OpenError::Io(error)),
            }
        })
    }

    fn stamp(&self, path: &Path) -> FileTask<Option<FileStamp>> {
        let path = sent(path);
        let stamp = self.ask(async move |session| session.metadata(path).await.map_err(io_error));
        Box::pin(async move {
            let file = stamp.await.ok()?;
            Some(FileStamp::new(file.modified().ok()?, file.len()))
        })
    }

    fn write(&self, path: &Path, bytes: Vec<u8>) -> FileTask<io::Result<()>> {
        let path = sent(path);
        self.ask(async move |session| save(&session, path, bytes).await)
    }

    fn create(&self, path: &Path, directory: bool) -> FileTask<io::Result<()>> {
        let path = sent(path);
        self.ask(async move |session| {
            let made = match directory {
                true => session.create_dir(path.as_str()).await,
                false => {
                    let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
                    match session.open_with_flags(path.as_str(), flags).await {
                        Ok(file) => return file.close().await,
                        Err(error) => Err(error),
                    }
                }
            };
            match made {
                Ok(()) => Ok(()),
                // The server only says that it failed: this is the usual reason.
                Err(_) if is_there(&session, &path).await => Err(taken(&path)),
                Err(error) => Err(io_error(error)),
            }
        })
    }

    /// Closed to others once it is there, while it is empty: the crate cannot say the
    /// permissions as it makes one. Whoever opens it in that moment can go on seeing the names
    /// of what is put in it, and nothing else of it.
    fn create_private(&self, path: &Path) -> FileTask<io::Result<()>> {
        let created = self.create(path, true);
        let path = sent(path);
        let closed = self.ask(async move |session| {
            let only_user = FileAttributes {
                permissions: Some(0o700),
                ..FileAttributes::empty()
            };
            // Whether it did is looked at.
            let _ = session.set_metadata(path.as_str(), only_user).await;
            let made = session.symlink_metadata(path.as_str()).await;
            let mode = made.ok().and_then(|it| it.permissions);
            if mode.is_some_and(|mode| mode & 0o077 == 0) {
                return Ok(());
            }
            let _ = session.remove_dir(path.as_str()).await;
            Err(not_private())
        });
        Box::pin(async move {
            created.await?;
            closed.await
        })
    }

    fn rename(&self, from: &Path, to: &Path) -> FileTask<io::Result<()>> {
        let (from, to) = (sent(from), sent(to));
        self.ask(async move |session| {
            if !is_there(&session, &to).await {
                // Which does not replace, should something appear there meanwhile.
                return session.rename(from, to).await.map_err(io_error);
            }
            // The same file under two spellings, as a change of case is where case is
            // ignored: not a clash. It is the same if its folder lists the old name and
            // not the new one, which then only finds the old.
            let (folder, old) = from.rsplit_once('/').unwrap_or((".", &from));
            let (to_folder, new) = to.rsplit_once('/').unwrap_or((".", &to));
            let same = folder == to_folder && {
                let listed = session.read_dir(folder).await.map_err(io_error)?;
                let names: Vec<String> = listed.map(|entry| entry.file_name()).collect();
                names.iter().any(|name| name == old) && !names.iter().any(|name| name == new)
            };
            if !same {
                return Err(taken(&to));
            }
            match session
                .posix_rename(from, to.as_str())
                .await
                .map_err(io_error)?
            {
                true => Ok(()),
                false => Err(taken(&to)),
            }
        })
    }

    fn delete_empty(&self, path: &Path) -> FileTask<io::Result<()>> {
        let path = sent(path);
        self.ask(async move |session| session.remove_dir(path).await.map_err(io_error))
    }

    fn holding_folder(&self) -> PathBuf {
        self.holding.clone()
    }

    fn delete(&self, path: &Path, how: Delete) -> FileTask<io::Result<()>> {
        let path = sent(path);
        self.ask(async move |session| {
            if how == Delete::ToTrash {
                let message = "There is no Trash on the other machine.";
                return Err(io::Error::new(io::ErrorKind::Unsupported, message));
            }
            let found = session
                .symlink_metadata(path.as_str())
                .await
                .map_err(io_error)?;
            match found.file_type().is_dir() {
                true => remove_folder(&session, path).await,
                false => session.remove_file(path).await.map_err(io_error),
            }
        })
    }
}

/// The error for a place that something has already.
fn taken(path: &str) -> io::Error {
    let message = format!("there is something at {path} already");
    io::Error::new(io::ErrorKind::AlreadyExists, message)
}

#[cfg(test)]
#[path = "sftp_tests.rs"]
mod tests;
