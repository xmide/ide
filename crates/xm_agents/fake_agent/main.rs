//! A coding agent for the tests of `xm_agents`: it does the least an agent must, and what its
//! arguments tell it to do wrong.
//!
//! - `--refuse`: answers `initialize` with an error.
//! - `--version=<n>`: answers that it speaks this version of the protocol.
//! - `--crash`: prints a line on its standard error and exits with code 3 once greeted.
//! - `--slow-crash`: once greeted closes its output, and does the same in a moment.
//! - `--save=<file>`: when its input is closed it closes its output, and writes this file in a
//!   moment, before it exits.
//! - `--stray`: prints lines that are no messages before it answers the greeting.
//! - `--noise`: prints such lines without end instead of answering it.
//! - `--long-line`: sends a line that is longer than one may be instead of answering it.
//! - `--stay`: goes on when its input is closed. Without this it exits with code 0.
//! - `--child=<address>`: starts a process that connects to this address and stays.
//! - `--hold=<address>`: is that process.
//!
//! It answers these requests, all of them its own (extensions of the protocol):
//! - `_echo`: with its parameters.
//! - `_start`: with the folder it runs in, its variable `FAKE` and how it was greeted.
//! - `_wait`: only when it is cancelled, with the error for that.
//! - `_ask`: sends the client the request `method` with `params` of the parameters, and with
//!   `cancel` cancels it at once. The whole answer to it is given back in a notification
//!   `_answer`.
//!
//! Any other it answers as a method that is not known.

use std::io::{self, BufReader, Write};
use std::net::TcpStream;
use std::process::{self, Command, Stdio};
use std::time::Duration;
use std::{env, thread};

use serde_json::{Value, json};
use xm_process::{MAX_LINE_SIZE, read_line, write_line};

struct Agent {
    arguments: Vec<String>,
    /// The parameters of `initialize`.
    greeting: Value,
    /// The number of the last request it sent.
    last_id: u64,
    /// The ids of the requests `_wait` that were not cancelled yet.
    waiting: Vec<Value>,
}

fn send(message: &Value) {
    print(message.to_string().as_bytes());
}

/// Writes a line on the standard output, a message or not.
fn print(line: &[u8]) {
    let mut stdout = io::stdout().lock();
    let written = write_line(&mut stdout, line).and_then(|()| stdout.flush());
    if written.is_err() {
        // Nobody reads any more.
        process::exit(1);
    }
}

fn respond(id: &Value, result: Value) {
    send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

fn refuse(id: &Value, code: i64, message: &str) {
    let error = json!({"code": code, "message": message});
    send(&json!({"jsonrpc": "2.0", "id": id, "error": error}));
}

fn notify(method: &str, params: Value) {
    send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
}

impl Agent {
    fn told(&self, argument: &str) -> bool {
        self.arguments.iter().any(|it| it == argument)
    }

    /// The value of the argument that starts with `name`, as `--version=`.
    fn value(&self, name: &str) -> Option<&str> {
        self.arguments.iter().find_map(|it| it.strip_prefix(name))
    }

    /// Sends the client a request, and returns its id.
    fn ask(&mut self, method: &Value, params: &Value) -> String {
        self.last_id += 1;
        let id = format!("ask-{}", self.last_id);
        send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    fn receive(&mut self, message: Value) {
        let (id, params) = (&message["id"], &message["params"]);
        match message["method"].as_str() {
            None => notify("_answer", message),
            Some("initialize") => self.greet(id, params.clone()),
            Some("$/cancel_request") => {
                let cancelled = &params["requestId"];
                if let Some(at) = self.waiting.iter().position(|id| id == cancelled) {
                    self.waiting.remove(at);
                    refuse(cancelled, -32800, "Request cancelled");
                }
            }
            Some("_echo") => respond(id, params.clone()),
            Some("_start") => {
                let folder = env::current_dir().expect("it runs in a folder");
                let started = json!({"folder": folder, "variable": env::var("FAKE").ok(),
                    "greeting": self.greeting});
                respond(id, started);
            }
            Some("_wait") => self.waiting.push(id.clone()),
            Some("_ask") => {
                let asked = self.ask(&params["method"], &params["params"]);
                if params["cancel"] == true {
                    notify("$/cancel_request", json!({"requestId": asked}));
                }
                respond(id, Value::Null);
            }
            Some(_) if id.is_null() => {}
            Some(_) => refuse(id, -32601, "Method not found"),
        }
    }

    fn greet(&mut self, id: &Value, params: Value) {
        self.greeting = params;
        if self.told("--refuse") {
            return refuse(id, -32603, "not today");
        }
        if self.told("--stray") {
            print(b"Fake agent is starting...");
            print(b"");
            print(br#"{"level":"info","text":"ready"}"#);
        }
        while self.told("--noise") {
            print(b"y");
        }
        if self.told("--long-line") {
            return print(&vec![b'x'; MAX_LINE_SIZE + 1]);
        }
        let version = self.value("--version=").unwrap_or("1");
        let answer = json!({
            "protocolVersion": version.parse::<u64>().expect("a number"),
            "agentCapabilities": {"loadSession": true, "sessionCapabilities": {"list": {}}},
            "agentInfo": {"name": "fake", "title": "Fake Agent", "version": "0.1"},
            "authMethods": [
                {"id": "browser", "name": "In the browser"},
                {"id": "shell", "type": "terminal", "name": "In a terminal", "args": ["login"]},
            ],
        });
        respond(id, answer);
        if self.told("--crash") {
            eprintln!("the fake agent crashes");
            process::exit(3);
        }
        if self.told("--slow-crash") {
            go_on_silent("echo 'the fake agent crashes' >&2; exit 3", "");
        }
    }
}

/// Goes on as a shell that closes its output and in a moment runs `script`, in which `$0` is
/// `argument`. It is the same process: a program cannot close its output without unsafe code.
#[cfg(unix)]
fn go_on_silent(script: &str, argument: &str) -> ! {
    use std::os::unix::process::CommandExt;
    let script = format!("exec >&-; sleep 0.2; {script}");
    let error = Command::new("sh").args(["-c", &script, argument]).exec();
    panic!("no shell: {error}");
}

#[cfg(not(unix))]
fn go_on_silent(_script: &str, _argument: &str) -> ! {
    panic!("not done on this system");
}

fn stay() -> ! {
    loop {
        thread::sleep(Duration::from_secs(60));
    }
}

fn main() {
    let mut agent = Agent {
        arguments: env::args().skip(1).collect(),
        greeting: Value::Null,
        last_id: 0,
        waiting: Vec::new(),
    };
    if let Some(address) = agent.value("--hold=") {
        let _held = TcpStream::connect(address).expect("the test listens");
        stay();
    }
    if let Some(address) = agent.value("--child=") {
        // With pipes of its own, as an agent runs its commands: it does not hold ours open.
        let mut child = Command::new(env::current_exe().expect("it has a path"));
        child.arg(format!("--hold={address}")).stdin(Stdio::null());
        child.stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = child.spawn().expect("it starts itself");
        thread::spawn(move || child.wait());
    }
    let mut stdin = BufReader::new(io::stdin().lock());
    while let Ok(Some(line)) = read_line(&mut stdin) {
        agent.receive(serde_json::from_slice(&line).expect("the client sends JSON"));
    }
    if let Some(file) = agent.value("--save=") {
        go_on_silent("echo saved > \"$0\"", file);
    }
    if agent.told("--stay") {
        stay();
    }
}
