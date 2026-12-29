//! With a command of the tests in place of docker: a script that runs here what it is told to run
//! in a container, or never answers. The real one is asked for nothing.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use futures::executor::block_on;
use xm_process::{Programs, token};
use xm_project::Files;

use crate::asked::Times;
use crate::{ContainerFiles, ContainerPrograms, Docker, terminal_command};

/// More than any of these takes, and less than what never answers does.
const LONG: Duration = Duration::from_secs(60);
/// Enough for the script to have begun, as a rule.
const SHORT: Duration = Duration::from_millis(200);

/// Never answers, and has started another that does not either. Who they are is in `silent`.
const SILENT: &str = "silent() { sleep 100 & echo $$ $! >> \"$here/silent\"; wait; }";

struct Fake {
    folder: PathBuf,
    docker: Docker,
}

impl Fake {
    /// `answers` is what the command does with its arguments, for `sh`.
    fn new(answers: &str, times: Times) -> Self {
        let folder = std::env::temp_dir().join(format!("xmide-fake-docker-{}", token()));
        fs::create_dir(&folder).unwrap();
        let program = folder.join("docker");
        let script = format!("#!/bin/sh\nhere=${{0%/*}}\n{SILENT}\n{answers}\n");
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        let mut docker = Docker::new(&program);
        docker.times = times;
        Self { folder, docker }
    }

    /// The group of a terminal, with a `-` before it.
    fn terminal(&self) -> String {
        let ids = fs::read_to_string(self.folder.join("silent")).unwrap();
        ids.lines().next().unwrap().to_owned()
    }

    /// Whether all that never answered are gone.
    fn left_nothing(&self) -> bool {
        let silent = fs::read_to_string(self.folder.join("silent")).unwrap_or_default();
        let is_there = |id: &str| {
            let asked = Command::new("kill").args(["-0", "--", id]).output();
            asked.unwrap().status.success()
        };
        let started = Instant::now();
        // Ended, it is there until the system has taken note.
        while silent.split_whitespace().any(is_there) {
            if started.elapsed() > LONG / 4 {
                return false;
            }
            std::thread::sleep(SHORT);
        }
        true
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn times(start: Duration, answer: Duration, silence: Duration) -> Times {
    Times {
        start,
        answer,
        silence,
        hang_up: answer,
    }
}

/// Runs here what is for a container, with nothing to read if it is not told `-i`.
const RUNS: &str =
    "shift; if [ \"$1\" = -i ]; then shift; else exec </dev/null; fi; shift; exec \"$@\"";

#[test]
fn a_docker_that_does_not_answer_is_not_waited_for() {
    let started = Instant::now();
    // The time of each question is its own: another would be too long.
    let short_start = Fake::new("silent", times(SHORT, LONG, LONG));
    let why = "docker does not answer".to_owned();
    assert_eq!(short_start.docker.containers(), Err(why.clone()));
    assert_eq!(short_start.docker.missing("it", &["cat"]), Err(why.clone()));
    assert!(short_start.left_nothing());

    let others = Fake::new("silent", times(LONG, SHORT, SHORT));
    assert!(!others.docker.is_running("it"));
    let files = ContainerFiles::new(others.docker.clone(), "it");
    let told = |error: std::io::Error| assert_eq!(error.to_string(), why);
    told(block_on(files.list("/".as_ref())).unwrap_err());
    // More than a pipe holds: it is not taken either.
    let bytes = vec![0; 1_000_000];
    told(block_on(files.write("/no/such".as_ref(), bytes)).unwrap_err());
    assert!(others.left_nothing());
    assert!(started.elapsed() < LONG);
}

#[test]
fn a_docker_that_works_without_a_word_is_waited_for() {
    // It ends when it was asked three times whether the container is there.
    let answers = r#"case $1 in
  inspect) echo asked >> "$here/asked"; echo true;;
  exec) i=0; until [ "$(wc -l < "$here/asked")" -ge 3 ] || [ $i -gt 3000 ]; do
    sleep 0.01; i=$((i + 1)); done 2>/dev/null; echo done;;
esac"#;
    let fake = Fake::new(answers, times(SHORT, LONG, SHORT));
    let said = fake.docker.exec("it", "", &[], None).unwrap();
    assert_eq!(said.stdout, b"done\n");
    let asked = fs::read_to_string(fake.folder.join("asked")).unwrap();
    assert!(asked.lines().count() >= 3, "{asked}");
}

