//! The sessions of the fake agent. A prompt is a script: each of its lines says what the agent
//! does next, one of these, or it is said back.
//!
//! - `say <text>`, `think <text>`: sends a piece of a message, or of a thought, without an id.
//! - `pieces <n> <text>`: says the text so many times.
//! - `update <json>`: sends this `session/update`, whatever it is: tool calls, plans, messages
//!   with an id, and what no client knows.
//! - `in <session> <json>`: sends this one of another session, as of one that it made for a
//!   subagent.
//! - `ask <json>`: asks for permission for this tool call, and says the outcome. The answers to
//!   choose from are its `options`, if it has them, and it is of the session `sessionId`, if it
//!   has that.
//! - `also <json>`: the same, and goes on with what follows without the outcome.
//! - `elicit <json>`: asks the user for this (`elicitation/create`), of its session unless it
//!   says of what, and says the answer.
//! - `also-elicit <json>`: the same, and goes on with what follows without the answer.
//! - `complete <id>`: says that what it asked the user with this name is finished.
//! - `withdraw`: does not want to know any more what it asked last.
//! - `use <name>`: uses this tool of the first server the session was lent, and says the answer.
//! - `folder`: says the folder of the session.
//! - `links`: says the links that came with the prompt.
//! - `answer`: answers the prompt, and goes on with the lines that follow.
//! - `hold`: does nothing until the work is cancelled, or another session says `go`.
//! - `go <n>`: the session made as number n, which holds, goes on until it holds again.
//! - `stubborn`: from here on, being cancelled only ends a `hold`: the lines that follow are done.
//! - `stop <reason>`: answers the prompt with this reason and does nothing more.
//! - `fail <message>`: answers the prompt with an error, in which `\n` is a line break, and does
//!   nothing more.
//! - `settle`: does what it was asked with `session/set_config_option` or `session/set_mode` and
//!   held, with `--set=hold`.
//! - `print <n>`: prints a line of so many letters on its standard error.
//! - `write <name> <text>`: writes this file of the folder of the session, in which `\n` is a line
//!   break.
//! - `delete <name>`, `rename <name> <name>`: does that to a file of it.
//! - `exit`: the agent ends, with code 3.
//!
//! After the last line the prompt is answered, if it was not.

use std::collections::VecDeque;
use std::path::Path;
use std::{fs, process};

use serde_json::{Value, json};

use crate::{notify, refuse, respond, send};

#[derive(Default)]
pub struct Sessions {
    made: Vec<Session>,
    /// What the client answered to what they asked.
    outcomes: Vec<Value>,
    /// The options of a new session, and what takes the place of some after one was set.
    pub offered: Value,
    pub then: Value,
    /// What was asked for and is held.
    held: Vec<(Value, Value)>,
    /// Those of before, and what was asked of them and is held.
    pub kept: Vec<Value>,
    held_list: Option<(Value, Value)>,
}

struct Session {
    id: String,
    folder: Value,
    /// What it was asked for with.
    params: Value,
    /// Its options, as in the answer to `session/new`.
    options: Value,
    is_open: bool,
    lines: VecDeque<String>,
    links: Vec<Value>,
    /// The id of the prompt that was not answered.
    prompt: Option<Value>,
    /// The ids of what it asked the client, and the one whose answer it waits for.
    asked: Vec<String>,
    waits: Option<String>,
    /// How many times it asked the user something.
    count: usize,
    holds: bool,
    stubborn: bool,
    cancelled: bool,
}

