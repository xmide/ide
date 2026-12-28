//! The IDE quits, and what is being ended ends in time. In a process of its own: it quits once.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use xm_process::{End, Patience, Program, finish_ending, run_whole};

/// More than any of this takes.
const LONG: Duration = Duration::from_secs(60);

/// Whether a process runs. One that ended and was not waited for yet does not.
fn runs(id: &str) -> bool {
    let asked = Command::new("ps").args(["-o", "stat=", "-p", id]).output();
    let state = asked.unwrap().stdout;
    !state.is_empty() && !state.starts_with(b"Z")
}

#[test]
fn what_is_being_ended_is_waited_for_and_no_longer() {
    let (ended, all_ended) = channel();
    for _ in 0..3 {
        let mut command = Command::new("sleep");
        command.arg("100");
        let ended = ended.clone();
        let there = move |_: End| {
            std::thread::sleep(Duration::from_millis(50));
            ended.send(()).map_err(|error| error.to_string())
        };
        let started = Program::start_command(command, "sleep", Some(Box::new(there)));
        // Dropped at once: who ends it does not need it.
        started.expect("it starts").0.kill();
    }
    // And one of this machine, which does as it was told a moment later.
    let args = ["-c".into(), "sleep 0.3".into()];
    let last = Program::start("sh", &args, &[], Path::new("/"));
    let (last, _pipes) = last.expect("it starts");
    last.kill_later();
    let (id, waited) = (last.id().to_string(), last.clone());
    std::thread::spawn(move || waited.wait_for_code());
    // Nobody waits for what this one says, and it is not left either.
    let said = std::env::temp_dir().join(format!("xm-quit-brief-{}", std::process::id()));
    let mut brief = Command::new("sh");
    let script = "echo $$ > \"$0.new\"; mv \"$0.new\" \"$0\"; exec sleep 100";
    brief.args(["-c", script]).arg(&said);
    std::thread::spawn(move || run_whole(brief, None, &Patience::Time(LONG)));
    let started = Instant::now();
    while !said.exists() && started.elapsed() < LONG {
        std::thread::sleep(Duration::from_millis(5));
    }
    let brief = std::fs::read_to_string(&said).unwrap();
    std::fs::remove_file(&said).unwrap();
    let brief = rustix::process::Pid::from_raw(brief.trim().parse().unwrap()).unwrap();
    assert!(finish_ending(LONG));
    // At once: a moment later it would have ended in any case.
    let is_there = rustix::process::test_kill_process(brief).is_ok();
    assert!(!is_there, "it was left to end by itself");
    assert!(!runs(&id), "it was not waited for");
    assert_eq!(all_ended.try_iter().count(), 3);
    assert!(started.elapsed() < LONG / 2);
}
