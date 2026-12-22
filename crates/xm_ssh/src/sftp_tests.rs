//! SFTP against the sshd that each test starts on this machine (see the tests of the
//! connections): the files it serves are those of a folder of the test.

use std::fs;
use std::os::unix::fs::symlink;
use std::time::{Instant, UNIX_EPOCH};

use futures::executor::block_on;
use tokio::io::AsyncWriteExt;
use xm_project::{Folder, LineEnding};

use super::*;
use crate::connection::tests::{Server, run};

/// The files of a server, over a connection to it that is kept with them.
fn files_of(server: &Server) -> (Connection, Arc<dyn Files>) {
    let connection = server.open("test").unwrap();
    let files = SftpFiles::open(&connection).unwrap();
    (connection, Arc::new(files))
}

/// A folder as a test reads it: its names in order, directories with a `/` after.
fn names(folder: io::Result<Folder>) -> Vec<String> {
    let entries = folder.unwrap().entries.into_iter();
    let name = |entry: Listed| match entry.is_directory {
        true => format!("{}/", entry.name),
        false => entry.name,
    };
    entries.map(name).collect()
}

fn kind_of<T>(answer: io::Result<T>) -> io::ErrorKind {
    answer.err().map(|error| error.kind()).expect("an error")
}

#[test]
fn the_files_of_a_folder_are_listed_read_and_stamped_links_included() {
    let Some(server) = Server::start("sftp") else {
        return;
    };
    let root = server.folder.join("files");
    fs::create_dir_all(root.join("dir")).unwrap();
    fs::write(root.join("dir/inside.txt"), "").unwrap();
    fs::write(root.join("text.txt"), "one\r\ntwo\r\n").unwrap();
    symlink(root.join("dir"), root.join("to-dir")).unwrap();
    symlink("text.txt", root.join("to-file")).unwrap();
    symlink(root.join("nowhere"), root.join("broken")).unwrap();
    let (_connection, files) = files_of(&server);

    // A link to a directory is a directory; one that leads nowhere is a file.
    let folder = block_on(files.folder(&root));
    assert_eq!(folder.as_ref().unwrap().real_path, root);
    assert_eq!(
        names(folder),
        ["dir/", "to-dir/", "broken", "text.txt", "to-file"]
    );
    // Through the link, the folder says where it really is.
    let linked = block_on(files.folder(&root.join("to-dir")));
    assert_eq!(linked.as_ref().unwrap().real_path, root.join("dir"));
    assert_eq!(names(linked), ["inside.txt"]);
    assert_eq!(
        names(block_on(files.folder(&root.join("dir")))),
        ["inside.txt"]
    );
    // What is not there, or is not a folder, says so.
    let missing = block_on(files.folder(&root.join("missing")));
    assert_eq!(kind_of(missing), io::ErrorKind::NotFound);
    assert!(block_on(files.list(&root.join("text.txt"))).is_err());

    // A file is read, by its name or by a link to it.
    for name in ["text.txt", "to-file"] {
        let read = block_on(files.read_text(&root.join(name))).unwrap();
        assert_eq!(read.text, "one\r\ntwo\r\n");
        assert_eq!(read.format.line_ending, LineEnding::CrLf);
    }
    let too_large = block_on(files.read(&root.join("text.txt"), 4));
    assert!(matches!(
        too_large,
        Err(OpenError::TooLarge { size: 10, limit: 4 })
    ));
    let missing = block_on(files.read(&root.join("broken"), 4));
    assert!(
        matches!(missing, Err(OpenError::Io(error)) if error.kind() == io::ErrorKind::NotFound)
    );

    // The stamp is that of the file, to the second, and another once it is written.
    let stamp = block_on(files.stamp(&root.join("text.txt"))).unwrap();
    let written = fs::metadata(root.join("text.txt"))
        .unwrap()
        .modified()
        .unwrap();
    let seconds = written.duration_since(UNIX_EPOCH).unwrap().as_secs();
    let to_the_second = UNIX_EPOCH + Duration::from_secs(seconds);
    assert_eq!(stamp, FileStamp::new(to_the_second, 10));
    assert_eq!(block_on(files.stamp(&root.join("to-file"))), Some(stamp));
    fs::write(root.join("text.txt"), "more than before").unwrap();
    assert_ne!(block_on(files.stamp(&root.join("text.txt"))), Some(stamp));
    assert_eq!(block_on(files.stamp(&root.join("missing"))), None);

    // Nothing is changed yet, and these files have no Trash.
    let unsupported = io::ErrorKind::Unsupported;
    assert_eq!(
        kind_of(block_on(files.write(&root.join("text.txt"), Vec::new()))),
        unsupported
    );
    assert_eq!(
        kind_of(block_on(files.create(&root.join("new"), true))),
        unsupported
    );
    assert_eq!(
        kind_of(block_on(files.delete(&root.join("dir"), Delete::ForGood))),
        unsupported
    );
    assert_eq!(
        fs::read_to_string(root.join("text.txt")).unwrap(),
        "more than before"
    );
    assert!(!files.has_trash() && !files.is_quick());
}

