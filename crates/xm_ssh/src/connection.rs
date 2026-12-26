//! One connection to a machine, shared by everything that uses the machine.
//!
//! [`Connection::open`] starts an ssh that authenticates and then only keeps the connection
//! (`-M -N`), listening on a socket in a private folder of ours. Whatever is started later
//! ([`Connection::ssh`]) is another ssh that finds that socket and goes through the
//! connection that is there, with no authentication of its own.
//!
//! Without an [`Asker`] this connects with what needs no question: an agent, or a key
//! without a passphrase, to a host that is known; where ssh would ask, it fails and says
//! why. With one, ssh asks it (`askpass.rs`).

use std::fmt;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use xm_process::ask::{self, Listener, kind_of};

use crate::left::Owned;
use crate::platform::{LONGEST_SOCKET_PATH, private_folder};
use crate::{Asker, Destination, Question};

/// How often a connection being made is looked at: whether it is there, failed or was
/// cancelled.
const LOOK_EVERY: Duration = Duration::from_millis(20);

/// How ssh is run.
#[derive(Clone, Debug)]
pub struct Ssh {
    /// The program: `ssh`, to be found in the `PATH`, unless said otherwise.
    pub program: PathBuf,
    /// A configuration to read in place of `~/.ssh/config`.
    pub config: Option<PathBuf>,
    /// The folder for the sockets of the connections. It is made, for this user alone. Its
    /// path has to be short: a socket cannot have a long one.
    pub sockets: PathBuf,
}

impl Ssh {
    /// The system's ssh with the user's configuration, its sockets in `sockets`.
    pub fn new(sockets: impl Into<PathBuf>) -> Self {
        Self {
            program: "ssh".into(),
            config: None,
            sockets: sockets.into(),
        }
    }
}

/// Gives up a connection that is being made.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Why there is no connection.
#[derive(Debug)]
pub enum ConnectError {
    /// ssh could not be started.
    NoSsh(io::Error),
    /// The folder of the sockets could not be made, or its path is too long for a socket.
    Sockets(io::Error),
    /// ssh ended without connecting; what it said, in its own words.
    Refused(String),
    /// Given up with [`Cancel`]; what ssh had said until then.
    Cancelled(String),
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSsh(error) => write!(f, "ssh could not be started: {error}"),
            Self::Sockets(error) => write!(f, "The connection has no place to be kept: {error}"),
            Self::Refused(said) if said.is_empty() => write!(f, "ssh ended without a reason."),
            Self::Refused(said) => write!(f, "{said}"),
            Self::Cancelled(said) if said.is_empty() => write!(f, "The connection was cancelled."),
            Self::Cancelled(said) => {
                write!(f, "The connection was cancelled. ssh had said: {said}")
            }
        }
    }
}

impl std::error::Error for ConnectError {}

/// A connection to a machine. Its copies are the same connection, which is closed when the
/// last one goes, by [`Connection::close`] or by [`close_all`].
#[derive(Clone)]
pub struct Connection(Arc<Shared>);

struct Shared {
    ssh: Ssh,
    destination: Destination,
    socket: PathBuf,
    /// The ssh that keeps the connection, which is ours. `None` once it is closed.
    master: Mutex<Option<(Child, Owned)>>,
}

/// Every connection that is open, to close them when the IDE quits.
static OPEN: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

/// Closes every connection. For when the IDE quits: no ssh nor socket is left behind.
pub fn close_all() {
    let open = std::mem::take(&mut *OPEN.lock().unwrap_or_else(|it| it.into_inner()));
    for shared in open.iter().filter_map(Weak::upgrade) {
        shared.close();
    }
}

