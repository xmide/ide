//! What ssh asks while it connects reaches who can ask the user, and the answer goes back
//! (decision-54): with the real xmide as the program ssh starts to ask, against the sshd
//! of the tests of `xm_ssh`. Where there is no sshd they say so and check nothing.

use std::fs;
use std::path::PathBuf;

use xm_ssh::test_server::{Server, run};
use xm_ssh::{Asker, Cancel, ConnectError, Connection, Destination, Question, QuestionKind};

/// Connects to `name`, answering each question with the next of `answers`; one that has
/// none left gives up. The connection, or why there is none, and what was asked.
fn connect(
    server: &Server,
    name: &str,
    answers: &[&str],
) -> (Result<Connection, ConnectError>, Vec<Question>) {
    let mut asked = Vec::new();
    let mut answer = |question: &Question| {
        asked.push(question.clone());
        answers
            .get(asked.len() - 1)
            .map(|answer| answer.to_string())
    };
    let asker = Asker {
        program: PathBuf::from(env!("CARGO_BIN_EXE_xmide")),
        answer: &mut answer,
    };
    let destination = Destination::parse(name).unwrap();
    let connection = Connection::open(&server.ssh(), &destination, &Cancel::default(), Some(asker));
    (connection, asked)
}

/// What `ps` shows of the processes of a connection, with their environment, at the first
/// question and at the second, which comes after `typed-by-the-user` was answered to the
/// first.
fn connect_seeing_processes(server: &Server) -> (String, String) {
    let mut seen = Vec::new();
    let mut answer = |_: &Question| {
        // With `e`, ps shows the environment of each process after its arguments.
        let listed = std::process::Command::new("ps")
            .arg("axeww")
            .output()
            .unwrap();
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        // Those of this connection: ssh, and what it starts to ask.
        let ours = listed
            .lines()
            .filter(|line| line.contains(" XMIDE_ASKPASS_SOCKET="));
        seen.push(ours.collect::<Vec<_>>().join("\n"));
        (seen.len() == 1).then(|| "typed-by-the-user".to_owned())
    };
    let asker = Asker {
        program: PathBuf::from(env!("CARGO_BIN_EXE_xmide")),
        answer: &mut answer,
    };
    let locked = Destination::parse("locked").unwrap();
    let _ = Connection::open(&server.ssh(), &locked, &Cancel::default(), Some(asker));
    (seen.remove(0), seen.remove(0))
}

#[test]
fn the_passphrase_of_a_key_is_asked_for_and_the_answer_reaches_ssh() {
    let Some(server) = Server::start("passphrase") else {
        return;
    };
    // The right one: connected, after one question that is a secret, in the words of ssh
    // and for the machine that was named.
    let (connection, asked) = connect(&server, "locked", &["open sesame"]);
    let connection = connection.unwrap();
    assert_eq!(run(&connection, "echo in").as_deref(), Ok("in"));
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].kind, QuestionKind::Secret);
    assert_eq!(asked[0].machine.to_string(), "locked");
    let key = server.folder.join("locked_key");
    let words = format!("Enter passphrase for key '{}': ", key.display());
    assert_eq!(asked[0].text, words);
    connection.close();

    // A wrong one is asked for again; with none right, ssh gives up and says why.
    let (connection, asked) = connect(&server, "locked", &["wrong", "open sesame"]);
    assert_eq!(asked.len(), 2);
    connection.unwrap().close();
    let (refused, asked) = connect(&server, "locked", &["one", "two", "three", "four"]);
    assert_eq!(asked.len(), 3);
    let refused = refused.unwrap_err();
    assert!(
        matches!(&refused, ConnectError::Refused(said) if said.contains("Permission denied")),
        "{refused}"
    );

    // No answer gives up the connection, and says so.
    let (cancelled, asked) = connect(&server, "locked", &[]);
    assert_eq!(asked.len(), 1);
    let cancelled = cancelled.unwrap_err();
    assert!(
        matches!(cancelled, ConnectError::Cancelled(_)),
        "{cancelled}"
    );
    assert!(
        cancelled
            .to_string()
            .starts_with("The connection was cancelled.")
    );
    // Neither a socket of a connection nor one of the questions is left.
    assert_eq!(server.sockets(), 0);

    // What was typed is in no argument and in no environment of a process of this user,
    // while ssh is still there asking again; and nobody else can reach the sockets.
    let (first, second) = connect_seeing_processes(&server);
    assert!(first.contains("ssh") && second.contains("ssh"));
    assert!(!second.contains("typed-by-the-user"));
    assert!(first.contains("SSH_ASKPASS_REQUIRE=force"));
    {
        use std::os::unix::fs::PermissionsExt;
        let sockets = fs::metadata(server.folder.join("s")).unwrap();
        assert_eq!(sockets.permissions().mode() & 0o777, 0o700);
    }

    // A key that needs nothing asks nothing.
    let (connection, asked) = connect(&server, "test", &[]);
    assert!(connection.is_ok() && asked.is_empty());
}

#[test]
fn a_machine_that_is_not_known_shows_its_fingerprint_and_asks() {
    let Some(server) = Server::start("unknown") else {
        return;
    };
    let known_hosts = server.folder.join("known_hosts");
    let fingerprint = {
        let key = server.folder.join("host_key.pub");
        let output = std::process::Command::new("ssh-keygen")
            .arg("-lf")
            .arg(key)
            .output();
        let output = String::from_utf8(output.unwrap().stdout).unwrap();
        output.split(' ').nth(1).unwrap().to_owned()
    };
    assert!(fingerprint.starts_with("SHA256:"), "{fingerprint}");

    // Refused: no connection, in the words of ssh, and the machine is still not known.
    fs::write(&known_hosts, "").unwrap();
    let (refused, asked) = connect(&server, "test", &["no"]);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].kind, QuestionKind::YesOrNo);
    assert!(asked[0].text.contains(&fingerprint), "{}", asked[0].text);
    assert!(asked[0].text.contains("(yes/no"), "{}", asked[0].text);
    let refused = refused.unwrap_err();
    assert!(
        matches!(&refused, ConnectError::Refused(said) if said.contains("Host key verification failed")),
        "{refused}"
    );
    assert_eq!(fs::read_to_string(&known_hosts).unwrap(), "");

    // Given up: the same, said as cancelled.
    let (cancelled, _) = connect(&server, "test", &[]);
    assert!(matches!(cancelled.unwrap_err(), ConnectError::Cancelled(_)));
    assert_eq!(fs::read_to_string(&known_hosts).unwrap(), "");

    // Trusted: connected, and ssh knows the machine from now on, so it does not ask again.
    let (connection, asked) = connect(&server, "test", &["yes"]);
    assert_eq!(asked.len(), 1);
    connection.unwrap().close();
    assert!(!fs::read_to_string(&known_hosts).unwrap().is_empty());
    let (connection, asked) = connect(&server, "test", &[]);
    assert!(connection.is_ok() && asked.is_empty());

    // Not known and with a key that asks: two questions, each of its kind.
    fs::write(&known_hosts, "").unwrap();
    let (connection, asked) = connect(&server, "locked", &["yes", "open sesame"]);
    assert!(connection.is_ok());
    let kinds: Vec<QuestionKind> = asked.iter().map(|question| question.kind).collect();
    assert_eq!(kinds, [QuestionKind::YesOrNo, QuestionKind::Secret]);
}
