//! SFTP against the sshd that each test starts on this machine (see the tests of the
//! connections): the files it serves are those of a folder of the test.

use std::fs;
use std::os::unix::fs::symlink;
use std::time::{Instant, UNIX_EPOCH};

use futures::executor::block_on;
use tokio::io::AsyncWriteExt;
use xm_project::{Folder, LineEnding};

use super::*;
use crate::test_server::{Server, run};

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

    // What is no file is not asked for: the server would wait for who writes in a pipe.
    let mut make = std::process::Command::new("mkfifo");
    assert!(make.arg(root.join("pipe")).status().unwrap().success());
    symlink("pipe", root.join("to-pipe")).unwrap();
    for (name, what) in [("to-pipe", "a named pipe"), ("dir", "a folder")] {
        let read = block_on(files.read(&root.join(name), 4));
        // Whoever waits for it is let go: opened to read too, this does not wait.
        let _ = fs::File::options()
            .read(true)
            .write(true)
            .open(root.join("pipe"));
        let why = format!("This file could not be read: it is {what}, not a file.");
        assert_eq!(read.unwrap_err().to_string(), why);
    }

    // The stamp is that of the file, to the second, and another once it is written.
    // What edits delete is held in a folder of that machine, under the user's own.
    let held = files.holding_folder();
    let home = block_on(files.real_path(Path::new("."))).unwrap();
    assert_eq!(held, home.join(".cache"));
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

    assert!(!files.has_trash() && !files.is_quick());
}

/// SFTP as the protocol has it, with none of what OpenSSH adds.
const PLAIN: &str = "Subsystem sftp internal-sftp -P posix-rename,statvfs,fstatvfs,hardlink,\
                     fsync,lsetstat,limits,expand-path,copy-data,home-directory,\
                     users-groups-by-id\n";

/// A server with an empty folder for its files: with what OpenSSH adds to SFTP, or `plain`.
/// `None` where there is no sshd.
fn server_of(name: &str, plain: bool) -> Option<(Server, PathBuf)> {
    let (name, sftp) = match plain {
        true => (format!("{name}-plain"), PLAIN),
        false => (name.to_owned(), "Subsystem sftp internal-sftp\n"),
    };
    let server = Server::start_with(&name, sftp)?;
    let root = server.folder.join("files");
    fs::create_dir_all(&root).unwrap();
    Some((server, root))
}

fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// The names in a folder of the disk, sorted.
fn on_disk(folder: &Path) -> Vec<String> {
    let names = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name());
    let mut names: Vec<String> = names
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_file_is_saved_whole_with_its_permissions_and_the_link_it_was_opened_by() {
    for plain in [false, true] {
        let Some((server, root)) = server_of("save", plain) else {
            return;
        };
        let at = |name: &str| root.join(name);
        fs::write(at("text.txt"), "old").unwrap();
        set_mode(&at("text.txt"), 0o640);
        symlink("text.txt", at("to-file")).unwrap();
        let (connection, files) = files_of(&server);

        // Through the link: the file it leads to has the text, and the link is a link.
        let read = block_on(files.stamp(&at("to-file"))).unwrap();
        block_on(files.write(&at("to-file"), b"new text".to_vec())).unwrap();
        assert_eq!(fs::read_to_string(at("text.txt")).unwrap(), "new text");
        assert!(fs::symlink_metadata(at("to-file")).unwrap().is_symlink());
        assert_eq!(mode_of(&at("text.txt")), 0o640, "plain: {plain}");
        // Nothing else is left in the folder, and the stamp says that it was written.
        assert_eq!(on_disk(&root), ["text.txt", "to-file"]);
        assert_ne!(block_on(files.stamp(&at("to-file"))), Some(read));

        // A file that is not there is made, and one more than a packet long is whole.
        let long: Vec<u8> = (0..300_000u32).flat_map(u32::to_le_bytes).collect();
        block_on(files.write(&at("long.bin"), long.clone())).unwrap();
        assert_eq!(fs::read(at("long.bin")).unwrap(), long);
        block_on(files.write(&at("long.bin"), b"short".to_vec())).unwrap();
        assert_eq!(fs::read(at("long.bin")).unwrap(), b"short");
        assert!(block_on(files.write(&at("none/file"), Vec::new())).is_err());

        // In a folder where no file can be made, the file is written where it is.
        fs::create_dir(at("closed")).unwrap();
        fs::write(at("closed/file"), "old").unwrap();
        set_mode(&at("closed"), 0o555);
        let written = block_on(files.write(&at("closed/file"), b"new".to_vec()));
        set_mode(&at("closed"), 0o755);
        written.unwrap();
        assert_eq!(fs::read_to_string(at("closed/file")).unwrap(), "new");
        // And a file that cannot be written says so, and is as it was.
        set_mode(&at("closed/file"), 0o444);
        set_mode(&at("closed"), 0o555);
        let refused = block_on(files.write(&at("closed/file"), b"never".to_vec()));
        set_mode(&at("closed"), 0o755);
        assert_eq!(kind_of(refused), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_to_string(at("closed/file")).unwrap(), "new");

        // The connection goes while a long file is saved: the file is the old one or the
        // new one, never part of either.
        let old = vec![b'o'; 4_000_000];
        let new = vec![b'n'; 60_000_000];
        fs::write(at("big"), &old).unwrap();
        let saving = {
            let (files, path, new) = (files.clone(), at("big"), new.clone());
            std::thread::spawn(move || block_on(files.write(&path, new)))
        };
        std::thread::sleep(Duration::from_millis(40));
        connection.close();
        let saved = saving.join().unwrap();
        let now = fs::read(at("big")).unwrap();
        match saved {
            Ok(()) => assert!(now == new, "saved, plain: {plain}"),
            Err(_) => assert!(now == old, "not saved, plain: {plain}"),
        }
    }
}

