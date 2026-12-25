//! What files are coloured with: the grammars plugins bring. The IDE has none of its own.
//!
//! Whoever brings a grammar (a plugin, from its manifest) declares it in the
//! [`GrammarRegistry`], for a language by its id. Nothing is read then: the files are read
//! and the grammar made ready, off the UI thread, when the first file of the language is
//! opened in a text editor, or the first file with a piece in the language, as CSS in HTML,
//! or when the first block of code in it is shown in a hover or in a plugin's view.
//! Until it is, the file is shown as it was: plain, if it was just opened. A grammar that
//! cannot be loaded is reported once, under its owner's name, and the files of its language
//! are plain.
//!
//! Which language a file is in is settled first, by its name (see `languages.rs`). Of
//! several grammars for that language, the one declared first is used. The choice does not
//! depend on whether the grammar works: one that fails is not replaced by another.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use gpui::{App, AppContext, Context, Global, SharedString};
use xm_markdown::{CodeHighlighter, Highlight};
use xm_syntax::{Language, SyntaxTree};
use xm_text::HighlightSpan;

use crate::{LanguageIdRegistry, Notification, NotificationLevel, Workspace, notify};

/// The stack a grammar is loaded with.
const STACK_SIZE: usize = 16 * 1024 * 1024;

/// A language's grammar and what to colour with it, as someone declared them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredGrammar {
    /// Who declared it: a plugin's id.
    pub owner: Arc<str>,
    /// The owner's name for the user, which a problem with the grammar is reported under.
    pub owner_name: SharedString,
    /// The id of the language (`rust`), and what it is called for the user (`Rust`).
    pub language: Arc<str>,
    pub language_name: String,
    /// The grammar, a tree-sitter WebAssembly file, and what it calls itself.
    pub file: PathBuf,
    pub grammar_name: String,
    /// The file with the highlight query.
    pub highlights: PathBuf,
    /// The file with the injection query, which finds the pieces in other languages.
    pub injections: Option<PathBuf>,
}

impl DeclaredGrammar {
    /// Reads the files and makes the grammar ready to use, waiting for it: not for the UI
    /// thread. It is done on a thread of its own: compiling a grammar takes much more of the
    /// stack than is sure to be left on a background thread (512 KB in all on macOS), and
    /// running out of it would end the IDE.
    fn load(self) -> Result<Language, String> {
        let thread = thread::Builder::new()
            .name("grammar".into())
            .stack_size(STACK_SIZE);
        let loading = thread.spawn(move || self.load_here());
        let loading = loading.map_err(|error| format!("no thread to load it: {error}"))?;
        let loaded = loading.join();
        loaded.unwrap_or_else(|_| Err("loading the grammar panicked".into()))
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "a grammar is a file of the IDE or of a plugin, on this machine"
    )]
    fn load_here(&self) -> Result<Language, String> {
        let unreadable = |file: &Path, error| format!("{} cannot be read: {error}", file.display());
        let grammar = fs::read(&self.file).map_err(|error| unreadable(&self.file, error))?;
        let read = |file: &Path| fs::read_to_string(file).map_err(|error| unreadable(file, error));
        let query = read(&self.highlights)?;
        let (id, name) = (&*self.language, &*self.language_name);
        let language = Language::from_wasm(id, name, &self.grammar_name, &grammar, &query);
        let language = match &self.injections {
            Some(file) => {
                let query = read(file)?;
                language.and_then(|language| language.with_injections(&query))
            }
            None => language,
        };
        language.map_err(|error| error.to_string())
    }
}

enum State {
    /// Nothing in the language was opened yet.
    Unused,
    Loading,
    Ready(Arc<Language>),
    /// It could not be loaded. The user was told.
    Failed,
}

struct Entry {
    declared: DeclaredGrammar,
    /// Which declaration it was, to tell it from a later one of the same owner.
    serial: u64,
    state: State,
}

impl Entry {
    fn loaded(&self) -> Option<Arc<Language>> {
        match &self.state {
            State::Ready(language) => Some(language.clone()),
            State::Unused | State::Loading | State::Failed => None,
        }
    }
}

/// The grammars that are declared, in declaration order.
#[derive(Default)]
pub struct GrammarRegistry {
    grammars: Vec<Entry>,
    declared: u64,
}

impl Global for GrammarRegistry {}

impl GrammarRegistry {
    pub fn register(&mut self, declared: DeclaredGrammar) {
        self.declared += 1;
        self.grammars.push(Entry {
            declared,
            serial: self.declared,
            state: State::Unused,
        });
    }

    /// Removes every grammar of `owner`, as when a plugin is unloaded.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.grammars
            .retain(|grammar| &*grammar.declared.owner != owner);
    }

    /// What the language `id` is called for the user, if it has a grammar.
    pub(crate) fn language_name(&self, id: &str) -> Option<&str> {
        self.of_language(id).map(|it| &*it.declared.language_name)
    }

    /// The grammar used for the language `id`: the first one declared.
    fn of_language(&self, id: &str) -> Option<&Entry> {
        let mut grammars = self.grammars.iter();
        grammars.find(|grammar| &*grammar.declared.language == id)
    }
}

