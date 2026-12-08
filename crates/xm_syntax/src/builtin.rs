//! The languages that ship inside xmide.
//!
//! Temporary: language support belongs in plugins, and Rust moves to the Rust plugin once
//! plugins can contribute grammars (decision 5). It is here so highlighting can be built and
//! tested before the plugin system exists.

use crate::{Language, LanguageRegistry};

impl LanguageRegistry {
    /// A registry with the built-in languages: Rust (`.rs`).
    pub fn with_builtin_languages() -> Self {
        let mut registry = Self::new();
        let rust = Language::new(
            "rust",
            "Rust",
            tree_sitter_rust::LANGUAGE.into(),
            tree_sitter_rust::HIGHLIGHTS_QUERY,
        )
        .expect("the query that ships with the Rust grammar fits it");
        registry.register(&["rs"], rust);
        registry
    }
}