#[test]
fn a_file_is_written_and_read_whole() {
    let fake = Fake::new(RUNS, times(LONG, LONG, LONG));
    let files = ContainerFiles::new(fake.docker.clone(), "it");
    let (path, bytes) = (fake.folder.join("file"), b"all of it\n".repeat(100_000));
    block_on(files.write(&path, bytes.clone())).unwrap();
    assert!(block_on(files.read(&path, 2_000_000)).unwrap() == bytes);
    // An empty one too: its input ends.
    block_on(files.write(&path, Vec::new())).unwrap();
    assert_eq!(block_on(files.read(&path, 10)).unwrap(), b"");
}

#[test]
fn a_file_that_cannot_be_read_is_told_from_one_that_did_not_come() {
    let fake = Fake::new(RUNS, times(LONG, LONG, LONG));
    let files: &dyn Files = &ContainerFiles::new(fake.docker.clone(), "it");
    let path = fake.folder.join("file");
    assert_eq!(block_on(files.read_small(&path)).unwrap(), None);
    fs::write(&path, "").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    for (path, why) in [
        (&path, "you have no permission to read it"),
        (&fake.folder, "it is not a file"),
    ] {
        let told = block_on(files.read_small(path)).unwrap_err();
        assert!(
            !told.did_not_come() && told.to_string().contains(why),
            "{told}"
        );
    }
    let gone = Fake::new("exit 1", times(LONG, LONG, LONG));
    let files: &dyn Files = &ContainerFiles::new(gone.docker.clone(), "it");
    assert!(
        block_on(files.read_small(&path))
            .unwrap_err()
            .did_not_come()
    );
}

/// Docker is ended while a file is written: what runs in the container goes on, and reads no more.
#[test]
fn a_file_that_does_not_come_whole_leaves_the_old_one() {
    // It passes on some of what it is given, and is silent then.
    let answers = r#"case $1 in
  inspect) i=0; until [ -e "$here/sent" ] || [ $i -gt 3000 ]; do sleep 0.01; i=$((i + 1)); done; exit 1;;
esac
shift 3
export here TMPDIR="$here"
exec perl -e 'use POSIX; pipe($in, $out);
  if (!fork) { setsid; close $out; open STDIN, "<&", $in; open STDOUT, ">", "/dev/null";
    system @ARGV; open $it, ">", "$ENV{here}/ended"; exit }
  close $in; read STDIN, $some, 300000; syswrite $out, $some; open $it, ">", "$ENV{here}/sent";
  sleep 100' "$@""#;
    let fake = Fake::new(answers, times(LONG, LONG, SHORT));
    let files = ContainerFiles::new(fake.docker.clone(), "it");
    let path = fake.folder.join("file");
    fs::write(&path, "old").unwrap();
    let error = block_on(files.write(&path, vec![b'x'; 2_000_000])).unwrap_err();
    assert_eq!(error.to_string(), "docker does not answer");
    let started = Instant::now();
    while !fake.folder.join("ended").exists() {
        assert!(started.elapsed() < LONG, "it goes on");
        std::thread::sleep(SHORT / 10);
    }
    assert_eq!(fs::read(&path).unwrap(), b"old");
    let left = fs::read_dir(&fake.folder)
        .unwrap()
        .map(|it| it.unwrap().file_name());
    let left: Vec<_> = left
        .filter(|it| it.to_string_lossy().starts_with("xmide-"))
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // Where there is no place for all of it first, it is written at once.
    let fake = Fake::new(
        &format!("export TMPDIR=/no/such\n{RUNS}"),
        times(LONG, LONG, LONG),
    );
    let files = ContainerFiles::new(fake.docker.clone(), "it");
    let path = fake.folder.join("file");
    block_on(files.write(&path, b"new".to_vec())).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
}

#[test]
fn a_program_is_stopped_here_when_docker_does_not_answer() {
    // The program is given its input (`-i`), what stops it is not.
    let answers = format!("[ \"$2\" = -i ] || silent\n{RUNS}");
    let fake = Fake::new(&answers, times(LONG, SHORT, LONG));
    let programs = ContainerPrograms::new(&fake.docker, "it");
    let sleep = programs.start("sleep", &["100".into()], &[], &fake.folder);
    let (program, _pipes) = sleep.unwrap();
    let started = Instant::now();
    program.interrupt();
    program.kill();
    let exit = program.wait_for_exit();
    assert!(started.elapsed() < LONG);
    let why = "It may still be running in the container, which could not be asked to stop it.";
    assert_eq!(exit.error.as_deref(), Some(why));
    assert!(fake.left_nothing());
}

