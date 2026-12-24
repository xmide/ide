//! Talking to language servers (the Language Server Protocol).
//!
//! This crate is a pure model: it knows nothing about windows. The messages themselves are
//! those of the `lsp-types` crate, given out again as [`lsp_types`]. How one is on the wire
//! and how a server's process is run are those of `xm_process`.
//!
//! - `message`: what a body is in JSON-RPC 2.0: a request, a notification or a response.
//! - `connection`: both directions of a conversation, over any reader and writer.
//! - `hover`, `completion`, `signature`, `definition`, `references`, `formatting`, `rename`,
//!   `code_action`: reading a server's answers to those questions.
//! - `diagnostics`: asking what is wrong in a document or in the whole project, of servers
//!   that wait for it.
//! - `configuration`: answering a server that asks for its settings.
//! - `workspace_edit`: reading the changes a server wants made to several files.
//! - `server`: a language server as a process, greeted, and ended.

mod call_hierarchy;
mod code_action;
mod code_lens;
mod completion;
mod configuration;
mod connection;
mod definition;
mod diagnostics;
mod file_operations;
mod folding;
mod formatting;
mod highlight;
mod hover;
mod inlay;
mod message;
mod outline;
mod position;
mod references;
mod rename;
mod semantic;
mod server;
mod signature;
mod symbols;
mod sync;
mod watched_files;
mod workspace_edit;

pub use call_hierarchy::{
    HierarchyItem, calls, hierarchy_items, provides_call_hierarchy, provides_type_hierarchy,
};
pub use code_action::{
    CodeAction, ServerCommand, code_actions, provides_code_actions, resolved_code_action,
    resolves_code_actions, runs_command,
};
pub use code_lens::{
    CodeLens, code_lenses, provides_code_lenses, resolved_code_lens, resolves_code_lenses,
};
pub use completion::{Completed, completion_items, completion_triggers, provides_completion};
pub use configuration::{configuration_answer, settings_over};
pub use connection::{Connection, Incoming, RequestError};
pub use definition::{GoTo, definition_places, file_path};
pub use diagnostics::{
    DiagnosticsAnswer, FileReport, ProjectAnswer, asked_diagnostics, diagnostics_answer,
    diagnostics_params, project_answer, project_params,
};
pub use file_operations::{asks_before_rename, hears_of_rename, rename_files_params};
pub use folding::{folding_ranges, provides_folding_ranges};
pub use formatting::{formatting_edits, provides_formatting};
pub use highlight::{document_highlights, provides_document_highlight};
pub use hover::{HoverText, hover_text, provides_hover};
pub use inlay::{InlayHintFound, inlay_hints, provides_inlay_hints};
pub use lsp_types;
pub use message::{RequestId, ResponseError};
pub use outline::{DocumentSymbolFound, document_symbols, provides_document_symbols};
pub use position::PositionEncoding;
pub use references::{provides_references, reference_places};
pub use rename::{RenameTarget, prepares_rename, provides_rename, rename_target};
pub use semantic::{
    SemanticToken, TOKEN_MODIFIERS, TOKEN_TYPES, modifier_bit, semantic_token_modifiers,
    semantic_token_types, semantic_tokens,
};
pub use server::{LanguageServer, ServerEvent, ServerSpec, file_uri};
pub use signature::{Signature, provides_signature_help, signature_help, signature_triggers};
pub use symbols::{FoundSymbol, provides_workspace_symbols, workspace_symbols};
pub use sync::{SyncedDocument, client_capabilities, difference};
pub use watched_files::FileWatchers;
pub use workspace_edit::{FileOperation, WorkspaceEdit, text_edit_ranges, workspace_edit};
pub use xm_process::{Error, Exit, STOP_TIMEOUT, StartError};
