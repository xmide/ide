//! The smallest xmide plugin: one command that greets the user, one view that does the same
//! for a name typed in it, and two commands that run a process and say what it printed.

use std::sync::Mutex;

use xm_plugin_api::guest::{
    self, LogLevel, MessageLevel, Plugin,
    process::{self, OutputStream, ProcessId, SpawnOptions},
    view::{Event, Node, NodeId, NodeKind, Patch, TextInput, Tree},
};

// Node ids of the view. They never change, so the IDE keeps the typed text across updates.
const ROOT: NodeId = 1;
const NAME: NodeId = 2;
const GREET: NodeId = 3;
const GREETING: NodeId = 4;

/// The name typed so far.
static TYPED: Mutex<String> = Mutex::new(String::new());

/// What the processes started so far have printed, both outputs together.
static PRINTED: Mutex<Vec<(ProcessId, Vec<u8>)>> = Mutex::new(Vec::new());

/// Starts a program found in `PATH`, with nothing else set.
fn spawn(program: &str, args: &[&str]) -> Result<ProcessId, String> {
    process::spawn(&SpawnOptions {
        program: program.into(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: None,
        env: Vec::new(),
    })
}

fn leaf(id: NodeId, kind: NodeKind) -> Node {
    Node {
        id,
        kind,
        children: Vec::new(),
    }
}

/// Looks for what a plugin without capabilities must not have.
fn probe_sandbox() -> Result<(), String> {
    if let Some((name, _)) = std::env::vars().next() {
        return Err(format!("sees the environment variable {name}"));
    }
    if std::env::args().next().is_some() {
        return Err("sees program arguments".into());
    }
    for folder in ["/", "."] {
        if std::fs::read_dir(folder).is_ok() {
            return Err(format!("can list the folder {folder}"));
        }
    }
    if std::net::TcpStream::connect("127.0.0.1:80").is_ok() {
        return Err("can open a network connection".into());
    }
    Ok(())
}

struct Hello;

impl Plugin for Hello {
    fn activate() {
        guest::log(LogLevel::Info, "hello plugin activated");
    }

    fn run_command(id: String) -> Result<(), String> {
        match id.as_str() {
            "say-hello" => {
                guest::show_message(MessageLevel::Info, "Hello from a plugin");
                Ok(())
            }
            // A process that prints and ends by itself.
            "run-echo" => spawn("echo", &["hello from a sidecar"]).map(|_| ()),
            // A process that is given input, and ends when the input does.
            "run-cat" => {
                let cat = spawn("cat", &[])?;
                process::write_stdin(cat, b"ping\n")?;
                process::close_stdin(cat);
                Ok(())
            }
            // For the host's tests: a process that does not end by itself.
            // It prints its process id first, so a test can see whether it is still there.
            "run-sleep" => spawn("sh", &["-c", "echo $$; exec sleep 600"]).map(|_| ()),
            // For the host's tests: what a plugin that fails looks like from outside.
            "crash" => panic!("the crash command always panics"),
            // For the host's tests: a plugin that never answers.
            "spin" => loop {
                std::hint::spin_loop();
            },
            // For the host's tests: a plugin that takes memory until it is refused.
            "hog-memory" => {
                let mut hoard = Vec::new();
                loop {
                    hoard.push(vec![1u8; 1024 * 1024]);
                }
            }
            // For the host's tests: an error if anything of the machine is visible.
            "probe-sandbox" => probe_sandbox(),
            _ => Err(format!("unknown command: {id}")),
        }
    }

    fn render_view(_view_id: String) -> Tree {
        let name = TextInput {
            value: TYPED.lock().unwrap().clone(),
            placeholder: Some("Your name".into()),
        };
        Tree {
            root: ROOT,
            nodes: vec![
                Node {
                    id: ROOT,
                    kind: NodeKind::Column,
                    children: vec![NAME, GREET, GREETING],
                },
                leaf(NAME, NodeKind::TextInput(name)),
                leaf(GREET, NodeKind::Button("Greet".into())),
                leaf(GREETING, NodeKind::Text(String::new())),
            ],
        }
    }

    fn handle_event(view_id: String, event: Event) {
        match event {
            Event::InputChanged(change) if change.node == NAME => {
                *TYPED.lock().unwrap() = change.value;
            }
            Event::Click(GREET) => {
                let greeting = format!("Hello, {}", TYPED.lock().unwrap());
                let patch = Patch::SetNode(leaf(GREETING, NodeKind::Text(greeting)));
                // Both views show the same tree; the one that was clicked is answered.
                guest::update_view(&view_id, &[patch]);
            }
            _ => {}
        }
    }

    fn handle_process_output(process: ProcessId, output: OutputStream, bytes: Vec<u8>) {
        let text = String::from_utf8_lossy(&bytes);
        let line = format!("process {process} printed {:?} on {output:?}", text.trim());
        guest::log(LogLevel::Debug, &line);
        let mut printed = PRINTED.lock().unwrap();
        match printed.iter_mut().find(|(id, _)| *id == process) {
            Some((_, so_far)) => so_far.extend(bytes),
            None => printed.push((process, bytes)),
        }
    }

    fn handle_process_exit(process: ProcessId, exit_code: Option<i32>) {
        let mut printed = PRINTED.lock().unwrap();
        let index = printed.iter().position(|(id, _)| *id == process);
        let bytes = index
            .map(|index| printed.remove(index).1)
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let message = format!(
            "The process printed {:?} and ended with {exit_code:?}",
            text.trim()
        );
        guest::show_message(MessageLevel::Info, &message);
    }
}

xm_plugin_api::export_plugin!(Hello);
