//! Syntax: finding out what the pieces of a text are, with tree-sitter.
//!
//! This crate is a pure model. It knows nothing about windows or files.
//!
//! - `language`: a [`Language`] is a tree-sitter grammar with the query that says what to
//!   highlight; a [`LanguageRegistry`] finds the language of a file by its extension.
//! - `highlight`: [`highlight`] parses a text and gives the spans an editor colours.
//! - `builtin`: the one language that ships inside xmide for now, Rust. Languages are meant
//!   to come from plugins; see decision 5.

mod builtin;
mod highlight;
mod language;

pub use highlight::highlight;
pub use language::{Language, LanguageRegistry};