/// The declared grammar for a file called `name`.
fn declared_for<'a>(name: &str, cx: &'a App) -> Option<&'a Entry> {
    let id = cx.try_global::<LanguageIdRegistry>()?.for_name(name)?;
    cx.try_global::<GrammarRegistry>()?.of_language(&id)
}

fn declared_for_path<'a>(path: &Path, cx: &'a App) -> Option<&'a Entry> {
    declared_for(path.file_name()?.to_str()?, cx)
}

/// What the file at `path` can be highlighted with as things are, going by its name. Loads
/// nothing: `None` also for a grammar that is not loaded.
pub(crate) fn language_of(path: &Path, cx: &App) -> Option<Arc<Language>> {
    declared_for_path(path, cx)?.loaded()
}

/// The declared grammar of the language people call `language`: its id, its name or the ending
/// of its files (`rust`, `Rust`, `rs`).
fn declared_called<'a>(language: &str, cx: &'a App) -> Option<&'a Entry> {
    let called = |grammar: &&Entry| {
        let declared = &grammar.declared;
        let names = [&*declared.language, &*declared.language_name];
        names.iter().any(|name| name.eq_ignore_ascii_case(language))
    };
    let registry = cx.try_global::<GrammarRegistry>()?;
    let declared = registry.grammars.iter().find(called);
    declared.or_else(|| declared_for(&format!("code.{language}"), cx))
}

/// What the pieces of `code` are, written in the language people call `language` (`rust`,
/// `rs`). `None` if it is not one the IDE can highlight, or not yet: its grammar is loaded if
/// it was not used before, and the [`GrammarRegistry`] changes when it is there.
pub fn highlight_code(language: &str, code: &str, cx: &mut App) -> Option<Vec<HighlightSpan>> {
    highlighter_of(language, cx).map(|highlight| highlight(code))
}

/// The same, to be asked on another thread.
fn highlighter_of(language: &str, cx: &mut App) -> Option<Highlight> {
    let grammar = declared_called(language, cx).map(|grammar| grammar.serial);
    match want_grammar(grammar, cx) {
        Wanted::Known(language) => {
            let language = language?;
            Some(Arc::new(move |code| xm_syntax::highlight(&language, code)))
        }
        Wanted::Loading => None,
    }
}

/// The grammar for the file at `path`, going by its name. `None` if there is none, or not
/// yet: it is loaded if it was not used before, and the [`GrammarRegistry`] changes then.
pub(crate) fn wanted_language(path: &Path, cx: &mut App) -> Option<Arc<Language>> {
    let grammar = declared_for_path(path, cx).map(|grammar| grammar.serial);
    match want_grammar(grammar, cx) {
        Wanted::Known(language) => language,
        Wanted::Loading => None,
    }
}

/// Has the blocks of code in Markdown, in a hover or a plugin's view, coloured as files are,
/// and again when the languages or the grammars that are known change.
pub fn colour_code_blocks(cx: &mut App) {
    fn set(cx: &mut App) {
        cx.set_global(CodeHighlighter(highlighter_of));
    }
    set(cx);
    cx.observe_global::<GrammarRegistry>(set).detach();
    cx.observe_global::<LanguageIdRegistry>(set).detach();
}

/// What an open file, a piece of it or a block of code is to be highlighted with.
enum Wanted {
    /// This, or nothing.
    Known(Option<Arc<Language>>),
    /// A grammar that is being loaded. The [`GrammarRegistry`] changes when it is there.
    Loading,
}

/// What to highlight the open file at `path` with, which starts loading its grammar if this
/// is the first file that needs it.
fn want_language(path: &Path, cx: &mut App) -> Wanted {
    let grammar = declared_for_path(path, cx).map(|grammar| grammar.serial);
    want_grammar(grammar, cx)
}

/// Gives `syntax`, the tree of an open file, the languages of its pieces, and starts loading
/// the grammars that are not. A language nobody has a grammar for is no problem: its pieces
/// are coloured as the text around them.
pub(crate) fn embed_languages(syntax: &mut SyntaxTree, cx: &mut App) {
    let mut asked = BTreeSet::new();
    // A piece can have pieces, which are found once its language is there.
    loop {
        let names = syntax.embedded();
        let mut new = names.difference(&asked).peekable();
        if new.peek().is_none() {
            return;
        }
        for name in new {
            let grammar = declared_called(name, cx).map(|grammar| grammar.serial);
            if let Wanted::Known(language) = want_grammar(grammar, cx) {
                syntax.embed(name, language);
            }
        }
        asked.extend(names);
    }
}

