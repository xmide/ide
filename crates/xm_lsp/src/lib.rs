//! Talking to language servers (the Language Server Protocol).
//!
//! This crate is a pure model: it knows nothing about windows, and so far nothing about
//! processes or about what the messages mean either.
//!
//! - `frame`: one message on the wire, a `Content-Length` header and a body.
//! - `message`: what a body is in JSON-RPC 2.0: a request, a notification or a response.
//! - `connection`: both directions of a conversation, over any reader and writer.

mod connection;
mod frame;
mod message;

pub use connection::{Connection, Incoming, RequestError};
pub use frame::{MAX_BODY_SIZE, MAX_HEADER_SIZE, read_frame, write_frame};
pub use message::{RequestId, ResponseError};

use std::{fmt, io};

/// Why a conversation cannot go on.
#[derive(Debug)]
pub enum Error {
    /// Reading or writing failed.
    Io(io::Error),
    /// What arrived is not a message: the reason, for a log.
    Malformed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Malformed(reason) => write!(f, "malformed message: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
