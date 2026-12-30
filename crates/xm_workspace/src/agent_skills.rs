//! The skills that a coding agent finds by itself, as they are on the disk (decision-153): which
//! there are, and what is said of them in the Agents tab (`agents_tab/skills.rs`). They are looked
//! for as the roles are ([`crate::AgentFiles`]). Nothing is run for it and nothing is written.
//!
//! One that came with a project can have been written by somebody else, and its header can let tools
//! run without asking. So all that it has beside its name and its description is listed, as it is
//! written, and what is beside its file. What it means is not known here, nor what its text tells the
//! agent: that is for the user to read. It is never said that one is safe, or that it was used.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use xm_agents::{
    FolderState, Role, RoleFolder, RoleUse, RoleValue, SkillList, SkillRules, SkillUse,
};

use crate::agent_chosen_role::{is_plain, joined, told_keys};
use crate::agent_messages::words;
use crate::agent_roles::{AgentLook, Asked};
use crate::agents_tab::roles::{doubt_in_words, folder_name, heading};
use crate::role_tab::Other;
use crate::shown_folder::seen;
use crate::{DeclaredAgent, recent_folder_label};

/// The skills that a look found, with what those of the project have. That is made with the look, and
/// not when it is drawn: headers can be long, and there can be many.
#[derive(PartialEq)]
pub(crate) struct FoundSkills {
    pub(crate) list: SkillList,
    /// By the path of each.
    pub(crate) told: HashMap<PathBuf, Vec<SkillRow>>,
}

impl AgentLook for FoundSkills {
    fn is_declared(agent: &DeclaredAgent) -> bool {
        agent.skills.is_some()
    }

    fn look(asked: &Asked, before: Option<&Self>) -> Option<Self> {
        let rules = asked.agent.skills.as_ref()?;
        let set = asked.set(&rules.user_variables);
        let (home, roots) = (asked.home(), &asked.roots);
        let before = before.map(|it| &it.list);
        let list = SkillList::look(rules, home, &set, roots, before);
        Some(Self::of(list))
    }
}

impl FoundSkills {
    pub(crate) fn of(list: SkillList) -> Self {
        let of_project = list.folders().iter().filter(|it| it.root.is_some());
        let of_project = of_project.flat_map(|it| &it.roles);
        let told = of_project.map(|it| (it.path.clone(), told_of(it, &list)));
        Self {
            told: told.collect(),
            list,
        }
    }
}

/// The letters of `allowed-tools`, which has the tools that one may use without asking in the public
/// format of skills.
const ALLOWED: &str = "allowedtools";
/// How many of the keys of one are listed, and how many letters of each value. A header has a few,
/// and one can be made to have more.
const MOST_KEYS: (usize, usize) = (50, 300);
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
    /// What the skill before it has, and whether that seems to be about not asking or to start
    /// programs.
    Key(Other, bool),
    /// What else is to be known of the skill before it.
    More(String),
}

impl SkillRow {
    /// All that it says: a row is one line, and in a narrow tab not all fits.
    pub(crate) fn whole(&self) -> String {
        match self {
            Self::Folder(it) | Self::Note(it) | Self::More(it) => it.clone(),
            Self::Key((key, value, None), _) => format!("{key} {value}"),
            Self::Key((key, value, Some(left)), _) => format!("{key} {value} ({left})"),
            Self::Skill {
                name, what, note, ..
            } => {
                let note = note.iter().map(|it| format!(" ({it})")).collect::<String>();
                format!("{name}: {what}{note}")
            }
        }
    }
}

/// Where the agent looks for skills too, if its plugin says that it does in what it cannot name.
pub(crate) fn others_in_words(rules: &SkillRules) -> Option<String> {
    let others = rules.others.as_ref()?;
    Some(format!(
        "The agent has skills from other folders too, which are not looked in: {}",
        seen(others)
    ))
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

/// What a skill of a project has beside its name and what it is for.
fn told_of(skill: &Role, list: &SkillList) -> Vec<SkillRow> {
    let Some(file) = &skill.file else {
        let unread = "What it has is not shown. The agent may read it all the same.";
        return vec![SkillRow::More(unread.into())];
    };
    let is_known = |key: &str| ["name", "description"].contains(&key);
    let told = file.fields().iter();
    let mut told: Vec<_> = told
        .filter(|it| !(is_known(&it.key) && is_plain(&it.value)))
        .collect();
    let is_allowed = |key: &str| joined(key) == ALLOWED;
    // Over all others, or many that seem to be about not asking could leave no place for it.
    told.sort_by_key(|it| !is_allowed(&it.key));
    let place = |key: &str| is_allowed(key).then_some(0);
    let (keys, more) = told_keys(told.into_iter(), MOST_KEYS, place);
    let mut rows: Vec<_> = keys
        .into_iter()
        .map(|it| SkillRow::Key(it.0, it.1))
        .collect();
    rows.extend(more.map(SkillRow::More));
    if file.fields().is_empty() {
        rows.push(SkillRow::More("No header was found in it.".into()));
    }
    if let Some(its) = list.beside(skill).filter(|it| it.count > 0) {
        let names: Vec<_> = its.names.iter().map(|it| words(it, 30)).collect();
        let left = match its.count - its.names.len() {
            0 => String::new(),
            left => format!(" and {left} more"),
        };
        rows.push(SkillRow::More(format!(
            "Also in its folder: {}{left}",
            names.join(", ")
        )));
    }
    rows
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
    found: &FoundSkills,
    rules: &SkillRules,
    query: &str,
) -> (Vec<SkillRow>, Vec<String>) {
    let list = &found.list;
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
                if root.is_some() {
                    its.extend(found.told.get(&skill.path).into_iter().flatten().cloned());
                }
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
