//! The files of a server, against the FTP server that each test starts on this machine.

use std::fs;
use std::io::ErrorKind;
use std::net::TcpListener;
use std::path::Path;

use futures::executor::block_on;
use xm_project::{Files, Listed, OpenError};

use crate::test_server::{PASSWORD, TestServer};
use crate::{ConnectError, FtpFiles, Security};

/// The names in a folder, those of folders with a `/` after them, sorted.
fn names(files: &FtpFiles, path: &str) -> Vec<String> {
    let listed = block_on(files.list(Path::new(path))).unwrap();
    let name = |Listed { name, is_directory }| match is_directory {
        true => format!("{name}/"),
        false => name,
    };
    let mut names: Vec<_> = listed.into_iter().map(name).collect();
    names.sort();
    names
}

/// What is asked of the files of a folder with `a.txt`, `sub/b.txt` and two links.
fn listed_and_read(files: &FtpFiles) {
    assert_eq!(files.home(), Path::new("/"));
    assert_eq!(names(files, "/"), ["a.txt", "sub/", "to-a.txt", "to-sub/"]);
    assert_eq!(names(files, "sub"), ["b.txt"]);
    assert_eq!(names(files, "/to-sub"), ["b.txt"]);
    let missing = block_on(files.list(Path::new("/none"))).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound, "{missing}");

    let read = |path: &str, limit| block_on(files.read(Path::new(path), limit));
    assert_eq!(read("/a.txt", 100).unwrap(), b"one\r\ntwo\n");
    assert_eq!(read("sub/b.txt", 100).unwrap(), b"three");
    // Its end of line is not changed on the way, and a limit is one of bytes.
    assert_eq!(read("/a.txt", 9).unwrap().len(), 9);
    let large = read("/a.txt", 8).unwrap_err();
    assert!(
        matches!(large, OpenError::TooLarge { size: 9, limit: 8 }),
        "{large:?}"
    );
    let missing = read("/none.txt", 100).unwrap_err();
    assert!(
        matches!(&missing, OpenError::Io(error) if error.kind() == ErrorKind::NotFound),
        "{missing:?}"
    );

    let stamp = |path: &str| block_on(files.stamp(Path::new(path)));
    assert_eq!(stamp("/a.txt").map(|stamp| stamp.size()), Some(9));
    assert_eq!(stamp("/a.txt"), stamp("sub/../a.txt"));
    assert_eq!(stamp("/none.txt"), None);
    assert_eq!(stamp("/sub"), None);

    let real = |path: &str| block_on(files.real_path(Path::new(path)));
    assert_eq!(real("sub/../a.txt").unwrap(), Path::new("/a.txt"));
    assert_eq!(real("/sub/.").unwrap(), Path::new("/sub"));
    assert_eq!(real("/none").unwrap_err().kind(), ErrorKind::NotFound);

    // Writing is another task: said, not done.
    let written = block_on(files.write(Path::new("/a.txt"), b"x".to_vec())).unwrap_err();
    assert_eq!(written.kind(), ErrorKind::Unsupported);
}

fn fill(server: &TestServer) {
    fs::write(server.files.join("a.txt"), "one\r\ntwo\n").unwrap();
    fs::create_dir(server.files.join("sub")).unwrap();
    fs::write(server.files.join("sub/b.txt"), "three").unwrap();
    std::os::unix::fs::symlink("a.txt", server.files.join("to-a.txt")).unwrap();
    std::os::unix::fs::symlink("sub", server.files.join("to-sub")).unwrap();
}

#[test]
fn a_folder_of_an_ftps_server_is_listed_and_its_files_are_read() {
    let Some(server) = TestServer::start("read", true) else {
        return;
    };
    fill(&server);
    let roots = [server.root.clone().unwrap()];
    let files =
        FtpFiles::open_trusting(&server.server(Security::Ftps), PASSWORD, None, &roots).unwrap();
    listed_and_read(&files);
    // The same from a server that lists only with LIST.
    files.without_mlsd();
    listed_and_read(&files);
    assert_eq!(
        fs::read(server.files.join("a.txt")).unwrap(),
        b"one\r\ntwo\n"
    );
}

#[test]
fn plain_ftp_is_only_what_is_asked_for_by_name() {
    // A server without FTPS: plain FTP reaches it, and FTPS does not go on in the clear.
    let Some(server) = TestServer::start("plain", false) else {
        return;
    };
    fill(&server);
    let files = FtpFiles::open(&server.server(Security::PlainFtp), PASSWORD, None).unwrap();
    listed_and_read(&files);
    let refused = FtpFiles::open(&server.server(Security::Ftps), PASSWORD, None);
    let Err(ConnectError::NotEncrypted(why)) = refused else {
        panic!("it connected without FTPS, or failed otherwise");
    };
    assert!(why.starts_with("localhost does not offer FTPS: "), "{why}");
}

#[test]
fn a_certificate_that_is_not_valid_is_refused_until_its_fingerprint_is_accepted() {
    let Some(server) = TestServer::start("certificate", true) else {
        return;
    };
    fill(&server);
    // Signed by an authority that this system does not know.
    let ftps = server.server(Security::Ftps);
    let Err(ConnectError::Certificate { why, fingerprint }) = FtpFiles::open(&ftps, PASSWORD, None)
    else {
        panic!("the certificate was not refused for itself");
    };
    let unknown = "The certificate of the server is not valid: \
                   it is not signed by anyone this system trusts.";
    assert_eq!(why, unknown);
    assert_eq!(fingerprint.len(), 32 * 3 - 1, "{fingerprint}");
    // Another fingerprint accepts nothing; its own lets it through.
    let other = fingerprint.replace(|it: char| it.is_ascii_hexdigit(), "0");
    let again = FtpFiles::open(&ftps, PASSWORD, Some(&other)).map(|_| ());
    let same = ConnectError::Certificate {
        why,
        fingerprint: fingerprint.clone(),
    };
    assert_eq!(again, Err(same));
    let files = FtpFiles::open(&ftps, PASSWORD, Some(&fingerprint)).unwrap();
    assert_eq!(names(&files, "sub"), ["b.txt"]);

    // Known, but for another name: said too.
    let roots = [server.root.clone().unwrap()];
    let by_address = crate::Server {
        host: "127.0.0.1".into(),
        ..ftps
    };
    let refused = FtpFiles::open_trusting(&by_address, PASSWORD, None, &roots).map(|_| ());
    let Err(ConnectError::Certificate { why, .. }) = refused else {
        panic!("the certificate was not refused for its name");
    };
    let named = "The certificate of the server is not valid: it is for a server of another name.";
    assert_eq!(why, named);
}

#[test]
fn a_wrong_password_and_a_server_that_is_not_there_say_why() {
    let Some(server) = TestServer::start("refused", true) else {
        return;
    };
    let roots = [server.root.clone().unwrap()];
    let ftps = server.server(Security::Ftps);
    let refused = FtpFiles::open_trusting(&ftps, "wrong", None, &roots).map(|_| ());
    let Err(ConnectError::Refused(why)) = refused else {
        panic!("a wrong password was let in, or failed otherwise");
    };
    assert!(
        !why.is_empty() && !why.starts_with(char::is_numeric),
        "{why}"
    );

    // A port where nothing listens.
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let nowhere = crate::Server { port, ..ftps };
    let refused = FtpFiles::open(&nowhere, PASSWORD, None).map(|_| ());
    let Err(ConnectError::NoServer(why)) = refused else {
        panic!("it connected to nothing, or failed otherwise");
    };
    let start = format!("localhost, port {port}, was not reached: ");
    assert!(why.starts_with(&start), "{why}");
}