#[test]
fn a_private_folder_is_only_for_its_user_and_never_one_that_is_there() {
    // The mask of this server takes nothing away.
    let sftp = "Subsystem sftp internal-sftp -u 0000\n";
    let Some(server) = Server::start_with("private", sftp) else {
        return;
    };
    let (_connection, files) = files_of(&server);
    let at = |name: &str| server.folder.join(name);
    block_on(files.create(&at("open"), true)).unwrap();
    block_on(files.create_private(&at("held"))).unwrap();
    assert_eq!((mode_of(&at("open")), mode_of(&at("held"))), (0o777, 0o700));
    // What is moved into it keeps its own, there and back.
    fs::write(at("text"), "text").unwrap();
    set_mode(&at("text"), 0o644);
    block_on(files.rename(&at("text"), &at("held/text"))).unwrap();
    assert_eq!(mode_of(&at("held/text")), 0o644);
    // It is not deleted with something in it.
    block_on(files.delete_empty(&at("held"))).unwrap_err();
    assert!(at("held/text").is_file());
    block_on(files.rename(&at("held/text"), &at("text"))).unwrap();
    assert_eq!(mode_of(&at("text")), 0o644);

    symlink(at("open"), at("link")).unwrap();
    symlink(at("nowhere"), at("broken")).unwrap();
    for name in ["held", "open", "link", "broken"] {
        let made = block_on(files.create_private(&at(name)));
        assert_eq!(kind_of(made), io::ErrorKind::AlreadyExists, "{name}");
    }
    assert!(!at("nowhere").exists());
    block_on(files.delete_empty(&at("held"))).unwrap();
    assert!(!at("held").exists());
}

#[test]
fn a_private_folder_that_cannot_be_closed_is_not_left() {
    let sftp = "Subsystem sftp internal-sftp -P setstat\n";
    let Some(server) = Server::start_with("not-private", sftp) else {
        return;
    };
    let (_connection, files) = files_of(&server);
    let open = server.folder.join("open");
    let made = block_on(files.create_private(&open));
    assert_eq!(kind_of(made), io::ErrorKind::Unsupported);
    assert!(!open.exists());
    // What is not there has no real path, though the server says one.
    let missing = block_on(files.real_path(&open));
    assert_eq!(kind_of(missing), io::ErrorKind::NotFound);
}

