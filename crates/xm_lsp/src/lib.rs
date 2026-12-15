//! Talking to language servers (the Language Server Protocol).
//!
//! This crate is a pure model: it knows nothing about windows. The messages themselves are
//! those of the `lsp-types` crate, given out again as [`lsp_types`].
//!
//! - `frame`: one message on the wire, a `Content-Length` header and a body.
//! - `message`: what a body is in JSON-RPC 2.0: a request, a notification or a response.
//! - `connection`: both directions of a conversation, over any reader and writer.
//! - `hover`, `completion`, `definition`, `formatting`, `rename`: reading a server's answers to
//!   those questions.
//! - `workspace_edit`: reading the changes a server wants made to several files.
//! - `server`: a language server as a process, greeted, and ended.
//! - `platform`: what of that depends on the operating system.

mod completion;
mod connection;
mod definition;
mod file_operations;
mod formatting;
mod frame;
mod hover;
mod message;
mod platform;
mod position;
mod rename;
mod server;
mod sync;
mod watched_files;
mod workspace_edit;

pub use completion::{Completed, completion_items, completion_triggers, provides_completion};
pub use connection::{Connection, Incoming, RequestError};
pub use definition::{definition_places, file_path, provides_definition};
pub use file_operations::{asks_before_rename, hears_of_rename, rename_files_params};
pub use formatting::{formatting_edits, provides_formatting};
pub use frame::{MAX_BODY_SIZE, MAX_HEADER_SIZE, read_frame, write_frame};
pub use hover::{hover_text, provides_hover};
pub use lsp_types;
pub use message::{RequestId, ResponseError};
pub use position::PositionEncoding;
pub use rename::{RenameTarget, prepares_rename, provides_rename, rename_target};
pub use server::{
    Exit, LanguageServer, STOP_TIMEOUT, ServerEvent, ServerSpec, StartError, file_uri,
};
pub use sync::{SyncedDocument, client_capabilities};
pub use watched_files::FileWatchers;
pub use workspace_edit::{FileOperation, WorkspaceEdit, text_edit_ranges, workspace_edit};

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
