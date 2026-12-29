//! A debug adapter for the tests of `xm_dap`: it does the least an adapter must, and what
//! its arguments tell it to do wrong.
//!
//! - `--refuse`: answers `initialize` with a failure.
//! - `--refuse-start`: answers `launch` or `attach` with a failure that has a text.
//! - `--crash`: prints a line on its standard error and exits with code 3 once greeted.
//! - `--garbage`: once started, prints something that is not a message, and stays.
//! - `--deaf`: answers neither `terminate` nor `disconnect`.
//! - `--terminate`: says it can end the program when asked to (`terminate`), and does.
//! - `--plain`: says it can do nothing: it does not wait for `configurationDone`.
//! - `--chatty`: once started, the adapter warns twice without ending the line (`output`
//!   events), the program prints `hello` in two pieces, the adapter sends a telemetry
//!   `output` event, and, once its question is answered, prints a line on its standard error.
//! - `--back`: the program can go back (`stepBack`, `reverseContinue`). It says so when it is
//!   to be started, in an event `capabilities`. Without this it answers both with a failure.
//! - `--no-hovers`: says that it does not answer `evaluate` for what the pointer is on.
//! - `--stop=<file>:<line>`: once started, the program it debugs stops there (`stopped`,
//!   in thread 1 of two, for a breakpoint), in `inner`, called from the first line of the
//!   file in `outer`, called from `start`, which is in no file. Thread 2 is in `wait`,
//!   on the second line of the file.
//! - `--refuse-changes`: answers `hotReload` with a failure.
//! - `--record=<file>`: adds to that file, a line each, the arguments of every
//!   `setBreakpoints` it is sent, before it answers.
//! - `--record-start=<file>`: writes to that file the arguments of the `launch` or
//!   `attach` it is sent.
//! - `--record-command=<file>`: writes to that file which of the two it was.
//!
//! As some real adapters do, it answers `launch` or `attach` only once the configuration
//! is done. Then it says what it was started with (an `output` event with the folder it
//! runs in, the request and its arguments, and how it was greeted) and asks for a terminal
//! (`runInTerminal`), whose answer it gives back as an event `answer`.
//!
//! Sent the breakpoints of a file (`setBreakpoints`) it takes each on its line, but one
//! with the condition `next` on the line after, and one with the condition `never` not at
//! all. Each gets an id that was not given before. Some change once it has answered (a
//! `breakpoint` event each, in this order): one with the condition `stale` is not taken,
//! and then said to be by the id it had the time before; `lost` is taken and then not;
//! `gone` is taken and then removed; `later` is not taken, and then is, on the line after.
//! Sent one with the condition `continue`, the program runs again (`continued`).
//!
//! The frame `inner` has two scopes: `Locals`, with `count` and `point`, in which are `x`
//! and `y`; and `Globals`, costly, with `LIMIT`. The other frames have `Locals` with
//! `total`. Asked to `evaluate` something for a hover, it knows `count`, `point`, `point.x`
//! and `total`, each in the frames that have it, and does not take `point.y`.
//!
//! Asked to `continue`, the program runs, and it says no more of it. Asked to `pause` it
//! stops where it was. A step stops it again at once, in the same thread: `next` a line
//! further, `stepIn` two lines further, `stepOut` a line back, `stepBack` two. Asked for
//! `reverseContinue` it stops where it stopped first, for the breakpoint again. There, both
//! are answered with a failure: nothing is before it.
//!
//! Asked for `hotReload` it answers how many times it was, and with `--refuse-changes` that it
//! cannot.
//!
//! It answers `echo` with its arguments. Asked to `finish`, the program it debugs ends:
//! it says `terminated`. Told to `disconnect` it exits: with code 0 if it is to end the
//! program, 4 if it is to leave it running, 5 if it is not told which.

use std::fs::OpenOptions;
use std::io::{self, BufReader, Write};
use std::{env, process, thread};

use serde_json::{Value, json};
use xm_process::{read_frame, write_frame};

/// Sends messages, counting them.
struct Sender(u64);

impl Sender {
    fn send(&mut self, mut message: Value) {
        self.0 += 1;
        message["seq"] = self.0.into();
        let mut stdout = io::stdout().lock();
        write_frame(&mut stdout, message.to_string().as_bytes()).expect("the client reads");
        stdout.flush().expect("the client reads");
    }

    fn event(&mut self, event: &str, body: Value) {
        self.send(json!({"type": "event", "event": event, "body": body}));
    }

