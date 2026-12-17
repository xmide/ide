//! Which language a file is written in, by its name.
//!
//! Whoever knows a language (a plugin, from its manifest) registers it in the
//! [`LanguageIdRegistry`] with the names of its files. [`language_id`] answers for a file
//! from that registry, and then from the languages built into the IDE ([`Languages`]).
//! Only the id is found here: the colours of a file still come from the built-in languages
//! alone (decision-5).

use std::path::Path;
use std::sync::Arc;

use gpui::{App, Global};
use xm_text::HighlightSpan;

use crate::file_tab::{Languages, language_of};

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

    /// Removes what `owner` registered, as when a plugin is unloaded.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.languages.retain(|entry| &*entry.owner != owner);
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

/// The id of the language the file at `path` is written in (`rust`), going by its name:
/// as the registered languages say, and if none of them has such a file, as the languages
/// built into the IDE do. `None` for a file of no known language.
pub fn language_id(path: &Path, cx: &App) -> Option<Arc<str>> {
    let name = path.file_name().and_then(|name| name.to_str());
    let registered = cx
        .try_global::<LanguageIdRegistry>()
        .zip(name)
        .and_then(|(registry, name)| registry.for_name(name));
    registered.or_else(|| language_of(path, cx).map(|language| language.id().into()))
}

/// What the pieces of `code` are, written in the language people call `language` (`rust`,
/// `rs`). `None` if it is not one the IDE can highlight.
pub fn highlight_code(language: &str, code: &str, cx: &App) -> Option<Vec<HighlightSpan>> {
    let language = cx.try_global::<Languages>()?.0.for_name(language)?;
    Some(xm_syntax::highlight(&language, code))
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use xm_text::SyntaxKind;

    use super::*;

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
    fn a_file_has_a_registered_language_or_else_a_built_in_one(cx: &mut TestAppContext) {
        let language = |path: &str, cx: &mut TestAppContext| {
            cx.update(|cx| language_id(Path::new(path), cx).map(|id| id.to_string()))
        };
        // Nothing is known at first.
        assert_eq!(language("/p/src/main.rs", cx), None);
        let highlighted = |language: &str, cx: &mut TestAppContext| {
            cx.update(|cx| highlight_code(language, "fn f() {}", cx))
        };
        assert_eq!(highlighted("rust", cx), None);
        cx.update(|cx| {
            let builtin = xm_syntax::LanguageRegistry::with_builtin_languages();
            cx.set_global(Languages(builtin));
        });
        assert_eq!(language("/p/src/main.rs", cx).unwrap(), "rust");
        assert_eq!(language("/p/notes.txt", cx), None);
        let keyword = HighlightSpan::new(0..2, SyntaxKind::Keyword);
        assert_eq!(highlighted("rs", cx).unwrap()[0], keyword);
        assert_eq!(highlighted("text", cx), None);

        // What is registered comes before what is built in, and goes by the name alone.
        cx.update(|cx| {
            let registry = cx.default_global::<LanguageIdRegistry>();
            registry.register("a", "plain", ending(".txt"));
            registry.register("a", "oxide", ending(".rs"));
        });
        assert_eq!(language("/p/notes.txt", cx).unwrap(), "plain");
        assert_eq!(language("/p/src/main.rs", cx).unwrap(), "oxide");
        assert_eq!(language("/p/x.txt/main.py", cx), None);
        assert_eq!(language("/", cx), None);

        cx.update(|cx| cx.global_mut::<LanguageIdRegistry>().unregister_owner("a"));
        assert_eq!(language("/p/src/main.rs", cx).unwrap(), "rust");
        assert_eq!(language("/p/notes.txt", cx), None);
    }
}
