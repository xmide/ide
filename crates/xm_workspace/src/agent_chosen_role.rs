//! What is said of the role that a chat works as, if it is of the project (decision-128): in which
//! file it is and what that has.
//!
//! The agent says only what it calls the role, so its file is found by that, as the plugin says that
//! the agent does. What is not sure is said: that no file was found, that there are several, that one
//! which cannot be read may be it, and that one was changed since the chat began. Nothing is said of
//! a role of the user's own.
//!
//! The keys are shown as they are in the file: what they mean is not known. Those whose words seem to
//! be about not asking come first, and then those that seem to start programs: that is a guess.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use xm_agents::{
    Role, RoleDoubt, RoleField, RoleFile, RoleFolder, RoleList, RoleRules, RoleUse, RoleValue,
};

use crate::agent_messages::words;
use crate::agent_options::{Said, its, ours, seems_unasked};
use crate::recent_folder_label;
use crate::role_tab::{NO_TOOLS, Other, RoleTab, empty_tools_said, shown_value};

/// How many keys of a file are shown, and how much of each value, in letters.
const MOST_KEYS: usize = 12;
const VALUE_LENGTH: usize = 80;
/// How many files with the same role are named.
const MOST_FILES: usize = 3;
const PATH_LENGTH: usize = 80;

/// What is in the names of keys that have an agent start programs, or say how to reach them.
const STARTS: [&str; 7] = [
    "hook", "mcp", "server", "command", "exec", "notify", "plugin",
];
/// What the value of a key is by which something is permitted without asking.
const ALLOWS: [&str; 7] = [
    "allow",
    "allowed",
    "allowall",
    "always",
    "alwaysallow",
    "auto",
    "acceptedits",
];

/// The letters and numbers of it, as small ones.
pub(crate) fn joined(text: &str) -> String {
    let letters = text.chars().filter(|it| it.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// Whether a key, or one in it, seems to permit something without asking, as `permission: allow`
/// and `permission: {bash: allow, edit: ask}`: neither the key nor the value says it alone. It is a
/// guess too.
fn seems_to_allow(key: &str, value: &RoleValue) -> bool {
    let key = joined(key);
    key.contains("permission") && has_allow(value)
        || match value {
            // That approval is never asked for.
            RoleValue::Text(it) => key.contains("approval") && joined(it) == "never",
            RoleValue::Table(all) => all.iter().any(|(key, value)| seems_to_allow(key, value)),
            RoleValue::List(all) => all.iter().any(|it| seems_to_allow("", it)),
            _ => false,
        }
}

fn has_allow(value: &RoleValue) -> bool {
    let is_allow = |it: &str| ALLOWS.contains(&&*joined(it));
    match value {
        RoleValue::Text(it) => is_allow(it),
        RoleValue::Flag(it) => *it,
        RoleValue::List(all) => all.iter().any(has_allow),
        // Also a list of what is allowed, if there is something in it.
        RoleValue::Table(all) => all.iter().any(|(key, value)| {
            has_allow(value)
                || is_allow(key)
                    && match value {
                        RoleValue::List(its) => !its.is_empty(),
                        RoleValue::Table(its) => !its.is_empty(),
                        RoleValue::Empty | RoleValue::Flag(_) => false,
                        RoleValue::Text(_) | RoleValue::Other(_) => true,
                    }
        }),
        RoleValue::Empty | RoleValue::Other(_) => false,
    }
}

/// Whether a key, or one in it, seems to start programs. It is a guess, as [`seems_unasked`] is.
fn seems_to_start(key: &str, value: &RoleValue) -> bool {
    let key = joined(key);
    STARTS.iter().any(|it| key.contains(it))
        || match value {
            RoleValue::Table(all) => all.iter().any(|(key, value)| seems_to_start(key, value)),
            RoleValue::List(all) => all.iter().any(|it| seems_to_start("", it)),
            _ => false,
        }
}

/// What is said of a role.
#[derive(Debug, PartialEq)]
pub(crate) struct Told {
    pub says: Vec<Said>,
    pub files: Vec<ToldFile>,
    /// What else there is to know.
    pub notes: Vec<String>,
    /// Whether no role of the project was found, but something there may be it.
    pub is_doubt: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) struct ToldFile {
    pub path: PathBuf,
    pub shown: String,
    /// Each with whether it seems to be about not asking, or to start programs.
    pub keys: Vec<(Other, bool)>,
    pub notes: Vec<String>,
}

/// What a role is looked for with.
pub(crate) struct Wanted {
    pub root: PathBuf,
    /// What the agent calls it.
    pub id: String,
    pub agent: String,
    pub began: SystemTime,
    /// Whether the chat began with it.
    pub is_first: bool,
}

type Found<'a> = (&'a RoleFolder, &'a Role, Option<RoleUse>);

fn all_of<'a>(list: &'a RoleList, root: &Path, id: &str) -> Vec<Found<'a>> {
    let mut all = list.of_root(Some(root));
    all.retain(|(_, role, _)| role.id.as_deref() == Some(id));
    all
}