/// The terminal of a container, closed as xmide does once the fake docker has written `ready`.
/// The process given is there in the place of xmide, still.
fn a_closed_terminal(answers: &str, hang_up: Duration) -> (Fake, Child) {
    // The group of the terminal is in `silent` too, for whatever is in it.
    let answers = format!("echo \"-$PPID\" >> \"$here/silent\"\n{answers}");
    let mut times = times(LONG, LONG, LONG);
    times.hang_up = hang_up;
    let fake = Fake::new(&answers, times);
    let command = terminal_command(&fake.docker, "it", &fake.folder, Some("/bin/sh"));
    let (program, arguments) = command.unwrap();
    // It gives the command a terminal.
    let mut script = Command::new("script");
    script.args(["-q", "/dev/null", &program]).args(arguments);
    script.stdin(Stdio::piped()).stdout(Stdio::null());
    let script = script.stderr(Stdio::null()).spawn().unwrap();
    let started = Instant::now();
    while !fake.folder.join("ready").exists() {
        assert!(started.elapsed() < LONG, "the terminal does not start");
        std::thread::sleep(SHORT / 10);
    }
    hang_up_on(fake.terminal().trim_start_matches('-'));
    (fake, script)
}

/// `id` is a process, or a group with a `-` before it.
fn hang_up_on(id: &str) {
    let _ = Command::new("kill").args(["-HUP", "--", id]).status();
    std::thread::sleep(SHORT / 4);
}

/// Closes a terminal as [`a_closed_terminal`] does, and then xmide is gone. Whether all that
/// was started for it goes with it.
fn a_closed_terminal_leaves_nothing(answers: &str, hang_up: Duration) -> bool {
    let (fake, mut script) = a_closed_terminal(answers, hang_up);
    // The system hangs up on all of it then: Linux does at once.
    hang_up_on(&fake.terminal());
    script.kill().unwrap();
    script.wait().unwrap();
    fake.left_nothing()
}

/// What a terminal is there, for the fake docker: a shell that says that it runs.
const SHELL: &str = "shift 3; echo > \"$here/ready\"; export TMPDIR=\"$here\"; exec \"$@\"";

#[test]
fn a_terminal_of_a_docker_that_does_not_answer_ends_with_the_terminal_here() {
    // Neither what is told to end, nor what tells the shell there, ever does.
    let deaf = "trap '' HUP TERM; echo > \"$here/ready\"; silent";
    assert!(a_closed_terminal_leaves_nothing(deaf, SHORT));
    // It answered until the terminal was closed.
    let since = format!("[ \"$2\" = -it ] || silent\n{SHELL}");
    assert!(a_closed_terminal_leaves_nothing(&since, SHORT));
    // The shell there ended by itself, and docker does not take note of it.
    let ended = "[ \"$2\" = -it ] || { echo > \"$here/ready\"; silent; }";
    assert!(a_closed_terminal_leaves_nothing(ended, SHORT));
}

#[test]
fn a_terminal_that_was_hung_up_on_is_not_waited_for() {
    let answers = format!("[ \"$2\" = -it ] || {{ shift 2; exec \"$@\"; }}\n{SHELL}");
    assert!(a_closed_terminal_leaves_nothing(&answers, LONG));
    // Nor is a command that does not end by itself then: it is told to.
    let stays = "[ \"$2\" = -it ] || exit; trap '' HUP; echo > \"$here/ready\"; exec sleep 100";
    assert!(a_closed_terminal_leaves_nothing(stays, LONG));
}

#[test]
fn a_slow_docker_is_waited_for_after_a_terminal_was_closed_while_xmide_is_there() {
    // It takes longer to tell the shell there than anything is left once xmide is gone.
    let tells = "sleep 1; shift 2; \"$@\"; echo > \"$here/told\"; exit";
    let slow = format!("export TMPDIR=\"$here\"; [ \"$2\" = -it ] || {{ {tells}; }}");
    let (fake, mut script) = a_closed_terminal(&format!("{slow}\n{SHELL}"), SHORT);
    assert!(fake.left_nothing());
    let told = fake.folder.join("told").exists();
    let _ = script.kill();
    script.wait().unwrap();
    assert!(told);
}
