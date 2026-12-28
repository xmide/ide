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
//! made whole. Some servers do not even say in `MLSD` that a name is a link, and show
//! what it leads to: before a folder is deleted with what is in it, and before a file
//! is put in the place of another, `LIST` is asked too, which shows links as `ls` does.
//!
//! Saving a file sends another beside it, which then takes its place: a transfer that
//! is cut leaves the file as it was. See [`Session::save`] for where that cannot be.
//! FTP has no way to make a file only if none is there, nor to rename without
//! replacing: what is there is looked at first, and something that appears between the
//! look and the act is not seen.

use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::channel::oneshot;
use rustls::pki_types::CertificateDer;
use suppaftp::list::{File, ListParser};
use suppaftp::{FtpError, RustlsFtpStream, Status, TlsStream, TransferStream};
use xm_project::{Delete, FileStamp, FileTask, Files, Listed, OpenError, not_private};

use crate::connect::{ConnectError, Server, connect, io_error};

type Job = Box<dyn FnOnce(&mut Session) + Send>;

/// The connection, and what was learnt of the server on it.
pub(crate) struct Session {
    ftp: RustlsFtpStream,
    home: String,
    /// The server has no `MLSD`: folders are listed with `LIST`.
    no_mlsd: bool,
}

/// Why a file that cannot be written over is not saved with another in its place.
const NOT_KEPT: &str =
    "; it was not saved, as a new file in its place might have other permissions";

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

    /// [`Self::open`], trusting also the certificates signed by `more_roots`, each in
    /// DER: for a server whose authority the system does not know, as the one of the
    /// tests.
    pub fn open_trusting(
        server: &Server,
        password: &str,
        accepted: Option<&str>,
        more_roots: &[Vec<u8>],
    ) -> Result<Self, ConnectError> {
        let more_roots: Vec<_> = more_roots
            .iter()
            .cloned()
            .map(CertificateDer::from)
            .collect();
        let more_roots = more_roots.as_slice();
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

    /// What `ask` answers on the connection, waited for.
    #[cfg(test)]
    pub(crate) fn in_session<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&mut Session) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        futures::executor::block_on(self.ask(ask))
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
    /// What a folder has, as the server lists it, without the folder itself and the
    /// one above.
    fn entries(&mut self, path: &str) -> io::Result<Vec<File>> {
        let mut files = match self.list_with_mlsd(path)? {
            Some(files) => files,
            None => files_in(&self.list_with_list(path)?),
        };
        files.retain(|file| file.name() != "." && file.name() != "..");
        Ok(files)
    }

    /// The folder as `MLSD` gives it. `None` if the server does not have it.
    fn list_with_mlsd(&mut self, path: &str) -> io::Result<Option<Vec<File>>> {
        if self.no_mlsd {
            return Ok(None);
        }
        match self.ftp.mlsd(Some(path)) {
            Ok(lines) => {
                let parse = |line: &str| ListParser::parse_mlsd(&link_as_link(line));
                Ok(Some(parsed(&lines, parse)))
            }
            Err(FtpError::UnexpectedResponse(response))
                if matches!(
                    response.status,
                    Status::BadCommand | Status::CommandNotImplemented
                ) =>
            {
                self.no_mlsd = true;
                Ok(None)
            }
            Err(error) => Err(io_error(error)),
        }
    }

    /// What a folder has, each with whether it is a folder.
    fn list(&mut self, path: &str) -> io::Result<Vec<Listed>> {
        let mut listed = Vec::new();
        for file in self.entries(path)? {
            let name = file.name();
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
    fn list_with_list(&mut self, path: &str) -> io::Result<Vec<String>> {
        self.ftp.cwd(path).map_err(io_error)?;
        let lines = self.ftp.list(None);
        let _ = self.ftp.cwd(&self.home);
        lines.map_err(io_error)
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

impl Session {
    /// Whether something is at `path`: a file, a folder, or a link to one.
    fn is_there(&mut self, path: &str) -> bool {
        self.stamp(path).is_some() || self.can_be_entered(path)
    }

    /// Replaces what the file at `path` has with what `bytes` gives, or makes the file.
    ///
    /// The bytes go to a new file beside it, which then takes its place: if the transfer
    /// is cut, the file is as it was. The new file is given the permissions of the old one.
    ///
    /// Where the server does not put one file in the place of another, the old one is
    /// removed and then the new one named: between the two there is no file by that
    /// name, and the new one is beside it. Where no file can be made in the folder, for a
    /// file opened by a link, and where the server does not say the permissions or does not
    /// give them to the new file, the file is written where it is, which keeps them: only then
    /// can it be left half written.
    pub(crate) fn save(&mut self, path: &str, bytes: impl Read + Clone) -> io::Result<()> {
        let old = self.ftp.mlst(Some(path)).ok();
        if old.is_none() && self.ftp.size(path).is_err() {
            return self.send(path, &mut { bytes });
        }
        // A link stays a link: written through, since another file in its place would
        // not be one, and FTP does not say where it leads.
        let (folder, name) = parent_and_name(path);
        let (links, lines) = self.links_and_lines(folder);
        if links.iter().any(|link| link == name) {
            return self.write_over(path, &mut { bytes }, "");
        }
        // The listing was asked for the links: nothing more is asked for the permissions.
        let mode = old.as_deref().and_then(mode_in).map(str::to_owned);
        let Some(mode) = mode.or_else(|| mode_in_list(&lines, name)) else {
            return self.write_over(path, &mut { bytes }, NOT_KEPT);
        };
        let new = beside(path);
        let others_read = u32::from_str_radix(&mode, 8).is_ok_and(|it| it & 0o44 == 0o44);
        // One that others may not read is closed to them while the new one is empty.
        if !others_read && !(self.send(&new, &mut io::empty()).is_ok() && self.close(&new, "600")) {
            let _ = self.ftp.rm(&new);
            return self.write_over(path, &mut { bytes }, NOT_KEPT);
        }
        // Nothing of `bytes` is taken before the server lets the new file be made.
        let Ok(transfer) = self.ftp.put_with_stream(&new) else {
            let _ = self.ftp.rm(&new);
            return self.write_over(path, &mut { bytes }, "");
        };
        receive(transfer, &mut bytes.clone()).inspect_err(|_| {
            let _ = self.ftp.rm(&new);
        })?;
        // Where it is refused, a new file may have the same ones all the same.
        let is_given = self.ftp.site(format!("CHMOD {mode} {new}")).is_ok()
            || (self.ftp.mlst(Some(&new))).is_ok_and(|it| mode_in(&it) == Some(mode.as_str()));
        if !is_given {
            let _ = self.ftp.rm(&new);
            return self.write_over(path, &mut { bytes }, NOT_KEPT);
        }
        if self.ftp.rename(new.as_str(), path).is_ok() {
            return Ok(());
        }
        if let Err(error) = self.ftp.rm(path) {
            let _ = self.ftp.rm(&new);
            return Err(io_error(error));
        }
        self.ftp.rename(new.as_str(), path).map_err(|error| {
            let error = io_error(error);
            let message = format!("{error}; what was to be saved is at {new}");
            io::Error::new(error.kind(), message)
        })
    }

    /// Sends what `bytes` gives to the file at `path`, which is made or written over.
    fn send(&mut self, path: &str, bytes: &mut dyn Read) -> io::Result<()> {
        let transfer = self.ftp.put_with_stream(path).map_err(io_error)?;
        receive(transfer, bytes)
    }

    /// [`Self::send`] to a file that is there. If it is cut the user is told what may be left;
    /// if the server does not let it be written over, nothing was done, and `why` goes after
    /// what the server said.
    fn write_over(&mut self, path: &str, bytes: &mut dyn Read, why: &str) -> io::Result<()> {
        let transfer = self.ftp.put_with_stream(path).map_err(|error| {
            let error = io_error(error);
            io::Error::new(error.kind(), format!("{error}{why}"))
        })?;
        receive(transfer, bytes).map_err(|error| {
            let message = format!("{error}; {path} may be half written on the server");
            io::Error::new(error.kind(), message)
        })
    }

    /// Makes an empty file, or a folder, where nothing is.
    fn create(&mut self, path: &str, directory: bool) -> io::Result<()> {
        if self.is_there(path) {
            return Err(taken(path));
        }
        match directory {
            true => self.ftp.mkdir(path).map_err(io_error),
            false => self.send(path, &mut io::empty()),
        }
    }

    /// Gives what is at `path` the permissions `mode`, which are only for its user. Whether it
    /// did, as far as the server says.
    fn close(&mut self, path: &str, mode: &str) -> bool {
        let closed = self.ftp.site(format!("CHMOD {mode} {path}")).is_ok();
        let facts = self.ftp.mlst(Some(path)).unwrap_or_default();
        closed && mode_in(&facts).is_none_or(|it| it.ends_with("00"))
    }

    /// Makes a folder where nothing is, and closes it to others while nothing is in it: FTP
    /// cannot say the permissions as it makes one. Where the server does not take
    /// `SITE CHMOD`, or says that they are others, there is none.
    fn create_private(&mut self, path: &str) -> io::Result<()> {
        self.create(path, true)?;
        if self.close(path, "700") {
            return Ok(());
        }
        let _ = self.ftp.rmdir(path);
        Err(not_private())
    }

    /// Gives what is at `from` the path `to`, if nothing else is there.
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        if self.is_there(to) {
            // The same file under two spellings, as a change of case is where case is
            // ignored: not a clash. It is the same if its folder lists the old name
            // and not the new one, which then only finds the old.
            let (folder, old) = parent_and_name(from);
            let (to_folder, new) = parent_and_name(to);
            let same = folder == to_folder && {
                let listed = self.entries(folder)?;
                let has = |name: &str| listed.iter().any(|file| file.name() == name);
                has(old) && !has(new)
            };
            if !same {
                return Err(taken(to));
            }
        }
        self.ftp.rename(from, to).map_err(io_error)
    }

    /// Deletes the file at `path`, or the folder with everything in it. A link is
    /// deleted, and what it leads to stays.
    fn delete(&mut self, path: &str) -> io::Result<()> {
        let (folder, name) = parent_and_name(path);
        let listed = self.entries(folder)?;
        let Some(found) = listed.iter().find(|file| file.name() == name) else {
            let message = format!("{path} is not on the server.");
            return Err(io::Error::new(io::ErrorKind::NotFound, message));
        };
        let folder = found.is_directory() && !self.links_in(folder).iter().any(|it| it == name);
        match folder {
            true => self.delete_folder(path),
            false => self.ftp.rm(path).map_err(io_error),
        }
    }

    fn delete_folder(&mut self, path: &str) -> io::Result<()> {
        let links = self.links_in(path);
        for file in self.entries(path)? {
            let inside = format!("{}/{}", path.trim_end_matches('/'), file.name());
            let folder = file.is_directory() && !links.iter().any(|it| it == file.name());
            match folder {
                true => self.delete_folder(&inside)?,
                false => self.ftp.rm(&inside).map_err(io_error)?,
            }
        }
        self.ftp.rmdir(path).map_err(io_error)
    }

    /// The names in a folder that are links, by either way of listing it: a server may
    /// say so in one and not in the other.
    fn links_in(&mut self, path: &str) -> Vec<String> {
        self.links_and_lines(path).0
    }

    /// [`Self::links_in`], and the lines of `LIST`: none if the server does not give them.
    fn links_and_lines(&mut self, path: &str) -> (Vec<String>, Vec<String>) {
        let by_mlsd = self.list_with_mlsd(path).ok().flatten().unwrap_or_default();
        let lines = self.list_with_list(path).unwrap_or_default();
        let listed = by_mlsd.into_iter().chain(files_in(&lines));
        let links = listed.filter(|file| file.is_symlink());
        (links.map(|file| file.name().to_owned()).collect(), lines)
    }
}

/// Sends what `bytes` gives over a transfer that is open, and ends it. If `bytes` fails,
/// the transfer is ended all the same, so that the server expects the next request: it
/// cannot be told that the file is not whole, which is why a file is not sent to its
/// own name.
fn receive<T: TlsStream>(mut transfer: TransferStream<T>, bytes: &mut dyn Read) -> io::Result<()> {
    let copied = io::copy(bytes, &mut transfer);
    let ended = transfer.finish().map_err(io_error);
    copied.and(ended)
}

/// The folder of a path and its name in it.
fn parent_and_name(path: &str) -> (&str, &str) {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some(("", name)) => ("/", name),
        Some((folder, name)) => (folder, name),
        None => (".", path),
    }
}

/// A name for a file beside `path` that nothing else has: it starts with a dot, so that
/// it is not seen while it is there.
fn beside(path: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let (folder, name) = parent_and_name(path);
    let moment = SystemTime::now().duration_since(UNIX_EPOCH);
    let moment = moment.map_or(0, |it| it.subsec_nanos());
    let unique = format!(
        "{:x}{:x}{:x}",
        std::process::id(),
        moment,
        NEXT.fetch_add(1, Relaxed)
    );
    format!("{}/.{name}.xmide-{unique}", folder.trim_end_matches('/'))
}

/// The permissions in what `MLST` says of a file (`UNIX.mode=0644;`), if it says them.
pub(crate) fn mode_in(facts: &str) -> Option<&str> {
    let facts = facts.trim_start().split(' ').next()?;
    let mode = facts.split(';').find_map(|fact| {
        let (name, value) = fact.split_once('=')?;
        name.eq_ignore_ascii_case("unix.mode").then_some(value)
    })?;
    let octal = (3..=4).contains(&mode.len()) && mode.bytes().all(|it| (b'0'..=b'7').contains(&it));
    octal.then_some(mode)
}

/// The permissions of the file `name`, in octal, in what `LIST` says of its folder: servers on
/// Unix write a line as `ls -l` does (`-rw-r--r-- 1 me us 5 Jan  1 12:00 a.txt`). `None` for
/// whatever is not surely that, so that nobody takes a private file for an open one: a file that
/// is not listed; one that is there twice; a line of Windows; one with a sign for more rules than
/// these (`+`, or the `@` of macOS); and a name with a dot, as some servers leave those out, and
/// a line for it can then be the end of another name that has a newline.
pub(crate) fn mode_in_list(lines: &[String], name: &str) -> Option<String> {
    if name.starts_with('.') {
        return None;
    }
    let its = lines.iter().filter(|line| line.ends_with(name));
    let mut found = its.filter_map(|line| {
        // A dot after the letters is of SELinux, which says nothing of who may read.
        let line = match line.as_bytes().get(10) {
            Some(b'.') => line.replacen('.', "", 1),
            _ => line.clone(),
        };
        let file = ListParser::parse_posix(&line).ok()?;
        // One space before the name: with two, the name starts with the other.
        let is_its = file.name() == name && !line.ends_with(&format!("  {name}"));
        (is_its && file.is_file()).then_some(line)
    });
    let (Some(line), None) = (found.next(), found.next()) else {
        return None;
    };
    let (mut mode, mut more) = (0, 0);
    for (index, letter) in line.as_bytes()[1..10].iter().enumerate() {
        let can_be: &[u8] = [b"r-", b"w-", b"x-sStT".as_slice()][index % 3];
        if !can_be.contains(letter) {
            return None;
        }
        mode = mode << 1 | u32::from(!b"-ST".contains(letter));
        // Setuid, setgid and the sticky bit are in the place of `x`: small if it is there too.
        if index % 3 == 2 {
            more = more << 1 | u32::from(b"sStT".contains(letter));
        }
    }
    Some(format!("{more:o}{mode:03o}"))
}

/// A line of `MLSD` whose type is a link as servers on Unix say it (`OS.unix=slink:to`,
/// `OS.unix=symlink`), with the type that the parser knows for one.
pub(crate) fn link_as_link(line: &str) -> std::borrow::Cow<'_, str> {
    let lower = line.to_ascii_lowercase();
    let Some(start) = lower.find("type=os.unix=s") else {
        return line.into();
    };
    let end = lower[start..]
        .find(';')
        .map_or(line.len(), |end| start + end);
    format!("{}type=link{}", &line[..start], &line[end..]).into()
}

