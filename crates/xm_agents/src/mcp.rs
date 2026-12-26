//! What a server of the Model Context Protocol answers, whatever way the request came: the one
//! that gives a [`ToolSet`]. It is of version 2026-07-28, in which nothing is greeted and each
//! request says by itself which version it is of.
//!
//! <https://modelcontextprotocol.io/specification/2026-07-28>

use serde_json::{Map, Value, json};

use crate::content::{Content, take, take_text};
use crate::tools::{Tool, ToolSet};

/// The one version that is spoken.
const VERSION: &str = "2026-07-28";

/// What a request says of itself, in its `_meta`.
const REQUEST_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
/// What an answer says of who gives it.
const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;

/// How much of a name that the agent made up is said back to it, in letters.
const SAID_BACK: usize = 100;

/// The result of a request, or the error object it is refused with.
pub(crate) type Outcome = Result<Value, Value>;

/// What becomes of a request.
#[derive(Debug, PartialEq)]
pub(crate) enum Reply {
    Now(Outcome),
    /// A tool of the set is to be used, and [`used`] makes the answer of what comes out.
    Use {
        tool: String,
        arguments: Map<String, Value>,
    },
}

/// Reads a request to the server of `set`.
pub(crate) fn reply(set: &ToolSet, method: &str, mut params: Value) -> Reply {
    if let Err(error) = check_version(&params["_meta"]) {
        return Reply::Now(Err(error));
    }
    Reply::Now(match method {
        "server/discover" => Ok(kept(json!({
            "supportedVersions": [VERSION],
            "capabilities": {"tools": {}},
        }))),
        // The list has one page, so no cursor is of it.
        "tools/list" if params["cursor"].is_null() => {
            let tools: Vec<_> = set.tools.iter().map(describe).collect();
            Ok(kept(json!({"tools": tools})))
        }
        "tools/list" => Err(refusal(INVALID_PARAMS, "Unknown cursor")),
        "tools/call" => {
            let name = take_text(&mut params, "name").unwrap_or_default();
            let arguments = match take(&mut params, "arguments") {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(arguments)) => arguments,
                Some(_) => {
                    let error = refusal(INVALID_PARAMS, "The arguments are not an object");
                    return Reply::Now(Err(error));
                }
            };
            match set.tools.iter().find(|it| it.name == name) {
                None => {
                    let message = format!("Unknown tool: {}", start_of(&name));
                    Err(refusal(INVALID_PARAMS, &message))
                }
                // An error that the model sees and can mend, unlike the others.
                Some(tool) => match misfit(&tool.input, &arguments) {
                    Some(problem) => Ok(used(Err(problem))),
                    None => {
                        return Reply::Use {
                            tool: name,
                            arguments,
                        };
                    }
                },
            }
        }
        _ => {
            let message = format!("Method not found: {}", start_of(method));
            Err(refusal(METHOD_NOT_FOUND, &message))
        }
    })
}

/// The result of using a tool: what it gave, or why it could not, for the model to read.
pub(crate) fn used(answer: Result<Vec<Content>, String>) -> Value {
    let (content, is_error) = match answer {
        Ok(content) => (content, false),
        Err(problem) => (vec![Content::Text(problem)], true),
    };
    // The blocks are those of a prompt: that protocol took them from this one.
    let content: Vec<_> = content.iter().filter_map(Content::write).collect();
    complete(json!({"content": content, "isError": is_error}))
}

fn check_version(meta: &Value) -> Result<(), Value> {
    let missing = |name: &str| refusal(INVALID_PARAMS, &format!("There is no {name} in _meta"));
    match meta[REQUEST_VERSION].as_str() {
        None => Err(missing(REQUEST_VERSION)),
        Some(VERSION) if meta[CLIENT_CAPABILITIES].is_object() => Ok(()),
        Some(VERSION) => Err(missing(CLIENT_CAPABILITIES)),
        Some(other) => {
            let mut error = refusal(UNSUPPORTED_VERSION, "Unsupported protocol version");
            error["data"] = json!({"supported": [VERSION], "requested": start_of(other)});
            Err(error)
        }
    }
}

fn describe(tool: &Tool) -> Value {
    json!({
        "name": tool.name,
        "title": tool.title,
        "description": tool.description,
        "inputSchema": tool.input,
        "annotations": {"readOnlyHint": tool.only_reads},
    })
}

/// What is wrong with the names of `arguments`, if something is.
fn misfit(schema: &Value, arguments: &Map<String, Value>) -> Option<String> {
    let is_closed = schema["additionalProperties"] == false;
    let mut names = arguments.keys();
    if let Some(name) = names.find(|name| is_closed && schema["properties"].get(name).is_none()) {
        return Some(format!("There is no argument {:?}.", start_of(name)));
    }
    let required = schema["required"].as_array().into_iter().flatten();
    let mut required = required.filter_map(Value::as_str);
    let missing = required.find(|name| !arguments.contains_key(*name))?;
    Some(format!("The argument {missing:?} is missing."))
}

fn refusal(code: i64, message: &str) -> Value {
    json!({"code": code, "message": message})
}

