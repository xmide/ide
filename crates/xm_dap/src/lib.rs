//! Talking to debug adapters (the Debug Adapter Protocol).
//!
//! This crate is a pure model: it knows nothing about windows.
//!
//! - `message`: what a body is in the protocol: a request, a response or an event.
//! - `connection`: both directions of a conversation, over any reader and writer.
//! - `adapter`: a debug adapter as a process, greeted, told what to debug, and ended.
//!
//! A message is on the wire as a language server's is, a `Content-Length` header and a
//! body, and an adapter's process is run as a server's: both parts are those of `xm_process`.

mod adapter;
mod connection;
mod message;

pub use adapter::{AdapterEvent, AdapterSpec, DebugAdapter, Start};
pub use connection::{Connection, Incoming, RequestError};
pub use message::{RequestId, ResponseError};
pub use xm_process::{Error, Exit, STOP_TIMEOUT, StartError};
