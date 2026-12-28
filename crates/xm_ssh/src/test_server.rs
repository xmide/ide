//! An sshd for the tests, started on this machine with keys and a configuration of its own:
//! nothing of the user's is read or changed. Where there is no sshd a test says so and checks
//! nothing. Where there is one that does not start, the test fails: nobody sees what a test
//! that passes has said.
//!
//! Also for the tests of other crates, behind the feature `test-server`.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::platform::private_folder;
use crate::{Cancel, ConnectError, Connection, Destination, Ssh};

/// An sshd on a port of this machine that lets one key in, and the files to reach it. Ended
/// and deleted with the value, and so are the connections to it that are still open.
pub struct Server {
    pub folder: PathBuf,
    pub port: u16,
    sshd: Child,
    /// One test at a time: `close_all` closes the connections of them all.
    _alone: std::sync::MutexGuard<'static, ()>,
}

impl Server {
    /// `None`, after saying so, where there is no sshd.
    pub fn start(name: &str) -> Option<Self> {
        Self::start_with(name, "Subsystem sftp internal-sftp\n")
    }

    /// With `more` in the configuration of sshd, in place of its usual SFTP.
    pub fn start_with(name: &str, more: &str) -> Option<Self> {
        Self::start_on(name, more, free_port)
    }

