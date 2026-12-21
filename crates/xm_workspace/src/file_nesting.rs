//! File nesting: files shown under another file of their folder in the Explorer, as
//! `service.part.dart` under `service.dart`. Only how the tree is drawn: nothing moves on
//! disk.
//!
//! The setting `explorer.file_nesting.patterns` names, for a pattern of the parent's name,
//! the patterns of what goes under it. A `*` stands for any text; what the first one of the
//! parent's pattern stood for is `${capture}` in the others:
//!
//! ```toml
//! [explorer.file_nesting]
//! enabled = true
//! patterns = { "*.dart" = ["${capture}.part.dart", "${capture}.g.dart"] }
//! ```
//!
//! There is one level: a file that goes under another has none under itself.

use std::collections::{BTreeMap, HashMap};

use gpui::App;
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};

use crate::Workspace;

pub(crate) const ENABLED_KEY: &str = "explorer.file_nesting.enabled";
pub(crate) const PATTERNS_KEY: &str = "explorer.file_nesting.patterns";

/// What stands in a child's pattern for what the `*` of its parent's stood for.
const CAPTURE: &str = "${capture}";

/// Registers the settings of file nesting.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_file_nesting_settings(
    registry: &mut SettingsRegistry,
) -> Result<(), RegisterError> {
    let settings = [
        (
            ENABLED_KEY,
            Kind::Bool,
            Value::Bool(false),
            "Whether the Explorer shows files under another file of their folder, as \
             explorer.file_nesting.patterns says.",
        ),
        (
            PATTERNS_KEY,
            Kind::Map { lists: true },
            Value::Map(BTreeMap::new()),
            "For the pattern of a file's name, the patterns of the files shown under it. A * \
             is any text, and ${capture} is what the * of the first pattern was: \
             *.dart = ${capture}.part.dart, ${capture}.g.dart",
        ),
    ];
    for (key, kind, default, description) in settings {
        registry.register(Setting {
            key: key.into(),
            kind,
            default,
            description: description.into(),
            per_language: false,
        })?;
    }
    Ok(())
}

/// Which files go under which: the patterns of the parents, each with those of its children.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileNesting(Vec<(String, Vec<String>)>);

impl FileNesting {
    /// What a map of the settings says. What is not a list in it says nothing.
    pub(crate) fn new(patterns: &BTreeMap<String, Value>) -> Self {
        let rule = |(parent, children): (&String, &Value)| match children {
            Value::List(children) if !children.is_empty() => {
                Some((parent.clone(), children.clone()))
            }
            _ => None,
        };
        Self(patterns.iter().filter_map(rule).collect())
    }

    /// Whether no file goes under another.
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// For each of `names`, the names of the files of one folder, which of them it goes
    /// under, if any: the first, in their order, that names it. A file that goes under
    /// another has none under itself, and none goes under a file that is not there.
    pub(crate) fn parents(&self, names: &[&str]) -> Vec<Option<usize>> {
        let by_name: HashMap<&str, usize> = names.iter().copied().zip(0..).collect();
        // Every file that names each one as its child.
        let mut named_by = vec![Vec::new(); names.len()];
        for (parent, name) in names.iter().enumerate() {
            let rules = self
                .0
                .iter()
                .filter_map(|(pattern, children)| Some((capture(pattern, name)?, children)));
            for (captured, children) in rules {
                for child in children {
                    let child = child.replace(CAPTURE, captured);
                    match child.contains('*') {
                        // One name: no need to try them all.
                        false => named_by[parent].extend(by_name.get(child.as_str())),
                        true => {
                            let all = names.iter().enumerate();
                            let found = all.filter(|(_, name)| capture(&child, name).is_some());
                            named_by[parent].extend(found.map(|(at, _)| at));
                        }
                    }
                }
            }
        }
        let mut parents: Vec<Vec<usize>> = vec![Vec::new(); names.len()];
        for (parent, children) in named_by.iter().enumerate() {
            for &child in children.iter().filter(|child| **child != parent) {
                parents[child].push(parent);
            }
        }
        let is_child = |at: &usize| !parents[*at].is_empty();
        let parent = |of: &Vec<usize>| of.iter().copied().find(|at| !is_child(at));
        parents.iter().map(parent).collect()
    }
}