impl Sessions {
    /// Makes a session. With `early`, says something in it before that is answered, and in one
    /// that nobody asked for.
    pub fn create(&mut self, id: &Value, params: Value, early: bool, same_id: bool) {
        let number = if same_id { 1 } else { self.made.len() + 1 };
        let session = Session {
            id: format!("fake-{number}"),
            folder: params["cwd"].clone(),
            params,
            options: self.offered.clone(),
            is_open: true,
            lines: VecDeque::new(),
            links: Vec::new(),
            prompt: None,
            asked: Vec::new(),
            waits: None,
            count: 0,
            holds: false,
            stubborn: false,
            cancelled: false,
        };
        if early {
            session.say("agent_message_chunk", "early");
            let update = json!({"sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "lost"}});
            notify(
                "session/update",
                json!({"sessionId": "other", "update": update}),
            );
        }
        let mut answer = json!({"sessionId": session.id});
        for (name, value) in session.options.as_object().into_iter().flatten() {
            answer[name] = value.clone();
        }
        respond(id, answer);
        self.made.push(session);
    }

    /// Lists those of before that are of the folder.
    pub fn list(&mut self, id: &Value, params: &Value, how: &str, size: usize) {
        match how {
            "refuse" => return refuse(id, -32000, "Authentication required"),
            "wrong" => return respond(id, json!({"sessions": "none"})),
            "hold" if self.held_list.is_none() => {
                self.held_list = Some((id.clone(), params.clone()));
                return;
            }
            _ => {}
        }
        if let Some((id, params)) = self.held_list.take() {
            self.list(&id, &params, "", size);
        }
        let is_listed = |it: &&Value| how == "everywhere" || it["cwd"] == params["cwd"];
        let listed: Vec<_> = self.kept.iter().filter(is_listed).cloned().collect();
        let from = params["cursor"]
            .as_str()
            .map_or(0, |it| it.parse().expect("its own"));
        let page: Vec<_> = listed.iter().skip(from).take(size).collect();
        let mut answer = json!({"sessions": page});
        if from + size < listed.len() {
            answer["nextCursor"] = (from + size).to_string().into();
        }
        respond(id, answer);
    }

    pub fn delete(&mut self, id: &Value, params: &Value) {
        let count = self.kept.len();
        self.kept
            .retain(|it| it["sessionId"] != params["sessionId"]);
        match self.kept.len() < count {
            true => respond(id, json!({})),
            false => refuse(id, -32002, "Resource not found"),
        }
    }

    pub fn outcomes(&self) -> Value {
        self.outcomes.clone().into()
    }

    /// What the sessions that are open were asked for with.
    pub fn open(&self) -> Value {
        let open = self.made.iter().filter(|it| it.is_open);
        open.map(|it| it.params.clone()).collect()
    }

    pub fn prompt(&mut self, id: &Value, params: &Value) {
        let Some(at) = self
            .find(params)
            .filter(|at| self.made[*at].prompt.is_none())
        else {
            return refuse(id, -32602, "no such session, or it works");
        };
        let blocks = params["prompt"].as_array().into_iter().flatten();
        let links = blocks.clone().filter(|it| it["type"] == "resource_link");
        let text: Vec<_> = blocks.filter_map(|it| it["text"].as_str()).collect();
        let session = &mut self.made[at];
        session.lines = text.join("\n").lines().map(str::to_string).collect();
        session.links = links.cloned().collect();
        session.prompt = Some(id.clone());
        (session.stubborn, session.cancelled) = (false, false);
        self.run(at);
    }

    /// Sets an option, or the mode.
    pub fn set(&mut self, id: &Value, params: &Value, how: &str) {
        let Some(at) = self.find(params) else {
            return refuse(id, -32602, "no such session");
        };
        let session = &mut self.made[at];
        let config = params["configId"].as_str();
        match how {
            "refuse" => return refuse(id, -32603, "not\u{202e} now"),
            "sign-in" => return refuse(id, -32000, "Authentication required"),
            "hold" => return self.held.push((id.clone(), params.clone())),
            "ignore" => {}
            "fallback" => {
                let first = session.options["modes"]["availableModes"][0]["id"].clone();
                session.update(&json!({"sessionUpdate": "current_mode_update",
                    "currentModeId": first}));
                session.options["modes"]["currentModeId"] = first;
            }
            _ if config.is_none() => {
                session.options["modes"]["currentModeId"] = params["modeId"].clone();
            }
            _ => {
                let options = session.options["configOptions"].as_array_mut();
                let then = self.then.as_array().into_iter().flatten();
                for option in options.expect("it has options") {
                    if option["id"] == params["configId"] {
                        option["currentValue"] = params["value"].clone();
                    } else if let Some(then) = then.clone().find(|it| it["id"] == option["id"]) {
                        *option = then.clone();
                    }
                }
            }
        }
        let is_whole = config.is_some() && how != "bare";
        let options = &session.options["configOptions"];
        respond(
            id,
            match is_whole {
                true => json!({"configOptions": options}),
                false => json!({}),
            },
        );
        if how == "tell" {
            let mode = &session.options["modes"]["currentModeId"];
            session.update(&json!({"sessionUpdate": "current_mode_update", "currentModeId": mode}));
        }
    }

    pub fn cancel(&mut self, params: &Value) {
        if let Some(at) = self.find(params) {
            let session = &mut self.made[at];
            (session.cancelled, session.holds) = (true, false);
            if !session.stubborn {
                session.lines.clear();
            }
            self.run(at);
        }
    }

    pub fn close(&mut self, id: &Value, params: &Value) {
        self.cancel(params);
        if let Some(at) = self.find(params) {
            self.made[at].is_open = false;
        }
        respond(id, json!({}));
    }

    /// The client answered something. Returns whether a session asked it.
    pub fn answered(&mut self, answer: &Value) -> bool {
        let is_it = |id: &String| answer["id"] == **id;
        let mut sessions = self.made.iter();
        let Some(at) = sessions.position(|it| it.asked.iter().any(is_it)) else {
            return false;
        };
        let session = &mut self.made[at];
        session.asked.retain(|id| !is_it(id));
        session.waits.take_if(|id| is_it(id));
        let answer = answer.get("result").unwrap_or(&answer["error"]);
        session.say("agent_message_chunk", &answer.to_string());
        self.outcomes.push(answer.clone());
        self.run(at);
        true
    }

    fn find(&self, params: &Value) -> Option<usize> {
        let mut sessions = self.made.iter();
        sessions.position(|it| it.is_open && params["sessionId"] == it.id)
    }

    /// Does what the lines of a session say until it holds, asks, or has done them all.
    fn run(&mut self, at: usize) {
        loop {
            let session = &mut self.made[at];
            if session.holds || session.waits.is_some() {
                return;
            }
            let Some(line) = session.lines.pop_front() else {
                return session.answer(None);
            };
            let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
            match word {
                "say" => session.say("agent_message_chunk", rest),
                "think" => session.say("agent_thought_chunk", rest),
                "pieces" => {
                    let (count, text) = rest.split_once(' ').expect("a number and a text");
                    for _ in 0..count.parse::<usize>().expect("a number") {
                        session.say("agent_message_chunk", text);
                    }
                }
                "update" => session.update(&json(rest)),
                "in" => {
                    let (other, update) = rest.split_once(' ').expect("a session and an update");
                    let params = json!({"sessionId": other, "update": json(update)});
                    notify("session/update", params);
                }
                "ask" => {
                    session.ask(json(rest));
                    session.waits = session.asked.last().cloned();
                }
                "also" => session.ask(json(rest)),
                "elicit" => {
                    session.elicit(json(rest));
                    session.waits = session.asked.last().cloned();
                }
                "also-elicit" => session.elicit(json(rest)),
                "complete" => notify("elicitation/complete", json!({"elicitationId": rest})),
                "withdraw" => {
                    let last = session.asked.last().expect("it asked something");
                    notify("$/cancel_request", json!({"requestId": last}));
                }
                "use" => session.use_tool(rest),
                "folder" => session.say("agent_message_chunk", &session.folder.to_string()),
                "links" => session.say("agent_message_chunk", &json!(session.links).to_string()),
                "settle" => {
                    for (id, params) in std::mem::take(&mut self.held) {
                        self.set(&id, &params, "");
                    }
                }
                "answer" => session.answer(None),
                "hold" => session.holds = true,
                "go" => {
                    let other = rest.parse::<usize>().expect("a number") - 1;
                    self.made[other].holds = false;
                    self.run(other);
                }
                "stubborn" => session.stubborn = true,
                "stop" => {
                    session.answer(Some(rest));
                    session.lines.clear();
                }
                "fail" => {
                    if let Some(prompt) = session.prompt.take() {
                        refuse(&prompt, -32603, &rest.replace("\\n", "\n"));
                    }
                    session.lines.clear();
                }
                "print" => eprintln!("{}", "x".repeat(rest.parse().expect("a number"))),
                "write" | "delete" | "rename" => session.change_file(word, rest),
                "exit" => process::exit(3),
                _ => session.say("agent_message_chunk", &line),
            }
        }
    }
}

impl Session {
    fn update(&self, update: &Value) {
        notify(
            "session/update",
            json!({"sessionId": self.id, "update": update}),
        );
    }

    fn say(&self, kind: &str, text: &str) {
        self.update(&json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}));
    }

