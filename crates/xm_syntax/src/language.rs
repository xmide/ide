//! Languages: what is needed to highlight the files written in each.

use std::fmt;
use std::sync::OnceLock;

use tree_sitter::{Parser, Query, QueryError, WasmStore, wasmtime};
use xm_text::SyntaxKind;

use crate::pieces::PieceQuery;

/// What is needed to highlight one language.
pub struct Language {
    id: String,
    name: String,
    pub(crate) grammar: tree_sitter::Language,
    /// The highlight query: patterns over the syntax tree, each naming what it matches
    /// (`@keyword`, `@function.method`, ...). These names are called captures.
    pub(crate) query: Query,
    /// The kind each capture of the query is drawn as, by capture index. `None` for names
    /// that have no colour.
    pub(crate) kinds: Vec<Option<SyntaxKind>>,
    /// Which pieces of a text are in another language, if some can be.
    pub(crate) pieces: Option<PieceQuery>,
}

impl Language {
    /// Fails if the query does not fit the grammar.
    fn new(
        id: String,
        name: String,
        grammar: tree_sitter::Language,
        highlight_query: &str,
    ) -> Result<Self, QueryError> {
        let query = Query::new(&grammar, highlight_query)?;
        let kinds = query
            .capture_names()
            .iter()
            .map(|name| kind_of_capture(name))
            .collect();
        Ok(Self {
            id,
            name,
            grammar,
            query,
            kinds,
            pieces: None,
        })
    }

    /// A language whose grammar is a tree-sitter WebAssembly file, as `tree-sitter build
    /// --wasm` makes it. `grammar` is the whole file, and `grammar_name` what the grammar calls itself, which is in the
    /// name of what the file exports (`tree_sitter_<grammar_name>`): often the id, with `_`
    /// for `-`. `highlight_query` is the text of a tree-sitter highlight query for it, usually
    /// the `highlights.scm` that comes with it.
    ///
    /// The grammar is checked and made ready to run here, which takes a while for a large
    /// one: not something to do while the user waits.
    ///
    /// # Errors
    /// If the file is not such a grammar, was made for a tree-sitter this one cannot run,
    /// or the query does not fit it: with the reason.
    pub fn from_wasm(
        id: impl Into<String>,
        name: impl Into<String>,
        grammar_name: &str,
        grammar: &[u8],
        highlight_query: &str,
    ) -> Result<Self, GrammarError> {
        if grammar_name.contains('\0') {
            return Err(GrammarError::Grammar("its name has a NUL in it".into()));
        }
        let mut store = wasm_store().map_err(GrammarError::Grammar)?;
        let loaded = store.load_language(grammar_name, grammar);
        let grammar = loaded.map_err(|error| GrammarError::Grammar(error.message))?;
        // One it cannot parse with is of no use: said now, and not at the first file.
        let mut parser = Parser::new();
        let fits = parser
            .set_wasm_store(store)
            .and_then(|()| parser.set_language(&grammar));
        fits.map_err(|error| GrammarError::Grammar(error.to_string()))?;
        Self::new(id.into(), name.into(), grammar, highlight_query).map_err(GrammarError::Query)
    }

    /// The same language, whose texts can have pieces in other languages: `injection_query`
    /// is the text of a tree-sitter injection query, usually the `injections.scm` that comes
    /// with the grammar.
    ///
    /// # Errors
    /// If the query does not fit the grammar.
    pub fn with_injections(mut self, injection_query: &str) -> Result<Self, GrammarError> {
        let query = Query::new(&self.grammar, injection_query).map_err(GrammarError::Injections)?;
        self.pieces = Some(PieceQuery::new(query));
        Ok(self)
    }

    /// A parser for texts of the language. `None` if its grammar cannot be used (it was
    /// built for another version of tree-sitter).
    pub(crate) fn parser(&self) -> Option<Parser> {
        let mut parser = Parser::new();
        // The grammar runs in a store of the parser's own.
        parser.set_wasm_store(wasm_store().ok()?).ok()?;
        parser.set_language(&self.grammar).ok()?;
        Some(parser)
    }

    /// What the language is called by programs (`rust`), as plugins and language servers
    /// name it.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// What the language is called for the user (`Rust`).
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Why a grammar that is a file could not be made a [`Language`].
#[derive(Debug)]
pub enum GrammarError {
    /// The file is not a grammar this tree-sitter can run.
    Grammar(String),
    /// The highlight query does not fit the grammar.
    Query(QueryError),
    /// The injection query does not fit the grammar.
    Injections(QueryError),
}

impl fmt::Display for GrammarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Grammar(why) => write!(f, "the grammar cannot be used: {why}"),
            Self::Query(error) => write!(f, "the highlight query does not fit it: {error}"),
            Self::Injections(error) => write!(f, "the injection query does not fit it: {error}"),
        }
    }
}

impl std::error::Error for GrammarError {}

/// Somewhere for grammars to run. They all share one engine, which
/// keeps what it compiled; each parser has a store of its own.
fn wasm_store() -> Result<WasmStore, String> {
    static ENGINE: OnceLock<wasmtime::Engine> = OnceLock::new();
    let engine = ENGINE.get_or_init(wasmtime::Engine::default);
    WasmStore::new(engine).map_err(|error| error.message)
}

/// The kind a capture name stands for. Names are dotted, from general to specific
/// (`function.method`, `punctuation.bracket`); only the first part decides.
fn kind_of_capture(name: &str) -> Option<SyntaxKind> {
    Some(match name.split('.').next()? {
        "comment" => SyntaxKind::Comment,
        "keyword" => SyntaxKind::Keyword,
        "string" => SyntaxKind::String,
        "number" => SyntaxKind::Number,
        "constant" | "escape" => SyntaxKind::Constant,
        "type" | "constructor" => SyntaxKind::Type,
        "function" => SyntaxKind::Function,
        "variable" => SyntaxKind::Variable,
        "property" => SyntaxKind::Property,
        "operator" => SyntaxKind::Operator,
        "punctuation" => SyntaxKind::Punctuation,
        "attribute" => SyntaxKind::Attribute,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_names_map_to_kinds_by_their_first_part() {
        assert_eq!(kind_of_capture("keyword"), Some(SyntaxKind::Keyword));
        assert_eq!(
            kind_of_capture("function.method"),
            Some(SyntaxKind::Function)
        );
        assert_eq!(
            kind_of_capture("punctuation.bracket"),
            Some(SyntaxKind::Punctuation)
        );
        assert_eq!(kind_of_capture("constructor"), Some(SyntaxKind::Type));
        assert_eq!(kind_of_capture("label"), None);
        assert_eq!(kind_of_capture(""), None);
    }
}
