//! The language the tests of this crate use: Rust, from the files of a grammar.

use std::sync::{Arc, OnceLock};

use crate::Language;

pub(crate) const GRAMMAR: &[u8] = include_bytes!("../tests/fixtures/rust-grammar/rust.wasm");
pub(crate) const QUERY: &str = include_str!("../tests/fixtures/rust-grammar/highlights.scm");

/// Loaded once for all the tests, as it takes a while.
pub(crate) fn rust() -> Arc<Language> {
    static RUST: OnceLock<Arc<Language>> = OnceLock::new();
    let load = || Arc::new(Language::from_wasm("rust", "Rust", "rust", GRAMMAR, QUERY).unwrap());
    RUST.get_or_init(load).clone()
}
