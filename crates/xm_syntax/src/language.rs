//! Languages, and which files are written in them.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use tree_sitter::{Parser, Query, QueryError, WasmStore, wasmtime};
use xm_text::SyntaxKind;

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
}

impl Language {
    /// `highlight_query` is the text of a tree-sitter highlight query for `grammar`, usually
    /// the `highlights.scm` that comes with it. Fails if the query does not fit the grammar.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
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
            id: id.into(),
            name: name.into(),
            grammar,
            query,
            kinds,
        })
    }

    /// A language whose grammar is a tree-sitter WebAssembly file, as `tree-sitter build
    /// --wasm` makes it: the form a grammar has when it does not come with xmide. `grammar`
    /// is the whole file, and `grammar_name` what the grammar calls itself, which is in the
    /// name of what the file exports (`tree_sitter_<grammar_name>`): often the id, with `_`
    /// for `-`.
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
        Self::new(id, name, grammar, highlight_query).map_err(GrammarError::Query)
    }

    /// A parser for texts of the language. `None` if its grammar cannot be used (it was
    /// built for another version of tree-sitter).
    pub(crate) fn parser(&self) -> Option<Parser> {
        let mut parser = Parser::new();
        // A grammar that is WebAssembly runs in a store of the parser's own.
        if self.grammar.is_wasm() {
            parser.set_wasm_store(wasm_store().ok()?).ok()?;
        }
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
}

impl fmt::Display for GrammarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Grammar(why) => write!(f, "the grammar cannot be used: {why}"),
            Self::Query(error) => write!(f, "the highlight query does not fit it: {error}"),
        }
    }
}

impl std::error::Error for GrammarError {}

/// Somewhere for grammars that are WebAssembly to run. They all share one engine, which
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

/// The languages xmide knows, found by file extension or by name.
#[derive(Default)]
pub struct LanguageRegistry {
    by_extension: HashMap<String, Arc<Language>>,
    /// By its id and by what it is called for the user, in lower case.
    by_name: HashMap<String, Arc<Language>>,
}

impl LanguageRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes `language` the one for files with these extensions, written without the dot
    /// (`"rs"`). Upper and lower case are the same. An extension registered twice belongs
    /// to the last language, and so does a name.
    pub fn register(&mut self, extensions: &[&str], language: Language) {
        let language = Arc::new(language);
        for name in [language.id(), language.name()] {
            self.by_name.insert(name.to_lowercase(), language.clone());
        }
        for extension in extensions {
            self.by_extension
                .insert(extension.to_lowercase(), language.clone());
        }
    }

    /// The language of a file, going by its extension. `None` if no language has it.
    pub fn for_path(&self, path: impl AsRef<Path>) -> Option<Arc<Language>> {
        let extension = path.as_ref().extension()?.to_str()?.to_lowercase();
        self.by_extension.get(&extension).cloned()
    }

    /// The language people call `name`, as after the fence of a block of code in markdown:
    /// its id, its name, or an extension of its files (`rust`, `Rust`, `rs`). `None` if no
    /// language is called so.
    pub fn for_name(&self, name: &str) -> Option<Arc<Language>> {
        let name = name.to_lowercase();
        let named = self.by_name.get(&name);
        named.or_else(|| self.by_extension.get(&name)).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_the_language_of_its_extension() {
        let registry = LanguageRegistry::with_builtin_languages();
        for path in ["main.rs", "/a/b/lib.rs", "SHOUT.RS", "archive.tar.rs"] {
            let language = registry.for_path(path).unwrap();
            assert_eq!((language.id(), language.name()), ("rust", "Rust"), "{path}");
        }
        for path in ["notes.txt", "rs", "Makefile", ".rs", "main.rs.bak", ""] {
            assert!(registry.for_path(path).is_none(), "{path}");
        }
        assert!(LanguageRegistry::new().for_path("main.rs").is_none());
    }

    #[test]
    fn a_language_is_found_by_what_people_call_it() {
        let mut registry = LanguageRegistry::with_builtin_languages();
        for name in ["rust", "Rust", "RS"] {
            assert_eq!(registry.for_name(name).unwrap().id(), "rust", "{name}");
        }
        for name in ["", "text", "main.rs", ".rs"] {
            assert!(registry.for_name(name).is_none(), "{name}");
        }
        // A name comes before an extension.
        let grammar: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
        let other = Language::new("rs", "Other", grammar, "").unwrap();
        registry.register(&["other"], other);
        assert_eq!(registry.for_name("rs").unwrap().id(), "rs");
        assert_eq!(registry.for_path("main.rs").unwrap().id(), "rust");
    }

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

    #[test]
    fn a_query_that_does_not_fit_the_grammar_is_refused() {
        let grammar: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
        assert!(Language::new("rust", "Rust", grammar.clone(), "(no_such_node) @keyword").is_err());
        assert!(Language::new("rust", "Rust", grammar, "(line_comment) @comment").is_ok());
    }
}