impl Connection {
    /// Connects to `destination` and waits until the connection is there, ssh gives up, or
    /// `cancel` is used. How long ssh tries is its own business (`ConnectTimeout`).
    ///
    /// What ssh asks meanwhile goes to `asker`, and the connection waits for each answer;
    /// with none, ssh asks nothing and fails where it would.
    pub fn open(
        ssh: &Ssh,
        destination: &Destination,
        cancel: &Cancel,
        mut asker: Option<Asker<'_>>,
    ) -> Result<Self, ConnectError> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        private_folder(&ssh.sockets).map_err(ConnectError::Sockets)?;
        // With the time, no process that is given our id later uses these names again.
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let name = format!(
            "{}-{:x}-{}",
            std::process::id(),
            now.map_or(0, |now| now.as_secs()),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let socket = ssh.sockets.join(name);
        // Where the questions of ssh arrive, while it connects.
        let questions = socket.with_extension("ask");
        // ssh first makes its socket with 17 characters more, and then gives it this name.
        if socket.as_os_str().len() + 17 > LONGEST_SOCKET_PATH {
            let message = format!("{} is too long a path for a socket", socket.display());
            return Err(ConnectError::Sockets(io::Error::other(message)));
        }
        // ssh would read a `%` in the path as one of its tokens (`%h`).
        if socket.to_string_lossy().contains('%') {
            let message = format!("{} has a '%' in it", socket.display());
            return Err(ConnectError::Sockets(io::Error::other(message)));
        }
        let owned = Owned::new(&socket).map_err(ConnectError::Sockets)?;

        let shared = Shared {
            ssh: ssh.clone(),
            destination: destination.clone(),
            socket,
            master: Mutex::new(None),
        };
        let mut options = vec!["-M", "-N", "-o", "ControlPersist=no"];
        if asker.is_none() {
            // Never a question on the terminal xmide may have been started from.
            options.extend(["-o", "BatchMode=yes"]);
        }
        let mut master = shared.command(&options);
        let listener = match &asker {
            Some(asker) => {
                master.env("SSH_ASKPASS", &asker.program);
                // Also when xmide was started from a terminal, which ssh would use.
                master.env("SSH_ASKPASS_REQUIRE", "force");
                master.env(ask::SOCKET, &questions);
                Some(Listener::at(&questions).map_err(ConnectError::Sockets)?)
            }
            None => None,
        };
        master
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut master = master.spawn().map_err(ConnectError::NoSsh)?;
        // Read as it comes, so that ssh never waits for someone to read it.
        let said = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = master.stderr.take() {
            let said = said.clone();
            thread::spawn(move || {
                let mut bytes = [0; 1024];
                while let Ok(count @ 1..) = stderr.read(&mut bytes) {
                    let text = String::from_utf8_lossy(&bytes[..count]);
                    said.lock()
                        .unwrap_or_else(|it| it.into_inner())
                        .push_str(&text);
                }
            });
        }
        let said = || {
            said.lock()
                .unwrap_or_else(|it| it.into_inner())
                .trim()
                .to_owned()
        };
        loop {
            if let Ok(Some(_)) = master.try_wait() {
                // What it said last may still be on its way.
                thread::sleep(LOOK_EVERY);
                let _ = std::fs::remove_file(&shared.socket);
                return Err(ConnectError::Refused(said()));
            }
            if cancel.0.load(Ordering::Relaxed) {
                let _ = master.kill();
                let _ = master.wait();
                let _ = std::fs::remove_file(&shared.socket);
                return Err(ConnectError::Cancelled(said()));
            }
            let asked = listener.as_ref().and_then(Listener::question);
            if let (Some((hint, text, reply)), Some(asker)) = (asked, &mut asker) {
                let question = Question {
                    kind: kind_of(&hint, &text),
                    machine: destination.clone(),
                    text,
                };
                let answer = (asker.answer)(&question);
                reply.send(answer.as_deref());
                if answer.is_none() {
                    cancel.cancel();
                }
                continue;
            }
            // ssh makes the socket once it has authenticated.
            if shared.socket.exists() && shared.is_open() {
                break;
            }
            thread::sleep(LOOK_EVERY);
        }
        *shared.master.lock().unwrap_or_else(|it| it.into_inner()) = Some((master, owned));
        let shared = Arc::new(shared);
        let mut open = OPEN.lock().unwrap_or_else(|it| it.into_inner());
        open.retain(|it| it.strong_count() > 0);
        open.push(Arc::downgrade(&shared));
        Ok(Self(shared))
    }

    /// The machine this is a connection to.
    pub fn destination(&self) -> &Destination {
        &self.0.destination
    }

    /// An ssh that goes through this connection, without authenticating again and without
    /// ever asking anything, given `options` of its own (`-s` for a subsystem, `-tt` for a
    /// terminal). What is added to it is what runs there: a command, as ssh takes it, in
    /// one argument or several that it joins with spaces; or the name of the subsystem.
    ///
    /// It fails, saying so, if the connection is closed: it never connects by itself.
    pub fn ssh(&self, options: &[&str]) -> Command {
        self.0.command(options)
    }

    /// Whether the connection is there.
    pub fn is_open(&self) -> bool {
        self.0.is_open()
    }

    /// Closes the connection, for every copy of it: what runs through it ends, and no ssh
    /// nor socket is left.
    pub fn close(&self) {
        self.0.close();
    }
}

impl Shared {
    /// ssh with this connection's socket and machine, and `options` before the machine.
    fn command(&self, options: &[&str]) -> Command {
        let mut command = Command::new(&self.ssh.program);
        if let Some(config) = &self.ssh.config {
            command.arg("-F").arg(config);
        }
        command.arg("-S").arg(&self.socket);
        if !options.contains(&"-M") {
            // Never a question, and never a connection of its own when ours is gone:
            // without the socket ssh would connect by itself, and authenticate. In place
            // of the network it gets a program that ends at once, so it fails instead.
            command.args(["-o", "BatchMode=yes", "-o", "ControlMaster=no"]);
            command.args(["-o", "ProxyCommand=false"]);
        }
        command.args(self.destination.options());
        command.args(options);
        // After `--` nothing is an option.
        command.arg("--").arg(self.destination.host());
        command
    }

    fn is_open(&self) -> bool {
        self.control("check")
    }

    /// Asks the ssh that keeps the connection for something (`-O`). Whether it did it.
    fn control(&self, request: &str) -> bool {
        let mut command = self.command(&["-O", request]);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command.status().is_ok_and(|status| status.success())
    }

    fn close(&self) {
        let master = self
            .master
            .lock()
            .unwrap_or_else(|it| it.into_inner())
            .take();
        let Some((mut master, _owned)) = master else {
            return;
        };
        // Asked first, so that it ends what runs through it and removes its socket.
        if !self.control("exit") {
            let _ = master.kill();
        }
        let _ = master.wait();
        let _ = std::fs::remove_file(&self.socket);
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.close();
    }
}

/// The same connection, not one to the same machine.
impl PartialEq for Connection {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Connection({})", self.0.destination)
    }
}

/// The socket of a connection, for the tests.
#[cfg(test)]
fn socket_of(connection: &Connection) -> &std::path::Path {
    &connection.0.socket
}

#[cfg(test)]
#[path = "connection_tests.rs"]
mod tests;