    fn ask(&mut self, mut call: Value) {
        self.count += 1;
        let id = format!("{}-asks-{}", self.id, self.count);
        let option = |kind: &str, name| json!({"optionId": kind.replace('_', "-"), "kind": kind, "name": name});
        let usual = json!([
            option("allow_once", "Allow once"),
            option("allow_always", "Always allow"),
            option("reject_once", "Reject"),
        ]);
        let its = call.get_mut("options").map(Value::take);
        let options = its.unwrap_or(usual);
        let of = call.get_mut("sessionId").map(Value::take);
        let of = of.unwrap_or_else(|| self.id.clone().into());
        let params = json!({"sessionId": of, "toolCall": call, "options": options});
        send(
            &json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission",
            "params": params}),
        );
        self.asked.push(id);
    }

    fn elicit(&mut self, mut params: Value) {
        self.count += 1;
        let id = format!("{}-asks-{}", self.id, self.count);
        if params["sessionId"].is_null() && params["requestId"].is_null() {
            params["sessionId"] = self.id.clone().into();
        }
        send(
            &json!({"jsonrpc": "2.0", "id": id, "method": "elicitation/create",
            "params": params}),
        );
        self.asked.push(id);
    }

    fn use_tool(&mut self, name: &str) {
        let id = format!("{}-{}", self.id, self.lines.len());
        let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {}});
        let server = &self.params["mcpServers"][0]["serverId"];
        let params = json!({"serverId": server, "requestId": id, "method": "tools/call",
            "params": {"name": name, "arguments": {}, "_meta": meta}});
        send(&json!({"jsonrpc": "2.0", "id": id, "method": "mcp/message", "params": params}));
        self.asked.push(id.clone());
        self.waits = Some(id);
    }

    /// What the tools of an agent do: nothing of it goes through the client.
    fn change_file(&self, what: &str, rest: &str) {
        let folder = Path::new(self.folder.as_str().expect("a folder"));
        let (name, more) = rest.split_once(' ').unwrap_or((rest, ""));
        let path = folder.join(name);
        let done = match what {
            "write" => fs::write(path, more.replace("\\n", "\n")),
            "delete" => fs::remove_file(path),
            _ => fs::rename(path, folder.join(more)),
        };
        done.expect("a file of the folder");
    }

    fn answer(&mut self, reason: Option<&str>) {
        let reason = reason.unwrap_or(if self.cancelled {
            "cancelled"
        } else {
            "end_turn"
        });
        if let Some(prompt) = self.prompt.take() {
            respond(&prompt, json!({"stopReason": reason}));
        }
    }
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("the script has JSON")
}
