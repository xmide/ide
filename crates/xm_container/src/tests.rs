//! Against a real container, where there is one to be had: the command, what it talks
//! to, and the image, which is never fetched. Without them the tests pass having tried
//! nothing.

use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};

use futures::executor::block_on;
use xm_project::{Delete, Files, OpenError};

use super::*;

const IMAGE: &str = "alpine:3";

/// A container of the tests, removed with them.
pub(crate) struct Running(pub(crate) String);

impl Running {
    pub(crate) fn start(name: &str) -> Option<Self> {
        let name = format!("xmide-test-{name}-{}", std::process::id());
        let mut run = Command::new("docker");
        run.args(["run", "-d", "--rm", "--pull=never", "--name", &name, IMAGE]);
        run.args(["sleep", "600"]).stderr(Stdio::null());
        let started = run.output().is_ok_and(|run| run.status.success());
        if !started {
            eprintln!("no container to test with: docker, or the image {IMAGE}, is not here");
        }
        started.then_some(Self(name))
    }

    /// What a command prints in it.
    pub(crate) fn run(&self, command: &[&str]) -> String {
        let mut exec = Command::new("docker");
        let output = exec
            .arg("exec")
            .arg(&self.0)
            .args(command)
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut remove = Command::new("docker");
        remove.args(["rm", "-f", &self.0]).stdout(Stdio::null());
        let _ = remove.stderr(Stdio::null()).status();
    }
}

#[test]
fn the_containers_that_run_are_listed_and_asked_what_they_lack() {
    let Some(running) = Running::start("list") else {
        return;
    };
    let docker = Docker::default();
    let containers = docker.containers().unwrap();
    let ours = containers.iter().find(|it| it.name == running.0).unwrap();
    assert_eq!(ours.image, IMAGE);

    // By its id as by its name.
    assert_eq!(docker.missing(&ours.id, NEEDED), Ok(Vec::new()));
    let lacks = docker.missing(&running.0, &["cat", "xmide-no-such", "also not"]);
    assert_eq!(lacks.unwrap(), ["xmide-no-such", "also not"]);
    assert!(docker.files(&running.0).is_ok());
    assert!(docker.missing("xmide-no-such-container", NEEDED).is_err());

    let none = Docker {
        program: "xmide-no-such-docker".into(),
    };
    let error = none.containers().unwrap_err();
    assert!(error.starts_with("xmide-no-such-docker could not be run"));
}

#[test]
fn the_files_of_a_container_are_listed_read_and_written() {
    let Some(running) = Running::start("files") else {
        return;
    };
    let files = Docker::default().files(&running.0).unwrap();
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
