//! The files of a server, for [`Files`].
//!
//! FTP answers one request at a time on its connection, and each listing or file goes
//! over a connection of its own that the server opens for it (passive mode). One thread
//! has the connection and does what is asked in turn; an answer is a future that waits
//! for its turn.
//!
//! A folder is listed with `MLSD`, whose answer is the same on every server, and with
//! `LIST` where the server has none. FTP does not say where a link leads: a link is a
//! folder if the server lets it be entered, and the real path of a file is its path
//! made whole.

use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use futures::channel::oneshot;
use rustls::pki_types::CertificateDer;
use suppaftp::list::{File, ListParser};
use suppaftp::{FtpError, RustlsFtpStream, Status};
use xm_project::{Delete, FileStamp, FileTask, Files, Listed, OpenError, holding_name};

use crate::connect::{ConnectError, Server, connect, io_error};

type Job = Box<dyn FnOnce(&mut Session) + Send>;

/// The connection, and what was learnt of the server on it.
struct Session {
    ftp: RustlsFtpStream,
    home: String,
    /// The server has no `MLSD`: folders are listed with `LIST`.
    no_mlsd: bool,
}

/// The files of a server reached by FTP or FTPS.
pub struct FtpFiles {
    jobs: Sender<Job>,
    /// The folder the user is in after logging in.
    home: PathBuf,
}

impl FtpFiles {
    /// Connects to `server` and logs in with `password`. `accepted` is the fingerprint
    /// of a certificate that is let through though it is not valid, because the user
    /// said so having seen why ([`ConnectError::Certificate`]).
    pub fn open(
        server: &Server,
        password: &str,
        accepted: Option<&str>,
    ) -> Result<Self, ConnectError> {
        Self::open_trusting(server, password, accepted, &[])
    }

    /// [`Self::open`], trusting also the certificates signed by `more_roots`: for the
    /// server of the tests, which no system trusts.
    pub(crate) fn open_trusting(
        server: &Server,
        password: &str,
        accepted: Option<&str>,
        more_roots: &[CertificateDer<'static>],
    ) -> Result<Self, ConnectError> {
        let (ftp, home) = connect(server, password, accepted, more_roots)?;
        let mut session = Session {
            ftp,
            home: sent(&home),
            no_mlsd: false,
        };
        let (jobs, asked) = mpsc::channel::<Job>();
        let work = move || {
            for job in asked {
                job(&mut session);
            }
            // Nobody has the files any more.
            let _ = session.ftp.quit();
        };
        let started = thread::Builder::new().name("ftp".into()).spawn(work);
        started.map_err(|error| ConnectError::NoServer(format!("{error}.")))?;
        Ok(Self { jobs, home })
    }

    /// The folder the user is in after logging in: where browsing starts.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// As against a server that has no `MLSD`.
    #[cfg(test)]
    pub(crate) fn without_mlsd(&self) {
        let job: Job = Box::new(|session| session.no_mlsd = true);
        self.jobs.send(job).unwrap();
    }

    /// An answer of the files: `ask` is done on the connection's thread, in its turn,
    /// once the answer is polled.
    fn ask<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&mut Session) -> io::Result<T> + Send + 'static,
    ) -> FileTask<io::Result<T>> {
        let jobs = self.jobs.clone();
        Box::pin(async move {
            let (answer, answered) = oneshot::channel();
            let job: Job = Box::new(move |session| {
                let _ = answer.send(ask(session));
            });
            let closed = || io::Error::other("the connection to the server was closed");
            jobs.send(job).map_err(|_| closed())?;
            answered.await.map_err(|_| closed())?
        })
    }

    /// The path of a file there, whole: one that does not start at the root starts at
    /// the folder the user is in after logging in.
    fn whole(&self, path: &Path) -> PathBuf {
        let mut whole = PathBuf::from("/");
        for part in self.home.join(path).components() {
            match part {
                Component::Normal(name) => whole.push(name),
                Component::ParentDir => {
                    whole.pop();
                }
                Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
            }
        }
        whole
    }
}

