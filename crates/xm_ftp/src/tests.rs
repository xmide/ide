//! The files of a server, against the FTP server that each test starts on this machine.

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpListener;
use std::path::Path;

use futures::executor::block_on;
use xm_project::{Delete, Files, Listed, OpenError};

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

/// The files of a server that has what [`fill`] makes, over FTPS; and the server.
fn filled(name: &str, without_mlsd: bool) -> Option<(TestServer, FtpFiles)> {
    let server = TestServer::start(name, true)?;
    fill(&server);
    let roots = [server.root.clone().unwrap()];
    let files =
        FtpFiles::open_trusting(&server.server(Security::Ftps), PASSWORD, None, &roots).unwrap();
    if without_mlsd {
        files.without_mlsd();
    }
    Some((server, files))
}

/// Every name in a folder of this disk, hidden ones too, sorted.
fn on_disk(folder: &Path) -> Vec<String> {
    let listed = fs::read_dir(folder).unwrap();
    let mut names: Vec<_> = listed
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Gives a few bytes and then fails, as a transfer that is cut.
#[derive(Clone)]
struct Cut(bool);

impl std::io::Read for Cut {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        if std::mem::replace(&mut self.0, true) {
            return Err(std::io::Error::other("cut"));
        }
        bytes[..4].copy_from_slice(b"half");
        Ok(4)
    }
}

#[test]
fn a_file_is_saved_whole_and_stays_as_it_was_if_the_transfer_is_cut() {
    let Some((server, files)) = filled("save", false) else {
        return;
    };
    let at = |name: &str| server.files.join(name);
    let write =
        |path: &str, text: &str| block_on(files.write(Path::new(path), text.as_bytes().to_vec()));
    let all = ["a.txt", "sub", "to-a.txt", "to-sub"];
    // Over what was there, and nothing is left beside it.
    write("/a.txt", "new\r\ntext\n").unwrap();
    assert_eq!(fs::read(at("a.txt")).unwrap(), b"new\r\ntext\n");
    assert_eq!(on_disk(&server.files), all);
    // A file that was not there is made; in a folder that is not there, it is not.
    write("sub/c.txt", "made").unwrap();
    assert_eq!(fs::read(at("sub/c.txt")).unwrap(), b"made");
    let nowhere = write("/none/c.txt", "x").unwrap_err();
    assert_eq!(nowhere.kind(), ErrorKind::NotFound, "{nowhere}");
    // By a link: the file it leads to is written, and the link stays one.
    write("/to-a.txt", "by the link").unwrap();
    assert_eq!(fs::read(at("a.txt")).unwrap(), b"by the link");
    assert!(at("to-a.txt").is_symlink());
    assert_eq!(on_disk(&server.files), all);

    // Cut on the way: the file is as it was, nothing is left beside it, and the
    // connection goes on.
    let cut = files.in_session(|session| session.save("/a.txt", Cut(false)));
    assert_eq!(cut.unwrap_err().to_string(), "cut");
    assert_eq!(fs::read(at("a.txt")).unwrap(), b"by the link");
    assert_eq!(on_disk(&server.files), all);
    assert_eq!(names(&files, "sub"), ["b.txt", "c.txt"]);
    write("/a.txt", "after").unwrap();
    assert_eq!(fs::read(at("a.txt")).unwrap(), b"after");
    // Written where it is, as by a link: it may be half written, which is said.
    let cut = files.in_session(|session| session.save("/to-a.txt", Cut(false)));
    let said = "cut; /to-a.txt may be half written on the server";
    assert_eq!(cut.unwrap_err().to_string(), said);
}