/// The error for a place that something has already.
fn taken(path: &str) -> io::Error {
    let message = format!("there is something at {path} already");
    io::Error::new(io::ErrorKind::AlreadyExists, message)
}

/// The files that the lines of `LIST` say something of.
fn files_in(lines: &[String]) -> Vec<File> {
    let either =
        |line: &str| ListParser::parse_posix(line).or_else(|_| ListParser::parse_dos(line));
    parsed(lines, either)
}

/// The lines of a listing that say something of a file.
fn parsed<E>(lines: &[String], parse: impl Fn(&str) -> Result<File, E>) -> Vec<File> {
    lines.iter().filter_map(|line| parse(line).ok()).collect()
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

    fn write(&self, path: &Path, bytes: Vec<u8>) -> FileTask<io::Result<()>> {
        let path = sent(&self.whole(path));
        self.ask(move |session| session.save(&path, bytes.as_slice()))
    }

    fn stamp(&self, path: &Path) -> FileTask<Option<FileStamp>> {
        let path = sent(&self.whole(path));
        let stamp = self.ask(move |session| Ok(session.stamp(&path)));
        Box::pin(async move { stamp.await.ok()? })
    }

    fn create(&self, path: &Path, directory: bool) -> FileTask<io::Result<()>> {
        let path = sent(&self.whole(path));
        self.ask(move |session| session.create(&path, directory))
    }

    fn create_private(&self, path: &Path) -> FileTask<io::Result<()>> {
        let path = sent(&self.whole(path));
        self.ask(move |session| session.create_private(&path))
    }

    fn rename(&self, from: &Path, to: &Path) -> FileTask<io::Result<()>> {
        let (from, to) = (sent(&self.whole(from)), sent(&self.whole(to)));
        self.ask(move |session| session.rename(&from, &to))
    }

    fn delete(&self, path: &Path, how: Delete) -> FileTask<io::Result<()>> {
        let path = sent(&self.whole(path));
        self.ask(move |session| match how {
            Delete::ToTrash => {
                let message = "There is no Trash on a server reached by FTP.";
                Err(io::Error::new(io::ErrorKind::Unsupported, message))
            }
            Delete::ForGood => session.delete(&path),
        })
    }

    fn delete_empty(&self, path: &Path) -> FileTask<io::Result<()>> {
        let path = sent(&self.whole(path));
        self.ask(move |session| session.ftp.rmdir(path).map_err(io_error))
    }

    fn holding_folder(&self) -> PathBuf {
        self.home.join(".cache")
    }
}