#[test]
fn a_server_with_sftp_only_or_without_extensions_serves_the_files_and_one_without_sftp_says_so() {
    // No commands: whatever is asked for, the server runs SFTP.
    let only = "Subsystem sftp internal-sftp\nForceCommand internal-sftp\n";
    // SFTP as the protocol has it, with none of what OpenSSH adds.
    let plain = "Subsystem sftp internal-sftp -P posix-rename,statvfs,fstatvfs,hardlink,fsync,\
                 lsetstat,limits,expand-path,copy-data,home-directory,users-groups-by-id\n";
    for (name, configuration) in [("sftp-only", only), ("sftp-plain", plain)] {
        let Some(server) = Server::start_with(name, configuration) else {
            return;
        };
        let root = server.folder.join("files");
        fs::create_dir_all(root.join("dir")).unwrap();
        fs::write(root.join("text.txt"), "here").unwrap();
        let (connection, files) = files_of(&server);
        if name == "sftp-only" {
            assert_ne!(run(&connection, "echo here").as_deref(), Ok("here"));
        }
        assert_eq!(names(block_on(files.folder(&root))), ["dir/", "text.txt"]);
        assert_eq!(
            block_on(files.read_text(&root.join("text.txt")))
                .unwrap()
                .text,
            "here"
        );
        assert!(block_on(files.stamp(&root.join("text.txt"))).is_some());
    }

    let Some(server) = Server::start_with("sftp-none", "") else {
        return;
    };
    let connection = server.open("test").unwrap();
    let Err(refused) = SftpFiles::open(&connection) else {
        panic!("there is no SFTP there");
    };
    let refused = refused.to_string();
    assert!(
        refused.starts_with("SFTP did not start on the other machine"),
        "{refused}"
    );
    // Nor on a connection that is closed.
    connection.close();
    assert!(SftpFiles::open(&connection).is_err());
}

#[test]
fn many_folders_are_asked_at_once_and_a_request_with_no_answer_ends_with_an_error() {
    let Some(server) = Server::start("sftp-many") else {
        return;
    };
    let root = server.folder.join("files");
    for folder in 0..200 {
        fs::create_dir_all(root.join(format!("{folder}"))).unwrap();
        fs::write(root.join(format!("{folder}/file-{folder}")), "").unwrap();
    }
    let (_connection, files) = files_of(&server);
    let folders = (0..200).map(|folder| files.folder(&root.join(format!("{folder}"))));
    let listed = block_on(join_all(folders));
    for (folder, listed) in listed.into_iter().enumerate() {
        assert_eq!(names(listed), [format!("file-{folder}")]);
    }

    // A server that says hello and then nothing more, as when the network is gone.
    let (here, mut there) = tokio::io::duplex(64 * 1024);
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let mut hello = [0; 9];
            there.read_exact(&mut hello).await.unwrap();
            // A packet of 5 bytes: the version (2), which is 3.
            there.write_all(&[0, 0, 0, 5, 2, 0, 0, 0, 3]).await.unwrap();
            let mut rest = Vec::new();
            let _ = there.read_to_end(&mut rest).await;
        });
    });
    let files: Arc<dyn Files> = Arc::new(SftpFiles::over(here, 1).unwrap());
    let asked = Instant::now();
    let folders = (0..5).map(|folder| files.folder(Path::new(&format!("/{folder}"))));
    let answers = block_on(join_all(folders));
    // Each waited its second, and all at the same time.
    assert!(asked.elapsed() >= Duration::from_secs(1));
    assert!(
        asked.elapsed() < Duration::from_secs(3),
        "{:?}",
        asked.elapsed()
    );
    for answer in answers {
        let error = answer.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert_eq!(
            error.to_string(),
            "The other machine did not answer in time."
        );
    }
}
