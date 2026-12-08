//! What the body of a message is: JSON-RPC 2.0.
//!
//! A *request* has a method and an id and is owed a *response* with that id, carrying a
//! result or an error. A *notification* has a method and no id, and no answer. Either side
//! sends all three.

use std::fmt;

use serde_json::{Map, Value, json};

use crate::Error;

/// The id the other side gave one of its requests: a number or a string, given back as it
/// came.
#[derive(Clone, Debug, PartialEq)]
pub struct RequestId(pub(crate) Value);

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A request refused or failed, as its response says.
#[derive(Clone, Debug, PartialEq)]
pub struct ResponseError {
    /// One of the protocol's codes, or the answerer's own.
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl ResponseError {
    /// The protocol's code for a method the answerer does not know.
    pub const METHOD_NOT_FOUND: i64 = -32601;

    /// The answer to a request for a method that is not known.
    pub fn method_not_found(method: &str) -> Self {
        Self {
            code: Self::METHOD_NOT_FOUND,
            message: format!("unknown method {method}"),
            data: None,
        }
    }
}

impl fmt::Display for ResponseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (code {})", self.message, self.code)
    }
}

/// A message that arrived.
#[derive(Debug, PartialEq)]
pub(crate) enum Message {
    Request {
        id: RequestId,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// `id` is `None` when it is not one this side could have given: nobody waits for it.
    Response {
        id: Option<u64>,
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
        let id = fields.remove("id");
        let Some(method) = fields.remove("method") else {
            let id = id.as_ref().and_then(Value::as_u64);
            let result = match fields.remove("error") {
                Some(error) => Err(response_error(error)),
                None => Ok(fields.remove("result").unwrap_or(Value::Null)),
            };
            return Ok(Self::Response { id, result });
        };
        let Value::String(method) = method else {
            return Err(malformed("the method is not a string"));
        };
        let params = fields.remove("params").unwrap_or(Value::Null);
        match id {
            None => Ok(Self::Notification { method, params }),
            Some(id @ (Value::Number(_) | Value::String(_))) => Ok(Self::Request {
                id: RequestId(id),
                method,
                params,
            }),
            Some(_) => Err(malformed("the id of a request is not a number or a string")),
        }
    }
}

/// The error of a response, whatever shape it came in: this is for a person to read.
fn response_error(error: Value) -> ResponseError {
    let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
    let message = match error.get("message").and_then(Value::as_str) {
        Some(message) => message.to_string(),
        None => error.to_string(),
    };
    let data = error.get("data").cloned();
    ResponseError {
        code,
        message,
        data,
    }
}

/// The body of a request (with an id) or of a notification. Without parameters (`Null`)
/// the field is left out: some servers refuse a `null` there.
pub(crate) fn call(id: Option<u64>, method: &str, params: Value) -> Vec<u8> {
    let mut fields = Map::new();
    fields.insert("jsonrpc".into(), "2.0".into());
    if let Some(id) = id {
        fields.insert("id".into(), id.into());
    }
    fields.insert("method".into(), method.into());
    if !params.is_null() {
        fields.insert("params".into(), params);
    }
    Value::Object(fields).to_string().into_bytes()
}

/// The body of the response to the other side's request `id`.
pub(crate) fn response(id: &RequestId, result: Result<Value, ResponseError>) -> Vec<u8> {
    let body = match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id.0, "result": result }),
        Err(error) => {
            let mut fields = json!({ "code": error.code, "message": error.message });
            if let Some(data) = error.data {
                fields["data"] = data;
            }
            json!({ "jsonrpc": "2.0", "id": id.0, "error": fields })
        }
    };
    body.to_string().into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> Message {
        Message::parse(body.as_bytes()).unwrap()
    }

    fn reason(body: &str) -> String {
        match Message::parse(body.as_bytes()) {
            Err(Error::Malformed(reason)) => reason,
            other => panic!("parsed {other:?}"),
        }
    }

    #[test]
    fn a_body_is_a_request_a_notification_or_a_response() {
        let request = parse(r#"{"jsonrpc":"2.0","id":"a1","method":"m","params":[1]}"#);
        let expected = Message::Request {
            id: RequestId(json!("a1")),
            method: "m".into(),
            params: json!([1]),
        };
        assert_eq!(request, expected);
        let notification = parse(r#"{"jsonrpc":"2.0","method":"exit"}"#);
        let expected = Message::Notification {
            method: "exit".into(),
            params: Value::Null,
        };
        assert_eq!(notification, expected);

        let response = |id, result| Message::Response { id, result };
        let ok = parse(r#"{"jsonrpc":"2.0","id":7,"result":{"x":1}}"#);
        assert_eq!(ok, response(Some(7), Ok(json!({"x": 1}))));
        // A result of `null` may also be left out.
        assert_eq!(parse(r#"{"id":7}"#), response(Some(7), Ok(Value::Null)));
        let failed = parse(r#"{"id":8,"error":{"code":-32601,"message":"no","data":[2]}}"#);
        let error = ResponseError {
            code: -32601,
            message: "no".into(),
            data: Some(json!([2])),
        };
        assert_eq!(error.to_string(), "no (code -32601)");
        assert_eq!(failed, response(Some(8), Err(error)));
        // To a request that could not be read: an id that is nobody's.
        let nobody = parse(r#"{"id":null,"error":"what?"}"#);
        let Message::Response {
            id: None,
            result: Err(error),
        } = nobody
        else {
            panic!("parsed {nobody:?}");
        };
        assert_eq!((error.code, error.message.as_str()), (0, "\"what?\""));
    }

    #[test]
    fn what_is_not_json_rpc_is_an_error() {
        assert!(reason("{").starts_with("not JSON: "));
        assert_eq!(reason("[]"), "not a JSON object");
        assert_eq!(reason(r#"{"method":1}"#), "the method is not a string");
        let odd_id = reason(r#"{"id":{},"method":"m"}"#);
        assert_eq!(odd_id, "the id of a request is not a number or a string");
    }

    #[test]
    fn bodies_are_written_as_the_protocol_wants_them() {
        // Compared as JSON: the order of the fields is not ours to choose.
        let read = |body: Vec<u8>| serde_json::from_slice::<Value>(&body).unwrap();
        let request = read(call(Some(3), "m", json!({"a": 1})));
        let expected = json!({"jsonrpc": "2.0", "id": 3, "method": "m", "params": {"a": 1}});
        assert_eq!(request, expected);
        // No parameters: no field.
        let notification = read(call(None, "exit", Value::Null));
        assert_eq!(notification, json!({"jsonrpc": "2.0", "method": "exit"}));

        let id = RequestId(json!("a1"));
        assert_eq!(id.to_string(), "\"a1\"");
        // A result is always there, also when it is nothing.
        let ok = read(response(&id, Ok(Value::Null)));
        assert_eq!(ok, json!({"jsonrpc": "2.0", "id": "a1", "result": null}));
        let failed = read(response(&id, Err(ResponseError::method_not_found("m"))));
        let error = json!({"code": -32601, "message": "unknown method m"});
        assert_eq!(
            failed,
            json!({"jsonrpc": "2.0", "id": "a1", "error": error})
        );
    }
}
