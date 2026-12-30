//! The skills that a coding agent finds by itself, as they are on the disk (decision-153): which
//! there are, and what is said of them in the Agents tab (`agents_tab/skills.rs`). They are looked
//! for as the roles are ([`crate::AgentFiles`]). Nothing is run for it and nothing is written.
//! It is never said that one was used.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use xm_agents::{
    FolderState, Role, RoleFolder, RoleUse, RoleValue, SkillList, SkillRules, SkillUse,
};

use crate::agent_messages::words;
use crate::agent_roles::{AgentLook, Asked};
use crate::agents_tab::roles::{doubt_in_words, folder_name, heading};
use crate::shown_folder::seen;
use crate::{DeclaredAgent, recent_folder_label};

impl AgentLook for SkillList {
    fn is_declared(agent: &DeclaredAgent) -> bool {
        agent.skills.is_some()
    }

    fn look(asked: &Asked, before: Option<&Self>) -> Option<Self> {
        let rules = asked.agent.skills.as_ref()?;
        let variable = asked.variable(rules.user_variable.as_deref());
        let (home, roots) = (asked.home(), &asked.roots);
        Some(Self::look(rules, home, &variable, roots, before))
    }
}

const NONE_NAMED: &str = "The plugin names no folder, so xmide does not look in any.";

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SkillRow {
    /// Whose the skills after it are, and where.
    Folder(String),
    Note(String),
    Skill {
        /// The project it is of, if it is of one.
        root: Option<PathBuf>,
        path: PathBuf,
        name: String,
        /// What it is for, or what is wrong with it.
        what: String,
        is_wrong: bool,
        /// Not where there is no file: opening a pipe waits for ever.
        can_open: bool,
        /// Whether it counts, if it does not or that is not known.
        note: Option<String>,
        /// What the user writes to have it used.
        command: Option<String>,
    },
}

impl SkillRow {
    /// All that it says: a row is one line, and in a narrow tab not all fits.
    pub(crate) fn whole(&self) -> String {
        match self {
            Self::Folder(it) | Self::Note(it) => it.clone(),
            Self::Skill {
                name, what, note, ..
            } => {
                let note = note.iter().map(|it| format!(" ({it})")).collect::<String>();
                format!("{name}: {what}{note}")
            }
        }
    }
}

/// The folder that the skill at `path` is in with others.
fn folder_of(path: &Path) -> String {
    let folder = path.ancestors().nth(2).unwrap_or(path);
    seen(&recent_folder_label(folder))
}

fn note_of(its: &SkillUse, doubts: &mut Vec<String>) -> Option<String> {
    Some(match its {
        SkillUse::Ordered(RoleUse::Used) => return None,
        SkillUse::Ordered(RoleUse::Hidden(by)) => {
            format!("the one in {} goes first", folder_of(by))
        }
        SkillUse::Ordered(RoleUse::Unclear(doubt)) => doubt_in_words(doubt, doubts).into(),
        SkillUse::Both(other) => format!("also in {}: the agent has both", folder_of(other)),
        SkillUse::NotKnown(other) => {
            format!(
                "also in {}: which goes first is not known",
                folder_of(other)
            )
        }
    })
}

fn row_of(
    folder: &RoleFolder,
    skill: &Role,
    (list, rules): (&SkillList, &SkillRules),
    note: Option<String>,
) -> SkillRow {
    let name = match &skill.id {
        Some(id) => words(id, 60),
        None => {
            let inside = skill.path.strip_prefix(&folder.path);
            words(&inside.unwrap_or(&skill.path).to_string_lossy(), 60)
        }
    };
    let file = skill.file.as_ref();
    let what = match (&skill.problem, file.and_then(|it| it.value("description"))) {
        (Some(why), _) => seen(&why.to_string()),
        (None, Some(RoleValue::Text(text))) => words(text, 160),
        (None, _) => String::new(),
    };
    let command = rules.command.as_ref().zip(skill.id.as_ref());
    SkillRow::Skill {
        root: folder.root.clone(),
        path: skill.path.clone(),
        name,
        what,
        is_wrong: skill.problem.is_some(),
        can_open: list.beside(skill).is_some(),
        note,
        command: command.map(|(it, id)| it.replace("{id}", &words(id, 60))),
    }
}