/// Those that may be the one that the agent takes.
fn used_of<'a>(all: &'a [Found<'a>]) -> impl Iterator<Item = &'a Found<'a>> + Clone {
    // That of two folders of the project the first counts was not tried with the agents.
    let is_other = |path: &Path| {
        all.iter()
            .any(|it| it.0.root.is_some() && it.1.path == *path)
    };
    all.iter().filter(move |it| match &it.2 {
        Some(RoleUse::Hidden(by)) => it.0.root.is_some() && is_other(by),
        _ => true,
    })
}

/// The files that may be the role that an agent calls `id`, the project's and the user's, and
/// whether it is known that it is the only one.
pub(crate) fn files_of(list: &RoleList, root: &Path, id: &str) -> (Vec<PathBuf>, bool) {
    let all = all_of(list, root, id);
    let is_sure = used_of(&all).all(|it| it.2 == Some(RoleUse::Used));
    let files = used_of(&all).map(|it| it.1.path.clone());
    (files.collect(), is_sure)
}

/// The keys of a role that are told: all but its name, when to use it, its colour and its
/// instructions, and those too if they have no text, as that is not what the agent has the key for.
fn told_of<'a>(file: &'a RoleFile, rules: &RoleRules) -> impl Iterator<Item = &'a RoleField> {
    let instructions = rules.instructions_key.as_deref();
    let left_out = [
        rules.name_key_of(file),
        rules.keys.description.as_deref(),
        rules.keys.colour.as_deref(),
        instructions.filter(|_| file.body().is_none()),
    ];
    let left_out = left_out.map(|it| it.map(str::to_owned));
    file.fields().iter().filter(move |it| {
        !(is_plain(&it.value) && left_out.iter().flatten().any(|key| *key == it.key))
    })
}

/// Whether it is no list, table or yes: such a thing is told also of a key that is known.
pub(crate) fn is_plain(value: &RoleValue) -> bool {
    matches!(
        value,
        RoleValue::Empty | RoleValue::Text(_) | RoleValue::Other(_)
    )
}

/// The first of these keys, each with whether it seems to be about not asking or to start programs,
/// and what is not shown. In that order, and then the others, unless `place` says for one that it
/// comes elsewhere: 0 is not asking, 1 starting, and 3 the others. At most `most` of them, and
/// `width` letters of each value.
pub(crate) fn told_keys<'a>(
    fields: impl Iterator<Item = &'a RoleField>,
    (most, width): (usize, usize),
    place: impl Fn(&str) -> Option<u8>,
) -> (Vec<(Other, bool)>, Option<String>) {
    let mut keys: Vec<_> = fields
        .map(|it| {
            let value = shown_value(&it.value);
            let place = match place(&it.key) {
                _ if seems_unasked([&*it.key, &*value]) => 0,
                _ if seems_to_allow(&it.key, &it.value) => 0,
                Some(place) => place,
                None if seems_to_start(&it.key, &it.value) => 1,
                None => 3,
            };
            (place, (it.key.clone(), value))
        })
        .collect();
    keys.sort_by_key(|it| it.0);
    let (order, keys): (Vec<_>, Vec<_>) = keys.into_iter().unzip();
    let (rows, more) = RoleTab::others(&keys, most, width);
    let seem = order.iter().map(|it| *it < 2);
    (rows.into_iter().zip(seem).collect(), more)
}

impl Wanted {
    fn shown(&self, path: &Path) -> String {
        let inside = path.strip_prefix(&self.root);
        let shown =
            inside.map_or_else(|_| recent_folder_label(path), |it| it.display().to_string());
        words(&shown, PATH_LENGTH)
    }

