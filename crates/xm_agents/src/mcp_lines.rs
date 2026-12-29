//! The Model Context Protocol (`mcp.rs`) as a program speaks it on its input and output: each
//! message is a line. This is one conversation, and only what is said in it: who reads and writes
//! the lines is not known here.
//!
//! The client is of 2025-06-18 or 2025-11-25 and greets first, or of 2026-07-28 and says in each
//! request which version it is of. What it opens with decides, as the newest version wants of a
//! server that speaks both:
//! <https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning>. The messages are
//! those of <https://modelcontextprotocol.io/specification/2025-11-25/basic>.

use serde_json::{Map, Value, json};
use xm_process::rpc::mended;

use crate::content::{Content, take};
use crate::mcp::{self, INVALID_PARAMS, Reply, Version, refusal};
use crate::mcp_over_acp::{MAX_SIZE, room_left};
use crate::served::{MAX_WAITING, TOO_MANY};
use crate::tools::{ToolRequestId, ToolSet};

/// Where a client can say in `_meta` which of its sessions a request is for. The protocol has no
/// word for it: this one is what OpenCode writes. Of another client nothing is known.
const SESSION: &str = "ai.opencode/sessionID";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;

/// A conversation with a client that is given `set`.
pub(crate) struct Lines {
    set: ToolSet,
    /// What was agreed, if the client greeted.
    agreed: Option<Version>,
    waiting: Vec<Waiting>,
}

/// A tool is used, and the client waits.
struct Waiting {
    id: ToolRequestId,
    /// The client's id of the request, given back as it came.
    message: Value,
    version: Version,
}

/// What becomes of a line.
#[derive(Debug, PartialEq)]
pub(crate) enum Heard {
    Nothing,
    /// The client does not want an answer any more, if it waited for that.
    Cancelled,
    /// A line to write, without its end.
    Say(String),
    /// A tool of the set is to be used, and [`Lines::answer`] makes the line of what comes out.
    Use {
        tool: String,
        arguments: Map<String, Value>,
        /// The agent's name for its session that asks, whatever it is. Null if it says none.
        session: Value,
    },
}

impl Lines {
    pub fn new(set: ToolSet) -> Self {
        Self {
            set,
            agreed: None,
            waiting: Vec::new(),
        }
    }

    /// Takes a line of the client. If a tool is used for it, the request is `id`.
    pub fn hear(&mut self, line: &[u8], id: ToolRequestId) -> Heard {
        let read = |line: &[u8]| serde_json::from_slice::<Value>(line).ok();
        // Half a character, as JavaScript writes it, is mended as on every other connection.
        let Some(mut said) = read(line).or_else(|| read(&mended(line)?)) else {
            return self.refuse_unnamed(PARSE_ERROR, "The line is not JSON");
        };
        if !said.is_object() {
            // Many in one are of versions before these.
            return self.refuse_unnamed(INVALID_REQUEST, "The line is not one message");
        }
        let is_too_large = room_left(&said, MAX_SIZE).is_none();
        let (message, method) = (take(&mut said, "id"), take(&mut said, "method"));
        let Some(message) = message else {
            // It wants no answer, whatever it is.
            if method.is_some_and(|it| it == "notifications/cancelled") {
                let cancelled = &said["params"]["requestId"];
                self.waiting.retain(|it| it.message != *cancelled);
                return Heard::Cancelled;
            }
            return Heard::Nothing;
        };
        if method.is_none() && (said.get("result").is_some() || said.get("error").is_some()) {
            // An answer, and nothing was asked.
            return Heard::Nothing;
        }
        if !(message.is_string() || message.is_i64() || message.is_u64()) {
            let problem = "The id is not a text or a whole number";
            return self.refuse_unnamed(INVALID_REQUEST, problem);
        }
        let mut params = take(&mut said, "params").unwrap_or_default();
        let session = params.get_mut("_meta").and_then(|it| take(it, SESSION));
        let refused = |code, problem: &str| Reply::Now(Err(refusal(code, problem)));
        let mut version = self.agreed.unwrap_or(Version::July2026);
        let reply = match method {
            _ if is_too_large => refused(INVALID_PARAMS, "The request is too large"),
            _ if self.waiting.iter().any(|it| it.message == message) => {
                refused(INVALID_REQUEST, "The id is of another request")
            }
            Some(Value::String(_)) if !(params.is_null() || params.is_object()) => {
                refused(INVALID_PARAMS, "params is not an object")
            }
            Some(Value::String(method)) if mcp::says_its_version(&params) => {
                version = Version::July2026;
                mcp::reply(&self.set, mcp::WITH_GREETING, &method, params)
            }
            Some(Value::String(method)) => self.reply(&method, params),
            _ => refused(INVALID_REQUEST, "The method is not a text"),
        };
        match reply {
            Reply::Now(outcome) => Heard::Say(write(Some(&message), outcome)),
            Reply::Use { .. } if self.waiting.len() >= MAX_WAITING => {
                let result = mcp::used(version, Err(TOO_MANY.into()));
                Heard::Say(write(Some(&message), Ok(result)))
            }
            Reply::Use { tool, arguments } => {
                self.waiting.push(Waiting {
                    id,
                    message,
                    version,
                });
                Heard::Use {
                    tool,
                    arguments,
                    session: session.unwrap_or_default(),
                }
            }
        }
    }

