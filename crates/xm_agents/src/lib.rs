//! Talking to coding agents (the Agent Client Protocol, version 1; decision-121).
//!
//! This crate is a pure model: it knows nothing about windows, and no agent by name. Which
//! agents there are is said by plugins; what one can do, by itself when it is connected.
//!
//! - `agent`: an agent as a process, greeted, talked to, and ended.
//! - `greeting`: what is said in the first message, and what the agent answers: its name, what
//!   it can do and how one signs in to it.
//!
//! A message is JSON-RPC on a line of its own. The conversation, and how an agent's process is
//! run, are those of `xm_process`, shared with language servers and debug adapters.

mod agent;
mod greeting;

pub use agent::{Agent, AgentEvent, AgentSpec, Call};
pub use greeting::{AgentDetails, AuthKind, AuthMethod, Implementation, PROTOCOL_VERSION};
pub use xm_process::rpc::{RequestError, RequestId, ResponseError};
pub use xm_process::{Exit, STOP_TIMEOUT, StartError};