/// A path as it is sent to the server.
fn sent(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Session {
    /// What a folder has, each with whether it is a folder.
    fn list(&mut self, path: &str) -> io::Result<Vec<Listed>> {
        let files = match self.no_mlsd {
            true => self.list_with_list(path)?,
            false => match self.ftp.mlsd(Some(path)) {
                Ok(lines) => parsed(&lines, ListParser::parse_mlsd),
                Err(FtpError::UnexpectedResponse(response))
                    if matches!(
                        response.status,
                        Status::BadCommand | Status::CommandNotImplemented
                    ) =>
                {
                    self.no_mlsd = true;
                    self.list_with_list(path)?
                }
                Err(error) => return Err(io_error(error)),
            },
        };
        let mut listed = Vec::new();
        for file in files {
            let name = file.name();
            if name == "." || name == ".." {
                continue;
            }
            let is_directory = match file.is_symlink() {
                true => self.can_be_entered(&format!("{}/{name}", path.trim_end_matches('/'))),
                false => file.is_directory(),
            };
            listed.push(Listed {
                name: name.to_owned(),
                is_directory,
            });
        }
        Ok(listed)
    }

    /// The folder as `LIST` gives it: a line for each file, as `ls -l` or as `dir`
    /// writes them. From inside the folder: what follows `LIST` is, for some servers,
    /// options.
    fn list_with_list(&mut self, path: &str) -> io::Result<Vec<File>> {
        self.ftp.cwd(path).map_err(io_error)?;
        let lines = self.ftp.list(None);
        let _ = self.ftp.cwd(&self.home);
        let lines = lines.map_err(io_error)?;
        let either =
            |line: &str| ListParser::parse_posix(line).or_else(|_| ListParser::parse_dos(line));
        Ok(parsed(&lines, either))
    }

    /// Whether `path` is a folder, or a link to one.
    fn can_be_entered(&mut self, path: &str) -> bool {
        let entered = self.ftp.cwd(path).is_ok();
        let _ = self.ftp.cwd(&self.home);
        entered
    }

    /// The size of a file and when it was written. `None` if it is not there, or is a
    /// folder.
    fn stamp(&mut self, path: &str) -> Option<FileStamp> {
        if let Ok(line) = self.ftp.mlst(Some(path)) {
            let file = ListParser::parse_mlst(&line).ok()?;
            return file
                .is_file()
                .then(|| FileStamp::new(file.modified(), file.size() as u64));
        }
        let size = self.ftp.size(path).ok()?;
        let modified = self.ftp.mdtm(path).ok();
        // As the server says it: in UTC.
        let modified = modified.and_then(|at| jiff::tz::TimeZone::UTC.to_timestamp(at).ok());
        let modified = modified.and_then(|at| u64::try_from(at.as_second()).ok());
        let modified = modified.map_or(UNIX_EPOCH, |at| UNIX_EPOCH + Duration::from_secs(at));
        Some(FileStamp::new(modified, size as u64))
    }

    /// What a file has, if it is not over `limit` bytes.
    fn read(&mut self, path: &str, limit: u64) -> Result<Vec<u8>, OpenError> {
        // Asked first, where the server says: a large file is not brought to be refused.
        if let Ok(size) = self.ftp.size(path)
            && size as u64 > limit
        {
            let size = size as u64;
            return Err(OpenError::TooLarge { size, limit });
        }
        let read = self.ftp.retr(path, |data| {
            let mut bytes = Vec::new();
            let mut limited = data.take(limit + 1);
            limited
                .read_to_end(&mut bytes)
                .map_err(FtpError::ConnectionError)?;
            // The rest is read and left: the transfer ends as the server expects.
            let rest = io::copy(limited.into_inner(), &mut io::sink());
            let rest = rest.map_err(FtpError::ConnectionError)?;
            Ok((bytes, rest))
        });
        let (bytes, rest) = read.map_err(|error| OpenError::Io(io_error(error)))?;
        match bytes.len() as u64 > limit {
            true => Err(OpenError::TooLarge {
                size: bytes.len() as u64 + rest,
                limit,
            }),
            false => Ok(bytes),
        }
    }
}

/// The lines of a listing that say something of a file.
fn parsed<E>(lines: &[String], parse: impl Fn(&str) -> Result<File, E>) -> Vec<File> {
    lines.iter().filter_map(|line| parse(line).ok()).collect()
}

/// Writing is not there yet (backlog task 157.2).
fn not_yet<T: Send + 'static>() -> FileTask<io::Result<T>> {
    let why = "Files are not written over FTP yet.";
    Box::pin(async move { Err(io::Error::new(io::ErrorKind::Unsupported, why)) })
}

impl Files for FtpFiles {
    fn list(&self, path: &Path) -> FileTask<io::Result<Vec<Listed>>> {
        let path = sent(&self.whole(path));
        self.ask(move |session| session.list(&path))
    }

    fn real_path(&self, path: &Path) -> FileTask<io::Result<PathBuf>> {
        let whole = self.whole(path);
        let path = sent(&whole);
        self.ask(move |session| {
            let there = session.stamp(&path).is_some() || session.can_be_entered(&path);
            match there {
                true => Ok(whole),
                false => Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{path} is not on the server."),
                )),
            }
        })
    }

    fn read(&self, path: &Path, limit: u64) -> FileTask<Result<Vec<u8>, OpenError>> {
        let path = sent(&self.whole(path));
        let read = self.ask(move |session| Ok(session.read(&path, limit)));
        Box::pin(async move { read.await.map_err(OpenError::Io)? })
    }

    fn write(&self, _: &Path, _: Vec<u8>) -> FileTask<io::Result<()>> {
        not_yet()
    }

    fn stamp(&self, path: &Path) -> FileTask<Option<FileStamp>> {
        let path = sent(&self.whole(path));
        let stamp = self.ask(move |session| Ok(session.stamp(&path)));
        Box::pin(async move { stamp.await.ok()? })
    }

    fn create(&self, _: &Path, _: bool) -> FileTask<io::Result<()>> {
        not_yet()
    }

    fn rename(&self, _: &Path, _: &Path) -> FileTask<io::Result<()>> {
        not_yet()
    }

    fn delete(&self, _: &Path, _: Delete) -> FileTask<io::Result<()>> {
        not_yet()
    }

    fn holding_folder(&self) -> PathBuf {
        self.home.join(".cache").join(holding_name())
    }
}
