//! The IDE quits while programs are being ended. In a process of its own: it quits once.
#![cfg(unix)]

use std::io;
use std::path::Path;
use std::process::Command;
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
fn nothing_is_left_here_of_what_was_being_ended_and_all_have_one_time() {
    let folder = std::env::temp_dir().join(format!("xm-quit-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    // What asks for the end of the program is never answered. Each says who it is.
    let never = |name: String| {
        let said = folder.join(&name);
        let mut ask = Command::new("sh");
        let script = "echo $$ > \"$0.new\"; mv \"$0.new\" \"$0\"; exec sleep 100";
        ask.args(["-c", script]).arg(said);
        ask
    };
    let mut programs = Vec::new();
    for number in 0..3 {
        let mut command = Command::new("sleep");
        command.arg("100");
        let ask = never(format!("asked-{number}"));
        let ask = std::sync::Mutex::new(Some(ask));
        let there = move |_: End| {
            let ask = ask.lock().unwrap().take().expect("asked once");
            let asked = run_whole(ask, None, &Patience::Time(LONG));
            asked
                .map(drop)
                .map_err(|error: io::Error| error.to_string())
        };
        let started = Program::start_command(command, "sleep", Some(Box::new(there)));
        programs.push(started.expect("it starts"));
    }
    // One of this machine that was told to stop, and does not.
    let args = ["-c".into(), "trap '' TERM INT; sleep 100".into()];
    let stays = Program::start("sh", &args, &[], Path::new("/"));
    programs.push(stays.expect("it starts"));
    let started = Instant::now();
    let mut ids: Vec<_> = programs.iter().map(|it| it.0.id().to_string()).collect();
    for (program, _) in &programs[..3] {
        program.kill();
    }
    programs[3].0.kill_later();
    for number in 0..3 {
        let said = folder.join(format!("asked-{number}"));
        while !said.exists() && started.elapsed() < LONG {
            std::thread::sleep(Duration::from_millis(5));
        }
        ids.push(std::fs::read_to_string(said).unwrap().trim().to_owned());
    }
    assert!(ids.iter().all(|id| runs(id)));

    let before = Instant::now();
    assert!(!finish_ending(Duration::from_millis(100)), "they are left");
    assert!(before.elapsed() >= Duration::from_millis(100));
    let left: Vec<_> = ids.iter().filter(|id| runs(id)).collect();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(left.is_empty(), "{left:?}");
    // Nor is any that is asked for now waited for.
    let late = run_whole(never("late".into()), None, &Patience::Time(LONG));
    assert_eq!(late.unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert!(started.elapsed() < LONG);
}
