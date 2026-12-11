//! Talking to debug adapters (the Debug Adapter Protocol).
//!
//! This crate is a pure model: it knows nothing about windows.
//!
//! - `message`: what a body is in the protocol: a request, a response or an event.
//! - `connection`: both directions of a conversation, over any reader and writer.
//! - `adapter`: a debug adapter as a process, greeted, told what to debug, and ended.
//! - `platform`: what of that depends on the operating system.
//!
//! A message is on the wire as a language server's is, a `Content-Length` header and a
//! body, so that part and its [`Error`] are those of `xm_lsp`.

mod adapter;
mod connection;
mod message;
mod platform;

pub use adapter::{AdapterEvent, AdapterSpec, DebugAdapter, Exit, STOP_TIMEOUT, Start, StartError};
pub use connection::{Connection, Incoming, RequestError};
pub use message::{RequestId, ResponseError};
pub use xm_lsp::Error;
