//! How requests of the Model Context Protocol (`mcp.rs`) travel on the connection with the agent:
//! each is a request `mcp/message` of the agent, with what it asks inside, and is answered with
//! the outcome inside. No connection is opened or closed for it.
//!
//! It is a draft, and has changed more than once. All that is of it is in this file, as it was on
//! 2026-12-26: <https://agentclientprotocol.com/rfds/mcp-over-acp>.

use serde_json::{Value, json};
use xm_process::rpc::{RequestId, ResponseError};

use crate::content::{take, take_text};
use crate::mcp::Outcome;

/// What an agent that can do this says of itself.
pub(crate) const CAPABILITY: &str = "mcpCapabilities.acp";

/// The one method.
pub(crate) const MESSAGE: &str = "mcp/message";

const UNKNOWN_SERVER: i64 = -32002;
const OVERLOADED: i64 = -32004;
const INVALID_PARAMS: i64 = -32602;

/// How large a request may be, in bytes more or less. The arguments of a tool are written by a
/// model, and a line of the connection can have 64 times this.
pub(crate) const MAX_SIZE: usize = 1024 * 1024;

/// What the agent asks of a server.
pub(crate) struct Envelope {
    /// The id the server was declared with.
    pub server: String,
    /// The agent's name for the request, which is not the id of the message it came in.
    pub request: String,
    /// The session it is of, if the agent says it. It cannot before the session is there.
    pub session: Option<String>,
    pub method: String,
    pub params: Value,
}

impl Envelope {
    pub fn read(mut said: Value) -> Result<Self, ResponseError> {
        let mut text = |name: &str| {
            let text = take_text(&mut said, name);
            text.ok_or_else(|| wrong(&format!("{name} is not a text")))
        };
        let (server, request) = (text("serverId")?, text("requestId")?);
        let method = text("method")?;
        let session = match take(&mut said, "sessionId") {
            None | Some(Value::Null) => None,
            Some(Value::String(session)) => Some(session),
            Some(_) => return Err(wrong("sessionId is not a text")),
        };
        let params = take(&mut said, "params").unwrap_or_default();
        if !(params.is_null() || params.is_object()) {
            return Err(wrong("params is not an object"));
        }
        Ok(Self {
            server,
            request,
            session,
            method,
            params,
        })
    }
}

/// The server `id`, as a session is asked for with it. `name` is what the agent shows.
pub(crate) fn declare(id: &str, name: &str) -> Value {
    json!({"type": "acp", "name": name, "serverId": id})
}

/// The answer to an [`Envelope`]. An error of the server is no error of the message.
pub(crate) fn carry(outcome: Outcome) -> Value {
    match outcome {
        Ok(result) => json!({"result": result}),
        Err(error) => json!({"error": error}),
    }
}

/// Refuses a message that is larger than one may be, before anybody has to look at it. Its `id`
/// counts too: it can be a text, and is kept until the answer.
pub(crate) fn check_size(id: &RequestId, said: &Value) -> Result<(), ResponseError> {
    let room = MAX_SIZE.checked_sub(id.to_string().len());
    match room.and_then(|room| room_left(said, room)) {
        Some(_) => Ok(()),
        None => Err(wrong("the request is too large")),
    }
}

/// What is left of `room` after `value`, which is not looked at any further when it is too much.
pub(crate) fn room_left(value: &Value, room: usize) -> Option<usize> {
    // As much as a number may take, or the marks around something.
    let room = room.checked_sub(16)?;
    match value {
        Value::String(text) => room.checked_sub(text.len()),
        Value::Array(items) => items.iter().try_fold(room, |room, it| room_left(it, room)),
        Value::Object(fields) => fields.iter().try_fold(room, |room, (name, it)| {
            room_left(it, room.checked_sub(name.len())?)
        }),
        _ => Some(room),
    }
}

/// The message makes no sense, or names a session that it cannot be of.
pub(crate) fn wrong(message: &str) -> ResponseError {
    error(INVALID_PARAMS, message)
}

/// There is no such server, or not any more.
pub(crate) fn unknown_server() -> ResponseError {
    error(UNKNOWN_SERVER, "there is no such server")
}

/// It may be asked again when others were answered.
pub(crate) fn overloaded() -> ResponseError {
    error(OVERLOADED, "too many requests wait for an answer")
}

pub(crate) fn cancelled() -> ResponseError {
    error(ResponseError::CANCELLED, "cancelled")
}

fn error(code: i64, message: &str) -> ResponseError {
    ResponseError {
        code,
        message: message.into(),
        data: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_without_what_it_needs_is_refused() {
        let good = json!({"serverId": "s", "requestId": "r", "method": "m", "toolCallId": 3,
            "sessionId": null, "params": null});
        let read = Envelope::read(good.clone()).ok().unwrap();
        assert_eq!((read.session, read.params), (None, Value::Null));
        for (name, value) in [
            ("serverId", Value::Null),
            ("requestId", json!(1)),
            ("method", json!(["m"])),
            ("sessionId", json!(1)),
            ("params", json!([1])),
        ] {
            let mut said = good.clone();
            said[name] = value;
            let error = Envelope::read(said).err().expect(name);
            assert_eq!(error.code, -32602);
            assert!(error.message.starts_with(name), "{error}");
        }
        for said in [Value::Null, json!([good]), json!("serverId")] {
            assert!(Envelope::read(said).is_err());
        }
    }

    #[test]
    fn a_message_has_a_size_it_cannot_pass() {
        let id = RequestId::from_value(json!(7)).unwrap();
        let text = |length| json!({"params": {"text": "x".repeat(length)}});
        assert_eq!(check_size(&id, &text(MAX_SIZE - 1000)), Ok(()));
        assert!(check_size(&id, &text(MAX_SIZE)).is_err());
        // Made of a great many small things.
        assert!(check_size(&id, &json!(vec![0; MAX_SIZE / 10])).is_err());
        assert!(check_size(&id, &json!({"x".repeat(MAX_SIZE): 1})).is_err());
        // The two together.
        let id = RequestId::from_value(json!("x".repeat(MAX_SIZE / 2))).unwrap();
        assert_eq!(check_size(&id, &text(MAX_SIZE / 2 - 1000)), Ok(()));
        assert!(check_size(&id, &text(MAX_SIZE / 2)).is_err());
    }
}
