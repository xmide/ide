//! A coding agent for the tests of `xm_agents`: it does the least an agent must, what its
//! arguments tell it to do wrong, and what the lines of a prompt say (see `script.rs`).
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
//! - `--wait=<file>`: prints a line on its standard error, and answers the greeting once this
//!   file is there. It ends if that takes a minute.
//! - `--early`: says something of a new session before it answers that it is made.
//! - `--tools`: says that it takes tools over this connection, and as Claude's adapter asks each
//!   server of a new session for its tools before it answers that the session is made.
//! - `--eager`: with `--tools`, also uses the tool that has the name of the server before that.
//! - `--signed-out`: answers `session/new` with the error of one who has to sign in.
//! - `--same-id`: gives each session the same id.
//! - `--no-close`: does not know `session/close`.
//! - `--stay`: goes on when its input is closed. Without this it exits with code 0.
//! - `--child=<address>`: starts a process that connects to this address and stays until that is
//!   closed.
//! - `--keep-output`: that process holds the output of the agent open.
//! - `--hold=<address>`: is that process.
//!
//! Beside those of the protocol, it answers these requests of its own:
//! - `_echo`: with its parameters.
//! - `_start`: with the folder it runs in, its variable `FAKE` and how it was greeted.
//! - `_wait`: only when it is cancelled, with the error for that.
//! - `_ask`: sends the client the request `method` with `params` of the parameters, as `id` if
//!   that is there, and with `cancel` cancels it at once. The whole answer to it is given back
//!   in a notification `_answer`.
//! - `_tell`: sends the client the notification `method` with `params` of the parameters.
//! - `_sessions`: with what each session that is open was asked for with.
//! - `_outcomes`: with all that the client answered to what scripts asked, in order.
//!
//! Any other it answers as a method that is not known.

mod script;

use std::io::{self, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{self, Command, Stdio};
use std::time::{Duration, Instant};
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
    sessions: script::Sessions,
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
            None if self.sessions.answered(&message) => {}
            None => notify("_answer", message),
            Some("initialize") => self.greet(id, params.clone()),
            Some("$/cancel_request") => {
                let cancelled = &params["requestId"];
                if let Some(at) = self.waiting.iter().position(|id| id == cancelled) {
                    self.waiting.remove(at);
                    refuse(cancelled, -32800, "Request cancelled");
                }
            }
            Some("session/new") => {
                let params = params.clone();
                let takes_tools = self.told("--tools");
                let servers = params["mcpServers"].as_array().into_iter().flatten();
                for server in servers.filter(|_| takes_tools) {
                    let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
                        "io.modelcontextprotocol/clientCapabilities": {}});
                    let asked = json!({"serverId": server["serverId"], "requestId": "first",
                        "method": "tools/list", "params": {"_meta": meta}});
                    self.ask(&"mcp/message".into(), &asked);
                    if self.told("--eager") {
                        let used = json!({"serverId": server["serverId"], "requestId": "eager",
                            "method": "tools/call",
                            "params": {"name": server["name"], "_meta": meta}});
                        self.ask(&"mcp/message".into(), &used);
                    }
                }
                if self.told("--signed-out") {
                    return refuse(id, -32000, "Authentication required");
                }
                let (early, same_id) = (self.told("--early"), self.told("--same-id"));
                self.sessions.create(id, params, early, same_id);
            }
            Some("session/prompt") => self.sessions.prompt(id, params),
            Some("session/cancel") => self.sessions.cancel(params),
            Some("session/close") if !self.told("--no-close") => self.sessions.close(id, params),
            Some("_sessions") => respond(id, self.sessions.open()),
            Some("_outcomes") => respond(id, self.sessions.outcomes()),
            Some("_echo") => respond(id, params.clone()),
            Some("_start") => {
                let folder = env::current_dir().expect("it runs in a folder");
                let started = json!({"folder": folder, "variable": env::var("FAKE").ok(),
                    "greeting": self.greeting});
                respond(id, started);
            }
            Some("_tell") => {
                let method = params["method"].as_str().expect("a method");
                notify(method, params["params"].clone());
                respond(id, Value::Null);
            }
            Some("_wait") => self.waiting.push(id.clone()),
            Some("_ask") => {
                let method = &params["method"];
                let asked = match params["id"].as_str() {
                    Some(id) => {
                        send(&json!({"jsonrpc": "2.0", "id": id, "method": method,
                            "params": params["params"]}));
                        id.to_owned()
                    }
                    None => self.ask(method, &params["params"]),
                };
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
        if let Some(file) = self.value("--wait=") {
            eprintln!("the fake agent waits");
            let started = Instant::now();
            while !Path::new(file).exists() {
                if started.elapsed() > Duration::from_secs(60) {
                    process::exit(4);
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
        while self.told("--noise") {
            print(b"y");
        }
        if self.told("--long-line") {
            return print(&vec![b'x'; MAX_LINE_SIZE + 1]);
        }
        let mut can = json!({"list": {}, "close": {}});
        if self.told("--no-close") {
            can["close"] = Value::Null;
        }
        let mcp = json!({"http": true, "acp": self.told("--tools")});
        let version = self.value("--version=").unwrap_or("1");
        let answer = json!({
            "protocolVersion": version.parse::<u64>().expect("a number"),
            "agentCapabilities": {"loadSession": true, "mcpCapabilities": mcp,
                "sessionCapabilities": can},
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
        sessions: script::Sessions::default(),
    };
    if let Some(address) = agent.value("--hold=") {
        let mut held = TcpStream::connect(address).expect("the test listens");
        let _ = held.read(&mut [0]);
        return;
    }
    if let Some(address) = agent.value("--child=") {
        // With pipes of its own, as an agent runs its commands: it does not hold ours open.
        let mut child = Command::new(env::current_exe().expect("it has a path"));
        child.arg(format!("--hold={address}")).stdin(Stdio::null());
        child.stderr(Stdio::null());
        if !agent.told("--keep-output") {
            child.stdout(Stdio::null());
        }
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