/// The rows of those that have the words of `query`, the user's first, and why it is not known of
/// some whether they count.
pub(crate) fn rows_of(
    list: &SkillList,
    rules: &SkillRules,
    query: &str,
) -> (Vec<SkillRow>, Vec<String>) {
    let (mut all, mut doubts) = (Vec::new(), Vec::new());
    let query = query.to_lowercase();
    let is_searched = !query.trim().is_empty();
    let mut roots: Vec<_> = list.folders().iter().map(|it| it.root.as_deref()).collect();
    roots.retain(Option::is_some);
    roots.dedup();
    // In each folder of the project another one can go first.
    let mut notes = HashMap::new();
    let without = roots.is_empty().then_some(None);
    for root in roots.iter().copied().chain(without) {
        for (_, skill, its) in list.of_root(root) {
            if let Some(note) = its.and_then(|it| note_of(&it, &mut doubts)) {
                notes.entry(&*skill.path).or_insert(note);
            }
        }
    }
    for root in [None].into_iter().chain(roots) {
        let (mut rows, mut without) = (Vec::new(), Vec::new());
        for folder in list
            .folders()
            .iter()
            .filter(|it| it.root.as_deref() == root)
        {
            let before = list.folders().iter();
            let mut before = before.take_while(|it| !std::ptr::eq(*it, folder));
            let same = before
                .find(|it| it.root == folder.root && it.real.is_some() && it.real == folder.real);
            if let Some(same) = same {
                if !is_searched {
                    let same = seen(&recent_folder_label(&same.path));
                    rows.push(SkillRow::Folder(heading(folder)));
                    rows.push(SkillRow::Note(format!("The same folder as {same}.")));
                }
                continue;
            }
            let state = match &folder.state {
                FolderState::Wrong(why) => Some(format!("Not looked in: {}", seen(why))),
                FolderState::InPart(why) => Some(format!("There may be more: {}", seen(why))),
                FolderState::NotThere | FolderState::Looked => None,
            };
            if folder.roles.is_empty() && state.is_none() {
                let inside = root.and_then(|it| folder.path.strip_prefix(it).ok());
                without.push(match inside {
                    Some(inside) => seen(&inside.to_string_lossy()),
                    None => seen(&recent_folder_label(&folder.path)),
                });
                continue;
            }
            let mut its = Vec::new();
            for skill in &folder.roles {
                let note = notes.get(&*skill.path).cloned();
                let row = row_of(folder, skill, (list, rules), note);
                let SkillRow::Skill { name, what, .. } = &row else {
                    continue;
                };
                let text = format!("{name} {what}").to_lowercase();
                if !query.split_whitespace().all(|word| text.contains(word)) {
                    continue;
                }
                its.push(row);
            }
            if !(its.is_empty() && is_searched) {
                rows.push(SkillRow::Folder(heading(folder)));
                rows.extend(state.map(SkillRow::Note));
                rows.extend(its);
            }
        }
        if !is_searched {
            if rows.is_empty() {
                rows.push(SkillRow::Folder(match root {
                    None => "Yours".into(),
                    Some(root) => format!("Of the project {}", folder_name(root)),
                }));
                rows.push(SkillRow::Note(match without.is_empty() {
                    true => NONE_NAMED.into(),
                    false => format!("None. Looked in {}.", without.join(", ")),
                }));
            } else if !without.is_empty() {
                rows.push(SkillRow::Note(format!("None in {}.", without.join(", "))));
            }
        }
        all.extend(rows);
    }
    if rules.project.is_empty() && !is_searched {
        all.push(SkillRow::Folder("Of the project".into()));
        all.push(SkillRow::Note(NONE_NAMED.into()));
    }
    (all, doubts)
}
