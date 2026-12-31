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
//! - `--programs`: starts the programs that it is given as servers with a session, and greets each
//!   before it says that the session is made.
//! - `--programs-while=<file>`: the same, but only while this file is there.
//! - `--ended=<file>`: writes this file when one of those programs ends.
//! - `--no-http`, `--sse`: says that it does not take servers with an address, or also the older
//!   kind of them.
//! - `--no-servers`: refuses `session/new` if it comes with any server.
//! - `--quote`: refuses `session/new`, `session/load`, `session/resume` and `session/fork` with an error that has
//!   all its servers in it: each value, the JSON of them, and that as a text in JSON.
//! - `--quote-later`: makes the session, and refuses each prompt and option in this way.
//! - `--signed-out`: answers `session/new` with the error of one who has to sign in.
//! - `--print-refused`: prints the servers of a session that it refuses for that.
//! - `--account=<file>`: the user is signed in while this file is there. Without it a session is
//!   refused as with `--signed-out`. `authenticate` makes the file, and `logout` deletes it.
//! - `--late-refusal`: with `--account`, sessions are made anyway, and prompts are refused.
//! - `--authenticate=<how>`: what `authenticate` does before that. `refuse`: it is refused.
//!   `ask`: it asks the user to open a page, and is refused if they do not. `form`: it asks for
//!   a `team`, and is refused if that is not `red`. `wait`: it does
//!   nothing, until it is cancelled. `deaf`: nor then, until `_go_on`.
//! - `--sign-in-page=<how>`: asks the user to open a page, as adapters do for a server that they were
//!   given and that the user has to sign in to. `session`: of each session, once it is made or opened
//!   again, and says there what the user answered. `request`: of the request for a new one, which it
//!   makes when the user answered.
//! - `--auth-status`: with `--account`, knows `auth/status` too.
//! - `--late-status`: gives its first answer to that late, after the next one or after a `_tell`.
//! - `--quota=<json>`: knows `quota/status`, and answers it with this. `refuse`: with an error.
//!   `never`: not at all.
//! - `--providers=<json>`: says that it takes a provider of models, and has these.
//! - `--provider=<how>`: what it does with one. `refuse`: it says no, with all that it was given.
//!   `ended`: it exits with code 3. `forget`: it says yes, and goes on as before. `print`: it takes
//!   it, and prints it on its standard error, and in a line that is too long where a message is to be.
//! - `--expired`: sessions are refused also when `auth/status` says that the user is signed in.
//! - `--keep-in`: refuses `logout`.
//! - `--no-logout`: does not know it.
//! - `--key`: the user is signed in by a key too, which `logout` does not take away.
//! - `login`: is the program that signs in, in a terminal: it waits for a line, and with `ok`
//!   makes the file of `--account`. With another it exits with code 3.
//! - `--options=<json>`: has these fields in its answer to `session/new`, as `configOptions` and
//!   `modes`, and sets them when it is asked to.
//! - `--set=<how>`: how it does that. `refuse`: not. `sign-in`: not, as the user has to sign in.
//!   `tell`: it does, and then tells the mode too. `ignore`: it says that it did, and not. `bare`:
//!   it does, and only says so. `fallback`: it tells that it took the first value, and says that it
//!   did what it was asked. `hold`: it does nothing until a script says `settle`.
//! - `--then=<json>`: after that it has these in place of its options with the same ids.
//! - `--kept=<json>`: keeps these sessions from before, each as `session/list` says it, with the
//!   script that it does when it is opened again as its `script`. It loads them, and with `--resume`
//!   does not, and only resumes them. It deletes and renames them, but with `--keeps`.
//! - `--kept-file=<path>`: the same, of those that this file has when the agent starts.
//! - `--kept-again`: with that file, reads it each time it is asked for the list, once it is there.
//!   If there is no list in it, it does not list them.
//! - `--change=<how>`: what it does when it is asked to delete or rename one. `never`: nothing.
//!   `crash`: it exits with code 3. `close`: it closes its output, and exits once its input is
//!   closed. `late`: it refuses once it is asked to open one.
//! - `--fork=<how>`: makes copies of them, which it keeps too, and says a cursor in a script is
//!   the number of the lines of it that are before it. `cut`: it does so up to there. `all`: it
//!   copies the whole, wherever it is asked to. `fail`: the copy cannot be opened. `same`: it
//!   answers with the name of the one that was to be copied. `refuse`: it does not. `warn`: as with
//!   `cut`, and the copy warns of something when it is opened.
//! - `--named=<name>`: calls itself so in its answer to the greeting.
//! - `--no-past`: says that it can only list them.
//! - `--no-list`: says that it cannot list them.
//! - `--no-rename`: says that it cannot rename them.
//! - `--past-signed-in`: with `--account`, lists them and opens one only for a user who is signed in.
//! - `--page=<n>`: lists so many of them at a time.
//! - `--list=<how>`: how it does that. `refuse`: not. `wrong`: it answers with no list. `hold`: it
//!   answers when it is asked again, before that. `never`: only that it was cancelled.
//!   `everywhere`: it does not look at the folder.
//! - `--same-id`: gives each session the same id.
//! - `--no-close`: does not know `session/close`.
//! - `--stay`: goes on for a minute when its input is closed, and when it is interrupted. Without
//!   this it exits with code 0.
//! - `--pictures`: takes pictures in a prompt.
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
//! - `_go_on`: once each `authenticate` that waits has signed the user in.
//! - `_carry`: with what the first program of `session`, or of the last one, answers to the messages
//!   `lines`, when it has answered `count` times. Fewer if the program ended.
//! - `_sessions`: with what each session that is open was asked for with.
//! - `_told`: with the sessions it was told to cancel, to close, to load, to resume, to fork or not to open
//!   any more (`give up`), each after the word, in order.
//! - `_providers`: with what it was asked about its providers, each with how many sessions there
//!   were by then.
//! - `_quote_provider`: with an error that has the headers of its provider in it.
//! - `_variables`: with what a program that it starts has of the variables `names`, in their order.
//!   With `quote` it prints that, and answers with an error that has it.
//! - `_outcomes`: with all that the client answered to what scripts asked, in order.
//!
//! Any other it answers as a method that is not known.
//!
//! As a program that such an agent starts for the tools of xmide it takes the place of xmide, and
//! does what that does.