fn created_renamed_and_deleted(name: &str, without_mlsd: bool) {
    let Some((server, files)) = filled(name, without_mlsd) else {
        return;
    };
    let at = |name: &str| server.files.join(name);
    let kind = |answer: std::io::Result<()>| answer.map_err(|error| error.kind());
    let taken = Err(ErrorKind::AlreadyExists);
    let missing = Err(ErrorKind::NotFound);

    // Made where nothing is; what is there is left as it is.
    let create = |path: &str, directory| kind(block_on(files.create(Path::new(path), directory)));
    assert_eq!(create("/n.txt", false), Ok(()));
    assert_eq!(fs::read(at("n.txt")).unwrap(), b"");
    assert_eq!(create("/d", true), Ok(()));
    assert!(at("d").is_dir());
    for (path, directory) in [
        ("/a.txt", false),
        ("/a.txt", true),
        ("/sub", false),
        ("/d", true),
    ] {
        assert_eq!(create(path, directory), taken, "{path}");
    }
    assert_eq!(fs::read(at("a.txt")).unwrap(), b"one\r\ntwo\n");
    assert!(create("/none/x.txt", false).is_err());

    // Renamed and moved, never over something else.
    let rename =
        |from: &str, to: &str| kind(block_on(files.rename(Path::new(from), Path::new(to))));
    assert_eq!(rename("/n.txt", "/d/m.txt"), Ok(()));
    assert_eq!(on_disk(&at("d")), ["m.txt"]);
    assert_eq!(rename("/d", "/e"), Ok(()));
    assert_eq!(on_disk(&at("e")), ["m.txt"]);
    assert_eq!(rename("/e/m.txt", "/a.txt"), taken);
    assert_eq!(rename("/e", "/sub"), taken);
    assert_eq!(fs::read(at("a.txt")).unwrap(), b"one\r\ntwo\n");
    assert_eq!(on_disk(&at("sub")), ["b.txt"]);
    assert!(rename("/none.txt", "/x.txt").is_err());
    assert!(!at("x.txt").exists());

    // Deleted: a file, a link without what it leads to, a folder with what is in it.
    let delete = |path: &str, how| kind(block_on(files.delete(Path::new(path), how)));
    assert_eq!(
        delete("/a.txt", Delete::ToTrash),
        Err(ErrorKind::Unsupported)
    );
    assert_eq!(delete("/e/m.txt", Delete::ForGood), Ok(()));
    fs::write(at("e/kept.txt"), "kept").unwrap();
    assert_eq!(delete("/to-sub", Delete::ForGood), Ok(()));
    assert_eq!(on_disk(&at("sub")), ["b.txt"]);
    fs::create_dir_all(at("sub/deep/deeper")).unwrap();
    fs::write(at("sub/deep/deeper/f.txt"), "f").unwrap();
    std::os::unix::fs::symlink("../../e", at("sub/deep/to-e")).unwrap();
    assert_eq!(delete("/sub", Delete::ForGood), Ok(()));
    // What a link in it led to is not gone into.
    assert_eq!(on_disk(&server.files), ["a.txt", "e", "to-a.txt"]);
    assert_eq!(on_disk(&at("e")), ["kept.txt"]);
    assert_eq!(delete("/none", Delete::ForGood), missing);
    assert_eq!(delete("/e/none.txt", Delete::ForGood), missing);
}

#[test]
fn files_and_folders_are_created_renamed_and_deleted_without_replacing_what_is_there() {
    created_renamed_and_deleted("change", false);
}

#[test]
fn files_and_folders_are_changed_the_same_on_a_server_that_lists_only_with_list() {
    created_renamed_and_deleted("change-list", true);
}

#[test]
fn the_permissions_of_a_file_are_read_from_what_the_server_says_of_it() {
    use crate::files::{link_as_link, mode_in};
    let link = "type=OS.unix=slink:/srv/a b;size=4; to-a";
    assert_eq!(link_as_link(link), "type=link;size=4; to-a");
    assert_eq!(link_as_link("Type=OS.unix=symlink; l"), "type=link; l");
    assert_eq!(
        link_as_link("type=file;size=4; a.txt"),
        "type=file;size=4; a.txt"
    );
    assert_eq!(
        mode_in("type=file;size=9;UNIX.mode=0755; a.txt"),
        Some("0755")
    );
    assert_eq!(mode_in(" Type=file;unix.mode=644; /a b.txt"), Some("644"));
    assert_eq!(mode_in("type=file;size=9; UNIX.mode=0755;"), None);
    assert_eq!(mode_in("type=file;UNIX.mode=rwx; a.txt"), None);
}

/// What a server of [`asked_of`] says.
#[derive(Clone, Copy)]
struct Says {
    /// The permissions, by `MLST`; `None` for one that has neither that nor `MLSD`.
    mode: Option<&'static str>,
    /// Every folder, by `LIST`.
    list: &'static str,
    /// Whether it takes `SITE CHMOD`.
    chmod: bool,
    /// Whether it lets a file that is there be written over.
    overwrite: bool,
}