/// What the first `*` of `pattern` stands for in `name`, if the name is of the pattern;
/// nothing, if the pattern has no `*`.
pub(crate) fn capture<'a>(pattern: &str, name: &'a str) -> Option<&'a str> {
    let Some((start, rest)) = pattern.split_once('*') else {
        return (pattern == name).then_some("");
    };
    let after = name.strip_prefix(start)?;
    // The shortest text that leaves the rest of the pattern something it matches.
    let mut ends = after.char_indices().map(|(at, _)| at).chain([after.len()]);
    let end = ends.find(|end| capture(rest, &after[*end..]).is_some())?;
    Some(&after[..end])
}

impl Workspace {
    /// The file nesting of the settings, in the open folder: none while it is off.
    pub(crate) fn file_nesting(&self, cx: &App) -> FileNesting {
        let project = self.settings_project.as_deref();
        let Some(settings) = Settings::global(cx) else {
            return FileNesting::default();
        };
        let settings = settings.read(cx);
        match settings.get::<bool>(ENABLED_KEY, project) {
            Some(true) => FileNesting::new(&settings.map(PATTERNS_KEY, project)),
            _ => FileNesting::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nesting(rules: &[(&str, &[&str])]) -> FileNesting {
        let list = |all: &[&str]| Value::List(all.iter().map(|one| (*one).into()).collect());
        let rules = rules
            .iter()
            .map(|(parent, children)| ((*parent).to_owned(), list(children)));
        FileNesting::new(&rules.collect())
    }

    #[test]
    fn a_pattern_gives_what_its_first_star_stands_for() {
        assert_eq!(capture("*.dart", "a.g.dart"), Some("a.g"));
        assert_eq!(capture("*.dart", ".dart"), Some(""));
        assert_eq!(capture("*.dart", "a.dart.md"), None);
        assert_eq!(capture("package.json", "package.json"), Some(""));
        assert_eq!(capture("package.json", "package.jsonc"), None);
        assert_eq!(capture("a*.b*.c", "a1.b2.b3.c"), Some("1"));
        assert_eq!(capture("*", "añ"), Some("añ"));
        assert_eq!(capture("ñ*x", "ñéx"), Some("é"));
    }

    #[test]
    fn the_files_of_a_folder_go_under_the_first_that_names_them() {
        let dart = nesting(&[
            ("*.dart", &["${capture}.part.dart", "${capture}.g.dart"]),
            ("package.json", &["package-lock.json", ".npm*"]),
            ("empty", &[]),
        ]);
        assert!(!dart.is_empty());
        let names = [
            ".npmrc",
            "a.dart",
            "a.g.dart",
            "b.g.dart",
            "package-lock.json",
            "package.json",
            "service.dart",
            "service.part.dart",
        ];
        let under: Vec<_> = dart.parents(&names);
        let under: Vec<_> = under.iter().map(|at| at.map(|at| names[at])).collect();
        let (package, service) = (Some("package.json"), Some("service.dart"));
        // `b.g.dart` has no `b.dart` to go under.
        let expected = [
            package,
            None,
            Some("a.dart"),
            None,
            package,
            None,
            None,
            service,
        ];
        assert_eq!(under, expected);
        assert_eq!(dart.parents(&[]), []);
        assert!(nesting(&[("empty", &[])]).is_empty());
    }

    #[test]
    fn a_file_under_another_has_none_under_itself() {
        // `a.ts` names `a.d.ts`, which would name `a.d.d.ts`; `x` and `y` name each other.
        let rules = nesting(&[
            ("*.ts", &["${capture}.d.ts"]),
            ("x", &["y", "x"]),
            ("y", &["x"]),
        ]);
        let names = ["a.d.d.ts", "a.d.ts", "a.ts", "x", "y"];
        assert_eq!(rules.parents(&names), [None, Some(2), None, None, None]);
        // Two that name the same one: the first in the folder has it.
        let rules = nesting(&[("a*", &["z"]), ("b", &["z"])]);
        assert_eq!(rules.parents(&["a1", "b", "z"]), [None, None, Some(0)]);
    }
}