    /// On the first of the `ports` that nobody has: another program can take one that was
    /// free a moment ago.
    pub(crate) fn start_on(name: &str, more: &str, ports: impl FnMut() -> u16) -> Option<Self> {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = ALONE.lock().unwrap_or_else(|it| it.into_inner());
        let program = ["/usr/sbin/sshd", "/usr/bin/sshd", "/sbin/sshd"];
        let Some(program) = program.iter().find(|it| Path::new(it).exists()) else {
            eprintln!("xm_ssh: test `{name}` skipped: there is no sshd on this machine");
            return None;
        };
        // Short: the sockets go in it. Canonical: sshd and ssh want whole paths.
        let folder = PathBuf::from(format!("/tmp/xm_ssh-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        private_folder(&folder).unwrap();
        let folder = fs::canonicalize(folder).unwrap();
        let at = |file: &str| folder.join(file).display().to_string();
        for key in ["host_key", "user_key", "other_key"] {
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f", &at(key)])
                .status();
            assert!(made.is_ok_and(|status| status.success()), "ssh-keygen");
        }
        // A key that asks for its passphrase, which is `open sesame`.
        let made = Command::new("ssh-keygen")
            .args([
                "-q",
                "-t",
                "ed25519",
                "-N",
                "open sesame",
                "-f",
                &at("locked_key"),
            ])
            .status();
        assert!(made.is_ok_and(|status| status.success()), "ssh-keygen");
        let keys = [at("user_key.pub"), at("locked_key.pub")].map(fs::read_to_string);
        let keys = keys.map(Result::unwrap).concat();
        fs::write(at("authorized_keys"), keys).unwrap();
        let sshd_config = format!(
            "ListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\n\
             PidFile none\nStrictModes no\nUsePAM no\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\n{more}",
            at("host_key"),
            at("authorized_keys"),
        );
        fs::write(at("sshd_config"), sshd_config).unwrap();
        let mut tried = std::iter::repeat_with(ports).take(5).map(|port| {
            let log = folder.join("sshd.log");
            (
                port,
                listening(program, &folder.join("sshd_config"), &log, port),
            )
        });
        let is_taken = |it: &Result<Child, String>| {
            let said = it.as_ref().err();
            said.is_some_and(|log| log.contains("Address already in use"))
        };
        let (port, sshd) = match tried.find(|(_, it)| !is_taken(it)) {
            Some((port, Ok(sshd))) => (port, sshd),
            failed => {
                let why = failed.map_or("every port was taken".into(), |it| it.1.unwrap_err());
                let _ = fs::remove_dir_all(&folder);
                panic!("test `{name}`: sshd did not start: {why}");
            }
        };
        // From here on it is ended with this, also if something fails.
        let server = Self {
            sshd,
            folder,
            port,
            _alone: alone,
        };
        let at = |file: &str| server.folder.join(file).display().to_string();
        // `test` is a host of the configuration; the address itself is reached with the
        // same key. `locked` is the same machine with the key that has a passphrase.
        // `silent` is a port that accepts and never says anything.
        let config = format!(
            "Host test locked\n  HostName 127.0.0.1\n  Port {port}\n\
             Host silent\n  HostName 127.0.0.1\n\
             Host locked\n  IdentityFile {}\n\
             Host * !locked\n  IdentityFile {}\n\
             Host *\n  IdentitiesOnly yes\n  IdentityAgent none\n  \
             UserKnownHostsFile {}\n  GlobalKnownHostsFile /dev/null\n",
            at("locked_key"),
            at("user_key"),
            at("known_hosts"),
        );
        fs::write(at("config"), config).unwrap();
        server.trust("host_key");
        Some(server)
    }

    /// The key the machine is known by is `key` from now on.
    pub fn trust(&self, key: &str) {
        let key = fs::read_to_string(self.folder.join(format!("{key}.pub"))).unwrap();
        let known = format!("[127.0.0.1]:{} {key}", self.port);
        fs::write(self.folder.join("known_hosts"), known).unwrap();
    }

    pub fn ssh(&self) -> Ssh {
        Ssh {
            program: "ssh".into(),
            config: Some(self.folder.join("config")),
            sockets: self.folder.join("s"),
        }
    }

    pub fn open(&self, destination: &str) -> Result<Connection, ConnectError> {
        let destination = Destination::parse(destination).unwrap();
        Connection::open(&self.ssh(), &destination, &Cancel::default(), None)
    }

    /// The sockets there are now, without the file that is beside each.
    pub fn sockets(&self) -> usize {
        let files = fs::read_dir(self.folder.join("s")).into_iter().flatten();
        let paths = files.flatten().map(|it| it.path());
        paths
            .filter(|it| it.extension().is_none_or(|it| it != "lock"))
            .count()
    }

    /// Ends the ssh of every connection that is still open: one that a test left to a
    /// window, which is never closed, would stay when the test process is gone.
    fn close_connections(&self) {
        let sockets = fs::read_dir(self.folder.join("s")).into_iter().flatten();
        for socket in sockets.flatten().map(|it| it.path()) {
            // Where the questions of an ssh that is connecting arrive, or a lock.
            if socket.extension().is_some() {
                continue;
            }
            let _ = Command::new("ssh")
                .arg("-F")
                .arg(self.folder.join("config"))
                .arg("-S")
                .arg(&socket)
                .args(["-O", "exit", "--", "test"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.close_connections();
        let _ = self.sshd.kill();
        let _ = self.sshd.wait();
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// A port that is free now.
pub(crate) fn free_port() -> u16 {
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    free.local_addr().unwrap().port()
}

/// An sshd that listens on `port`, by its own word: whoever answers there may be another
/// program. What it said, if it ended or does not listen after a time that is long for a
/// loaded machine too.
fn listening(program: &str, config: &Path, log: &Path, port: u16) -> Result<Child, String> {
    let mut sshd = Command::new(program)
        .args(["-D", "-e", "-p", &port.to_string(), "-f"])
        .arg(config)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(log).unwrap())
        .spawn()
        .unwrap();
    let started = Instant::now();
    loop {
        // Before its log, which is whole once it ended.
        let ended = sshd.try_wait().is_ok_and(|it| it.is_some());
        let said = fs::read_to_string(log).unwrap_or_default();
        if !ended && said.contains(&format!("Server listening on 127.0.0.1 port {port}.")) {
            return Ok(sshd);
        }
        if ended || started.elapsed() > Duration::from_secs(60) {
            let _ = sshd.kill();
            let _ = sshd.wait();
            return Err(said);
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// What a command prints there, through the connection; or what ssh says if it fails.
pub fn run(connection: &Connection, command: &str) -> Result<String, String> {
    let output = connection
        .ssh(&[])
        .arg(command)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned()),
        false => Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
    }
}