/// The grammar declared as number `serial`, which is loaded if it was not used before.
fn want_grammar(serial: Option<u64>, cx: &mut App) -> Wanted {
    let registry = cx.try_global::<GrammarRegistry>();
    let mut grammars = registry.iter().flat_map(|registry| &registry.grammars);
    let Some(grammar) = grammars.find(|grammar| Some(grammar.serial) == serial) else {
        return Wanted::Known(None);
    };
    match &grammar.state {
        State::Ready(language) => return Wanted::Known(Some(language.clone())),
        State::Failed => return Wanted::Known(None),
        State::Loading => return Wanted::Loading,
        State::Unused => {}
    }
    let (serial, declared) = (grammar.serial, grammar.declared.clone());
    set_state(serial, State::Loading, cx);
    cx.spawn(async move |cx| {
        let (owner, language) = (declared.owner_name.clone(), declared.language_name.clone());
        let loaded = cx.background_spawn(async move { declared.load() }).await;
        let _ = cx.update(|cx| {
            let (state, error) = match loaded {
                Ok(language) => (State::Ready(Arc::new(language)), None),
                Err(error) => (State::Failed, Some(error)),
            };
            // Its owner may be gone by now: then nobody wants to know.
            if set_state(serial, state, cx)
                && let Some(error) = error
            {
                let text = format!("{language} files are shown without colours: {error}");
                notify(Notification::new(NotificationLevel::Error, owner, text), cx);
            }
        });
    })
    .detach();
    Wanted::Loading
}

/// Whether the grammar declared as number `serial` is still there, to be in `state` now.
fn set_state(serial: u64, state: State, cx: &mut App) -> bool {
    let registry = cx.default_global::<GrammarRegistry>();
    let mut grammars = registry.grammars.iter_mut();
    let grammar = grammars.find(|grammar| grammar.serial == serial);
    grammar.map(|grammar| grammar.state = state).is_some()
}

impl Workspace {
    /// Colours the open files whose language, or its grammar, is another than it was. For
    /// when a file is opened or gets another name, and when the languages or the grammars
    /// that are known changed.
    pub(crate) fn sync_colours(&mut self, cx: &mut Context<Self>) {
        let (mut changed, mut with_pieces) = (Vec::new(), Vec::new());
        // Only text editors are coloured: no grammar is loaded for anything else.
        let texts = self.open_files.iter().map(|file| self.text_view(file, cx));
        let texts: Vec<_> = texts.collect();
        for (file, text) in self.open_files.iter_mut().zip(texts) {
            let is_custom = file.custom_editor.is_some() && text.is_none();
            if is_custom || file.format.is_none() {
                continue;
            }
            // The language of a piece of it may be another, or there by now.
            let has_pieces = |syntax: &SyntaxTree| !syntax.embedded().is_empty();
            if file.syntax.as_ref().is_some_and(has_pieces) {
                with_pieces.extend(text);
            }
            let Wanted::Known(language) = want_language(&file.path, cx) else {
                continue;
            };
            if language.as_ref().map(Arc::as_ptr) != file.language.as_ref().map(Arc::as_ptr) {
                file.language = language;
                file.syntax = None;
                changed.push((text, file.views.clone()));
            }
        }
        for (text, views) in changed {
            // None of the old language's colours stay, nor what it says can be folded.
            for &view in &views {
                if let Some(editor) = self.editor_of(view, cx) {
                    editor.update(cx, |editor, cx| {
                        editor.set_highlights(Vec::new(), cx);
                        editor.set_fold_blocks(None, cx);
                    });
                }
            }
            if let Some(view) = text {
                self.highlight_view(view, cx);
            }
        }
        for view in with_pieces {
            self.highlight_view(view, cx);
        }
    }
}

/// The grammar of Rust the tests have.
#[cfg(test)]
pub(crate) fn rust_grammar() -> DeclaredGrammar {
    const FILES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../xm_syntax/tests/fixtures/rust-grammar"
    );
    DeclaredGrammar {
        owner: "fixture".into(),
        owner_name: "Fixture".into(),
        language: "rust".into(),
        language_name: "Rust".into(),
        file: Path::new(FILES).join("rust.wasm"),
        grammar_name: "rust".into(),
        highlights: Path::new(FILES).join("highlights.scm"),
        injections: None,
    }
}

/// Makes Rust known to a test, as a plugin does that brings its grammar, but with the grammar
/// loaded already: once for all the tests. What a test registers itself for the same files
/// comes before it.
#[cfg(test)]
pub(crate) fn know_rust(cx: &mut App) {
    use std::sync::OnceLock;

    static RUST: OnceLock<Arc<Language>> = OnceLock::new();
    let declared = rust_grammar();
    let load = || Arc::new(declared.clone().load().unwrap());
    let rust = RUST.get_or_init(load).clone();
    let registry = cx.default_global::<GrammarRegistry>();
    registry.register(declared);
    registry.grammars.last_mut().unwrap().state = State::Ready(rust);
    let is_rust = |name: &str| name.ends_with(".rs").then_some(0);
    cx.default_global::<LanguageIdRegistry>()
        .register("fixture", "rust", is_rust);
}
