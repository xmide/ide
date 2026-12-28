//! Both directions of a conversation in JSON-RPC, over any reader and writer.
//!
//! A [`Connection`] has two threads of its own. One writes what is sent, so that sending
//! never waits for the other side to read. The other reads what arrives: a response goes to
//! whoever sent its request, and everything else, in the order it came, to the one callback
//! the connection was made with. Callbacks run on that reading thread and should hand their
//! work on rather than do it there.
//!
//! The conversation ends when the other side closes its end or sends something that is not
//! a message. Every request still waiting is then answered with [`RequestError::Closed`],
//! and the callback gets a last [`Incoming::Closed`]. Dropping the connection closes this
//! side's writer once what was sent is written; the reading thread ends when the reader does
//! (for a process, when it exits).
//!
//! Where each message is a line ([`Framing::Lines`]), one that is not a message is reported
//! ([`Incoming::Broken`]) and skipped instead: some programs print something of their own
//! among the messages, and the next line can be read all the same. If it was a damaged message
//! it is lost: who waits for an answer that was in it waits until the end, and a request of the
//! other side goes unanswered. One kind of damage is common enough to be mended, half of a
//! character that JavaScript wrote.

use std::collections::HashMap;
use std::fmt;
use std::io::{BufReader, BufWriter, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use serde_json::Value;

use crate::rpc_message::{self as message, Message};
use crate::{Error, Framing};

pub use crate::rpc_message::{RequestId, ResponseError, mended};

/// How many lines that are no messages may come one after the other: what prints more is not
/// speaking the protocol, and would be reported without end.
const MAX_BROKEN_LINES: usize = 1000;

/// How many characters of such a line are reported.
const REPORTED_LINE: usize = 200;

/// What arrives from the other side, besides the responses to this side's requests.
#[derive(Debug)]
pub enum Incoming {
    /// A request: to be answered with [`Connection::respond`] and this id.
    Request {
        id: RequestId,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// A line that is not a message was skipped. Only with [`Framing::Lines`].
    Broken {
        /// The line, or how it starts if it is long.
        line: String,
        reason: String,
    },
    /// The conversation is over, with the reason unless the other side just closed. Nothing
    /// comes after this.
    Closed(Option<Error>),
}

/// Why a request got no result.
#[derive(Debug, PartialEq)]
pub enum RequestError {
    /// The other side answered with an error.
    Response(ResponseError),
    /// The conversation ended first, or was over already.
    Closed,
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Response(error) => write!(f, "{error}"),
            Self::Closed => write!(f, "the connection is closed"),
        }
    }
}

impl std::error::Error for RequestError {}

type OnResponse = Box<dyn FnOnce(Result<Value, RequestError>) + Send>;

/// A conversation in JSON-RPC with whoever is at the other end of a reader and a writer.
pub struct Connection {
    shared: Arc<Shared>,
    /// To the writing thread: the bodies of the messages to write, in order.
    /// `None` once nothing more is to be sent.
    outgoing: Mutex<Option<Sender<Vec<u8>>>>,
}

/// What the connection and its threads share.
#[derive(Default)]
struct Shared {
    /// The number of the last request sent.
    last_id: AtomicU64,
    waiting: Mutex<Waiting>,
}

/// The requests that have no response yet.
#[derive(Default)]
struct Waiting {
    /// The conversation is over: nothing more will be answered.
    closed: bool,
    by_id: HashMap<u64, OnResponse>,
}

