//! What the body of a message is: the base protocol of the Debug Adapter Protocol.
//!
//! Every message has a `seq`, a number its sender counts up from 1. A *request* has a
//! command and is owed a *response* naming its `seq`, which succeeded, with a body, or
//! failed. An *event* has a name and no answer. The IDE sends requests and the adapter
//! events, but the adapter asks a few things too (to run a program in a terminal, to start
//! another session).

use std::fmt;

use serde_json::{Map, Value};

use crate::Error;

/// One of the adapter's requests, to answer it.
#[derive(Clone, Debug, PartialEq)]
pub struct RequestId {
    pub(crate) seq: u64,
    /// A response repeats the command it answers.
    pub(crate) command: String,
}

/// A request refused or failed, as its response says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResponseError {
    /// The short form of the error, for programs: `cancelled`, `notStopped`, or the
    /// answerer's own. Empty if it gave none.
    pub message: String,
    /// What else the response carries: for a person, an `error` with a `format` text and
    /// the `variables` to put in it.
    pub body: Value,
}

impl ResponseError {
    /// The answer to a request for a command that is not known.
    pub fn unknown_command(command: &str) -> Self {
        Self {
            message: format!("unknown command {command}"),
            body: Value::Null,
        }
    }
}

/// What a person is told: the text of the body's `error` with its variables filled in,
/// else the short form.
impl fmt::Display for ResponseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let error = &self.body["error"];
        let Some(format) = error["format"].as_str() else {
            return match self.message.as_str() {
                "" => write!(f, "the request failed"),
                message => write!(f, "{message}"),
            };
        };
        let mut text = format.to_string();
        for (name, value) in error["variables"].as_object().into_iter().flatten() {
            let value = value.as_str().map_or_else(|| value.to_string(), Into::into);
            text = text.replace(&format!("{{{name}}}"), &value);
        }
        write!(f, "{text}")
    }
}

/// A message that arrived.
#[derive(Debug, PartialEq)]
pub(crate) enum Message {
    Request {
        id: RequestId,
        arguments: Value,
    },
    Event {
        event: String,
        body: Value,
    },
    /// `request_seq` is `None` when it is not a number: nobody waits for it.
    Response {
        request_seq: Option<u64>,
        result: Result<Value, ResponseError>,
    },
}

impl Message {
    /// Reads the body of a message.
    pub(crate) fn parse(body: &[u8]) -> Result<Self, Error> {
        let malformed = |reason: &str| Error::Malformed(reason.to_string());
        let value: Value = serde_json::from_slice(body)
            .map_err(|error| Error::Malformed(format!("not JSON: {error}")))?;
        let Value::Object(mut fields) = value else {
            return Err(malformed("not a JSON object"));
        };
        let mut take = |name: &str| fields.remove(name).unwrap_or(Value::Null);
        let text = |value: Value, reason: &str| match value {
            Value::String(text) => Ok(text),
            _ => Err(malformed(reason)),
        };
        match take("type").as_str() {
            Some("request") => {
                let seq = take("seq").as_u64();
                let seq = seq.ok_or_else(|| malformed("the seq of a request is not a number"))?;
                let command = text(take("command"), "the command is not a string")?;
                let id = RequestId { seq, command };
                let arguments = take("arguments");
                Ok(Self::Request { id, arguments })
            }
            Some("event") => Ok(Self::Event {
                event: text(take("event"), "the event is not a string")?,
                body: take("body"),
            }),
            Some("response") => {
                let request_seq = take("request_seq").as_u64();
                let (success, body) = (take("success"), take("body"));
                let result = match success.as_bool() {
                    Some(true) => Ok(body),
                    _ => Err(ResponseError {
                        message: take("message").as_str().unwrap_or_default().to_string(),
                        body,
                    }),
                };
                Ok(Self::Response {
                    request_seq,
                    result,
                })
            }
            _ => Err(malformed("the type is not request, response or event")),
        }
    }
}

/// The body of a request. Without arguments (`Null`) the field is left out.
pub(crate) fn request(seq: u64, command: &str, arguments: Value) -> Vec<u8> {
    let mut fields = Map::new();
    fields.insert("seq".into(), seq.into());
    fields.insert("type".into(), "request".into());
    fields.insert("command".into(), command.into());
    if !arguments.is_null() {
        fields.insert("arguments".into(), arguments);
    }
    Value::Object(fields).to_string().into_bytes()
}

/// The body of the response to the adapter's request `id`. A body that is `Null` is left
/// out.
pub(crate) fn response(seq: u64, id: &RequestId, result: Result<Value, ResponseError>) -> Vec<u8> {
    let mut fields = Map::new();
    fields.insert("seq".into(), seq.into());
    fields.insert("type".into(), "response".into());
    fields.insert("request_seq".into(), id.seq.into());
    fields.insert("command".into(), id.command.as_str().into());
    fields.insert("success".into(), result.is_ok().into());
    let body = match result {
        Ok(body) => body,
        Err(error) => {
            fields.insert("message".into(), error.message.into());
            error.body
        }
    };
    if !body.is_null() {
        fields.insert("body".into(), body);
    }
    Value::Object(fields).to_string().into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_failed_response_says_why_for_a_person() {
        let failed = |response: Value| {
            let body = response.to_string();
            let Ok(Message::Response { result, .. }) = Message::parse(body.as_bytes()) else {
                panic!("not a response");
            };
            result.unwrap_err().to_string()
        };
        let base = json!({"seq": 4, "type": "response", "request_seq": 2, "command": "launch"});
        let with = |more: Value| {
            let mut response = base.clone();
            let fields = response.as_object_mut().unwrap();
            fields.extend(more.as_object().unwrap().clone());
            response
        };
        let error = json!({"id": 7, "format": "no {what} at {line}",
            "variables": {"what": "program", "line": 3}});
        let long = with(json!({"success": false, "message": "failed", "body": {"error": error}}));
        assert_eq!(failed(long), "no program at 3");
        let short = with(json!({"success": false, "message": "cancelled"}));
        assert_eq!(failed(short), "cancelled");
        // Without `success` it did not succeed.
        assert_eq!(failed(base.clone()), "the request failed");
    }

    #[test]
    fn what_is_not_a_message_is_refused_with_the_reason() {
        let refused = |body: Value| {
            let error = Message::parse(body.to_string().as_bytes()).unwrap_err();
            error.to_string()
        };
        let reason = "malformed message: the type is not request, response or event";
        assert_eq!(refused(json!({"seq": 1, "type": "notice"})), reason);
        assert_eq!(refused(json!({"seq": 1, "command": "launch"})), reason);
        let reason = "malformed message: the seq of a request is not a number";
        assert_eq!(
            refused(json!({"type": "request", "command": "run"})),
            reason
        );
        let reason = "malformed message: the command is not a string";
        assert_eq!(refused(json!({"seq": 1, "type": "request"})), reason);
        let reason = "malformed message: the event is not a string";
        assert_eq!(
            refused(json!({"seq": 1, "type": "event", "event": 5})),
            reason
        );
        assert!(
            Message::parse(b"{")
                .unwrap_err()
                .to_string()
                .contains("not JSON")
        );
    }
}
