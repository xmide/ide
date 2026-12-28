//! The connections, against the sshd that each test starts on this machine.

use std::fs;
use std::net::TcpListener;
use std::path::Path;

use rustix::io::{FdFlags, fcntl_setfd};

use super::*;
use crate::test_server::{Server, free_port, run};

/// Whether a process with that id is running.
fn is_running(process: u32) -> bool {
    let mut kill = Command::new("kill");
    kill.args(["-0", &process.to_string()])
        .stderr(Stdio::null());
    kill.status().is_ok_and(|status| status.success())
}

fn master_of(connection: &Connection) -> u32 {
    connection.0.master.lock().unwrap().as_ref().unwrap().0.id()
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

#[test]
fn what_ssh_got_from_us_it_closes() {
    let Some(server) = Server::start("inherited") else {
        return;
    };
    // As a pipe is on macOS for a moment after it was made: all that is started has it.
    let (mut reader, writer) = std::io::pipe().unwrap();
    fcntl_setfd(&writer, FdFlags::empty()).unwrap();
    let connection = server.open("test").unwrap();
    let files = crate::SftpFiles::open(&connection).unwrap();
    drop(writer);
    let (send, end) = std::sync::mpsc::channel();
    thread::spawn(move || send.send(reader.read(&mut [0])));
    // Another test may have started something then that ends in a moment.
    let end = end.recv_timeout(Duration::from_secs(20));
    assert!(matches!(end, Ok(Ok(0))), "ssh holds it open: {end:?}");
    assert!(connection.is_open());
    drop(files);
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

    // Nothing listens there, and the system gives that port to nobody who asks for any.
    let refused = server.open("127.0.0.1:1").unwrap_err().to_string();
    assert!(refused.contains("Connection refused"), "{refused}");
    // No ssh to start.
    let ssh = Ssh {
        program: server.folder.join("no-ssh"),
        ..server.ssh()
    };
    let test = Destination::parse("test").unwrap();
    let none = Connection::open(&ssh, &test, &Cancel::default(), None).unwrap_err();
    assert!(matches!(none, ConnectError::NoSsh(_)), "{none}");
    // Sockets in a folder whose path no socket can have.
    let ssh = Ssh {
        sockets: server.folder.join("long".repeat(30)),
        ..server.ssh()
    };
    let none = Connection::open(&ssh, &test, &Cancel::default(), None).unwrap_err();
    assert!(matches!(none, ConnectError::Sockets(_)), "{none}");
    assert_eq!(server.sockets(), 0);
}

#[test]
fn the_server_of_the_tests_passes_over_a_port_that_somebody_has() {
    let taken = [(); 2].map(|()| TcpListener::bind("127.0.0.1:0").unwrap());
    let mut ports = taken.iter().map(|it| it.local_addr().unwrap().port());
    let next = || ports.next().unwrap_or_else(free_port);
    let Some(server) = Server::start_on("taken", "", next) else {
        return;
    };
    let has_it = |it: &TcpListener| it.local_addr().unwrap().port() == server.port;
    assert!(!taken.iter().any(has_it));
    assert_eq!(run(&server.open("test").unwrap(), "echo a").unwrap(), "a");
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
        thread::spawn(move || Connection::open(&ssh, &destination, &cancel, None))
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
    let connection = Connection::open(&ssh, &destination, &Cancel::default(), None);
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

#[test]
fn a_connection_left_open_ends_with_the_server_of_its_test() {
    let Some(server) = Server::start("left") else {
        return;
    };
    // Kept past the server, as a window that a test leaves keeps its own.
    let connection = server.open("test").unwrap();
    assert!(is_running(master_of(&connection)));
    drop(server);
    let started = std::time::Instant::now();
    let ended = || {
        let mut master = connection.0.master.lock().unwrap();
        matches!(master.as_mut().unwrap().0.try_wait(), Ok(Some(_)))
    };
    while !ended() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "ssh is still there"
        );
        thread::sleep(LOOK_EVERY);
    }
}
