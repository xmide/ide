//! Syntax: finding out what the pieces of a text are, with tree-sitter.
//!
//! This crate is a pure model. It knows nothing about windows or files.
//!
//! - `language`: a [`Language`] is a tree-sitter grammar with the query that says what to
//!   highlight. The grammar is compiled in, or a WebAssembly file ([`Language::from_wasm`]),
//!   which tree-sitter runs in a WebAssembly runtime of its own; a [`LanguageRegistry`] finds the language of a file by its extension,
//!   or of any text by the name of the language.
//! - `highlight`: [`highlight`] parses a text and gives the spans an editor colours.
//! - `tree`: a [`SyntaxTree`] does the same for a text that changes, redoing only what an
//!   edit touched.
//! - `builtin`: the one language that ships inside xmide for now, Rust. Languages are meant
//!   to come from plugins; see decision 5.

mod builtin;
mod highlight;
mod language;
mod tree;

pub use highlight::highlight;
pub use language::{GrammarError, Language, LanguageRegistry};
pub use tree::SyntaxTree;
