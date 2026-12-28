//! Against a real container, where there is one to be had: the command, what it talks
//! to, and the image, which is never fetched. Without them the tests pass having tried
//! nothing.

use std::io::ErrorKind;
use std::path::Path;

use futures::executor::block_on;
use xm_project::{Delete, Files, OpenError};

use super::*;
use crate::test_container::{DEBIAN, IMAGE, Running};

#[test]
fn the_containers_that_run_are_listed_and_asked_what_they_lack() {
    the_containers_that_run_are_listed_and_asked_what_they_lack_on(IMAGE);
}

#[test]
fn the_containers_that_run_are_listed_and_asked_what_they_lack_with_other_tools() {
    the_containers_that_run_are_listed_and_asked_what_they_lack_on(DEBIAN);
}

fn the_containers_that_run_are_listed_and_asked_what_they_lack_on(image: &str) {
    let Some(running) = Running::start_on("list", image) else {
        return;
    };
    let docker = crate::test_container::command();
    let containers = docker.containers().unwrap();
    let ours = containers.iter().find(|it| it.name == running.0).unwrap();
    // As it was asked for, or with where it comes from before it.
    assert!(ours.image.ends_with(image), "{}", ours.image);

    // By its id as by its name.
    assert_eq!(docker.missing(&ours.id, NEEDED), Ok(Vec::new()));
    let lacks = docker.missing(&running.0, &["cat", "xmide-no-such", "also not"]);
    assert_eq!(lacks.unwrap(), ["xmide-no-such", "also not"]);
    assert!(docker.files(&running.0).is_ok());
    assert!(docker.missing("xmide-no-such-container", NEEDED).is_err());

    let none = Docker::new("xmide-no-such-docker");
    let error = none.containers().unwrap_err();
    assert!(error.starts_with("xmide-no-such-docker could not be run"));
}

#[test]
fn a_private_folder_is_closed_before_its_mode_is_changed() {
    // Whatever `mkdir` does with `-m`, it finds a mask that lets nobody else in.
    let script = format!(
        "mkdir() {{ umask; echo $*; }}\n{}",
        crate::files::CREATE_PRIVATE
    );
    let mut sh = std::process::Command::new("sh");
    let output = sh.args(["-c", &script, "sh", "/no/such"]).output().unwrap();
    let printed = String::from_utf8(output.stdout).unwrap();
    assert_eq!(printed.trim_start_matches('0'), "77\n-m 700 -- /no/such\n");
}

#[test]
fn a_private_folder_of_a_container_is_only_for_its_user() {
    a_private_folder_of_a_container_is_only_for_its_user_on(IMAGE);
}

#[test]
fn a_private_folder_of_a_container_is_only_for_its_user_with_other_tools() {
    a_private_folder_of_a_container_is_only_for_its_user_on(DEBIAN);
}

fn a_private_folder_of_a_container_is_only_for_its_user_on(image: &str) {
    let Some(running) = Running::start_on("private", image) else {
        return;
    };
    let files = crate::test_container::command().files(&running.0).unwrap();
    let held = files.holding_folder().join(xm_project::holding_name());
    let of = |path: &str| running.run(&["stat", "-c", "%a %u", path]);
    let there = held.to_str().unwrap();
    block_on(files.create_private(&held)).unwrap();
    assert_eq!(of(there), "700 0\n");

    // A file of somebody else keeps its owner and its permissions, there and back.
    let shell = |script: &str| running.run(&["sh", "-c", script]);
    shell("mkdir /work; echo text > /work/a; chmod 644 /work/a; chown 1000 /work/a");
    let (place, a) = (held.join("a"), Path::new("/work/a"));
    block_on(files.rename(a, &place)).unwrap();
    assert_eq!(of(&format!("{there}/a")), "644 1000\n");
    let read_by_another = |path: &str| {
        let mut cat = std::process::Command::new(crate::test_container::program());
        cat.args(["exec", "-u", "1000", &running.0, "cat", path]);
        String::from_utf8(cat.output().unwrap().stdout).unwrap()
    };
    assert_eq!(read_by_another(&format!("{there}/a")), "");
    // It is not deleted with something in it.
    block_on(files.delete_empty(&held)).unwrap_err();
    assert_eq!(of(&format!("{there}/a")), "644 1000\n");
    block_on(files.rename(&place, a)).unwrap();
    assert_eq!(of("/work/a"), "644 1000\n");
    assert_eq!(read_by_another("/work/a"), "text\n");
    block_on(files.delete_empty(&held)).unwrap();
    assert_eq!(shell("ls /tmp"), "");

    // Never one that is there: of another user, or a link.
    shell("cd /tmp; mkdir -m 777 theirs; chown 1000 theirs; ln -s theirs link; ln -s no broken");
    for name in ["theirs", "link", "broken"] {
        let made = block_on(files.create_private(&Path::new("/tmp").join(name)));
        assert_eq!(made.unwrap_err().kind(), ErrorKind::AlreadyExists, "{name}");
    }
    assert_eq!(of("/tmp/theirs"), "777 1000\n");
}

#[test]
fn the_files_of_a_container_are_listed_read_and_written() {
    the_files_of_a_container_are_listed_read_and_written_on(IMAGE);
}

