//! Both directions of a conversation with a debug adapter, over any reader and writer.
//!
//! A [`Connection`] has two threads of its own. One writes what is sent, so that sending
//! never waits for the adapter to read. The other reads what arrives: a response goes to
//! whoever sent its request, and everything else, in the order it came, to the one callback
//! the connection was made with. Callbacks run on that reading thread and should hand their
//! work on rather than do it there.
//!
//! The conversation ends when the adapter closes its end or sends something that is not a
//! message. Every request still waiting is then answered with [`RequestError::Closed`], and
//! the callback gets a last [`Incoming::Closed`]. Dropping the connection closes this
//! side's writer once what was sent is written; the reading thread ends when the reader does
//! (for a process, when it exits).

use std::collections::HashMap;
use std::fmt;
use std::io::{BufReader, BufWriter, Read, Write};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use serde_json::Value;
use xm_lsp::{read_frame, write_frame};

use crate::Error;
use crate::message::{self, Message, RequestId, ResponseError};

/// What arrives from the adapter, besides the responses to this side's requests.
#[derive(Debug)]
pub enum Incoming {
    /// A request: to be answered with [`Connection::respond`] and this id.
    Request {
        id: RequestId,
        command: String,
        arguments: Value,
    },
    Event {
        event: String,
        body: Value,
    },
    /// The conversation is over, with the reason unless the adapter just closed. Nothing
    /// comes after this.
    Closed(Option<Error>),
}

/// Why a request got no body.
#[derive(Debug, PartialEq)]
pub enum RequestError {
    /// The adapter answered that it failed.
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

/// A conversation with the debug adapter at the other end of a reader and a writer.
pub struct Connection {
    shared: Arc<Shared>,
}

/// What the connection and its threads share.
struct Shared {
    state: Mutex<State>,
}

struct State {
    /// The `seq` of the last message sent.
    last_seq: u64,
    /// To the writing thread: the bodies of the messages to write. Sent while the state is
    /// held, so they are written in the order of their `seq`.
    outgoing: Sender<Vec<u8>>,
    /// The conversation is over: nothing more will be answered.
    closed: bool,
    /// The requests that have no response yet, by their `seq`.
    waiting: HashMap<u64, OnResponse>,
}

impl Connection {
    /// Starts a conversation: what the adapter sends is read from `reader`, and what is
    /// sent to it is written to `writer`. `on_incoming` is called, on a thread of the
    /// connection, with its events and requests and at last with the end.
    pub fn new(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        mut on_incoming: impl FnMut(Incoming) + Send + 'static,
    ) -> Self {
        let (outgoing, bodies) = mpsc::channel::<Vec<u8>>();
        let state = State {
            last_seq: 0,
            outgoing,
            closed: false,
            waiting: HashMap::new(),
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
        });

        let writing = shared.clone();
        thread::spawn(move || {
            let mut writer = BufWriter::new(writer);
            for body in bodies {
                let written = write_frame(&mut writer, &body).and_then(|()| writer.flush());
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
            let reason = loop {
                let body = match read_frame(&mut reader) {
                    Ok(Some(body)) => body,
                    Ok(None) => break None,
                    Err(error) => break Some(error),
                };
                match Message::parse(&body) {
                    Ok(Message::Response {
                        request_seq,
                        result,
                    }) => reading.answer(request_seq, result),
                    Ok(Message::Request { id, arguments }) => {
                        let command = id.command.clone();
                        on_incoming(Incoming::Request {
                            id,
                            command,
                            arguments,
                        });
                    }
                    Ok(Message::Event { event, body }) => {
                        on_incoming(Incoming::Event { event, body });
                    }
                    Err(error) => break Some(error),
                }
            };
            reading.close();
            on_incoming(Incoming::Closed(reason));
        });

        Self { shared }
    }

    /// Sends a request. Returns at once; `on_response` is called once, on a thread of the
    /// connection, with the body of the response, the error the adapter answered with, or
    /// the news that the conversation ended first. If it is over already, it is called here
    /// and now.
    pub fn request(
        &self,
        command: &str,
        arguments: Value,
        on_response: impl FnOnce(Result<Value, RequestError>) + Send + 'static,
    ) {
        let mut state = self.shared.lock();
        if state.closed {
            drop(state);
            on_response(Err(RequestError::Closed));
            return;
        }
        let seq = state.send(|seq| message::request(seq, command, arguments));
        state.waiting.insert(seq, Box::new(on_response));
    }

    /// Answers the request `id` of the adapter, with a body or an error.
    pub fn respond(&self, id: &RequestId, result: Result<Value, ResponseError>) {
        let mut state = self.shared.lock();
        state.send(|seq| message::response(seq, id, result));
    }

    /// Whether the conversation is over.
    pub fn is_closed(&self) -> bool {
        self.shared.lock().closed
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // The writing thread ends once it has written what was sent: nothing more comes.
        let (ended, _) = mpsc::channel();
        self.shared.lock().outgoing = ended;
    }
}

impl State {
    /// Sends the message `body` makes of the next `seq`, which is returned.
    fn send(&mut self, body: impl FnOnce(u64) -> Vec<u8>) -> u64 {
        self.last_seq += 1;
        // Fails only when the writing thread has ended, and then nobody is listening.
        let _ = self.outgoing.send(body(self.last_seq));
        self.last_seq
    }
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        // Nothing is left half done under this lock, whatever happened to its holder.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Gives a response to the request it is for. A response to nothing that waits (asked
    /// twice, or never) is dropped.
    fn answer(&self, request_seq: Option<u64>, result: Result<Value, ResponseError>) {
        let waiting = request_seq.and_then(|seq| self.lock().waiting.remove(&seq));
        if let Some(on_response) = waiting {
            on_response(result.map_err(RequestError::Response));
        }
    }

