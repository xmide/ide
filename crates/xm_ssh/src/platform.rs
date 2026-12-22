//! The parts of the connections that depend on the operating system.

use std::io;
use std::path::Path;

/// The longest path a socket can have, in bytes: the smallest limit of the systems we run
/// on (macOS allows 103, Linux 107).
pub const LONGEST_SOCKET_PATH: usize = 103;

/// Makes the folder at `path`, with those above it, for this user alone: nobody else can
/// reach the sockets in it. One that is there is made private again.
#[cfg(unix)]
pub fn private_folder(path: &Path) -> io::Result<()> {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
}

/// ssh cannot share a connection on this system (decision-54): there is nothing to make.
#[cfg(not(unix))]
pub fn private_folder(_path: &Path) -> io::Result<()> {
    let message = "Connections over SSH are not supported on this system yet.";
    Err(io::Error::new(io::ErrorKind::Unsupported, message))
}

#[cfg(unix)]
pub use sockets::{Listener, ask};

/// A question of ssh on its way from the xmide that ssh started to ask it (see
/// `askpass.rs`) to the xmide that connects: over a socket in the private folder, which
/// nobody else can reach. The asker sends a hint and the text, and gets `+` and the answer,
/// or `-` for none.
#[cfg(unix)]
mod sockets {
    use std::io::{self, Read, Write};
    use std::net::Shutdown;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    /// How long one side waits for the other to send what it has ready.
    const PATIENCE: Duration = Duration::from_secs(5);

    /// Where questions arrive. The socket is removed with it.
    pub struct Listener(UnixListener, PathBuf);

    /// The way back to who asked.
    pub struct Reply(UnixStream);

    impl Listener {
        pub fn at(path: &Path) -> io::Result<Self> {
            let _ = std::fs::remove_file(path);
            let listener = UnixListener::bind(path)?;
            listener.set_nonblocking(true)?;
            Ok(Self(listener, path.to_path_buf()))
        }

        /// A question that is waiting, if there is one: its hint and its text.
        pub fn question(&self) -> Option<(String, String, Reply)> {
            let (stream, _) = self.0.accept().ok()?;
            stream.set_nonblocking(false).ok()?;
            stream.set_read_timeout(Some(PATIENCE)).ok()?;
            let mut asked = String::new();
            (&stream).read_to_string(&mut asked).ok()?;
            let (hint, text) = asked.split_once('\n')?;
            Some((hint.to_owned(), text.to_owned(), Reply(stream)))
        }
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.1);
        }
    }

    impl Reply {
        pub fn send(mut self, answer: Option<&str>) {
            let _ = match answer {
                Some(answer) => self.0.write_all(format!("+{answer}").as_bytes()),
                None => self.0.write_all(b"-"),
            };
        }
    }

    /// Asks at the socket, and waits for the answer as long as it takes the user.
    pub fn ask(socket: &Path, hint: &str, text: &str) -> io::Result<Option<String>> {
        let mut stream = UnixStream::connect(socket)?;
        stream.write_all(format!("{hint}\n{text}").as_bytes())?;
        stream.shutdown(Shutdown::Write)?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer)?;
        Ok(answer.strip_prefix('+').map(str::to_owned))
    }
}

/// ssh cannot share a connection on this system (decision-54): no question ever comes.
#[cfg(not(unix))]
pub use no_sockets::{Listener, ask};

#[cfg(not(unix))]
mod no_sockets {
    use std::io;
    use std::path::Path;

    pub struct Listener;
    pub struct Reply;

    fn unsupported() -> io::Error {
        let message = "Connections over SSH are not supported on this system yet.";
        io::Error::new(io::ErrorKind::Unsupported, message)
    }

    impl Listener {
        pub fn at(_path: &Path) -> io::Result<Self> {
            Err(unsupported())
        }

        pub fn question(&self) -> Option<(String, String, Reply)> {
            None
        }
    }

    impl Reply {
        pub fn send(self, _answer: Option<&str>) {}
    }

    pub fn ask(_socket: &Path, _hint: &str, _text: &str) -> io::Result<Option<String>> {
        Err(unsupported())
    }
}