    /// Whether the client waits for the answer to the request `id`.
    pub fn is_waiting(&self, id: ToolRequestId) -> bool {
        self.waiting.iter().any(|it| it.id == id)
    }

    /// The client is gone, and waits for nothing.
    pub fn end(&mut self) {
        self.waiting.clear();
    }

    /// The line that answers the request `id`, as [`Sessions::answer_tool`] does it. `None` if it
    /// is not wanted any more.
    ///
    /// [`Sessions::answer_tool`]: crate::Sessions::answer_tool
    pub fn answer(
        &mut self,
        id: ToolRequestId,
        answer: Result<Vec<Content>, String>,
    ) -> Option<String> {
        let at = self.waiting.iter().position(|it| it.id == id)?;
        let asked = self.waiting.remove(at);
        let result = mcp::used(asked.version, answer);
        Some(write(Some(&asked.message), Ok(result)))
    }

    /// Reads a request that does not say which version it is of.
    fn reply(&mut self, method: &str, params: Value) -> Reply {
        Reply::Now(match (method, self.agreed) {
            // The one that may come before the greeting.
            ("ping", _) => Ok(json!({})),
            ("initialize", None) => mcp::greet(&params).map(|(version, result)| {
                self.agreed = Some(version);
                result
            }),
            ("initialize", Some(_)) => Err(refusal(INVALID_REQUEST, "It is initialized already")),
            (_, Some(version)) => return mcp::reply_in(version, &self.set, method, params),
            (_, None) => {
                let problem = "Neither was there an initialize, nor is a version in _meta";
                Err(refusal(INVALID_PARAMS, problem))
            }
        })
    }

    /// Refuses what has no id that could be given back. In 2025-06-18 there is no such message.
    fn refuse_unnamed(&self, code: i64, problem: &str) -> Heard {
        match self.agreed {
            Some(Version::June2025) => Heard::Nothing,
            _ => Heard::Say(write(None, Err(refusal(code, problem)))),
        }
    }
}