/// One that agrees, of files that it says have the permissions `mode`.
fn asked_of_one_that_agrees(mode: &'static str, ask: impl FnOnce(FtpFiles)) -> Vec<String> {
    let says = Says {
        mode: Some(mode),
        list: "",
        chmod: true,
        overwrite: true,
    };
    asked_of(says, ask)
}

/// What a server that says these things was asked, a line each, once the files are closed.
fn asked_of(says: Says, ask: impl FnOnce(FtpFiles)) -> Vec<String> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = crate::Server {
        host: "127.0.0.1".into(),
        port: listener.local_addr().unwrap().port(),
        user: "me".into(),
        security: Security::PlainFtp,
    };
    let serving = std::thread::spawn(move || {
        let (mut control, _) = listener.accept().unwrap();
        let mut asked = Vec::new();
        let mut data: Option<TcpListener> = None;
        control.write_all(b"220 ready\r\n").unwrap();
        for line in BufReader::new(control.try_clone().unwrap()).lines() {
            let line = line.unwrap();
            let answer = match line.split(' ').next().unwrap() {
                "USER" => "331 password".into(),
                "PASS" => "230 in".into(),
                "PWD" => "257 \"/\" is here".into(),
                "MKD" => "257 made".into(),
                "CWD" if line != "CWD /" => "550 no such folder".into(),
                "MLST" | "MLSD" if says.mode.is_none() => "500 what?".into(),
                "SITE" if !says.chmod => "550 no".into(),
                "STOR" if line == "STOR /a" && !says.overwrite => "550 no".into(),
                // Of the file that is saved, and of a folder once it is made.
                "MLST" if line.contains("held") && !asked.iter().any(|it| it == "MKD /held") => {
                    "550 nothing is there".into()
                }
                "MLST" => {
                    let mode = says.mode.unwrap();
                    format!("250-it is\r\n type=file;UNIX.mode={mode}; x\r\n250 end")
                }
                "SIZE" if says.mode.is_none() => "213 5".into(),
                "SIZE" => "550 nothing is there".into(),
                "PASV" => {
                    let opened = TcpListener::bind("127.0.0.1:0").unwrap();
                    let port = opened.local_addr().unwrap().port();
                    data = Some(opened);
                    format!("227 here (127,0,0,1,{},{})", port / 256, port % 256)
                }
                "MLSD" | "LIST" | "STOR" => {
                    control.write_all(b"150 go on\r\n").unwrap();
                    let (mut transfer, _) = data.take().unwrap().accept().unwrap();
                    let mut sent = String::new();
                    if line.starts_with("STOR") {
                        transfer.read_to_string(&mut sent).unwrap();
                    }
                    if line == "LIST" {
                        transfer.write_all(says.list.as_bytes()).unwrap();
                    }
                    asked.push(format!("{line} <{sent}>"));
                    "226 done".into()
                }
                "RNFR" => "350 and to".into(),
                "RNTO" | "RMD" | "DELE" => "250 done".into(),
                _ => "200 yes".into(),
            };
            asked.push(line);
            if control
                .write_all(format!("{answer}\r\n").as_bytes())
                .is_err()
            {
                break;
            }
        }
        asked
    });
    ask(FtpFiles::open(&server, "", None).unwrap());
    serving.join().unwrap()
}

/// Which of the lines that were `asked` start with one of these.
fn only<'a>(asked: &'a [String], starts: &[&str]) -> Vec<&'a str> {
    let asked = asked.iter().map(String::as_str);
    let chosen = asked.filter(|line| starts.iter().any(|start| line.starts_with(start)));
    chosen.collect()
}

#[test]
fn a_private_folder_is_closed_before_it_is_used_or_there_is_none() {
    let make = |files: &FtpFiles| block_on(files.create_private(Path::new("/held")));
    let steps = ["MKD", "SITE", "RMD"];
    let asked = asked_of_one_that_agrees("0700", |files| make(&files).unwrap());
    assert_eq!(only(&asked, &steps), ["MKD /held", "SITE CHMOD 700 /held"]);
    // One that says that it did, and did not.
    let asked = asked_of_one_that_agrees("0755", |files| {
        assert_eq!(make(&files).unwrap_err().kind(), ErrorKind::Unsupported);
    });
    assert_eq!(only(&asked, &steps)[2..], ["RMD /held"]);

    // One that has no such thing, as the server of the other tests.
    let Some((server, files)) = filled("private", false) else {
        return;
    };
    assert_eq!(make(&files).unwrap_err().kind(), ErrorKind::Unsupported);
    assert!(!server.files.join("held").exists());
    fs::create_dir(server.files.join("held")).unwrap();
    assert_eq!(make(&files).unwrap_err().kind(), ErrorKind::AlreadyExists);
    assert!(server.files.join("held").is_dir());

    // It is not deleted with something in it.
    let delete = || block_on(files.delete_empty(Path::new("/held")));
    let inside = server.files.join("held/a");
    fs::write(&inside, "").unwrap();
    delete().unwrap_err();
    assert!(inside.is_file());
    fs::remove_file(inside).unwrap();
    delete().unwrap();
    assert!(!server.files.join("held").exists());
}