/// A result that says for how long it may be kept: it may not, as it costs nothing to ask again.
fn kept(mut result: Value) -> Value {
    result["ttlMs"] = 0.into();
    result["cacheScope"] = "private".into();
    complete(result)
}

fn complete(mut result: Value) -> Value {
    let info = json!({"name": "xmide", "version": env!("CARGO_PKG_VERSION")});
    result["resultType"] = "complete".into();
    result["_meta"] = json!({ SERVER_INFO: info });
    result
}

fn start_of(name: &str) -> String {
    name.chars().take(SAID_BACK).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> ToolSet {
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
        ToolSet {
            name: "test".into(),
            tools: vec![tool("look", look), tool("run", run)],
        }
    }

    fn ask(method: &str, mut params: Value) -> Reply {
        params["_meta"] = json!({REQUEST_VERSION: VERSION, CLIENT_CAPABILITIES: {}});
        reply(&set(), method, params)
    }

    fn result(reply: Reply) -> Value {
        match reply {
            Reply::Now(Ok(result)) => result,
            other => panic!("no result: {other:?}"),
        }
    }

    fn error(reply: Reply) -> (i64, String) {
        match reply {
            Reply::Now(Err(error)) => (
                error["code"].as_i64().unwrap(),
                error["message"].as_str().unwrap().into(),
            ),
            other => panic!("no error: {other:?}"),
        }
    }

    #[test]
    fn the_server_says_what_it_is_and_its_tools() {
        let info = json!({"name": "xmide", "version": env!("CARGO_PKG_VERSION")});
        let expected = json!({"resultType": "complete", "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {}}, "ttlMs": 0, "cacheScope": "private",
            "_meta": {"io.modelcontextprotocol/serverInfo": info}});
        assert_eq!(result(ask("server/discover", json!({}))), expected);

        let list = result(ask("tools/list", json!({"cursor": null})));
        assert_eq!(list["resultType"], "complete");
        let look = json!({"name": "look", "title": "LOOK", "description": "Does look",
            "inputSchema": {"type": "object", "additionalProperties": false},
            "annotations": {"readOnlyHint": true}});
        assert_eq!(list["tools"][0], look);
        assert_eq!(list["tools"][1]["annotations"]["readOnlyHint"], false);
        assert_eq!(list["tools"].as_array().unwrap().len(), 2);
        assert!(list.get("nextCursor").is_none());
        assert_eq!(error(ask("tools/list", json!({"cursor": "2"}))).0, -32602);
    }

    #[test]
    fn a_tool_is_used_with_arguments_whose_names_are_right() {
        for params in [
            json!({"name": "look"}),
            json!({"name": "look", "arguments": null}),
        ] {
            let expected = Reply::Use {
                tool: "look".into(),
                arguments: Map::new(),
            };
            assert_eq!(ask("tools/call", params), expected);
        }
        let params = json!({"name": "run", "arguments": {"task": 1, "more": 2}});
        let Reply::Use { tool, arguments } = ask("tools/call", params) else {
            panic!("not used");
        };
        assert_eq!(
            (tool.as_str(), Value::from(arguments)),
            ("run", json!({"task": 1, "more": 2}))
        );

        for (params, problem) in [
            (
                json!({"name": "look", "arguments": {"at": 1}}),
                "There is no argument \"at\".",
            ),
            (json!({"name": "run"}), "The argument \"task\" is missing."),
        ] {
            let result = result(ask("tools/call", params));
            assert_eq!(result["isError"], true);
            assert_eq!(
                result["content"],
                json!([{"type": "text", "text": problem}])
            );
        }
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let long = "x".repeat(100_000);
        for (method, params, code, message) in [
            (
                "tools/call",
                json!({"name": "sudo"}),
                -32602,
                "Unknown tool: sudo",
            ),
            ("tools/call", json!({"name": 7}), -32602, "Unknown tool: "),
            (
                "tools/call",
                json!({"name": "look", "arguments": [1]}),
                -32602,
                "The arguments are not an object",
            ),
            (
                "initialize",
                json!({}),
                -32601,
                "Method not found: initialize",
            ),
        ] {
            assert_eq!(error(ask(method, params)), (code, message.into()));
        }
        assert!(error(ask("tools/call", json!({"name": long}))).1.len() < 200);
        assert!(error(ask(&long, json!({}))).1.len() < 200);
    }

    #[test]
    fn a_request_of_another_version_is_told_which_there_is() {
        // As a client of the versions that greet does it.
        let greeting = json!({"protocolVersion": "2025-11-25", "capabilities": {}});
        for params in [greeting, Value::Null, json!({"_meta": 3})] {
            assert_eq!(error(reply(&set(), "initialize", params)).0, -32602);
        }
        let params = json!({"_meta": {REQUEST_VERSION: VERSION}});
        assert_eq!(error(reply(&set(), "tools/list", params)).0, -32602);
        let params = json!({"_meta": {REQUEST_VERSION: "2030-01-01"}});
        let Reply::Now(Err(error)) = reply(&set(), "tools/list", params) else {
            panic!("answered");
        };
        let data = json!({"supported": ["2026-07-28"], "requested": "2030-01-01"});
        assert_eq!((&error["code"], &error["data"]), (&json!(-32022), &data));
    }
}
