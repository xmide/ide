//! The connections, against an sshd that each test starts on this machine, with keys and
//! a configuration of its own: nothing of the user's is read or changed. Where there is no
//! sshd, or it does not start, the tests say so and check nothing.

use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::Instant;

use super::*;

/// An sshd on a port of this machine that lets one key in, and the files to reach it. Ended
/// and deleted with the value.
pub(crate) struct Server {
    pub(crate) folder: PathBuf,
    port: u16,
    sshd: Child,
    /// One test at a time: `close_all` closes the connections of them all.
    _alone: std::sync::MutexGuard<'static, ()>,
}

impl Server {
    /// `None`, after saying why, where the test cannot be made.
    pub(crate) fn start(name: &str) -> Option<Self> {
        Self::start_with(name, "Subsystem sftp internal-sftp\n")
    }

    /// With `more` in the configuration of sshd, in place of its usual SFTP.
    pub(crate) fn start_with(name: &str, more: &str) -> Option<Self> {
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
        fs::copy(at("user_key.pub"), at("authorized_keys")).unwrap();
        // A port that is free now.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let sshd_config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\n\
             PidFile none\nStrictModes no\nUsePAM no\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\n{more}",
            at("host_key"),
            at("authorized_keys"),
        );
        fs::write(at("sshd_config"), sshd_config).unwrap();
        // `test` is a host of the configuration; the address itself is reached with the
        // same key. `silent` is a port that accepts and never says anything.
        let config = format!(
            "Host test\n  HostName 127.0.0.1\n  Port {port}\n\
             Host silent\n  HostName 127.0.0.1\n\
             Host *\n  IdentityFile {}\n  IdentitiesOnly yes\n  IdentityAgent none\n  \
             UserKnownHostsFile {}\n  GlobalKnownHostsFile /dev/null\n",
            at("user_key"),
            at("known_hosts"),
        );
        fs::write(at("config"), config).unwrap();
        let mut server = Self {
            sshd: Command::new(program)
                .args(["-D", "-e", "-f", &at("sshd_config")])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
            folder,
            port,
            _alone: alone,
        };
        server.trust("host_key");
        let started = Instant::now();
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            if started.elapsed() > Duration::from_secs(5)
                || server.sshd.try_wait().is_ok_and(|it| it.is_some())
            {
                eprintln!("xm_ssh: test `{name}` skipped: sshd did not start for this user");
                return None;
            }
            thread::sleep(LOOK_EVERY);
        }
        Some(server)
    }

    /// The key the machine is known by is `key` from now on.
    fn trust(&self, key: &str) {
        let key = fs::read_to_string(self.folder.join(format!("{key}.pub"))).unwrap();
        let known = format!("[127.0.0.1]:{} {key}", self.port);
        fs::write(self.folder.join("known_hosts"), known).unwrap();
    }

    fn ssh(&self) -> Ssh {
        Ssh {
            program: "ssh".into(),
            config: Some(self.folder.join("config")),
            sockets: self.folder.join("s"),
        }
    }

    pub(crate) fn open(&self, destination: &str) -> Result<Connection, ConnectError> {
        let destination = Destination::parse(destination).unwrap();
        Connection::open(&self.ssh(), &destination, &Cancel::default())
    }

    /// The sockets there are now.
    fn sockets(&self) -> usize {
        fs::read_dir(self.folder.join("s")).map_or(0, Iterator::count)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.sshd.kill();
        let _ = self.sshd.wait();
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// What a command prints there, through the connection; or what ssh says if it fails.
pub(crate) fn run(connection: &Connection, command: &str) -> Result<String, String> {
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

/// Whether a process with that id is running.
fn is_running(process: u32) -> bool {
    let mut kill = Command::new("kill");
    kill.args(["-0", &process.to_string()])
        .stderr(Stdio::null());
    kill.status().is_ok_and(|status| status.success())
}

fn master_of(connection: &Connection) -> u32 {
    connection.0.master.lock().unwrap().as_ref().unwrap().id()
}

#[test]
fn a_connection_is_shared_by_what_is_started_later_and_leaves_nothing_when_closed() {
    let Some(server) = Server::start("shared") else {
        return;
    };
    // A host of the configuration.
    let connection = server.open("test").unwrap();
    assert!(connection.is_open());
    assert_eq!(run(&connection, "echo one two").as_deref(), Ok("one two"));

    // The key is not let in any more: what is started now still goes through, so it does
    // not authenticate; a connection of its own would be refused, in the words of ssh.
    fs::remove_file(server.folder.join("authorized_keys")).unwrap();
    assert_eq!(
        run(&connection.clone(), "echo again").as_deref(),
        Ok("again")
    );
    let refused = server.open("test").unwrap_err();
    assert!(
        matches!(&refused, ConnectError::Refused(said) if said.contains("Permission denied")),
        "{refused}"
    );
    assert_eq!(server.sockets(), 1);

    // Closed: the ssh that kept it is gone and so is its socket, for every copy.
    let (copy, master) = (connection.clone(), master_of(&connection));
    let socket = socket_of(&connection).to_path_buf();
    assert!(socket.exists() && is_running(master));
    connection.close();
    assert!(!socket.exists() && !is_running(master));
    assert!(!copy.is_open());
    // What is started on it now fails, and does not connect by itself.
    fs::copy(
        server.folder.join("user_key.pub"),
        server.folder.join("authorized_keys"),
    )
    .unwrap();
    assert!(run(&copy, "echo late").is_err());
    copy.close();
}

#[test]
fn a_user_a_host_and_a_port_connect_and_the_last_copy_or_quitting_closes() {
    let Some(server) = Server::start("named") else {
        return;
    };
    let user = run_here("id", &["-un"]);
    let named = format!("{user}@127.0.0.1:{}", server.port);
    let connection = server.open(&named).unwrap();
    assert_eq!(connection.destination().to_string(), named);
    assert_eq!(run(&connection, "echo $USER"), Ok(user));

    // The last copy goes: closed.
    let (copy, master) = (connection.clone(), master_of(&connection));
    drop(connection);
    assert!(copy.is_open());
    drop(copy);
    assert!(!is_running(master));
    assert_eq!(server.sockets(), 0);

    // The IDE quits with connections open.
    let (first, second) = (server.open("test").unwrap(), server.open("test").unwrap());
    let masters = [master_of(&first), master_of(&second)];
    assert_eq!(server.sockets(), 2);
    close_all();
    assert!(!is_running(masters[0]) && !is_running(masters[1]));
    assert!(!first.is_open() && !second.is_open());
    assert_eq!(server.sockets(), 0);
}

/// What a program of this machine prints.
fn run_here(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program).args(arguments).output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn a_host_whose_key_changed_is_refused_and_a_failure_says_why() {
    let Some(server) = Server::start("refused") else {
        return;
    };
    // Known by another key than the one it shows.
    server.trust("other_key");
    let refused = server.open("test").unwrap_err().to_string();
    assert!(
        refused.contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
        "{refused}"
    );
    assert!(
        refused.contains("Host key verification failed"),
        "{refused}"
    );
    // Not known at all: ssh would ask, and here it does not.
    fs::write(server.folder.join("known_hosts"), "").unwrap();
    let refused = server.open("test").unwrap_err().to_string();
    assert!(
        refused.contains("Host key verification failed"),
        "{refused}"
    );
    server.trust("host_key");
    server.open("test").unwrap();

    // Nothing listens there.
    let free = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let refused = server
        .open(&format!("127.0.0.1:{free}"))
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Connection refused"), "{refused}");
    // No ssh to start.
    let ssh = Ssh {
        program: server.folder.join("no-ssh"),
        ..server.ssh()
    };
    let test = Destination::parse("test").unwrap();
    let none = Connection::open(&ssh, &test, &Cancel::default()).unwrap_err();
    assert!(matches!(none, ConnectError::NoSsh(_)), "{none}");
    // Sockets in a folder whose path no socket can have.
    let ssh = Ssh {
        sockets: server.folder.join("long".repeat(30)),
        ..server.ssh()
    };
    let none = Connection::open(&ssh, &test, &Cancel::default()).unwrap_err();
    assert!(matches!(none, ConnectError::Sockets(_)), "{none}");
    assert_eq!(server.sockets(), 0);
}

#[test]
fn a_connection_that_is_being_made_can_be_given_up() {
    let Some(server) = Server::start("cancel") else {
        return;
    };
    // Accepts, by the system, and never says a word: ssh waits.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let destination = Destination::parse(&format!("silent:{port}")).unwrap();
    let (ssh, cancel) = (server.ssh(), Cancel::default());
    let connecting = {
        let cancel = cancel.clone();
        thread::spawn(move || Connection::open(&ssh, &destination, &cancel))
    };
    thread::sleep(Duration::from_millis(300));
    assert!(!connecting.is_finished());
    cancel.cancel();
    let given_up = connecting.join().unwrap().unwrap_err();
    assert!(matches!(given_up, ConnectError::Cancelled(_)), "{given_up}");
    assert!(
        given_up
            .to_string()
            .starts_with("The connection was cancelled.")
    );
    assert_eq!(server.sockets(), 0);
}

/// Against a real machine, named in `XM_SSH_TEST_DESTINATION` as the user would type it,
/// with the user's own configuration and agent, or the configuration at
/// `XM_SSH_TEST_CONFIG`: `XM_SSH_TEST_DESTINATION=name cargo test -p xm_ssh -- --ignored`.
#[test]
#[ignore]
fn a_machine_of_the_user_is_connected_to() {
    let name = std::env::var("XM_SSH_TEST_DESTINATION").expect("XM_SSH_TEST_DESTINATION");
    let folder = PathBuf::from(format!("/tmp/xm_ssh-{}-real", std::process::id()));
    let destination = Destination::parse(&name).unwrap();
    let ssh = Ssh {
        config: std::env::var_os("XM_SSH_TEST_CONFIG").map(PathBuf::from),
        ..Ssh::new(&folder)
    };
    let connection = Connection::open(&ssh, &destination, &Cancel::default());
    let connection = connection.unwrap_or_else(|error| panic!("{error}"));
    let system = run(&connection, "uname -sm").unwrap();
    eprintln!("xm_ssh: {name} answers: {system}");
    assert!(!system.is_empty());
    // And its files: the folder SFTP starts in, which is the user's own.
    use xm_project::Files;
    let files: std::sync::Arc<dyn Files> =
        std::sync::Arc::new(crate::SftpFiles::open(&connection).unwrap());
    let home = futures::executor::block_on(files.folder(Path::new("."))).unwrap();
    let count = home.entries.len();
    eprintln!("xm_ssh: {} has {count} entries", home.real_path.display());
    drop(files);
    connection.close();
    fs::remove_dir(&folder).unwrap();
}
