//! What a new role can start from (decision-143): a name, when to use it and instructions, in words
//! that are right for any agent and any project.
//!
//! They only start a form, so one that changes here changes no role that is there. They have nothing
//! that gives a role more, nor tools, whose names each agent has its own of. What is of a language
//! or of a framework is not here: that is for plugins.

use std::sync::LazyLock;

use super::{RoleFile, RoleFormat, RoleValue};

/// A start for a new role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleTemplate {
    /// What it is called where it is chosen.
    pub title: &'static str,
    pub name: String,
    pub description: String,
    pub instructions: String,
}

/// Each is the file of a role, in Markdown.
const FILES: [(&str, &str); 6] = [
    ("Architecture", include_str!("templates/architecture.md")),
    ("Backend", include_str!("templates/backend.md")),
    ("UI", include_str!("templates/ui.md")),
    ("QA", include_str!("templates/qa.md")),
    ("Review", include_str!("templates/review.md")),
    ("Documentation", include_str!("templates/documentation.md")),
];

impl RoleTemplate {
    /// Those there are, in the order they are offered.
    pub fn all() -> &'static [Self] {
        static ALL: LazyLock<Vec<RoleTemplate>> = LazyLock::new(|| {
            let all = FILES.iter();
            all.filter_map(|(title, text)| RoleTemplate::read(title, text))
                .collect()
        });
        &ALL
    }

    fn read(title: &'static str, text: &str) -> Option<Self> {
        // Git can give them another end of line.
        let file = RoleFile::parse(text.replace("\r\n", "\n"), RoleFormat::Markdown).ok()?;
        let text = |key: &str| match file.value(key)? {
            RoleValue::Text(text) => Some(text.clone()),
            _ => None,
        };
        Some(Self {
            title,
            name: text("name")?,
            description: text("description")?,
            instructions: file.body()?.trim().to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_has_words_and_nothing_that_gives_a_role_more() {
        let all = RoleTemplate::all();
        assert_eq!(all.len(), FILES.len(), "one of them cannot be read");
        for ((title, text), its) in FILES.iter().zip(all) {
            let file = RoleFile::parse((*text).to_owned(), RoleFormat::Markdown).unwrap();
            let keys: Vec<_> = file.fields().iter().map(|it| &*it.key).collect();
            assert_eq!(keys, ["name", "description"], "{title}");
            let is_name = |it: char| it.is_ascii_lowercase();
            assert!(its.name.chars().all(is_name), "{title}");
            // They are read by the agent each time: none is long.
            assert!((80..200).contains(&its.description.len()), "{title}");
            assert!((400..1300).contains(&its.instructions.len()), "{title}");
            let is_plain = |it: char| it == '\n' || (it.is_ascii() && !it.is_control());
            assert!(text.chars().all(is_plain), "{title}");
            let with_others = RoleTemplate::read(title, &text.replace('\n', "\r\n"));
            assert_eq!(with_others.as_ref(), Some(its), "{title}");
            let others = all.iter().filter(|it| it.name == its.name);
            assert_eq!(others.count(), 1, "{title}");
        }
    }
}