    /// Why another file may be the role, and that file.
    fn doubt(&self, doubt: &RoleDoubt) -> Option<(String, Option<PathBuf>)> {
        let (path, why, file) = match doubt {
            RoleDoubt::Same(_) => return None,
            RoleDoubt::Wrong(path) => (path, "cannot be read, and may be this role", Some(path)),
            RoleDoubt::NotWhole(path) => (path, "was not looked at whole, and may have it", None),
        };
        Some((format!("{} {why}.", self.shown(path)), file.cloned()))
    }

    /// What is to be said, if something is.
    pub fn told(&self, list: &RoleList, rules: &RoleRules) -> Option<Told> {
        let all = all_of(list, &self.root, &self.id);
        let used = used_of(&all);
        let of_project: Vec<_> = used.clone().filter(|it| it.0.root.is_some()).collect();
        let doubt = used.clone().find_map(|it| match &it.2 {
            Some(RoleUse::Unclear(doubt)) => self.doubt(doubt),
            _ => None,
        });
        let (name, agent) = (its(&self.id, ""), &self.agent);
        let (says, doubt) = match (of_project.len(), all.is_empty()) {
            (0, true) => {
                let unlisted = list.unlisted(&self.root, &self.id);
                if self.is_first && !unlisted.as_ref().is_some_and(|it| it.1) {
                    return None;
                }
                let says = vec![
                    name,
                    ours("has no file here."),
                    ours("It may come with the agent, its settings, a plugin or a folder above."),
                ];
                (says, unlisted.and_then(|it| self.doubt(&it.0)))
            }
            // One of the user's own: only if something of the project may go before it.
            (0, false) => {
                let says = vec![
                    name,
                    ours("is a role of yours,"),
                    ours("but this project may have it too."),
                ];
                (says, Some(doubt?))
            }
            (1, _) => {
                // Above them: not all may be in view.
                let count = of_project[0].1.file.as_ref();
                let has = match count.map_or(0, |it| told_of(it, rules).count()) {
                    0 => "with only its instructions.".into(),
                    1 => "with 1 setting:".into(),
                    count => format!("with {count} settings:"),
                };
                (
                    vec![name, ours("is a role of this project,"), ours(has)],
                    doubt,
                )
            }
            (count, _) => {
                let says = format!("is in {count} files of this project.");
                let known = format!("Which one {agent} takes is not known.");
                (vec![name, ours(says), ours(known)], doubt)
            }
        };
        let (note, wrong) = doubt.unzip();
        let mut notes: Vec<_> = note.into_iter().collect();
        if !of_project.is_empty() && all.iter().any(|it| it.0.root.is_none()) {
            notes.push("You have a role of this name too: the project's goes first.".into());
        }
        // Of several only where they are: which one counts is not known.
        let files = of_project.iter().take(MOST_FILES);
        let files = files.map(|it| match of_project.len() {
            1 => self.file(it.1, rules),
            _ => self.file_of(it.1.path.clone()),
        });
        let wrong = wrong.flatten().map(|it| self.file_of(it));
        Some(Told {
            says,
            files: files.chain(wrong).collect(),
            notes,
            is_doubt: of_project.is_empty(),
        })
    }

    fn file_of(&self, path: PathBuf) -> ToldFile {
        ToldFile {
            shown: self.shown(&path),
            path,
            keys: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn file(&self, role: &Role, rules: &RoleRules) -> ToldFile {
        let mut told = self.file_of(role.path.clone());
        let Some(file) = &role.file else {
            return told;
        };
        let known = &rules.keys;
        let more;
        let most = (MOST_KEYS, VALUE_LENGTH);
        (told.keys, more) = told_keys(told_of(file, rules), most, |key| match Some(key) {
            key if key == known.tools.as_deref() => Some(2),
            key if key == known.model.as_deref() => Some(4),
            _ => None,
        });
        told.notes = more.into_iter().collect();
        if let Some(key) = known.tools.as_deref() {
            let given = file.value(key).map(|it| rules.given_by(it));
            told.notes.extend(match given {
                None => Some(NO_TOOLS.into()),
                Some(given) => given.map(|it| empty_tools_said(it, &self.agent)),
            });
        }
        if role.changed().is_some_and(|it| it > self.began) {
            told.notes.push(format!(
                "It was changed after this chat began: {} may still go by what it was.",
                self.agent
            ));
        }
        told
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
