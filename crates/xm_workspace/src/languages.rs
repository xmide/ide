//! Which language a file is written in, by its name.
//!
//! Whoever knows a language (a plugin, from its manifest) registers it in the
//! [`LanguageIdRegistry`] with the names of its files, from which [`language_id`] answers
//! for a file. The IDE has no languages of its own.
//! Only the id is found here: what the files of a language are coloured with is in
//! `grammars.rs`.
//!
//! What has to be known of a language to write in it (what opens a block, besides a
//! bracket, how comments are written, and which brackets and quotes are not closed when typed)
//! is registered there too, and the open files are told it, and which language they are in, for
//! the settings it has.

use std::path::Path;
use std::sync::Arc;

use gpui::{App, Context, Global};
use xm_editor::CommentMarkers;
use xm_icons::ThemeIcon;

use crate::Workspace;

/// Says whether a file with a given name is written in a language, and how closely the name
/// is described: a greater number is a closer description.
type Matcher = Arc<dyn Fn(&str) -> Option<usize> + Send + Sync>;

struct Entry {
    owner: Arc<str>,
    id: Arc<str>,
    matches: Matcher,
}

/// The languages that are known by the names of their files, in registration order.
#[derive(Default)]
pub struct LanguageIdRegistry {
    languages: Vec<Entry>,
    /// What opens a block at the end of a line: whose it is, in which language, and what.
    endings: Vec<(Arc<str>, Arc<str>, String)>,
    /// How comments are written: who says it, of which language, and how.
    comments: Vec<(Arc<str>, Arc<str>, CommentMarkers)>,
    /// The brackets and quotes that are not closed when typed: who says it, of which
    /// language, and which.
    not_closed: Vec<(Arc<str>, Arc<str>, char)>,
}

impl Global for LanguageIdRegistry {}

impl LanguageIdRegistry {
    /// Adds the language `id` as `owner` knows it: `matches` says whether a file with a
    /// given name is written in it, and how closely the name is described. Several owners
    /// can know the same language, each by its own names.
    pub fn register(
        &mut self,
        owner: &str,
        id: &str,
        matches: impl Fn(&str) -> Option<usize> + Send + Sync + 'static,
    ) {
        self.languages.push(Entry {
            owner: owner.into(),
            id: id.into(),
            matches: Arc::new(matches),
        });
    }

    /// As `owner` knows the language `id`, a line that ends with one of `endings` opens a
    /// block, as one that ends with an opening bracket does in any language.
    pub fn indent_after(&mut self, owner: &str, id: &str, endings: &[String]) {
        let endings = endings.iter().cloned();
        self.endings
            .extend(endings.map(|ending| (owner.into(), id.into(), ending)));
    }

    /// As `owner` knows the language `id`, its comments are written with `markers`.
    pub fn comments(&mut self, owner: &str, id: &str, markers: CommentMarkers) {
        if markers != CommentMarkers::default() {
            self.comments.push((owner.into(), id.into(), markers));
        }
    }

    /// As `owner` knows the language `id`, the brackets and quotes in `open` do not bring
    /// their closing one when typed.
    pub fn not_closed(&mut self, owner: &str, id: &str, open: &[char]) {
        let open = open.iter().map(|open| (owner.into(), id.into(), *open));
        self.not_closed.extend(open);
    }

    /// Removes what `owner` registered, as when a plugin is unloaded.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.languages.retain(|entry| &*entry.owner != owner);
        self.endings.retain(|(of, ..)| &**of != owner);
        self.comments.retain(|(of, ..)| &**of != owner);
        self.not_closed.retain(|(of, ..)| &**of != owner);
    }

    /// What opens a block at the end of a line in the language `id`, as any owner says.
    pub fn endings(&self, id: &str) -> Vec<String> {
        let of_language = self.endings.iter().filter(|(_, of, _)| &**of == id);
        of_language.map(|(.., ending)| ending.clone()).collect()
    }

    /// How comments are written in the language `id`: of several owners that say it, the
    /// first one (decision-74).
    pub fn markers(&self, id: &str) -> Option<&CommentMarkers> {
        let mut of_language = self.comments.iter().filter(|(_, of, _)| &**of == id);
        of_language.next().map(|(.., markers)| markers)
    }

    /// The brackets and quotes that are not closed in the language `id`, as any owner says
    /// (decision-75).
    pub fn left_open(&self, id: &str) -> Vec<char> {
        let of_language = self.not_closed.iter().filter(|(_, of, _)| &**of == id);
        of_language.map(|(.., open)| *open).collect()
    }

    /// The language of a file called `name`: the one that describes the name most closely,
    /// and of several that do so equally, the one registered first.
    pub fn for_name(&self, name: &str) -> Option<Arc<str>> {
        let mut best: Option<(usize, &Entry)> = None;
        for entry in &self.languages {
            let Some(closeness) = (entry.matches)(name) else {
                continue;
            };
            if best.is_none_or(|(most, _)| closeness > most) {
                best = Some((closeness, entry));
            }
        }
        best.map(|(_, entry)| entry.id.clone())
    }
}