/// An answer as a line: JSON has no line end inside, unless it is written for a person.
fn write(message: Option<&Value>, outcome: mcp::Outcome) -> String {
    let mut answer = match outcome {
        Ok(result) => json!({"jsonrpc": "2.0", "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "error": error}),
    };
    if let Some(message) = message {
        answer["id"] = message.clone();
    }
    answer.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Tool;

    const META: &str = r#""_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}"#;

    /// With the tools `look`, which takes nothing, and `run`, which needs a `task`.
    fn lines() -> Lines {
        let tool = |name: &str, input| Tool {
            name: name.into(),
            title: name.to_uppercase(),
            description: format!("Does {name}"),
            input,
            only_reads: name == "look",
        };
        let look = json!({"type": "object", "additionalProperties": false});
        let run = json!({"type": "object", "properties": {"task": {"type": "string"}},
            "required": ["task"]});
        Lines::new(ToolSet {
            name: "test".into(),
            tools: vec![tool("look", look), tool("run", run)],
        })
    }

    /// A conversation in which `version` was agreed.
    fn greeted(version: &str) -> Lines {
        let mut lines = lines();
        let result = said(&mut lines, &initialize(version))["result"].take();
        assert_eq!(result["protocolVersion"], version);
        let notified = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(hear(&mut lines, notified), Heard::Nothing);
        lines
    }

    fn initialize(version: &str) -> String {
        let client = json!({"name": "test", "version": "1"});
        let params = json!({"protocolVersion": version, "capabilities": {}, "clientInfo": client});
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": params}).to_string()
    }

    fn call(id: Value, params: Value) -> String {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params}).to_string()
    }

    fn look(id: impl Into<Value>) -> String {
        call(id.into(), json!({"name": "look"}))
    }

    fn hear(lines: &mut Lines, line: &str) -> Heard {
        lines.hear(line.as_bytes(), ToolRequestId(1))
    }

    /// The answer to a line that is answered at once.
    fn said(lines: &mut Lines, line: &str) -> Value {
        match hear(lines, line) {
            Heard::Say(answer) => {
                assert!(!answer.contains('\n'));
                let answer: Value = serde_json::from_str(&answer).unwrap();
                assert_eq!(answer["jsonrpc"], "2.0");
                answer
            }
            other => panic!("no answer to {line:.200}: {other:?}"),
        }
    }

    fn error(lines: &mut Lines, line: &str) -> (Value, i64) {
        let answer = said(lines, line);
        let code = answer["error"]["code"].as_i64();
        (answer["id"].clone(), code.expect("an error"))
    }

    fn is_used(heard: Heard) -> bool {
        matches!(heard, Heard::Use { .. })
    }

    #[test]
    fn a_client_that_greets_is_given_its_version_or_the_newest_of_those() {
        for (wanted, agreed) in [
            ("2025-06-18", "2025-06-18"),
            ("2025-11-25", "2025-11-25"),
            ("2024-11-05", "2025-11-25"),
            ("2026-07-28", "2025-11-25"),
            ("", "2025-11-25"),
        ] {
            let info = json!({"name": "xmide", "version": env!("CARGO_PKG_VERSION")});
            let result = json!({"protocolVersion": agreed, "capabilities": {"tools": {}},
                "serverInfo": info});
            let expected = json!({"jsonrpc": "2.0", "id": 0, "result": result});
            assert_eq!(said(&mut lines(), &initialize(wanted)), expected);
        }
    }

    #[test]
    fn nothing_but_a_ping_goes_before_the_greeting_which_is_one() {
        let mut lines = lines();
        let ping = r#"{"jsonrpc":"2.0","id":"p","method":"ping"}"#;
        let pong = json!({"jsonrpc": "2.0", "id": "p", "result": {}});
        assert_eq!(said(&mut lines, ping), pong);
        assert_eq!(error(&mut lines, &look(1)), (json!(1), -32602));
        let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        assert_eq!(error(&mut lines, list), (json!(2), -32602));
        // One that says no version is none.
        let empty = r#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{}}"#;
        assert_eq!(error(&mut lines, empty), (json!(3), -32602));
        assert_eq!(error(&mut lines, list), (json!(2), -32602));

        said(&mut lines, &initialize("2025-06-18"));
        assert_eq!(said(&mut lines, ping), pong);
        assert!(said(&mut lines, list)["result"]["tools"].is_array());
        // The version stays: in the other one this line has an answer.
        let again = initialize("2025-11-25");
        assert_eq!(error(&mut lines, &again), (json!(0), -32600));
        assert_eq!(hear(&mut lines, "?"), Heard::Nothing);
    }

    #[test]
    fn every_version_has_the_same_tools_and_only_the_newest_says_more() {
        let ask = |lines: &mut Lines, method: &str, params: &str| {
            let line =
                format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#);
            said(lines, &line)["result"].take()
        };
        let mut newest = ask(&mut lines(), "tools/list", &format!("{{{META}}}"));
        let more = newest.as_object_mut().unwrap();
        for name in ["resultType", "ttlMs", "cacheScope", "_meta"] {
            assert!(more.remove(name).is_some(), "{name}");
        }
        assert_eq!(newest["tools"].as_array().unwrap().len(), 2);

        let text = || Ok(vec![Content::Text("seen\nit".into())]);
        for version in ["2025-06-18", "2025-11-25"] {
            let mut lines = greeted(version);
            assert_eq!(ask(&mut lines, "tools/list", "{}"), newest);
            let heard = hear(
                &mut lines,
                &call(
                    json!(1),
                    json!({"name": "run",
                "arguments": {"task": "a"}, "_meta": {"progressToken": 1}}),
                ),
            );
            let arguments = json!({"task": "a"}).as_object().unwrap().clone();
            let tool = "run".to_string();
            let session = Value::Null;
            let expected = Heard::Use {
                tool,
                arguments,
                session,
            };
            assert_eq!(heard, expected);
            let answer = lines.answer(ToolRequestId(1), text()).unwrap();
            assert!(!answer.contains('\n'));
            let content = json!([{"type": "text", "text": "seen\nit"}]);
            let expected = json!({"jsonrpc": "2.0", "id": 1,
                "result": {"content": content, "isError": false}});
            assert_eq!(serde_json::from_str::<Value>(&answer).unwrap(), expected);
            // Once.
            assert_eq!(lines.answer(ToolRequestId(1), text()), None);

            let wrong = json!({"name": "run"});
            let result = said(&mut lines, &call(json!(1), wrong))["result"].take();
            let content = json!([{"type": "text", "text": "The argument \"task\" is missing."}]);
            assert_eq!(result, json!({"content": content, "isError": true}));
            let unknown = call(json!(1), json!({"name": "sudo"}));
            assert_eq!(error(&mut lines, &unknown).1, -32602);
            let discover = r#"{"jsonrpc":"2.0","id":1,"method":"server/discover"}"#;
            assert_eq!(error(&mut lines, discover).1, -32601);
        }
    }

    #[test]
    fn a_client_that_does_not_greet_says_its_version_in_each_request() {
        // Also beside one that did.
        for mut lines in [lines(), greeted("2025-06-18")] {
            let line = |method: &str, meta: &str| {
                let params = format!(r#"{{"name":"look",{meta}}}"#);
                format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#)
            };
            let found = said(&mut lines, &line("server/discover", META))["result"].take();
            let spoken = json!(["2026-07-28", "2025-11-25", "2025-06-18"]);
            assert_eq!(found["supportedVersions"], spoken);
            assert!(is_used(hear(&mut lines, &line("tools/call", META))));
            let answer = lines.answer(ToolRequestId(1), Err("no".into())).unwrap();
            let answer: Value = serde_json::from_str(&answer).unwrap();
            assert_eq!(answer["result"]["resultType"], "complete");
            assert_eq!(answer["result"]["isError"], true);
            // They are gone in this one.
            for method in ["ping", "initialize"] {
                assert_eq!(error(&mut lines, &line(method, META)).1, -32601);
            }
            let later = META.replace("2026-07-28", "2030-01-01");
            let refused = said(&mut lines, &line("ping", &later))["error"].take();
            assert_eq!(refused["code"], -32022);
            // Also those for which it has to greet: it may know no other.
            assert_eq!(refused["data"]["supported"], spoken);
        }
    }

    #[test]
    fn an_id_is_a_text_or_a_whole_number_and_comes_back_as_it_was() {
        let mut lines = greeted("2025-11-25");
        // Two that are not the same.
        for id in [json!(7), json!("7"), json!(-1), json!(u64::MAX), json!("")] {
            assert!(is_used(hear(&mut lines, &look(id.clone()))));
            // One that waits is not used again.
            assert_eq!(error(&mut lines, &look(id.clone())), (id, -32600));
        }
        assert_eq!(lines.waiting.len(), 5);
        let first = lines.answer(ToolRequestId(1), Ok(Vec::new())).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&first).unwrap()["id"], 7);
        for id in [Value::Null, json!(1.5), json!([1]), json!(true)] {
            assert_eq!(error(&mut lines, &look(id)), (Value::Null, -32600));
        }
    }

    #[test]
    fn a_line_that_is_no_request_does_nothing() {
        let mut lines = greeted("2025-11-25");
        let batch = format!("[{},{}]", look(1), look(2));
        for (line, code) in [
            (batch.as_str(), -32600),
            ("[]", -32600),
            ("7", -32600),
            ("{", -32700),
            ("", -32700),
        ] {
            let answer = said(&mut lines, line);
            assert_eq!(answer["error"]["code"], code, "{line}");
            assert!(answer.get("id").is_none());
        }
        assert!(matches!(
            lines.hear(b"\"\xff\"", ToolRequestId(1)),
            Heard::Say(_)
        ));
        for line in [
            r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"look"}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/other","params":3}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":1,"message":"no"}}"#,
        ] {
            assert_eq!(hear(&mut lines, line), Heard::Nothing, "{line}");
        }
        let nothing = r#"{"jsonrpc":"2.0","method":"notifications/cancelled"}"#;
        assert_eq!(hear(&mut lines, nothing), Heard::Cancelled);
        for (line, code) in [
            (r#"{"jsonrpc":"2.0","id":1}"#, -32600),
            (r#"{"jsonrpc":"2.0","id":1,"method":2}"#, -32600),
            (
                r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":[1]}"#,
                -32602,
            ),
            (
                r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#,
                -32601,
            ),
        ] {
            assert_eq!(error(&mut lines, line), (json!(1), code), "{line}");
        }
        assert!(lines.waiting.is_empty());

        // There is no message for it in this version.
        let mut lines = greeted("2025-06-18");
        for line in [batch.as_str(), "{", &look(Value::Null)] {
            assert_eq!(hear(&mut lines, line), Heard::Nothing, "{line}");
        }
    }

    #[test]
    fn a_cancelled_call_has_no_answer() {
        let mut lines = greeted("2025-06-18");
        lines.hear(look(1).as_bytes(), ToolRequestId(1));
        lines.hear(look("1").as_bytes(), ToolRequestId(2));
        let cancel = |id: Value| {
            let params = json!({"requestId": id, "reason": "changed my mind"});
            json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": params})
                .to_string()
        };
        assert_eq!(hear(&mut lines, &cancel(json!(9))), Heard::Cancelled);
        assert_eq!(hear(&mut lines, &cancel(json!(1))), Heard::Cancelled);
        assert_eq!(lines.answer(ToolRequestId(1), Ok(Vec::new())), None);
        assert!(lines.answer(ToolRequestId(2), Ok(Vec::new())).is_some());
    }

    #[test]
    fn there_is_a_limit_to_a_request_and_to_how_many_wait() {
        let mut lines = greeted("2025-11-25");
        let run = |id: Value, length| {
            let arguments = json!({"task": "x".repeat(length)});
            call(id, json!({"name": "run", "arguments": arguments}))
        };
        let large = error(&mut lines, &run(json!("a"), MAX_SIZE));
        assert_eq!(large, (json!("a"), -32602));
        // The id counts too.
        let id = json!("x".repeat(MAX_SIZE / 2));
        assert_eq!(error(&mut lines, &run(id, MAX_SIZE / 2)).1, -32602);

        for id in 0..MAX_WAITING as u64 {
            let line = run(json!(id), MAX_SIZE / 100);
            assert!(is_used(lines.hear(line.as_bytes(), ToolRequestId(id))));
        }
        let result = said(&mut lines, &look("more"))["result"].take();
        assert_eq!(result["isError"], true);
        assert!(result.get("resultType").is_none());
        // What waits for nothing is answered all the same, and there is room after an answer.
        let ping = r#"{"jsonrpc":"2.0","id":"p","method":"ping"}"#;
        assert_eq!(said(&mut lines, ping)["result"], json!({}));
        assert!(lines.answer(ToolRequestId(3), Ok(Vec::new())).is_some());
        assert!(is_used(hear(&mut lines, &look("more"))));
    }

    #[test]
    fn half_a_character_is_mended() {
        let mut lines = greeted("2025-11-25");
        let line = call(
            json!(1),
            json!({"name": "run", "arguments": {"task": "HALF"}}),
        );
        let Heard::Use { arguments, .. } = hear(&mut lines, &line.replace("HALF", "a\\ud83d"))
        else {
            panic!("not used");
        };
        assert_eq!(arguments["task"], "a\u{fffd}");
    }
}
