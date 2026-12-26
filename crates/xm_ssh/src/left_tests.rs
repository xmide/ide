//! What is left by a process that is ended by force: another run of this test program, which
//! has a connection to the sshd of the test.

use std::io::{BufRead, BufReader};
use std::process::Child;
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::test_server::Server;
use crate::{Cancel, Connection, Destination};

/// The folder of the server for the other process, which is a test only in name.
const FOLDER: &str = "XM_SSH_TEST_HOLDS";

#[test]
fn holds_a_connection_for_another_test() {
    let Some(folder) = std::env::var_os(FOLDER).map(PathBuf::from) else {
        return;
    };
    let ssh = Ssh {
        config: Some(folder.join("config")),
        ..Ssh::new(folder.join("s"))
    };
    let test = Destination::parse("test").unwrap();
    let connection = Connection::open(&ssh, &test, &Cancel::default(), None).unwrap();
    println!("\nit is open");
    // Until it is ended; not for ever, should the test end before that.
    thread::sleep(Duration::from_secs(60));
    drop(connection);
}

/// Another process with a connection to `server`, which it has when this returns.
fn other(server: &Server) -> Child {
    let mut other = Command::new(std::env::current_exe().unwrap());
    other.args([
        "--exact",
        "left::tests::holds_a_connection_for_another_test",
    ]);
    other.arg("--nocapture").env(FOLDER, &server.folder);
    let mut other = other.stdout(Stdio::piped()).spawn().unwrap();
    let lines = BufReader::new(other.stdout.take().unwrap()).lines();
    let open = lines.map_while(Result::ok).any(|it| it == "it is open");
    assert!(open, "the other process has no connection");
    other
}

/// The socket of the connection of another process.
fn socket_of(process: &Child, server: &Server) -> PathBuf {
    let name = format!("{}-", process.id());
    let files = fs::read_dir(server.folder.join("s")).unwrap();
    let mut paths = files.map(|it| it.unwrap().path());
    let is_it = |path: &PathBuf| {
        let file = path.file_name().unwrap().to_string_lossy();
        file.starts_with(&name) && path.extension().is_none()
    };
    paths.find(is_it).unwrap()
}

/// The id of the ssh behind a socket, if there is one.
fn ssh_behind(socket: &Path) -> Option<String> {
    let mut check = Command::new("ssh");
    check.args(["-F", "/dev/null", "-S"]).arg(socket);
    let said = check.args(["-O", "check", "left"]).output().unwrap().stderr;
    let said = String::from_utf8_lossy(&said).into_owned();
    let (_, process) = said.split_once("pid=")?;
    Some(process.trim_end().trim_end_matches(')').to_owned())
}

fn is_running(process: &str) -> bool {
    let mut kill = Command::new("kill");
    kill.args(["-0", process]).stderr(Stdio::null());
    kill.status().is_ok_and(|status| status.success())
}

#[test]
fn the_connection_of_a_process_ended_by_force_is_closed_later_and_no_other() {
    let Some(server) = Server::start("left-behind") else {
        return;
    };
    let (mut ended, mut running) = (other(&server), other(&server));
    let ours = server.open("test").unwrap();
    // Nobody has ended: nothing is closed.
    close_left(&server.ssh());
    assert_eq!(server.sockets(), 3);

    let socket = socket_of(&ended, &server);
    let ssh = ssh_behind(&socket).unwrap();
    ended.kill().unwrap();
    ended.wait().unwrap();
    assert!(is_running(&ssh) && socket.exists());
    // Its process id was given again, to this process, which runs.
    let again = socket.with_file_name(format!("{}-1-0", std::process::id()));
    fs::rename(&socket, &again).unwrap();
    fs::rename(socket.with_extension(LOCK), again.with_extension(LOCK)).unwrap();

    // Without an ssh to ask, nothing is lost.
    let no_ssh = Ssh {
        program: server.folder.join("no-ssh"),
        ..server.ssh()
    };
    close_left(&no_ssh);
    assert!(is_running(&ssh) && again.exists());

    close_left(&server.ssh());
    let closed = Instant::now();
    while is_running(&ssh) {
        assert!(closed.elapsed() < Duration::from_secs(5), "it is open");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!again.exists() && !again.with_extension(LOCK).exists());
    assert!(ours.is_open() && ssh_behind(&socket_of(&running, &server)).is_some());
    assert_eq!(server.sockets(), 2);

    // A socket with nobody behind it goes too; and one that is closed leaves nothing.
    let socket = socket_of(&running, &server);
    let ssh = ssh_behind(&socket).unwrap();
    running.kill().unwrap();
    running.wait().unwrap();
    let kill = Command::new("kill").args(["-KILL", &ssh]).status();
    assert!(kill.unwrap().success());
    assert!(socket.exists());
    close_left(&server.ssh());
    // One without a socket may still get it, if its ssh was connecting: not for ever.
    let connecting = server.folder.join("s/1-0-0.lock");
    let file = File::create(&connecting).unwrap();
    close_left(&server.ssh());
    assert!(connecting.exists());
    let before = std::time::SystemTime::now() - 2 * CONNECTING;
    file.set_modified(before).unwrap();
    close_left(&server.ssh());
    ours.close();
    assert_eq!(fs::read_dir(server.folder.join("s")).unwrap().count(), 0);
}
