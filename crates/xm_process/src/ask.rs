//! What a process asks its user while it works: a password, the passphrase of a key, a code,
//! whether to trust a machine it does not know.
//!
//! Programs as ssh and git ask another program for it, the one a variable names
//! (`SSH_ASKPASS`, `GIT_ASKPASS`), with the question as its argument, and read the answer from
//! what that prints. That program is xmide itself (decision-54, decision-107): started so, it
//! does nothing but carry the question to the xmide that started the process ([`answer`]),
//! which asks the user ([`Listener`]). On another machine there is no xmide: `ask_there.rs`.
//!
//! What the user types goes from one to the other over a socket in a folder that only this user
//! can reach, and to the process over a pipe. It is never an argument nor in the environment of
//! a process, where others could read it, and nothing here keeps it or writes it down.

use std::io;
use std::path::Path;

#[path = "ask_there.rs"]
mod there;

pub use there::{ListenerThere, start_asking_there};

/// The longest question that is heard, in bytes.
const LONGEST: u64 = 16 * 1024;

/// The longest path a socket can have, in bytes: the smallest limit of the systems we run
/// on (macOS allows 103, Linux 107).
pub const LONGEST_SOCKET_PATH: usize = 103;

/// The variable that tells an xmide that it was started to ask, and where.
pub const SOCKET: &str = "XMIDE_ASKPASS_SOCKET";

/// What kind of answer a question wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionKind {
    /// A password, a passphrase, a code: what is typed is to be hidden.
    Secret,
    /// `yes` or `no`, as whether to go on connecting to a machine that is not known.
    YesOrNo,
    /// A name, which can be seen while it is typed.
    Text,
    /// It only says something, as that a key is to be touched: there is nothing to answer.
    Nothing,
}

/// A program does not say what it asks for: ssh can give a hint, which was empty whenever it was
/// tried, so the text tells. When in doubt it is a secret, which shows the least.
pub fn kind_of(hint: &str, text: &str) -> QuestionKind {
    let lower = text.trim_start().to_lowercase();
    match () {
        () if hint == "confirm" || lower.contains("(yes/no") => QuestionKind::YesOrNo,
        () if hint == "none" => QuestionKind::Nothing,
        () if lower.contains("password") || lower.contains("passphrase") => QuestionKind::Secret,
        () if lower.starts_with("username for '") || lower.trim_end() == "username:" => {
            QuestionKind::Text
        }
        () => QuestionKind::Secret,
    }
}

/// If this program was started by a process to ask something: asks it of the xmide that started
/// that, prints the answer, and gives the code to end with. `None` if it was not: the program is
/// then the IDE.
///
/// To be called first thing in `main`.
pub fn answer() -> Option<i32> {
    let socket = std::env::var_os(SOCKET)?;
    let text = std::env::args().nth(1).unwrap_or_default();
    let hint = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    match ask(Path::new(&socket), &hint, &text) {
        Ok(Some(answer)) => {
            println!("{answer}");
            Some(0)
        }
        // Any other end is taken for no answer.
        Ok(None) | Err(_) => Some(1),
    }
}

#[cfg(unix)]
use sockets::ask;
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

/// Not done on this system yet: there is nothing to make.
#[cfg(not(unix))]
pub fn private_folder(_path: &Path) -> io::Result<()> {
    let message = "Private folders are not supported on this system yet.";
    Err(io::Error::new(io::ErrorKind::Unsupported, message))
}

#[cfg(unix)]
pub use sockets::Listener;

/// The way back to who asked. Dropped, it is no answer.
#[derive(Debug)]
pub struct Reply(Option<Way>);

#[derive(Debug)]
enum Way {
    Here(ways::Reply),
    There(there::Reply),
}

/// Who asked, while it waits for the answer.
#[derive(Debug)]
pub struct Waiting(WaitingFor);

#[derive(Debug)]
enum WaitingFor {
    Here(ways::Waiting),
    There(there::Reply),
}

impl Reply {
    /// To a question of this machine.
    fn here(reply: ways::Reply) -> Self {
        Self(Some(Way::Here(reply)))
    }

    fn there(reply: there::Reply) -> Self {
        Self(Some(Way::There(reply)))
    }

    pub fn send(mut self, answer: Option<&str>) {
        match self.0.take() {
            Some(Way::Here(reply)) => reply.send(answer),
            Some(Way::There(reply)) => reply.send(answer),
            None => {}
        }
    }

    /// To know when nobody waits for the answer any more.
    ///
    /// # Errors
    /// If that cannot be known.
    pub fn waiting(&self) -> io::Result<Waiting> {
        let waiting = match &self.0 {
            Some(Way::Here(reply)) => WaitingFor::Here(reply.waiting()?),
            Some(Way::There(reply)) => WaitingFor::There(reply.clone()),
            None => return Err(io::Error::other("it was answered")),
        };
        Ok(Waiting(waiting))
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        // One of this machine sees that it is gone.
        if let Some(Way::There(reply)) = self.0.take() {
            reply.send(None);
        }
    }
}

impl Waiting {
    /// Whether it ended, or has its answer.
    pub fn is_over(&self) -> bool {
        match &self.0 {
            WaitingFor::Here(waiting) => waiting.is_over(),
            WaitingFor::There(reply) => reply.is_over(),
        }
    }
}

#[cfg(not(unix))]
use no_sockets as ways;
#[cfg(unix)]
use sockets as ways;