#[test]
fn files_and_folders_are_created_renamed_and_deleted_without_replacing_what_is_there() {
    for plain in [false, true] {
        let Some((server, root)) = server_of("change", plain) else {
            return;
        };
        let at = |name: &str| root.join(name);
        let (_connection, files) = files_of(&server);
        let taken = io::ErrorKind::AlreadyExists;

        block_on(files.create(&at("a.txt"), false)).unwrap();
        block_on(files.create(&at("dir"), true)).unwrap();
        assert!(at("a.txt").is_file() && at("dir").is_dir());
        // Not over what is there, of either kind, and not in a folder that is not.
        fs::write(at("a.txt"), "kept").unwrap();
        assert_eq!(kind_of(block_on(files.create(&at("a.txt"), false))), taken);
        assert_eq!(kind_of(block_on(files.create(&at("a.txt"), true))), taken);
        assert_eq!(kind_of(block_on(files.create(&at("dir"), false))), taken);
        assert_eq!(kind_of(block_on(files.create(&at("dir"), true))), taken);
        assert_eq!(
            kind_of(block_on(files.create(&at("none/b.txt"), false))),
            io::ErrorKind::NotFound
        );

        // A rename never replaces: a file, a folder, or a link to the file itself.
        block_on(files.create(&at("b.txt"), false)).unwrap();
        symlink("b.txt", at("link")).unwrap();
        for to in ["a.txt", "dir", "link"] {
            assert_eq!(
                kind_of(block_on(files.rename(&at("b.txt"), &at(to)))),
                taken
            );
        }
        assert_eq!(
            kind_of(block_on(files.rename(&at("link"), &at("b.txt")))),
            taken
        );
        assert_eq!(fs::read_to_string(at("a.txt")).unwrap(), "kept");
        assert!(at("b.txt").is_file() && fs::symlink_metadata(at("link")).unwrap().is_symlink());
        // A change of case only, where the folder ignores case: the same file, which the
        // rename of the protocol alone cannot tell from another.
        if at("B.TXT").exists() {
            let renamed = block_on(files.rename(&at("b.txt"), &at("B.txt")));
            match plain {
                true => assert_eq!(kind_of(renamed), taken),
                false => assert!(renamed.is_ok() && on_disk(&root).contains(&"B.txt".to_owned())),
            }
        }
        block_on(files.rename(&at("b.txt"), &at("dir/c.txt"))).unwrap();
        block_on(files.rename(&at("dir"), &at("moved"))).unwrap();
        assert!(at("moved/c.txt").is_file() && !at("b.txt").exists() && !at("dir").exists());
        assert!(block_on(files.rename(&at("gone"), &at("d.txt"))).is_err());

        // For good, as there is no Trash: a file; a link, and not what it leads to; a
        // folder with all that is in it, and not what a link in it leads to.
        let trash = block_on(files.delete(&at("a.txt"), Delete::ToTrash));
        assert_eq!(kind_of(trash), io::ErrorKind::Unsupported);
        block_on(files.delete(&at("a.txt"), Delete::ForGood)).unwrap();
        fs::create_dir_all(at("outside")).unwrap();
        fs::write(at("outside/stays"), "").unwrap();
        symlink(at("outside"), at("to-outside")).unwrap();
        block_on(files.delete(&at("to-outside"), Delete::ForGood)).unwrap();
        fs::create_dir_all(at("moved/deep/deeper")).unwrap();
        fs::create_dir_all(at("moved/empty")).unwrap();
        fs::write(at("moved/deep/deeper/file"), "").unwrap();
        fs::write(at("moved/deep/.hidden"), "").unwrap();
        symlink(at("outside"), at("moved/deep/to-outside")).unwrap();
        block_on(files.delete(&at("moved"), Delete::ForGood)).unwrap();
        assert_eq!(on_disk(&root), ["link", "outside"]);
        assert!(at("outside/stays").is_file());
        let gone = block_on(files.delete(&at("moved"), Delete::ForGood));
        assert_eq!(kind_of(gone), io::ErrorKind::NotFound);
    }
}

#[test]
fn a_server_with_sftp_only_or_without_extensions_serves_the_files_and_one_without_sftp_says_so() {
    // No commands: whatever is asked for, the server runs SFTP.
    let only = "Subsystem sftp internal-sftp\nForceCommand internal-sftp\n";
    for (name, configuration) in [("sftp-only", only), ("sftp-plain", PLAIN)] {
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