/// The pictures plugins give the files of their languages, in the order they were given
/// (decision-68).
#[derive(Default)]
pub struct LanguageIcons {
    /// Whose it is, of which language, and the picture.
    icons: Vec<(Arc<str>, Arc<str>, ThemeIcon)>,
}

impl Global for LanguageIcons {}

impl LanguageIcons {
    /// Gives the files of the language `id` the picture `icon`, as `owner` has it.
    pub fn register(&mut self, owner: &str, id: &str, icon: ThemeIcon) {
        self.icons.push((owner.into(), id.into(), icon));
    }

    /// Removes what `owner` registered, as when a plugin is unloaded.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.icons.retain(|(of, ..)| &**of != owner);
    }

    /// The picture of the files of the language `id`: of several, the one given first.
    pub fn for_language(&self, id: &str) -> Option<&ThemeIcon> {
        let mut of_language = self.icons.iter().filter(|(_, of, _)| &**of == id);
        of_language.next().map(|(.., icon)| icon)
    }
}

/// The picture a plugin gives a file called `name`: which language it is in is settled
/// first, by its name, and then that language's picture is looked for.
pub fn language_icon(name: &str, cx: &App) -> Option<ThemeIcon> {
    let language = cx.try_global::<LanguageIdRegistry>()?.for_name(name)?;
    cx.try_global::<LanguageIcons>()?
        .for_language(&language)
        .cloned()
}

/// The id of the language the file at `path` is written in (`rust`), going by its name, as
/// the registered languages say. `None` for a file of no known language.
pub fn language_id(path: &Path, cx: &App) -> Option<Arc<str>> {
    let name = path.file_name()?.to_str()?;
    cx.try_global::<LanguageIdRegistry>()?.for_name(name)
}

