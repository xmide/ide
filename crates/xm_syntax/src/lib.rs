//! Syntax: finding out what the pieces of a text are, with tree-sitter.
//!
//! This crate is a pure model. It knows nothing about windows or files.
//!
//! - `language`: a [`Language`] is a tree-sitter grammar with the query that says what to
//!   highlight. The grammar is a WebAssembly file, which tree-sitter runs in a WebAssembly
//!   runtime of its own. None comes with this crate: plugins bring them (decisions 5 and 57).
//! - `pieces`: the pieces of a text that are in another language, as the CSS in an HTML file,
//!   which a language's injection query finds.
//! - `blocks`: the blocks of a text that can be folded, which every tree tells the same way.
//! - `highlight`: [`highlight`] parses a text and gives the spans an editor colours.
//! - `tree`: a [`SyntaxTree`] does the same for a text that changes, redoing only what an
//!   edit touched.

mod blocks;
mod highlight;
mod language;
mod pieces;
mod tree;

#[cfg(test)]
mod fixture;

pub use highlight::highlight;
pub use language::{GrammarError, Language};
pub use tree::SyntaxTree;