    /// The conversation is over: every request still waiting is told.
    fn close(&self) {
        let waiting = {
            let mut state = self.lock();
            state.closed = true;
            std::mem::take(&mut state.waiting)
        };
        // In the order they were sent.
        let mut waiting: Vec<_> = waiting.into_iter().collect();
        waiting.sort_unstable_by_key(|(seq, _)| *seq);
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
        let (to_connection, reader) = pipe();
        let (writer, from_connection) = pipe();
        let (sender, incoming) = channel();
        let connection = Connection::new(reader, writer, move |incoming| {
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
        command: &str,
        arguments: Value,
    ) -> Receiver<Result<Value, RequestError>> {
        let (sender, answer) = channel();
        connection.request(command, arguments, move |result| {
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
        let sent = json!({"seq": 1, "type": "request", "command": "first", "arguments": {"n": 1}});
        assert_eq!(peer.receive().unwrap(), sent);
        let sent = json!({"seq": 2, "type": "request", "command": "second"});
        assert_eq!(peer.receive().unwrap(), sent);
        assert_eq!(peer.receive().unwrap()["seq"], 3);

        // A response nobody waits for is dropped; the others find their request.
        let response = |request_seq: u64, success: bool, more: Value| {
            let mut response = json!({"seq": 1, "type": "response", "command": "any",
                "request_seq": request_seq, "success": success});
            let fields = response.as_object_mut().unwrap();
            fields.extend(more.as_object().unwrap().clone());
            response
        };
        peer.send(response(99, true, json!({"body": "stray"})));
        peer.send(response(3, true, json!({"body": "c"})));
        peer.send(response(1, false, json!({"message": "notStopped"})));
        assert_eq!(third.recv_timeout(WAIT).unwrap(), Ok(json!("c")));
        let refused = first.recv_timeout(WAIT).unwrap().unwrap_err();
        assert_eq!(refused.to_string(), "notStopped");
        // Answered twice: the second answer is dropped too.
        peer.send(response(3, true, json!({"body": "again"})));
        peer.send(response(2, true, json!({})));
        assert_eq!(second.recv_timeout(WAIT).unwrap(), Ok(Value::Null));
        assert!(third.recv_timeout(WAIT).is_err());

        // Dropping the connection closes its side, after what was sent.
        let _ = request(&connection, "disconnect", Value::Null);
        drop(connection);
        assert_eq!(peer.receive().unwrap()["command"], "disconnect");
        assert!(peer.receive().is_none());
    }

    #[test]
    fn what_the_adapter_sends_arrives_in_order_and_its_requests_are_answered() {
        let (connection, mut peer) = connect();
        let event = |seq: u64, line: u64| json!({"seq": seq, "type": "event", "event": "output", "body": {"line": line}});
        peer.send(event(1, 1));
        peer.send(
            json!({"seq": 2, "type": "request", "command": "runInTerminal",
            "arguments": {"args": ["ls"]}}),
        );
        peer.send(json!({"seq": 3, "type": "request", "command": "unknown"}));
        peer.send(event(4, 2));

        let Incoming::Event { event, body } = peer.incoming() else {
            panic!("not an event");
        };
        assert_eq!((event.as_str(), body), ("output", json!({"line": 1})));
        let Incoming::Request {
            id: first,
            command,
            arguments,
        } = peer.incoming()
        else {
            panic!("not a request");
        };
        assert_eq!(command, "runInTerminal");
        assert_eq!(arguments, json!({"args": ["ls"]}));
        let Incoming::Request {
            id: second,
            command,
            arguments,
        } = peer.incoming()
        else {
            panic!("not a request");
        };
        assert_eq!(arguments, Value::Null);
        let Incoming::Event { body, .. } = peer.incoming() else {
            panic!("not an event");
        };
        assert_eq!(body, json!({"line": 2}));

        // Answered in another order than asked, each naming the request it is for, and
        // counted with this side's own messages.
        let asked = request(&connection, "threads", Value::Null);
        assert_eq!(peer.receive().unwrap()["seq"], 1);
        connection.respond(&second, Err(ResponseError::unknown_command(&command)));
        connection.respond(&first, Ok(json!({"processId": 7})));
        let refused = json!({"seq": 2, "type": "response", "request_seq": 3,
            "command": "unknown", "success": false, "message": "unknown command unknown"});
        assert_eq!(peer.receive().unwrap(), refused);
        let answered = json!({"seq": 3, "type": "response", "request_seq": 2,
            "command": "runInTerminal", "success": true, "body": {"processId": 7}});
        assert_eq!(peer.receive().unwrap(), answered);
        assert!(asked.try_recv().is_err());
    }

    #[test]
    fn when_the_adapter_closes_every_waiting_request_is_told() {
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
        // A body that is not of the protocol, after a message that is.
        let (connection, mut peer) = connect();
        let waiting = request(&connection, "launch", Value::Null);
        peer.send(json!({"seq": 1, "type": "event", "event": "initialized"}));
        peer.send_together(&[
            json!(["not", "a", "message"]),
            json!({"seq": 2, "type": "event", "event": "never read"}),
        ]);
        assert!(matches!(peer.incoming(), Incoming::Event { .. }));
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
}