impl Connection {
    /// Starts a conversation: what the other side sends is read from `reader`, and what is
    /// sent to it is written to `writer`, both as `framing` says. `on_incoming` is called, on a
    /// thread of the connection, with its requests and notifications and at last with the end.
    pub fn new(
        framing: Framing,
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        mut on_incoming: impl FnMut(Incoming) + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let (outgoing, bodies) = mpsc::channel::<Vec<u8>>();

        let writing = shared.clone();
        thread::spawn(move || {
            let mut writer = BufWriter::new(writer);
            for body in bodies {
                let written = framing
                    .write(&mut writer, &body)
                    .and_then(|()| writer.flush());
                if written.is_err() {
                    // Nothing sent from now on arrives, so nothing will be answered.
                    writing.close();
                    return;
                }
            }
        });

        let reading = shared.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(reader);
            // How many lines that are no messages came one after the other.
            let mut broken = 0;
            let reason = loop {
                let body = match framing.read(&mut reader) {
                    Ok(Some(body)) => body,
                    Ok(None) => break None,
                    Err(error) => break Some(error),
                };
                let mut parsed = Message::parse(&body);
                if parsed.is_err()
                    && framing == Framing::Lines
                    && let Some(mended) = message::mended(&body)
                {
                    parsed = Message::parse(&mended);
                }
                let message = match parsed {
                    // JSON that somebody printed reads as this too.
                    Ok(Message::Response { id: None, .. }) if framing == Framing::Lines => {
                        Err(Error::Malformed("an answer to no request".into()))
                    }
                    message => message,
                };
                let message = match message {
                    Ok(message) => message,
                    Err(Error::Malformed(reason))
                        if framing == Framing::Lines && broken < MAX_BROKEN_LINES =>
                    {
                        broken += 1;
                        let line = String::from_utf8_lossy(&body);
                        let line = line.trim_end().chars().take(REPORTED_LINE).collect();
                        on_incoming(Incoming::Broken { line, reason });
                        continue;
                    }
                    Err(error) => break Some(error),
                };
                broken = 0;
                match message {
                    Message::Response { id, result } => reading.answer(id, result),
                    Message::Request { id, method, params } => {
                        on_incoming(Incoming::Request { id, method, params });
                    }
                    Message::Notification { method, params } => {
                        on_incoming(Incoming::Notification { method, params });
                    }
                }
            };
            reading.close();
            on_incoming(Incoming::Closed(reason));
        });

        let outgoing = Mutex::new(Some(outgoing));
        Self { shared, outgoing }
    }

    /// Sends a request. Returns at once; `on_response` is called once, on a thread of the
    /// connection, with the result, the error the other side answered with, or the news that
    /// the conversation ended first. If it is over already, it is called here and now.
    ///
    /// Returns the id the request was sent with, for a protocol that can cancel one.
    pub fn request(
        &self,
        method: &str,
        params: Value,
        on_response: impl FnOnce(Result<Value, RequestError>) + Send + 'static,
    ) -> u64 {
        let id = self.shared.last_id.fetch_add(1, Ordering::Relaxed) + 1;
        {
            let mut waiting = self.shared.lock();
            if waiting.closed {
                drop(waiting);
                on_response(Err(RequestError::Closed));
                return id;
            }
            waiting.by_id.insert(id, Box::new(on_response));
        }
        if !self.send(message::call(Some(id), method, params)) {
            // It is not going to be answered.
            if let Some(on_response) = self.shared.take(id) {
                on_response(Err(RequestError::Closed));
            }
        }
        id
    }

    /// Whether the request with this id has no answer yet.
    pub fn is_waiting(&self, id: u64) -> bool {
        self.shared.lock().by_id.contains_key(&id)
    }

    /// Closes this side's writer, once what was sent is written: nothing is sent from now on.
    /// What the other side still sends is read, answers too.
    pub fn finish(&self) {
        *self.outgoing() = None;
    }

    /// Sends a notification: no answer comes. Returns at once.
    pub fn notify(&self, method: &str, params: Value) {
        self.send(message::call(None, method, params));
    }

    /// Answers the request `id` of the other side, with a result or an error.
    pub fn respond(&self, id: &RequestId, result: Result<Value, ResponseError>) {
        self.send(message::response(id, result));
    }

    /// Whether the conversation is over.
    pub fn is_closed(&self) -> bool {
        self.shared.lock().closed
    }

    /// Returns whether it is going to be written. It is not when the writing thread has ended,
    /// and then nobody is listening, or after [`Self::finish`].
    fn send(&self, body: Vec<u8>) -> bool {
        let outgoing = self.outgoing();
        outgoing.as_ref().is_some_and(|it| it.send(body).is_ok())
    }

    fn outgoing(&self) -> MutexGuard<'_, Option<Sender<Vec<u8>>>> {
        self.outgoing.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        // Nothing is left half done under this lock, whatever happened to its holder.
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives a response to the request it is for. A response to nothing that waits (asked
    /// twice, or never) is dropped.
    fn answer(&self, id: Option<u64>, result: Result<Value, ResponseError>) {
        let waiting = id.and_then(|id| self.take(id));
        if let Some(on_response) = waiting {
            on_response(result.map_err(RequestError::Response));
        }
    }

    fn take(&self, id: u64) -> Option<OnResponse> {
        self.lock().by_id.remove(&id)
    }

    /// The conversation is over: every request still waiting is told.
    fn close(&self) {
        let waiting = {
            let mut waiting = self.lock();
            waiting.closed = true;
            std::mem::take(&mut waiting.by_id)
        };
        // In the order they were sent.
        let mut waiting: Vec<_> = waiting.into_iter().collect();
        waiting.sort_unstable_by_key(|(id, _)| *id);
        for (_, on_response) in waiting {
            on_response(Err(RequestError::Closed));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use serde_json::json;

    use crate::{read_frame, write_frame};

    /// One direction of a pipe in memory: what is written at one end is read at the other,
    /// which waits for it, and sees the end when the writing end is dropped.
    fn pipe() -> (PipeWriter, PipeReader) {
        let (sender, receiver) = channel();
        (PipeWriter(sender), PipeReader(receiver, Vec::new()))
    }

    struct PipeWriter(Sender<Vec<u8>>);
    struct PipeReader(Receiver<Vec<u8>>, Vec<u8>);

    impl Write for PipeWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let sent = self.0.send(bytes.to_vec());
            sent.map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for PipeReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.1.is_empty() {
                // An error here is the writing end dropped: the end of the stream.
                self.1 = self.0.recv().unwrap_or_default();
            }
            let count = self.1.len().min(buffer.len());
            buffer[..count].copy_from_slice(&self.1[..count]);
            self.1.drain(..count);
            Ok(count)
        }
    }

    /// The other side of a connection under test: it writes and reads raw messages.
    struct Peer {
        to_connection: Option<PipeWriter>,
        from_connection: BufReader<PipeReader>,
        /// What the connection handed to its callback, as it came.
        incoming: Receiver<Incoming>,
    }

    fn connect() -> (Connection, Peer) {
        connect_with(Framing::Headers)
    }

    fn connect_with(framing: Framing) -> (Connection, Peer) {
        let (to_connection, reader) = pipe();
        let (writer, from_connection) = pipe();
        let (sender, incoming) = channel();
        let connection = Connection::new(framing, reader, writer, move |incoming| {
            let _ = sender.send(incoming);
        });
        let peer = Peer {
            to_connection: Some(to_connection),
            from_connection: BufReader::new(from_connection),
            incoming,
        };
        (connection, peer)
    }

    impl Peer {
        fn send(&mut self, body: Value) {
            let writer = self.to_connection.as_mut().unwrap();
            write_frame(writer, body.to_string().as_bytes()).unwrap();
        }

        /// Several messages in one write: the connection may close on any of them, and a
        /// write after that fails.
        fn send_together(&mut self, bodies: &[Value]) {
            let mut frames = Vec::new();
            for body in bodies {
                write_frame(&mut frames, body.to_string().as_bytes()).unwrap();
            }
            let writer = self.to_connection.as_mut().unwrap();
            writer.write_all(&frames).unwrap();
        }

        /// The next message the connection wrote. `None` once it has closed its side.
        fn receive(&mut self) -> Option<Value> {
            let body = read_frame(&mut self.from_connection).unwrap()?;
            Some(serde_json::from_slice(&body).unwrap())
        }

        fn incoming(&self) -> Incoming {
            self.incoming.recv_timeout(WAIT).expect("something arrives")
        }

        fn close(&mut self) {
            self.to_connection = None;
        }
    }

    const WAIT: Duration = Duration::from_secs(10);

    /// A request whose answer can be waited for.
    fn request(
        connection: &Connection,
        method: &str,
        params: Value,
    ) -> Receiver<Result<Value, RequestError>> {
        let (sender, answer) = channel();
        connection.request(method, params, move |result| {
            let _ = sender.send(result);
        });
        answer
    }

    #[test]
    fn a_request_gets_its_response_in_whatever_order_they_come() {
        let (connection, mut peer) = connect();
        let first = request(&connection, "first", json!({"n": 1}));
        let second = request(&connection, "second", Value::Null);
        let third = request(&connection, "third", json!([3]));
        let sent = peer.receive().unwrap();
        assert_eq!(
            sent,
            json!({"jsonrpc": "2.0", "id": 1, "method": "first", "params": {"n": 1}})
        );
        assert_eq!(
            peer.receive().unwrap(),
            json!({"jsonrpc": "2.0", "id": 2, "method": "second"})
        );
        assert_eq!(peer.receive().unwrap()["id"], 3);

        // A response nobody waits for is dropped; the others find their request.
        peer.send(json!({"jsonrpc": "2.0", "id": 99, "result": "stray"}));
        peer.send(json!({"jsonrpc": "2.0", "id": 3, "result": "c"}));
        peer.send(json!({"jsonrpc": "2.0", "id": 1, "error": {"code": 5, "message": "no"}}));
        assert_eq!(third.recv_timeout(WAIT).unwrap(), Ok(json!("c")));
        let refused = first.recv_timeout(WAIT).unwrap().unwrap_err();
        assert_eq!(refused.to_string(), "no (code 5)");
        // Answered twice: the second answer is dropped too.
        peer.send(json!({"jsonrpc": "2.0", "id": 3, "result": "again"}));
        peer.send(json!({"jsonrpc": "2.0", "id": 2, "result": null}));
        assert_eq!(second.recv_timeout(WAIT).unwrap(), Ok(Value::Null));
        assert!(third.recv_timeout(WAIT).is_err());

        // Dropping the connection closes its side, after what was sent.
        connection.notify("exit", Value::Null);
        drop(connection);
        assert_eq!(
            peer.receive().unwrap(),
            json!({"jsonrpc": "2.0", "method": "exit"})
        );
        assert!(peer.receive().is_none());
    }

    #[test]
    fn what_the_other_side_sends_arrives_in_order_and_its_requests_are_answered() {
        let (connection, mut peer) = connect();
        peer.send(json!({"jsonrpc": "2.0", "method": "log", "params": {"line": 1}}));
        peer.send(json!({"jsonrpc": "2.0", "id": "r1", "method": "configuration"}));
        peer.send(json!({"jsonrpc": "2.0", "id": 2, "method": "unknown", "params": [1]}));
        peer.send(json!({"jsonrpc": "2.0", "method": "log", "params": {"line": 2}}));

        let Incoming::Notification { method, params } = peer.incoming() else {
            panic!("not a notification");
        };
        assert_eq!((method.as_str(), params), ("log", json!({"line": 1})));
        let Incoming::Request {
            id: first,
            method,
            params,
        } = peer.incoming()
        else {
            panic!("not a request");
        };
        assert_eq!((method.as_str(), params), ("configuration", Value::Null));
        let Incoming::Request {
            id: second, method, ..
        } = peer.incoming()
        else {
            panic!("not a request");
        };
        let Incoming::Notification { params, .. } = peer.incoming() else {
            panic!("not a notification");
        };
        assert_eq!(params, json!({"line": 2}));

        // Answered in another order than asked, each with the id it came with.
        connection.respond(&second, Err(ResponseError::method_not_found(&method)));
        connection.respond(&first, Ok(json!([{"tab": 4}])));
        let refused = json!({"code": -32601, "message": "unknown method unknown"});
        assert_eq!(
            peer.receive().unwrap(),
            json!({"jsonrpc": "2.0", "id": 2, "error": refused})
        );
        let answered = json!({"jsonrpc": "2.0", "id": "r1", "result": [{"tab": 4}]});
        assert_eq!(peer.receive().unwrap(), answered);
    }

    #[test]
    fn when_the_other_side_closes_every_waiting_request_is_told() {
        let (connection, mut peer) = connect();
        let first = request(&connection, "first", Value::Null);
        let second = request(&connection, "second", Value::Null);
        assert!(!connection.is_closed());
        peer.close();
        assert_eq!(first.recv_timeout(WAIT).unwrap(), Err(RequestError::Closed));
        assert_eq!(
            second.recv_timeout(WAIT).unwrap(),
            Err(RequestError::Closed)
        );
        // An orderly end has no reason.
        assert!(matches!(peer.incoming(), Incoming::Closed(None)));
        assert!(connection.is_closed());

        // Asked after the end, a request is answered at once.
        let late = request(&connection, "late", Value::Null);
        assert_eq!(late.try_recv().unwrap(), Err(RequestError::Closed));
    }

    #[test]
    fn something_that_is_not_a_message_ends_the_conversation() {
        // A body that is not JSON-RPC, after a message that is.
        let (connection, mut peer) = connect();
        let waiting = request(&connection, "m", Value::Null);
        peer.send(json!({"jsonrpc": "2.0", "method": "fine"}));
        peer.send_together(&[
            json!(["not", "a", "message"]),
            json!({"jsonrpc": "2.0", "method": "never read"}),
        ]);
        assert!(matches!(peer.incoming(), Incoming::Notification { .. }));
        let Incoming::Closed(Some(reason)) = peer.incoming() else {
            panic!("not closed with a reason");
        };
        assert_eq!(reason.to_string(), "malformed message: not a JSON object");
        assert_eq!(
            waiting.recv_timeout(WAIT).unwrap(),
            Err(RequestError::Closed)
        );
        assert!(
            peer.incoming.recv_timeout(WAIT).is_err(),
            "nothing after the end"
        );

        // Headers that are not headers.
        let (_connection, mut peer) = connect();
        let writer = peer.to_connection.as_mut().unwrap();
        writer.write_all(b"Content-Length: many\r\n\r\n").unwrap();
        let Incoming::Closed(Some(Error::Malformed(reason))) = peer.incoming() else {
            panic!("not closed with a reason");
        };
        assert_eq!(reason, "Content-Length is \"many\"");
    }

    #[test]
    fn a_line_that_is_not_a_message_is_reported_and_skipped() {
        let (connection, mut peer) = connect_with(Framing::Lines);
        let mut print = |lines: &str| {
            let writer = peer.to_connection.as_mut().unwrap();
            writer.write_all(lines.as_bytes()).unwrap();
        };
        let answer = request(&connection, "m", Value::Null);
        print("starting...\r\n\n{\"level\":\"info\"}\n");
        print("{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":\"fine\"}\n");
        assert_eq!(answer.recv_timeout(WAIT).unwrap(), Ok(json!("fine")));
        print(&format!("{}\n", "\u{e9}".repeat(1000)));
        let broken = || match peer.incoming.recv_timeout(WAIT).unwrap() {
            Incoming::Broken { line, reason } => (line, reason),
            other => panic!("not a broken line: {other:?}"),
        };
        let (line, reason) = broken();
        assert_eq!(line, "starting...");
        assert!(reason.starts_with("not JSON: "), "{reason}");
        let expected = (r#"{"level":"info"}"#, "an answer to no request");
        let (line, reason) = broken();
        assert_eq!((line.as_str(), reason.as_str()), expected);
        assert_eq!(broken().0, "\u{e9}".repeat(REPORTED_LINE));
        assert!(!connection.is_closed());

        // One that prints and prints is not speaking the protocol.
        let writer = peer.to_connection.as_mut().unwrap();
        let noise = "y\n".repeat(MAX_BROKEN_LINES + 1);
        writer.write_all(noise.as_bytes()).unwrap();
        for _ in 0..MAX_BROKEN_LINES - 1 {
            assert!(matches!(peer.incoming(), Incoming::Broken { .. }));
        }
        let Incoming::Closed(Some(reason)) = peer.incoming() else {
            panic!("not closed with a reason");
        };
        assert!(reason.to_string().starts_with("malformed message: "));
    }

    #[test]
    fn a_message_with_half_a_character_is_still_a_message() {
        // As JavaScript writes a text that was cut inside an emoji.
        let (connection, mut peer) = connect_with(Framing::Lines);
        let answer = request(&connection, "m", Value::Null);
        let writer = peer.to_connection.as_mut().unwrap();
        let lines = "{\"id\":1,\"result\":\"cut \\ud83d\"}\n\
                     {\"id\":7,\"method\":\"ask\",\"params\":[\"\\ude00\"]}\n";
        writer.write_all(lines.as_bytes()).unwrap();
        assert_eq!(
            answer.recv_timeout(WAIT).unwrap(),
            Ok(json!("cut \u{fffd}"))
        );
        let Incoming::Request { id, params, .. } = peer.incoming() else {
            panic!("not a request");
        };
        assert_eq!(
            (id.to_string().as_str(), params),
            ("7", json!(["\u{fffd}"]))
        );
    }

    #[test]
    fn after_the_last_word_this_side_is_closed_and_the_other_is_still_heard() {
        let (connection, mut peer) = connect();
        let asked = request(&connection, "last", Value::Null);
        connection.finish();
        assert_eq!(peer.receive().unwrap()["method"], "last");
        assert!(peer.receive().is_none());
        // Asked now it would never be sent.
        let late = request(&connection, "late", Value::Null);
        assert_eq!(late.try_recv().unwrap(), Err(RequestError::Closed));
        assert!(connection.is_waiting(1) && !connection.is_waiting(2));
        peer.send(json!({"jsonrpc": "2.0", "id": 1, "result": 7}));
        assert_eq!(asked.recv_timeout(WAIT).unwrap(), Ok(json!(7)));
        assert!(!connection.is_waiting(1));
    }
}