mod script;

use std::io::{self, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{self, Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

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
    /// The answer to the first `auth/status`, if it is given late, and whether there was one.
    held: Option<(Value, Value)>,
    has_held: bool,
    /// The ids of the requests `authenticate` that wait, and that of the question of one.
    signing_in: Vec<Value>,
    asked: Option<String>,
    /// The session that waits for the answer to a question, with the id of that and of its request.
    asked_first: Option<(String, Value, Value)>,
    /// The ids of the requests that it refuses late.
    late: Vec<Value>,
    sessions: script::Sessions,
    /// The sessions it was told to cancel, to close or to open, or not to.
    told: Vec<String>,
    /// What it was asked about its providers.
    providers: Vec<Value>,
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

/// Refuses as one who says all that it was given with the session.
fn quote(id: &Value, servers: &Value) {
    let named = |it: &Value| [&it["env"], &it["headers"]].map(Value::clone);
    let all = servers.as_array().into_iter().flatten().flat_map(named);
    let all = all.flat_map(|it| it.as_array().cloned().unwrap_or_default());
    let values: Vec<_> = all
        .map(|it| it["value"].as_str().unwrap().to_owned())
        .collect();
    let message = format!("cannot use {} of {servers}", values.join(" and "));
    let data = json!({"servers": servers, "text": json!(servers.to_string()).to_string()});
    let error = json!({"code": -32603, "message": message, "data": data});
    send(&json!({"jsonrpc": "2.0", "id": id, "error": error}));
}

fn notify(method: &str, params: Value) {
    send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
}

/// Refuses as one who says the provider that it was given.
fn quote_provider(id: &Value, given: &Value) {
    let headers = given["headers"].as_object().into_iter().flatten();
    let values: Vec<_> = headers.filter_map(|(_, it)| it.as_str()).collect();
    let message = format!("no {} of {given}", values.join(" and "));
    let error = json!({"code": -32602, "message": message, "data": given});
    send(&json!({"jsonrpc": "2.0", "id": id, "error": error}));
}

impl Agent {
    fn told(&self, argument: &str) -> bool {
        self.arguments.iter().any(|it| it == argument)
    }

    /// The value of the argument that starts with `name`, as `--version=`.
    fn keeps(&self) -> bool {
        ["--kept=", "--kept-file="]
            .iter()
            .any(|it| self.value(it).is_some())
    }

    /// See `--kept-again`.
    fn keeps_anew(&mut self) -> bool {
        let file = self.value("--kept-file=").expect("a file").to_owned();
        let started = Instant::now();
        while !Path::new(&file).exists() {
            assert!(started.elapsed() < Duration::from_secs(20), "no list");
            thread::sleep(Duration::from_millis(5));
        }
        let kept: Value = serde_json::from_slice(&fs::read(file).expect("the file is there"))
            .expect("the file is JSON");
        let kept = kept.as_array().cloned();
        let is_there = kept.is_some();
        self.sessions.kept = kept.unwrap_or_default();
        is_there
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.arguments.iter().find_map(|it| it.strip_prefix(name))
    }

    fn give_held(&mut self) {
        if let Some((id, answer)) = self.held.take() {
            respond(&id, answer);
        }
    }

    /// Sends the client a request, and returns its id.
    fn ask(&mut self, method: &Value, params: &Value) -> String {
        self.last_id += 1;
        let id = format!("ask-{}", self.last_id);
        send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    fn is_signed_out(&self) -> bool {
        let account = self.value("--account=");
        let is_out = account.is_some_and(|it| !Path::new(it).exists());
        self.told("--signed-out") || (is_out && !self.told("--key"))
    }

    fn sign_in(&self) {
        let file = self.value("--account=").expect("it has an account");
        fs::write(file, "").expect("the file can be made");
    }

    fn authenticate(&mut self, id: &Value, params: &Value) {
        if params["methodId"] != "browser" {
            return refuse(id, -32602, "no such way");
        }
        match self.value("--authenticate=") {
            Some("refuse") => refuse(id, -32603, "no\u{202e} browser"),
            Some(how) => {
                let asks = match how {
                    "ask" => json!({"mode": "url", "message": "Sign in", "requestId": id,
                        "elicitationId": "in", "url": "https://example.com/in"}),
                    "form" => json!({"mode": "form", "message": "Whose account is it?",
                        "requestId": id, "requestedSchema": {"type": "object",
                            "properties": {"team": {"type": "string", "title": "Your team"}},
                            "required": ["team"]}}),
                    _ => Value::Null,
                };
                if !asks.is_null() {
                    self.asked = Some(self.ask(&"elicitation/create".into(), &asks));
                }
                self.signing_in.push(id.clone());
            }
            None => {
                self.sign_in();
                respond(id, json!({}));
            }
        }
    }

    /// Answers each `authenticate` that waits: that the user is signed in, or not.
    fn go_on(&mut self, is_in: bool) {
        for id in std::mem::take(&mut self.signing_in) {
            if is_in {
                self.sign_in();
                respond(&id, json!({}));
            } else {
                refuse(&id, -32603, "not opened");
            }
        }
    }

    /// The provider that it was given.
    fn given(&self) -> Option<&Value> {
        let mut asked = self.providers.iter().rev();
        Some(&asked.find(|it| it[0] == "providers/set")?[1])
    }

    /// Answers what it is asked about its providers.
    fn provide(&mut self, id: &Value, method: &str, params: &Value) {
        let sessions = self.sessions.open().as_array().map_or(0, Vec::len);
        self.providers.push(json!([method, params, sessions]));
        match (method, self.value("--provider=")) {
            ("providers/list", how) => {
                let all = self.value("--providers=").expect("it has some");
                let mut all: Value = serde_json::from_str(all).expect("the argument is JSON");
                if let Some(given) = self.given().filter(|_| how != Some("forget")) {
                    all[0]["current"] =
                        json!({"apiType": given["apiType"], "baseUrl": given["baseUrl"]});
                }
                respond(id, json!({"providers": all}));
            }
            (_, Some("refuse")) => quote_provider(id, params),
            (_, Some("ended")) => process::exit(3),
            (_, how) => {
                if how == Some("print") {
                    eprintln!("given {params}");
                    // 200 characters are told of a line: with the beginning of a value of a header.
                    for (_, value) in params["headers"].as_object().into_iter().flatten() {
                        let value = value.as_str().unwrap_or_default();
                        println!("{}{value}", "-".repeat(200 - value.len() + 4));
                    }
                }
                respond(id, json!({}));
            }
        }
    }

    fn receive(&mut self, message: Value) {
        let (id, params) = (&message["id"], &message["params"]);
        if let Some(
            what @ ("session/cancel" | "session/close" | "session/load" | "session/resume"
            | "session/fork"),
        ) = message["method"].as_str()
        {
            let session = params["sessionId"].as_str().expect("a session");
            let what = what.trim_start_matches("session/");
            self.told.push(format!("{what} {session}"));
        }
        match message["method"].as_str() {
            Some("session/new" | "session/load" | "session/resume" | "session/fork")
                if self.told("--quote") =>
            {
                quote(id, &params["mcpServers"]);
            }
            Some("session/prompt" | "session/set_mode") if self.told("--quote-later") => {
                quote(id, &self.sessions.open()[0]["mcpServers"]);
            }
            None if message["id"].as_str() == self.asked.as_deref() && !id.is_null() => {
                self.asked = None;
                let result = &message["result"];
                let is_right = self.value("--authenticate=") != Some("form")
                    || result["content"] == json!({"team": "red"});
                self.go_on(result["action"] == "accept" && is_right);
            }
            None if self.asked_first.as_ref().is_some_and(|it| *id == it.0) => {
                let (_, id, params) = self.asked_first.take().expect("it is there");
                self.sessions.create(&id, params, false, false);
            }
            None if self.sessions.answered(&message) => {}
            None => notify("_answer", message),
            Some("initialize") => self.greet(id, params.clone()),
            Some("$/cancel_request") => {
                let cancelled = &params["requestId"];
                if let Some(at) = self.waiting.iter().position(|id| id == cancelled) {
                    self.waiting.remove(at);
                    refuse(cancelled, -32800, "Request cancelled");
                }
                let given_up = self.sessions.give_up(cancelled);
                self.told.extend(given_up.map(|it| format!("give up {it}")));
                if self.value("--authenticate=") != Some("deaf") {
                    for id in self.signing_in.extract_if(.., |id| id == cancelled) {
                        refuse(&id, -32800, "Request cancelled");
                    }
                }
            }
            Some("session/new")
                if self.told("--no-servers") && params["mcpServers"] != json!([]) =>
            {
                refuse(id, -32602, "no servers");
            }
            Some("session/new") => {
                let params = params.clone();
                let takes_tools = self.told("--tools");
                let servers = params["mcpServers"].as_array().into_iter().flatten();
                for server in servers.filter(|it| takes_tools && it["type"] == "acp") {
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
                let is_out = self.is_signed_out() && !self.told("--late-refusal");
                if is_out || self.told("--expired") {
                    if self.told("--print-refused") {
                        eprintln!("{}", params["mcpServers"]);
                    }
                    return refuse(id, -32000, "Authentication required");
                }
                if self.value("--sign-in-page=") == Some("request") {
                    let mut page = script::page_to_sign_in();
                    page["requestId"] = id.clone();
                    let asked = self.ask(&"elicitation/create".into(), &page);
                    self.asked_first = Some((asked, id.clone(), params));
                    return;
                }
                let (early, same_id) = (self.told("--early"), self.told("--same-id"));
                self.sessions.create(id, params, early, same_id);
            }
            Some("session/prompt") if self.is_signed_out() => {
                refuse(id, -32000, "Authentication required");
            }
            Some("session/prompt") => self.sessions.prompt(id, params),
            Some("session/set_config_option" | "session/set_mode") => {
                let how = self.value("--set=").unwrap_or_default().to_owned();
                self.sessions.set(id, params, &how);
            }
            Some("authenticate") => self.authenticate(id, params),
            Some("logout") if self.told("--keep-in") => refuse(id, -32603, "not now"),
            Some("logout") => {
                let file = self.value("--account=").expect("it has an account");
                fs::remove_file(file).expect("the user is signed in");
                respond(id, json!({}));
            }
            Some("auth/status") if self.told("--auth-status") => {
                let state = match self.is_signed_out() {
                    true => "unauthenticated",
                    false => "authenticated",
                };
                let accounts = json!([{"label": "Pro", "email": "a@b.c"}]);
                let answer = json!({"state": state, "accounts": accounts});
                if self.told("--late-status") && !self.has_held {
                    (self.held, self.has_held) = (Some((id.clone(), answer)), true);
                    return;
                }
                respond(id, answer);
                self.give_held();
            }
            Some("quota/status") => match self.value("--quota=") {
                Some("never") => {}
                Some("refuse") | None => refuse(id, -32603, "it is not known"),
                Some(said) => respond(id, serde_json::from_str(said).expect("a quota")),
            },
            Some("_go_on") => {
                self.go_on(true);
                respond(id, Value::Null);
            }
            Some("session/list" | "session/load")
                if self.told("--past-signed-in") && self.is_signed_out() =>
            {
                refuse(id, -32000, "Authentication required");
            }
            Some("session/list") if self.told("--list=never") => self.waiting.push(id.clone()),
            Some("session/list") if self.told("--kept-again") && !self.keeps_anew() => {
                refuse(id, -32603, "it has no list now");
            }
            Some("session/list") => {
                let how = self.value("--list=").unwrap_or_default().to_owned();
                let size = self
                    .value("--page=")
                    .map(|it| it.parse().expect("a number"));
                self.sessions.list(id, params, &how, size.unwrap_or(100));
            }
            Some("session/load") if !self.told("--resume") => {
                for late in self.late.drain(..) {
                    refuse(&late, -32603, "it is late");
                }
                self.sessions.open_kept(id, params);
            }
            Some("session/fork") if self.value("--fork=").is_some() => {
                let how = self.value("--fork=").unwrap_or_default().to_owned();
                self.sessions.fork(id, params, &how);
            }
            Some("session/resume") if self.told("--resume") => self.sessions.open_kept(id, params),
            Some("session/delete" | "session/set_title") if self.told("--keeps") => {
                refuse(id, -32603, "it is kept");
            }
            Some("session/delete" | "session/set_title") if self.told("--change=never") => {}
            Some("session/delete" | "session/set_title") if self.told("--change=late") => {
                self.late.push(id.clone());
            }
            #[cfg(unix)]
            Some("session/delete" | "session/set_title") if self.told("--change=close") => {
                go_on_silent("cat > /dev/null", "");
            }
            Some("session/delete" | "session/set_title") if self.told("--change=crash") => {
                process::exit(3);
            }
            Some("session/delete") => self.sessions.delete(id, params),
            Some("session/set_title") => self.sessions.rename(id, params),
            Some("session/cancel") => self.sessions.cancel(params),
            Some("session/close") if !self.told("--no-close") => self.sessions.close(id, params),
            Some("_sessions") => respond(id, self.sessions.open()),
            Some("_carry") => {
                let lines = params["lines"].as_array().expect("lines");
                let count = params["count"].as_u64().expect("a count");
                let answers = self.sessions.carry(&params["session"], lines, count);
                respond(id, answers.into());
            }
            Some("_told") => respond(id, json!(self.told)),
            Some(method @ ("providers/list" | "providers/set"))
                if self.value("--providers=").is_some() =>
            {
                self.provide(id, method, params);
            }
            Some("_providers") => respond(id, json!(self.providers)),
            Some("_quote_provider") => {
                quote_provider(id, self.given().unwrap_or(&Value::Null));
            }
            Some("_variables") => {
                let names = params["names"].as_array().expect("names").iter();
                let values: Vec<_> = names
                    .map(|it| variable_of_a_program(it.as_str().expect("a name")))
                    .collect();
                if params["quote"] == true {
                    eprintln!("given {}", json!(values));
                    refuse(id, -32603, &format!("no {}", json!(values)));
                } else {
                    respond(id, json!(values));
                }
            }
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
                self.give_held();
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
        if self.keeps() && !self.told("--no-past") {
            for name in ["delete", "title"] {
                can[name] = json!({});
            }
        }
        for (told, name) in [
            (self.told("--resume"), "resume"),
            (self.value("--fork=").is_some(), "fork"),
        ] {
            if told {
                can[name] = json!({});
            }
        }
        let without = [
            ("--no-close", "close"),
            ("--no-list", "list"),
            ("--no-rename", "title"),
        ];
        for (told, name) in without {
            if self.told(told) {
                can[name] = Value::Null;
            }
        }
        let loads = !self.told("--resume") && !self.told("--no-past");
        let mcp = json!({"http": !self.told("--no-http"), "sse": self.told("--sse"),
            "acp": self.told("--tools")});
        let mut auth = json!({});
        if self.value("--account=").is_some() && !self.told("--no-logout") {
            auth["logout"] = json!({});
        }
        if self.told("--auth-status") {
            auth["status"] = json!({});
        }
        let version = self.value("--version=").unwrap_or("1");
        let mut answer = json!({
            "protocolVersion": version.parse::<u64>().expect("a number"),
            "agentCapabilities": {"loadSession": loads, "mcpCapabilities": mcp,
                "promptCapabilities": {"image": self.told("--pictures")},
                "sessionCapabilities": can, "auth": auth},
            "agentInfo": {"name": self.value("--named=").unwrap_or("fake"), "title": "Fake Agent",
                "version": self.value("--versioned=").unwrap_or("0.1")},
            "authMethods": [
                {"id": "browser", "name": "In the browser"},
                {"id": "shell", "type": "terminal", "name": "In a terminal", "args": ["login"]},
            ],
        });
        if self.value("--quota=").is_some() {
            answer["agentCapabilities"]["quota"] = json!({});
        }
        if self.value("--providers=").is_some() {
            answer["agentCapabilities"]["providers"] = json!({});
        }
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

/// Goes on as the same process that ignores what Ctrl-C sends, which a shell can ask for.
#[cfg(unix)]
fn ignore_interrupt() {
    use std::os::unix::process::CommandExt;
    const DONE: &str = "XM_FAKE_AGENT_IGNORES_INTERRUPT";
    if env::var_os(DONE).is_none() {
        let mut shell = Command::new("sh");
        shell.args(["-c", "trap '' INT; exec \"$0\" \"$@\""]);
        let itself = env::current_exe().expect("it has a path");
        let error = shell
            .arg(itself)
            .args(env::args_os().skip(1))
            .env(DONE, "1")
            .exec();
        panic!("no shell: {error}");
    }
}

#[cfg(not(unix))]
fn ignore_interrupt() {}

/// What the agent has is not all: what it runs has it too, or not.
fn variable_of_a_program(name: &str) -> Option<String> {
    let printed = Command::new("printenv").arg(name).output();
    let printed = printed.expect("it runs").stdout;
    let printed = String::from_utf8(printed).expect("text");
    printed.strip_suffix('\n').map(str::to_owned)
}

/// Longer than any test waits, and not for ever: one that fails ends nothing.
fn stay() -> ! {
    thread::sleep(Duration::from_secs(60));
    process::exit(0);
}

fn main() {
    if let Some(code) = xm_process::carry::run() {
        process::exit(code);
    }
    let mut agent = Agent {
        arguments: env::args().skip(1).collect(),
        greeting: Value::Null,
        last_id: 0,
        waiting: Vec::new(),
        held: None,
        has_held: false,
        signing_in: Vec::new(),
        asked: None,
        asked_first: None,
        late: Vec::new(),
        sessions: script::Sessions::default(),
        told: Vec::new(),
        providers: Vec::new(),
    };
    if agent.told("--stay") {
        ignore_interrupt();
    }
    let json = |name| -> Value {
        let value = agent.value(name).unwrap_or("null");
        serde_json::from_str(value).expect("the argument is JSON")
    };
    let (offered, then) = (json("--options="), json("--then="));
    let kept = match agent.value("--kept-file=") {
        Some(file) => {
            let file = fs::read(file).expect("the file is there");
            serde_json::from_slice(&file).expect("the file is JSON")
        }
        None => json("--kept="),
    };
    (agent.sessions.offered, agent.sessions.then) = (offered, then);
    agent.sessions.starts_programs = agent.told("--programs");
    agent.sessions.starts_while = agent.value("--programs-while=").map(String::from);
    agent.sessions.asks_to_sign_in = agent.value("--sign-in-page=") == Some("session");
    agent.sessions.ended = agent.value("--ended=").map(String::from);
    agent.sessions.kept = kept.as_array().cloned().unwrap_or_default();
    if let Some(address) = agent.value("--hold=") {
        let mut held = TcpStream::connect(address).expect("the test listens");
        let _ = held.read(&mut [0]);
        return;
    }
    if agent.told("login") {
        println!("the fake agent signs in");
        let mut line = String::new();
        // It ends also when its terminal does.
        io::stdin().read_line(&mut line).expect("a terminal");
        if line.trim() != "ok" {
            process::exit(3);
        }
        return agent.sign_in();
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