/// A question on its way from the xmide that a process started to ask it to the one that
/// started the process. The asker sends a hint and the text, up to a zero, and gets `+` and the answer,
/// or `-` for none.
#[cfg(unix)]
mod sockets {
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::net::Shutdown;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::LONGEST;

    /// How long one side waits for the other to send what it has ready.
    const PATIENCE: Duration = Duration::from_secs(5);
    /// What the question ends with.
    const END: u8 = 0;

    /// Where questions arrive. The socket is removed with it.
    pub struct Listener(UnixListener, PathBuf);

    /// The way back to who asked. Dropped, it is no answer.
    #[derive(Debug)]
    pub struct Reply(UnixStream);

    impl Listener {
        pub fn at(path: &Path) -> io::Result<Self> {
            let _ = std::fs::remove_file(path);
            let listener = UnixListener::bind(path)?;
            listener.set_nonblocking(true)?;
            Ok(Self(listener, path.to_path_buf()))
        }

        /// A question that is waiting, if there is one: its hint and its text.
        pub fn question(&self) -> Option<(String, String, super::Reply)> {
            let (stream, _) = self.0.accept().ok()?;
            stream.set_nonblocking(false).ok()?;
            stream.set_read_timeout(Some(PATIENCE)).ok()?;
            let mut asked = Vec::new();
            let mut reader = BufReader::new(&stream).take(LONGEST);
            reader.read_until(END, &mut asked).ok()?;
            // One that is longer is not asked: nobody would read it.
            if asked.pop() != Some(END) {
                return None;
            }
            let asked = String::from_utf8_lossy(&asked);
            let (hint, text) = asked.split_once('\n')?;
            let reply = super::Reply::here(Reply(stream));
            Some((hint.to_owned(), text.to_owned(), reply))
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

        /// To know when nobody waits for the answer any more.
        pub fn waiting(&self) -> io::Result<Waiting> {
            self.0.try_clone().map(Waiting)
        }
    }

    impl Drop for Reply {
        fn drop(&mut self) {
            // Also for whoever has it to know if it is waited for.
            let _ = self.0.shutdown(Shutdown::Both);
        }
    }

    /// Who asked, while it waits for the answer.
    #[derive(Debug)]
    pub struct Waiting(UnixStream);

    impl Waiting {
        /// Whether it ended, or has its answer. It sends nothing more after the question.
        pub fn is_over(&self) -> bool {
            let _ = self.0.set_nonblocking(true);
            let read = (&self.0).read(&mut [0]);
            // It is the same stream for the one that answers.
            let _ = self.0.set_nonblocking(false);
            !matches!(read, Err(error) if error.kind() == io::ErrorKind::WouldBlock)
        }
    }

    /// Asks at the socket, and waits for the answer as long as it takes the user.
    pub fn ask(socket: &Path, hint: &str, text: &str) -> io::Result<Option<String>> {
        let mut stream = UnixStream::connect(socket)?;
        stream.write_all(format!("{hint}\n{text}").as_bytes())?;
        stream.write_all(&[END])?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer)?;
        Ok(answer.strip_prefix('+').map(str::to_owned))
    }
}

/// Not done on this system yet: no question ever comes.
#[cfg(not(unix))]
pub use no_sockets::Listener;
#[cfg(not(unix))]
use no_sockets::ask;

#[cfg(not(unix))]
mod no_sockets {
    use std::io;
    use std::path::Path;

    pub struct Listener;

    #[derive(Debug)]
    pub struct Reply;

    fn unsupported() -> io::Error {
        let message = "Asking for a process is not supported on this system yet.";
        io::Error::new(io::ErrorKind::Unsupported, message)
    }

    #[derive(Debug)]
    pub struct Waiting;

    impl Waiting {
        pub fn is_over(&self) -> bool {
            true
        }
    }

    impl Listener {
        pub fn at(_path: &Path) -> io::Result<Self> {
            Err(unsupported())
        }

        pub fn question(&self) -> Option<(String, String, super::Reply)> {
            None
        }
    }

    impl Reply {
        pub fn send(self, _answer: Option<&str>) {}

        pub fn waiting(&self) -> io::Result<Waiting> {
            Err(unsupported())
        }
    }

    pub fn ask(_socket: &Path, _hint: &str, _text: &str) -> io::Result<Option<String>> {
        Err(unsupported())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_a_secret_unless_it_plainly_asks_something_else() {
        let unknown = "The authenticity of host '[127.0.0.1]:2222 ([127.0.0.1]:2222)' can't be \
                       established.\nED25519 key fingerprint is SHA256:abc.\nAre you sure you \
                       want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(kind_of("", unknown), QuestionKind::YesOrNo);
        assert_eq!(
            kind_of("confirm", "Allow use of the key?"),
            QuestionKind::YesOrNo
        );
        for name in ["Username for 'https://example.org': ", "username: "] {
            assert_eq!(kind_of("", name), QuestionKind::Text);
        }
        for secret in [
            "Password for 'https://username@example.org': ",
            "username2@example.org's password: ",
            "Enter passphrase for key '/home/ana/.ssh/id_ed25519': ",
            "ana@example.org's password: ",
            "Verification code: ",
            "",
        ] {
            assert_eq!(kind_of("", secret), QuestionKind::Secret);
        }
        assert_eq!(
            kind_of("none", "Confirm user presence"),
            QuestionKind::Nothing
        );
    }
}