/// What was done to save `/a`, with the name of the new file, another each time, as `NEW`.
fn steps_of(asked: &[String]) -> Vec<String> {
    let steps = only(asked, &["STOR", "SITE", "DELE", "RNTO"]);
    let new = steps[0].split(' ').nth(1).unwrap().to_owned();
    let steps = steps
        .iter()
        .filter(|it| it.contains('<') || !it.starts_with("STOR"));
    let named = |it: &&str| match new.as_str() {
        "/a" => (*it).to_owned(),
        new => it.replace(new, "NEW"),
    };
    steps.map(named).collect()
}

#[test]
fn a_file_that_others_may_not_read_is_never_open_to_them_while_it_is_saved() {
    let save = |mode| {
        steps_of(&asked_of_one_that_agrees(mode, |files| {
            block_on(files.write(Path::new("/a"), b"secret".to_vec())).unwrap();
        }))
    };
    let closed = ["STOR NEW <>", "SITE CHMOD 600 NEW", "STOR NEW <secret>"];
    assert_eq!(
        save("0400"),
        [&closed[..], &["SITE CHMOD 0400 NEW", "RNTO /a"]].concat()
    );
    // One that says that it did, and did not: written where it is, which keeps them.
    assert_eq!(
        save("0640"),
        [&closed[..2], &["DELE NEW", "STOR /a <secret>"]].concat()
    );
    // Of one that all may read it is as it was.
    assert_eq!(
        save("0644"),
        ["STOR NEW <secret>", "SITE CHMOD 0644 NEW", "RNTO /a"]
    );
    // It takes no `SITE CHMOD`, and says that the new file has them all the same.
    let says = Says {
        mode: Some("0644"),
        list: "",
        chmod: false,
        overwrite: true,
    };
    let asked = asked_of(says, |files| {
        block_on(files.write(Path::new("/a"), b"secret".to_vec())).unwrap();
    });
    assert_eq!(steps_of(&asked).last().unwrap(), "RNTO /a");
}

/// Servers that have no `MLST`, as vsftpd.
#[test]
fn a_save_keeps_the_permissions_that_only_list_says_and_asks_no_more_for_them() {
    let save = |list, chmod| {
        let says = Says {
            mode: None,
            list,
            chmod,
            overwrite: true,
        };
        let asked = asked_of(says, |files| {
            block_on(files.write(Path::new("/a"), b"secret".to_vec())).unwrap();
        });
        // The one listing that is asked for the links of the folder.
        assert_eq!(only(&asked, &["LIST <", "MLSD <"]).len(), 1);
        steps_of(&asked)
    };
    let private = "-rw-------    1 1000     1000            5 Jan 01 12:00 a\r\n";
    let (made, closed) = ("STOR NEW <>", "SITE CHMOD 600 NEW");
    let expected = [
        made,
        closed,
        "STOR NEW <secret>",
        "SITE CHMOD 0600 NEW",
        "RNTO /a",
    ];
    assert_eq!(save(private, true), expected);
    let in_place = "STOR /a <secret>";
    assert_eq!(save(private, false), [made, closed, "DELE NEW", in_place]);
    let open = "-rw-r--r--    1 1000     1000            5 Jan 01 12:00 a\r\n";
    let given = ["STOR NEW <secret>", "SITE CHMOD 0644 NEW"];
    assert_eq!(save(open, true), [&given[..], &["RNTO /a"]].concat());
    // The new file would not have them: a page of a site could be closed to all.
    let expected = [&given[..], &["DELE NEW", in_place]].concat();
    assert_eq!(save(open, false), expected);
    // Nobody says them: it is written where it is, with or without `SITE CHMOD`.
    for list in ["", "01-01-26  12:00PM                    5 a\r\n"] {
        assert_eq!(save(list, true), [in_place]);
        assert_eq!(save(list, false), [in_place]);
    }
}