#[test]
fn the_files_of_a_container_are_listed_read_and_written_with_other_tools() {
    the_files_of_a_container_are_listed_read_and_written_on(DEBIAN);
}

fn the_files_of_a_container_are_listed_read_and_written_on(image: &str) {
    let Some(running) = Running::start_on("files", image) else {
        return;
    };
    let files = crate::test_container::command().files(&running.0).unwrap();
    assert_eq!(files.holding_folder(), Path::new("/tmp"));
    let work = Path::new("/wo rk");
    let kind = |result: std::io::Result<()>| result.unwrap_err().kind();

    block_on(files.create(work, true)).unwrap();
    block_on(files.create(&work.join("src"), true)).unwrap();
    // A name with what a shell would read, and one that starts as an option does.
    let odd = work.join("it's $HOME; `x`\n.txt");
    block_on(files.write(&odd, b"odd".to_vec())).unwrap();
    block_on(files.create(&work.join("-n"), false)).unwrap();
    block_on(files.create(&work.join(".hidden"), false)).unwrap();
    assert_eq!(
        kind(block_on(files.create(&odd, false))),
        ErrorKind::AlreadyExists
    );
    assert!(block_on(files.create(&work.join("gone/file"), false)).is_err());
    running.run(&["ln", "-s", "src", "/wo rk/to-src"]);
    running.run(&["ln", "-s", "nowhere", "/wo rk/broken"]);

    let mut listed = block_on(files.list(work)).unwrap();
    listed.sort_by(|a, b| a.name.cmp(&b.name));
    let listed: Vec<_> = listed
        .iter()
        .map(|it| (&*it.name, it.is_directory))
        .collect();
    let all = [
        ("-n", false),
        (".hidden", false),
        ("broken", false),
        ("it's $HOME; `x`\n.txt", false),
        ("src", true),
        ("to-src", true),
    ];
    assert_eq!(listed, all);
    assert_eq!(block_on(files.list(&work.join("src"))).unwrap(), []);
    let missing = block_on(files.list(&work.join("gone"))).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound);
    assert!(block_on(files.list(&odd)).is_err());

    // Bytes as they are, and the size before they are brought.
    let bytes: Vec<u8> = (0..=255).chain([b'\r', b'\n', 0]).collect();
    let data = work.join("src/data");
    block_on(files.write(&data, bytes.clone())).unwrap();
    assert_eq!(block_on(files.read(&data, 1000)).unwrap(), bytes);
    assert_eq!(block_on(files.read(&odd, 3)).unwrap(), b"odd");
    let large = block_on(files.read(&data, 258)).unwrap_err();
    assert!(matches!(
        large,
        OpenError::TooLarge {
            size: 259,
            limit: 258
        }
    ));
    let gone = block_on(files.read(&work.join("gone"), 9)).unwrap_err();
    assert!(matches!(gone, OpenError::Io(error) if error.kind() == ErrorKind::NotFound));
    assert!(block_on(files.read(work, 9)).is_err());

    // Written in place: its permissions stay, and a link is written through.
    running.run(&["chmod", "750", "/wo rk/src/data"]);
    running.run(&["ln", "-s", "src/data", "/wo rk/link"]);
    block_on(files.write(&work.join("link"), b"new".to_vec())).unwrap();
    assert_eq!(running.run(&["cat", "/wo rk/src/data"]), "new");
    assert_eq!(
        running.run(&["stat", "-c", "%a", "/wo rk/src/data"]),
        "750\n"
    );
    let real = block_on(files.real_path(&work.join("to-src/../link"))).unwrap();
    assert_eq!(real, data);
    let nowhere = block_on(files.real_path(&work.join("broken"))).unwrap_err();
    assert_eq!(nowhere.kind(), ErrorKind::NotFound);

    let stamp = block_on(files.stamp(&data)).unwrap();
    assert_eq!(stamp.size(), 3);
    assert_eq!(block_on(files.stamp(&work.join("link"))), Some(stamp));
    assert_eq!(block_on(files.stamp(&work.join("gone"))), None);

    // Never onto something else.
    let moved = work.join("moved");
    assert_eq!(
        kind(block_on(files.rename(&data, &odd))),
        ErrorKind::AlreadyExists
    );
    assert_eq!(
        kind(block_on(files.rename(&moved, &data))),
        ErrorKind::NotFound
    );
    block_on(files.rename(&work.join("src"), &moved)).unwrap();
    assert_eq!(running.run(&["cat", "/wo rk/moved/data"]), "new");

    assert_eq!(
        kind(block_on(files.delete(&moved, Delete::ToTrash))),
        ErrorKind::Unsupported
    );
    block_on(files.delete(&moved, Delete::ForGood)).unwrap();
    block_on(files.delete(&work.join("-n"), Delete::ForGood)).unwrap();
    assert_eq!(
        kind(block_on(files.delete(&moved, Delete::ForGood))),
        ErrorKind::NotFound
    );
    assert_eq!(
        running.run(&["ls", "/wo rk"]),
        "broken\nit's $HOME; `x`\n.txt\nlink\nto-src\n"
    );
}