impl Workspace {
    /// Tells every open file how its language is written. For when a file is opened or
    /// gets another name, or the languages that are known changed.
    pub(crate) fn tell_languages(&mut self, cx: &mut Context<Self>) {
        for file in &self.open_files {
            let Some(document) = self.document_of(&file.path, cx) else {
                continue;
            };
            let language = language_id(&file.path, cx);
            let known = cx.try_global::<LanguageIdRegistry>().zip(language.as_ref());
            let endings = known.map(|(registry, language)| registry.endings(language));
            let markers = known.and_then(|(registry, language)| registry.markers(language));
            let markers = markers.cloned().unwrap_or_default();
            let not_closed = known.map(|(registry, language)| registry.left_open(language));
            document.update(cx, |document, cx| {
                document.set_indent_after(endings.unwrap_or_default());
                document.set_comments(markers);
                document.set_not_closed(not_closed.unwrap_or_default());
                document.set_language(language, cx);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use xm_text::{HighlightSpan, SyntaxKind};

    use super::*;
    use crate::grammars::{know_rust, rust_grammar};
    use crate::{GrammarRegistry, NotificationCenter, colour_code_blocks, highlight_code};

    /// A matcher for one name ending, as close as the ending is long.
    fn ending(ending: &'static str) -> impl Fn(&str) -> Option<usize> + Send + Sync {
        move |name| name.ends_with(ending).then_some(ending.len())
    }

    #[test]
    fn the_closest_description_of_a_name_says_its_language() {
        let mut registry = LanguageIdRegistry::default();
        registry.register("text", "plain", ending(".txt"));
        registry.register("build", "cmake", ending("CMakeLists.txt"));
        registry.register("build", "make", ending("Makefile"));
        registry.register("other", "note", ending(".txt"));
        let language = |registry: &LanguageIdRegistry, name: &str| {
            registry.for_name(name).map(|id| id.to_string())
        };
        assert_eq!(language(&registry, "CMakeLists.txt").unwrap(), "cmake");
        // Equally close: the first one registered.
        assert_eq!(language(&registry, "notes.txt").unwrap(), "plain");
        assert_eq!(language(&registry, "Makefile").unwrap(), "make");
        assert_eq!(language(&registry, "main.rs"), None);

        registry.unregister_owner("text");
        assert_eq!(language(&registry, "notes.txt").unwrap(), "note");
        registry.unregister_owner("build");
        assert_eq!(language(&registry, "CMakeLists.txt").unwrap(), "note");
        assert_eq!(language(&registry, "Makefile"), None);
    }

    #[gpui::test]
    fn a_file_has_the_language_registered_for_its_name(cx: &mut TestAppContext) {
        let language = |path: &str, cx: &mut TestAppContext| {
            cx.update(|cx| language_id(Path::new(path), cx).map(|id| id.to_string()))
        };
        // Nothing is known at first.
        assert_eq!(language("/p/src/main.rs", cx), None);
        cx.update(|cx| {
            let registry = cx.default_global::<LanguageIdRegistry>();
            registry.register("a", "plain", ending(".txt"));
            registry.register("a", "oxide", ending(".rs"));
        });
        // It goes by the name alone.
        assert_eq!(language("/p/notes.txt", cx).unwrap(), "plain");
        assert_eq!(language("/p/src/main.rs", cx).unwrap(), "oxide");
        assert_eq!(language("/p/x.txt/main.py", cx), None);
        assert_eq!(language("/", cx), None);

        cx.update(|cx| cx.global_mut::<LanguageIdRegistry>().unregister_owner("a"));
        assert_eq!(language("/p/src/main.rs", cx), None);
    }

    #[gpui::test]
    fn code_is_highlighted_in_a_language_by_what_people_call_it(cx: &mut TestAppContext) {
        let highlighted = |language: &str, cx: &mut TestAppContext| {
            cx.update(|cx| highlight_code(language, "fn f() {}", cx))
        };
        assert_eq!(highlighted("rust", cx), None);
        cx.update(know_rust);
        let keyword = HighlightSpan::new(0..2, SyntaxKind::Keyword);
        for name in ["rust", "Rust", "rs"] {
            assert_eq!(highlighted(name, cx).unwrap()[0], keyword, "{name}");
        }
        assert_eq!(highlighted("text", cx), None);
    }

    #[gpui::test]
    fn a_block_of_code_has_its_grammar_loaded_when_it_is_shown(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};
        use xm_markdown::{CodeHighlighter, Markdown};

        let set = Rc::new(Cell::new(0));
        cx.update(|cx| {
            colour_code_blocks(cx);
            let registry = cx.default_global::<GrammarRegistry>();
            registry.register(rust_grammar());
            // One that cannot be loaded.
            let mut broken = rust_grammar();
            (broken.language, broken.language_name) = ("bad".into(), "Bad".into());
            broken.file = "/no/such.wasm".into();
            registry.register(broken);
            let set = set.clone();
            cx.observe_global::<CodeHighlighter>(move |_| set.set(set.get() + 1))
                .detach();
        });
        cx.run_until_parked();
        let notified = |cx: &mut TestAppContext| {
            cx.update(|cx| NotificationCenter::global(cx).read(cx).shown().count())
        };
        let read = |language: &str, cx: &mut TestAppContext| {
            let source = format!("```{language}\nfn f() {{}}\n```");
            cx.update(|cx| Markdown::new(&source, cx))
        };
        let again = |text: &mut Markdown, cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.update(|cx| text.highlight_again(cx))
        };

        // Nobody brings it: nothing happens.
        let before = set.get();
        assert!(!again(&mut read("nobody", cx), cx));
        assert_eq!((set.get(), notified(cx)), (before, 0));
        // Loaded for the block, which is told when it is there. The next one has it at once.
        let mut first = read("rust", cx);
        let plain = first.clone();
        assert!(again(&mut first, cx) && set.get() > before);
        assert!(read("rust", cx) == first && first != plain);
        // Said once, however many blocks there are.
        assert!(!again(&mut read("bad", cx), cx));
        assert!(!again(&mut read("bad", cx), cx));
        assert_eq!(notified(cx), 1);
        // Taken away.
        cx.update(|cx| {
            cx.global_mut::<GrammarRegistry>()
                .unregister_owner("fixture")
        });
        assert!(again(&mut first, cx) && first == plain);
    }
}