    /// Answers `request`: with `body`, or that it failed.
    fn respond(&mut self, request: &Value, result: Result<Value, Value>) {
        let (seq, command) = (&request["seq"], &request["command"]);
        let mut response = json!({"type": "response", "request_seq": seq, "command": command});
        match result {
            Ok(body) => {
                response["success"] = true.into();
                response["body"] = body;
            }
            Err(failure) => {
                response["success"] = false.into();
                let fields = response.as_object_mut().unwrap();
                fields.extend(failure.as_object().unwrap().clone());
            }
        }
        self.send(response);
    }
}

/// The value of the argument that starts with `name`, as `--record=`.
fn arguments_named<'a>(name: &str, given: &'a [String]) -> Option<&'a str> {
    given.iter().find_map(|given| given.strip_prefix(name))
}

/// Writes `file`, which is there only once it has all of `text`: a test waits until it is there.
fn record(file: &str, text: &str) {
    let part = format!("{file}.part");
    let written = std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, file));
    written.expect("the record can be written");
}

fn main() {
    let arguments_given: Vec<String> = env::args().skip(1).collect();
    let told = |argument: &str| arguments_given.iter().any(|given| given == argument);

    let mut sender = Sender(0);
    let mut stdin = BufReader::new(io::stdin().lock());
    let mut greeting = Value::Null;
    // The last id given to a breakpoint, and the one the `stale` breakpoint was last given.
    let (mut last_breakpoint, mut stale) = (0_u64, None);
    // The `launch` or `attach` that waits for the configuration to be done.
    let mut start = Value::Null;
    // How many lines after where it stopped the program is, for the steps it was asked.
    let mut stepped: i64 = 0;
    // How many times it was asked to apply changed code.
    let mut reloads = 0;
    while let Ok(Some(body)) = read_frame(&mut stdin) {
        let message: Value = serde_json::from_slice(&body).expect("the client sends JSON");
        // A response names the command it answers: it is not asked to do it.
        let asked = message["type"] == "request";
        match message["command"].as_str().filter(|_| asked) {
            Some("initialize") if told("--refuse") => {
                sender.respond(&message, Err(json!({"message": "not today"})));
            }
            Some("initialize") => {
                greeting = message["arguments"].clone();
                let capabilities = match told("--plain") {
                    true => json!({}),
                    false => json!({
                        "supportsConfigurationDoneRequest": true,
                        "supportsConditionalBreakpoints": true,
                        "supportsHitConditionalBreakpoints": true,
                        "supportsLogPoints": true,
                        "supportTerminateDebuggee": true,
                        "supportsEvaluateForHovers": !told("--no-hovers"),
                        "supportsTerminateRequest": told("--terminate"),
                        "supportsStepBack": false,
                    }),
                };
                sender.respond(&message, Ok(capabilities));
                if told("--crash") {
                    eprintln!("the fake adapter crashes");
                    process::exit(3);
                }
                sender.event("initialized", Value::Null);
            }
            Some("launch" | "attach") if told("--refuse-start") => {
                let error = json!({"id": 1, "format": "no program called {name}",
                    "variables": {"name": message["arguments"]["program"]}});
                let failure = json!({"message": "failed", "body": {"error": error}});
                sender.respond(&message, Err(failure));
            }
            Some("launch" | "attach") => {
                if let Some(file) = arguments_named("--record-start=", &arguments_given) {
                    let arguments = message["arguments"].to_string();
                    record(file, &arguments);
                }
                if let Some(file) = arguments_named("--record-command=", &arguments_given) {
                    let command = message["command"].as_str().unwrap();
                    record(file, command);
                }
                if told("--back") {
                    let more = json!({"capabilities": {"supportsStepBack": true}});
                    sender.event("capabilities", more);
                }
                start = message.clone();
            }
            Some("configurationDone") => sender.respond(&message, Ok(Value::Null)),
            Some("setBreakpoints") => {
                let arguments = &message["arguments"];
                let record = arguments_named("--record=", &arguments_given);
                if let Some(file) = record {
                    let mut file = OpenOptions::new().create(true).append(true).open(file);
                    let file = file.as_mut().expect("the record can be written");
                    // Written at once: other adapters may be adding to the file too.
                    let line = format!("{arguments}\n");
                    file.write_all(line.as_bytes())
                        .expect("the record can be written");
                }
                // What is said of each afterwards, by what its condition is.
                let mut changes = Vec::new();
                let mut taken = |breakpoint: &Value| {
                    last_breakpoint += 1;
                    let (id, line) = (last_breakpoint, breakpoint["line"].as_u64().unwrap_or(0));
                    let condition = breakpoint["condition"].as_str().unwrap_or_default();
                    let (verified, on) = match condition {
                        "never" | "later" | "stale" => (false, None),
                        "next" => (true, Some(line + 1)),
                        _ => (true, Some(line)),
                    };
                    let change = |reason: &str, breakpoint: Value| json!({"reason": reason, "breakpoint": breakpoint});
                    let change = match condition {
                        "stale" => stale.replace(id).map(|before| {
                            change("changed", json!({"id": before, "verified": true}))
                        }),
                        "lost" => Some(change("changed", json!({"id": id, "verified": false}))),
                        "gone" => Some(change("removed", json!({"id": id, "verified": true}))),
                        "later" => {
                            let now = json!({"id": id, "verified": true, "line": line + 1});
                            Some(change("changed", now))
                        }
                        _ => None,
                    };
                    changes.extend(change.map(|change| (condition.to_string(), change)));
                    json!({"id": id, "verified": verified, "line": on})
                };
                let breakpoints = arguments["breakpoints"].as_array();
                let breakpoints: Vec<Value> =
                    breakpoints.into_iter().flatten().map(&mut taken).collect();
                sender.respond(&message, Ok(json!({"breakpoints": breakpoints})));
                let order = ["stale", "lost", "gone", "later"];
                changes.sort_by_key(|(condition, _)| order.iter().position(|of| of == condition));
                for (_, change) in changes {
                    sender.event("breakpoint", change);
                }
                let sent = arguments["breakpoints"].as_array();
                let mut sent = sent.into_iter().flatten();
                if sent.any(|breakpoint| breakpoint["condition"] == "continue") {
                    let all = json!({"threadId": 1, "allThreadsContinued": true});
                    sender.event("continued", all);
                }
            }
            Some("threads") => {
                let threads = json!([{"id": 1, "name": "main"}, {"id": 2, "name": "worker"}]);
                sender.respond(&message, Ok(json!({"threads": threads})));
            }
            Some("stackTrace") => {
                let place = arguments_named("--stop=", &arguments_given).unwrap_or_default();
                let (file, line) = place.rsplit_once(':').unwrap_or((place, "1"));
                let line: u64 = line.parse().expect("a line to stop at");
                let source = json!({"name": "stopped", "path": file});
                let frames = match message["arguments"]["threadId"].as_i64() {
                    Some(2) => json!([
                        {"id": 20, "name": "wait", "source": source, "line": 2, "column": 1},
                    ]),
                    _ => json!([
                                                {"id": 10, "name": "inner", "source": source,
                            "line": line.saturating_add_signed(stepped), "column": 1},
                        {"id": 11, "name": "outer", "source": source, "line": 1, "column": 1},
                        {"id": 12, "name": "start", "line": 0, "column": 0},
                    ]),
                };
                let stack = json!({"stackFrames": frames});
                sender.respond(&message, Ok(stack));
            }
            Some("stepBack" | "reverseContinue") if !told("--back") || stepped == 0 => {
                let failure = json!({"message": "there is nothing before this"});
                sender.respond(&message, Err(failure));
            }
            Some(
                command @ ("continue" | "pause" | "next" | "stepIn" | "stepOut" | "stepBack"
                | "reverseContinue"),
            ) => {
                let body = match command {
                    "continue" => json!({"allThreadsContinued": true}),
                    _ => Value::Null,
                };
                sender.respond(&message, Ok(body));
                let (reason, lines) = match command {
                    "continue" => (None, 0),
                    "pause" => (Some("pause"), 0),
                    "next" => (Some("step"), 1),
                    "stepIn" => (Some("step"), 2),
                    "stepBack" => (Some("step"), -2),
                    "reverseContinue" => (Some("breakpoint"), -stepped),
                    _ => (Some("step"), -1),
                };
                stepped += lines;
                if let Some(reason) = reason {
                    let thread = &message["arguments"]["threadId"];
                    let stopped = json!({"reason": reason, "threadId": thread,
                        "allThreadsStopped": true});
                    sender.event("stopped", stopped);
                }
            }
            Some("scopes") => {
                let scopes = match message["arguments"]["frameId"].as_i64() {
                    Some(10) => json!([
                        {"name": "Locals", "variablesReference": 100, "expensive": false},
                        {"name": "Globals", "variablesReference": 200, "expensive": true},
                    ]),
                    _ => json!([{"name": "Locals", "variablesReference": 110}]),
                };
                sender.respond(&message, Ok(json!({"scopes": scopes})));
            }
            Some("variables") => {
                let variables = match message["arguments"]["variablesReference"].as_i64() {
                    Some(100) => json!([
                        {"name": "count", "value": "3", "variablesReference": 0},
                        {"name": "point", "value": "Point", "variablesReference": 101},
                    ]),
                    Some(101) => json!([
                        {"name": "x", "value": "1", "variablesReference": 0},
                        {"name": "y", "value": "2", "variablesReference": 0},
                    ]),
                    Some(110) => json!([{"name": "total", "value": "7", "variablesReference": 0}]),
                    Some(200) => json!([{"name": "LIMIT", "value": "10", "variablesReference": 0}]),
                    _ => json!([]),
                };
                sender.respond(&message, Ok(json!({"variables": variables})));
            }
            Some("evaluate") => {
                let arguments = &message["arguments"];
                let expression = arguments["expression"].as_str().unwrap_or_default();
                let result = match (arguments["frameId"].as_i64(), expression) {
                    _ if arguments["context"] != "hover" => Value::Null,
                    (Some(10), "count") => json!({"result": "3", "type": "int"}),
                    (Some(10), "point") => json!({"result": "Point", "type": "Point",
                        "variablesReference": 101}),
                    (Some(10), "point.x") => json!({"result": "1"}),
                    (Some(11 | 12), "total") => json!({"result": "7"}),
                    _ => Value::Null,
                };
                let failure = json!({"message": "there is nothing called that"});
                let result = Some(result).filter(|result| !result.is_null());
                sender.respond(&message, result.ok_or(failure));
            }
            Some("hotReload") if told("--refuse-changes") => {
                sender.respond(
                    &message,
                    Err(json!({"message": "a card changed its shape"})),
                );
            }
            Some("hotReload") => {
                reloads += 1;
                sender.respond(&message, Ok(json!({"reloads": reloads})));
            }
            Some("echo") => sender.respond(&message, Ok(message["arguments"].clone())),
            Some("finish") => {
                sender.respond(&message, Ok(Value::Null));
                sender.event("terminated", Value::Null);
            }
            Some("terminate") if !told("--deaf") => {
                sender.respond(&message, Ok(Value::Null));
                sender.event("terminated", Value::Null);
            }
            Some("disconnect") if !told("--deaf") => {
                sender.respond(&message, Ok(Value::Null));
                process::exit(match message["arguments"]["terminateDebuggee"].as_bool() {
                    Some(true) => 0,
                    Some(false) => 4,
                    None => 5,
                });
            }
            // The answer to its question.
            None if !asked => {
                if told("--chatty") {
                    eprintln!("the fake adapter warns");
                }
                sender.event("answer", message["body"].clone());
            }
            _ => {}
        }
        let done = asked && message["command"] == "configurationDone";
        let configured = done || told("--plain");
        if configured && !start.is_null() {
            let started = std::mem::take(&mut start);
            sender.respond(&started, Ok(Value::Null));
            if told("--garbage") {
                print!("this is not a message\r\n\r\n");
                io::stdout().flush().unwrap();
                loop {
                    thread::park();
                }
            }
            let folder = env::current_dir().unwrap();
            let said = json!({
                "category": "console",
                "output": folder.to_string_lossy(),
                "data": {
                    "command": started["command"],
                    "arguments": started["arguments"],
                    "greeting": greeting,
                },
            });
            sender.event("output", said);
            if told("--chatty") {
                for (category, output) in [
                    ("important", "mind the cards"),
                    ("important", "and the dice"),
                    ("stdout", "hel"),
                    ("console", ""),
                    ("stdout", "lo\n"),
                ] {
                    let printed = json!({"category": category, "output": output});
                    sender.event("output", printed);
                }
                let measured = json!({"category": "telemetry", "output": "a measure\n"});
                sender.event("output", measured);
            }
            let question = json!({"type": "request", "command": "runInTerminal",
                "arguments": {"args": ["ls"]}});
            sender.send(question);
            if arguments_named("--stop=", &arguments_given).is_some() {
                let stopped = json!({"reason": "breakpoint", "threadId": 1,
                    "allThreadsStopped": true});
                sender.event("stopped", stopped);
            }
        }
    }
    // The client closed its side without a word.
    process::exit(2);
}
