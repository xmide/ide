//! The IDE quits while a program in a terminal has a moment to end. In a process of its own: it quits
//! once.
#![cfg(unix)]

use std::sync::mpsc::channel;
use std::time::Duration;

use xm_terminal::{Palette, Size, Terminal, TerminalEvent, TerminalOptions};

/// More than any of this takes.
const LONG: Duration = Duration::from_secs(60);

#[test]
fn it_is_waited_for() {
    let file = std::env::temp_dir().join(format!("xm-terminal-quit-{}", std::process::id()));
    let script = format!(
        "trap 'sleep 0.3; echo all > {}; exit' HUP; printf '\\a'; while :; do sleep 0.1; done",
        file.display()
    );
    let (sender, events) = channel();
    let options = TerminalOptions {
        program: "/bin/sh".into(),
        arguments: vec!["-c".into(), script],
        folder: std::env::temp_dir(),
        environment: Vec::new(),
        size: Size {
            columns: 40,
            lines: 5,
            cell_width: 8,
            cell_height: 16,
        },
        palette: Palette {
            foreground: (0, 0, 0),
            background: (0, 0, 0),
            cursor: (0, 0, 0),
            indexed: [(0, 0, 0); 256],
        },
        scrollback: 100,
        by_force: true,
    };
    let terminal = Terminal::start(options, move |event| _ = sender.send(event)).unwrap();
    while events.recv_timeout(LONG).unwrap() != TerminalEvent::Bell {}
    terminal.hang_up(|_| {});
    assert!(xm_process::finish_ending(LONG));
    let said = std::fs::read_to_string(&file);
    let _ = std::fs::remove_file(&file);
    assert_eq!(said.unwrap(), "all\n");
}
