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
//! For now the files are only read: what changes them says that it is not there yet.

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use futures::future::join_all;
use russh_sftp::client::error::Error;
use russh_sftp::client::{Config, SftpSession};
use russh_sftp::protocol::StatusCode;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::runtime::Runtime;
use xm_project::{Delete, FileStamp, FileTask, Files, Listed, OpenError};

use crate::Connection;

/// How long an answer may take, in seconds. A request that has none by then ends with an
/// error, as when the other machine is not there any more.
const ANSWER_WITHIN: u64 = 15;

/// The files of the machine of a [`Connection`].
pub struct SftpFiles {
    session: Arc<SftpSession>,
    /// Runs the session and the ssh under it. `None` only while it is being dropped.
    runtime: Option<Runtime>,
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
        Ok(Self {
            session: Arc::new(session),
            runtime: Some(runtime),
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
        Ok(Self {
            session: Arc::new(session),
            runtime: Some(runtime),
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
        F: Future<Output = Result<T, Error>> + Send + 'static,
    {
        let session = self.session.clone();
        let runtime = self.runtime.as_ref().map(|it| it.handle().clone());
        Box::pin(async move {
            let Some(runtime) = runtime else {
                return Err(io::Error::other("the files were closed"));
            };
            match runtime.spawn(ask(session)).await {
                Ok(answer) => answer.map_err(io_error),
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

/// For what changes files, until it is there.
fn not_yet<T: Send + 'static>() -> FileTask<io::Result<T>> {
    let message = "Files of another machine cannot be changed yet.";
    Box::pin(async move { Err(io::Error::new(io::ErrorKind::Unsupported, message)) })
}

impl Files for SftpFiles {
    fn list(&self, path: &Path) -> FileTask<io::Result<Vec<Listed>>> {
        let path = sent(path);
        self.ask(async move |session| {
            let entries: Vec<_> = session.read_dir(path).await?.collect();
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
            let real = session.canonicalize(path).await?;
            Ok(PathBuf::from(real))
        })
    }

    fn read(&self, path: &Path, limit: u64) -> FileTask<Result<Vec<u8>, OpenError>> {
        let path = sent(path);
        let read = self.ask(async move |session| {
            // The size is asked first, so that a huge file is never brought.
            let size = session.metadata(path.as_str()).await?.len();
            if size > limit {
                return Ok(Err(size));
            }
            Ok(Ok(session.read(path).await?))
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
        let stamp = self.ask(async move |session| session.metadata(path).await);
        Box::pin(async move {
            let file = stamp.await.ok()?;
            Some(FileStamp::new(file.modified().ok()?, file.len()))
        })
    }

    fn write(&self, _path: &Path, _bytes: Vec<u8>) -> FileTask<io::Result<()>> {
        not_yet()
    }

    fn create(&self, _path: &Path, _directory: bool) -> FileTask<io::Result<()>> {
        not_yet()
    }

    fn rename(&self, _from: &Path, _to: &Path) -> FileTask<io::Result<()>> {
        not_yet()
    }

    fn delete(&self, _path: &Path, _how: Delete) -> FileTask<io::Result<()>> {
        not_yet()
    }
}

#[cfg(test)]
#[path = "sftp_tests.rs"]
mod tests;