#[test]
fn a_save_that_may_not_keep_who_can_read_the_file_is_not_done_or_says_what_is_left() {
    let mut says = Says {
        mode: None,
        list: "",
        chmod: true,
        overwrite: false,
    };
    let asked = asked_of(says, |files| {
        let refused = block_on(files.write(Path::new("/a"), b"secret".to_vec()));
        let said = refused.unwrap_err().to_string();
        assert!(
            said.ends_with(
                "; it was not saved, as a new file in its place might have other permissions"
            ),
            "{said}"
        );
    });
    assert_eq!(only(&asked, &["STOR", "SITE", "DELE", "RN"]), ["STOR /a"]);
    says.overwrite = true;
    asked_of(says, |files| {
        let cut = files.in_session(|session| session.save("/a", Cut(false)));
        let said = "cut; /a may be half written on the server";
        assert_eq!(cut.unwrap_err().to_string(), said);
    });
}

#[test]
fn a_private_file_of_a_server_stays_private_after_a_save() {
    use std::os::unix::fs::PermissionsExt;
    // It takes no `SITE CHMOD`, and says no permissions but by `LIST`.
    for without_mlsd in [false, true] {
        let Some((server, files)) = filled("save-private", without_mlsd) else {
            return;
        };
        let file = server.files.join("a.txt");
        for mode in [0o600, 0o640, 0o644] {
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            let text = format!("{mode:o}").into_bytes();
            block_on(files.write(Path::new("/a.txt"), text.clone())).unwrap();
            assert_eq!(fs::read(&file).unwrap(), text);
            let now = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(now, mode, "{now:o}");
        }
        assert_eq!(
            on_disk(&server.files),
            ["a.txt", "sub", "to-a.txt", "to-sub"]
        );
    }
}

#[test]
fn the_permissions_are_read_from_a_line_of_list_or_are_not_known() {
    let mode = |lines: &str, name: &str| {
        let lines: Vec<_> = lines.lines().map(str::to_owned).collect();
        crate::files::mode_in_list(&lines, name)
    };
    let whole = "total 8\n\
        drwxr-xr-x   2 me us     4096 Jan  1  2020 sub\n\
        -rw-r-----   1 me us        5 Jan  1  2020 a.txt\n\
        -rwxr-xr-x 1 me us 5 Feb 11 09:05 my a.txt\n\
        lrwxrwxrwx 1 me us 5 Jan  1  2020 to-a -> a.txt\n\
        -rw-------.  1 me us        5 Jan  1  2020 selinux\n\
        -rw-r--r--+  1 me us        5 Jan  1  2020 rules\n\
        -rw-r--r--@  1 me us        5 Jan  1  2020 of-a-mac\n\
        -rwsr-Sr-t   1 me us        5 Jan  1  2020 more\n\
        -rw-r--r--   1 me us        5 Jan  1  2020 twice\n\
        -rw-------   1 me us        5 Jan  1  2020 twice\n\
        -rw-r--r--   1 me us        5 Jan  1  2020  spaced\n\
        -rw-r--r--   1 me us        5 Jan  1  2020 .env\n\
        -rw-r--r--   1 me domain us 5 Jan  1  2020 three\n\
        -rw-r--r--   1 me us        5 2020-01-01 12:00 iso\n\
        -wr-r--r--   1 me us        5 Jan  1  2020 odd\n\
        01-01-20  12:00PM           5 dos.txt\n\
        rubbish";
    for (name, expected) in [
        ("a.txt", Some("0640")),
        ("my a.txt", Some("0755")),
        ("selinux", Some("0600")),
        ("more", Some("7745")),
        ("sub", None),
        ("to-a", None),
        ("rules", None),
        ("of-a-mac", None),
        ("twice", None),
        ("spaced", None),
        ("three", None),
        ("iso", None),
        ("odd", None),
        ("dos.txt", None),
        ("rubbish", None),
        (".env", None),
        ("A.txt", None),
    ] {
        assert_eq!(mode(whole, name).as_deref(), expected, "{name}");
    }
    assert_eq!(mode("", "a.txt"), None);
}
