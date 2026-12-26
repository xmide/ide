//! Connections to other machines, made with the system's `ssh` program (decision-54).
//!
//! What works in the user's terminal works here: `~/.ssh/config`, `known_hosts`, agents,
//! jump hosts and keys are ssh's own business. This crate only starts it.
//!
//! - `destination`: the machine to connect to, as the user names it, checked so that no
//!   name can become an option of ssh or a command.
//! - `connection`: one connection to a machine, which everything that uses the machine
//!   shares (ssh's `ControlMaster`), so that only the first authenticates.
//! - `hosts`: the machines the user's ssh configuration names, to offer them.
//! - `left`: the connections of an xmide that crashed, closed by the next one.
//! - `askpass`: what ssh asks while it connects, carried to who can ask the user.
//! - `sftp`: the files of a machine, for a project that is there, over a connection.
//! - `platform`: the parts that depend on the operating system.
//!
//! Everything here waits for ssh: it is to be called away from the UI thread.

mod askpass;
mod connection;
mod destination;
mod hosts;
mod left;
mod platform;
mod programs;
mod sftp;
#[cfg(any(test, feature = "test-server"))]
pub mod test_server;

pub use askpass::{Asker, Question, QuestionKind};
pub use connection::{Cancel, ConnectError, Connection, Ssh, close_all};
pub use destination::{Destination, DestinationError};
pub use hosts::hosts_of;
pub use left::close_left;
pub use programs::{SshPrograms, quoted, terminal_command};
pub use sftp::SftpFiles;
