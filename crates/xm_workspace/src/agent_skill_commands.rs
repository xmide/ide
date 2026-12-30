//! Whose skill a command of the agent is: of the project, which others may have written, or of the
//! user (decision-156). The protocol has a skill as any command, with a name and a description, and
//! does not say what is one, nor where it is from. So it is found by its name, as the plugin says
//! that a skill is asked for, in the files that the page of the agent lists.
//!
//! That a file has the name does not say that the command is that file: the agent can have one of
//! its own, or of a plugin. It is only said to be if the description is the same too. If there are
//! two, and it is not known which goes first, or one that cannot be read may be it, that is said.
//! One is only said to be of the user if nothing that was found in the project can be it: a wrong
//! comfort is worse than a doubt. So it is where the agent looks in folders that the plugin cannot
//! name.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use xm_agents::{
    Role, RoleDoubt, RoleFolder, RoleUse, RoleValue, SkillFirst, SkillList, SkillRules, SkillUse,
};

use crate::agent_chosen_role::joined;
use crate::agent_skills::{FoundSkills, SkillRow, others_in_words};
use crate::agents_tab::roles::doubt_in_words;
use crate::recent_folder_label;
use crate::shown_folder::{seen, shortened};

const MAY_BE: &str = "may be a skill of this project";
/// How wide the path of a file is at most, in letters: what the skill has is to be in view with it.
const PATH_LENGTH: usize = 40;

/// What is known of the commands of an agent.
#[derive(Default, PartialEq)]
pub(crate) struct WhoseSkills {
    /// Of those that have the name of a skill.
    pub by_name: HashMap<String, Whose>,
    /// What there is in the project that may be any of the others.
    pub unread: Option<String>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Whose {
    /// After the name.
    pub says: &'static str,
    /// Those of the project that it may be. None if it is one of the user.
    pub files: Vec<SkillFile>,
    pub notes: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct SkillFile {
    pub path: PathBuf,
    /// From the folder of the project.
    pub shown: String,
    /// Not if there is no file to open.
    pub can_open: bool,
    /// What it has beside its name and what it is for.
    pub has: Vec<SkillRow>,
}

impl Whose {
    pub fn may_be_of_project(&self) -> bool {
        self.says == MAY_BE
    }
}

type Found<'a> = (&'a RoleFolder, &'a Role, Option<SkillUse>);

/// Of these `commands` of the agent, each with its description, whose they are for one that works in
/// `root`.
pub(crate) fn whose_all(
    found: &FoundSkills,
    rules: &SkillRules,
    root: &Path,
    commands: &[(String, String)],
) -> WhoseSkills {
    let Some((before, after)) = rules.command.as_ref().and_then(|it| it.split_once("{id}")) else {
        return WhoseSkills::default();
    };
    let all = found.list.of_root(Some(root));
    let above = above(found, rules, root);
    let not_named = others_in_words(rules);
    let by_name = commands.iter().filter_map(|(name, said)| {
        let written = format!("/{name}");
        let id = written.strip_prefix(before)?.strip_suffix(after)?;
        let its = all.iter().filter(|it| it.1.id.as_deref() == Some(id));
        // What it is called is not known, or is another name, but it is where one of this name would
        // be. Or the agent may write its name so.
        let letters = joined(id);
        let is_there = |it: &&Found| {
            let is_like = |its: &String| !letters.is_empty() && joined(its) == letters;
            let is_in = folder_of(it) == Some(Component::Normal(id.as_ref()));
            is_in || it.1.id.as_ref().is_some_and(is_like)
        };
        let is_other = |it: &&Found| it.0.root.is_some() && it.1.id.as_deref() != Some(id);
        let others = all.iter().filter(is_other).filter(is_there);
        // The user's own goes before all of these, if the plugin says so.
        let is_own = |it: &&Found| it.0.root.is_none();
        let is_first = rules.first == Some(SkillFirst::User) && its.clone().any(|it| is_own(&it));
        let more = match is_first {
            true => None,
            false => {
                let is_found = its.clone().next().is_some();
                let more = elsewhere(id, is_found, found, &above);
                more.or_else(|| not_named.clone().filter(|_| is_found))
            }
        };
        let mut its = whose(its.collect(), others.collect(), more, found, (root, said))?;
        // With a file of the project too: the one that the agent takes can be another, with more in it.
        let note = not_named
            .iter()
            .filter(|_| !is_first && !its.files.is_empty());
        let note = note.filter(|it| !its.notes.contains(it)).cloned();
        its.notes.extend(note.collect::<Vec<_>>());
        Some((name.clone(), its))
    });
    let folders = found.list.folders().iter();
    let wrong = folders.filter_map(|it| it.root.as_ref().and(it.doubt("")));
    let unread = wrong.fold(Vec::new(), |mut all, it| {
        doubt_in_words(&it, &mut all);
        all
    });
    WhoseSkills {
        by_name: by_name.collect(),
        unread: unread
            .into_iter()
            .next()
            .or(not_named.map(|it| it.replacen("The", "the", 1))),
    }
}

/// The skills in the folders above that of the chat, up to that of the repository: agents look there
/// too, and the page does not. Without those of the user, whose folder can be one of them.
#[allow(
    clippy::disallowed_methods,
    reason = "nothing is looked for where the folder is on another machine"
)]
fn above(found: &FoundSkills, rules: &SkillRules, root: &Path) -> Vec<RoleFolder> {
    let top = root.ancestors().position(|it| it.join(".git").exists());
    let roots = root.ancestors().take(top.map_or(0, |it| it + 1)).skip(1);
    let roots: Vec<_> = roots.map(Path::to_path_buf).collect();
    if roots.is_empty() {
        return Vec::new();
    }
    let list = SkillList::look(rules, None, &Ok(HashMap::new()), &roots, None);
    let own = found.list.folders().iter().filter(|it| it.root.is_none());
    let own: Vec<_> = own.filter_map(|it| it.real.as_ref()).collect();
    let is_its = |it: &&RoleFolder| {
        it.root.is_some() && it.real.as_ref().is_none_or(|real| !own.contains(&real))
    };
    list.folders().iter().filter(is_its).cloned().collect()
}

/// Why something else of the project may be the skill with this `id`. `is_found` is whether there is
/// one: what cannot be read is then not known to be another.
fn elsewhere(
    id: &str,
    is_found: bool,
    found: &FoundSkills,
    above: &[RoleFolder],
) -> Option<String> {
    let has = |it: &&RoleFolder| it.roles.iter().any(|it| it.id.as_deref() == Some(id));
    if let Some(folder) = above.iter().find(has) {
        let at = shortened(&seen(&recent_folder_label(&folder.path)), 2 * PATH_LENGTH);
        return Some(format!(
            "There is one in {at}, above the folder of this chat"
        ));
    }
    let here = found.list.folders().iter().filter(|it| it.root.is_some());
    let doubt = here.chain(above).find_map(|it| it.doubt(id));
    let mut notes = Vec::new();
    doubt_in_words(&doubt.filter(|_| is_found)?, &mut notes);
    notes.pop()
}

/// The first name after the folder that the skill is listed in.
fn folder_of<'a>(it: &Found<'a>) -> Option<Component<'a>> {
    it.1.path.strip_prefix(&it.0.path).ok()?.components().next()
}

/// `others` may be it too, and so may `more`, which has no file to show.
fn whose(
    its: Vec<&Found>,
    others: Vec<&Found>,
    more: Option<String>,
    found: &FoundSkills,
    (root, said): (&Path, &str),
) -> Option<Whose> {
    if its.is_empty() && others.is_empty() && more.is_none() {
        return None;
    }
    let is_used = |it: &&Found| !matches!(&it.2, Some(SkillUse::Ordered(RoleUse::Hidden(_))));
    let (used, hidden): (Vec<&Found>, Vec<&Found>) = its.into_iter().partition(is_used);
    let its = used.iter().copied();
    let (of_project, own): (Vec<&Found>, Vec<_>) = its.partition(|it| it.0.root.is_some());
    // Why another may go before it. Two of a name in one folder are of the same.
    let doubt = used.iter().find_map(|it| match &it.2 {
        Some(SkillUse::Ordered(RoleUse::Unclear(doubt))) => match doubt {
            RoleDoubt::Same(_) => None,
            RoleDoubt::Wrong(_) | RoleDoubt::NotWhole(_) => Some(doubt),
        },
        _ => None,
    });
    let may_be_of_project = !others.is_empty() || more.is_some();
    let is_same = used.iter().all(|it| is_said(it.1, said));
    let is_whole = used.iter().all(|it| is_all_said(it.1, said));
    let says = match (of_project.is_empty(), own.is_empty()) {
        (false, false) => "is a skill of this project or of yours: which is not known",
        (false, true) if doubt.is_some() => MAY_BE,
        (true, _) if may_be_of_project => MAY_BE,
        (false, true) if is_same => "is a skill of this project",
        (false, true) => "has the name of a skill of this project",
        (true, _) if is_whole => "is a skill of yours",
        (true, _) => "has the name of a skill of yours",
    };
    let mut notes = Vec::new();
    if let Some(doubt) = doubt {
        doubt_in_words(doubt, &mut notes);
    }
    let more = more.filter(|it| of_project.is_empty() && !notes.contains(it));
    notes.extend(more);
    if of_project.len() > 1 {
        notes.push("Which of these the agent takes is not known".into());
    }
    if own.is_empty() && hidden.iter().any(|it| it.0.root.is_none()) {
        notes.push("You have a skill of this name too: that of the project goes first".into());
    }
    let files = of_project.into_iter().chain(others);
    let files = files.map(|(_, skill, _)| SkillFile {
        shown: {
            let inside = skill.path.strip_prefix(root);
            let shown = inside.map(|it| it.to_string_lossy().into_owned());
            let shown = shown.unwrap_or_else(|_| recent_folder_label(&skill.path));
            shortened(&seen(&shown), PATH_LENGTH)
        },
        can_open: found.list.beside(skill).is_some(),
        has: found.told.get(&skill.path).cloned().unwrap_or_default(),
        path: skill.path.clone(),
    });
    Some(Whose {
        says,
        files: files.collect(),
        notes,
    })
}

const CUT: [char; 2] = ['.', '\u{2026}'];

fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a skill says that it is for.
fn told(skill: &Role) -> Option<String> {
    let RoleValue::Text(its) = skill.file.as_ref()?.value("description")? else {
        return None;
    };
    let its = plain(its).trim_end_matches(CUT).to_owned();
    (!its.is_empty()).then_some(its)
}

/// Whether what the agent says of a command is what the file of the skill has. It can be cut, or have
/// more after it.
fn is_said(skill: &Role, said: &str) -> bool {
    let said = plain(said);
    let said = said.trim_end_matches(CUT);
    let is_same = |its: String| its.starts_with(said) || said.starts_with(&its);
    !said.is_empty() && told(skill).is_some_and(is_same)
}

/// Whether it is that and nothing else: that of another can begin in the same way. It is only shorter
/// if it says so, and what is after it is in the header too, as when to use the skill.
fn is_all_said(skill: &Role, said: &str) -> bool {
    let said = plain(said);
    let is_cut = said.ends_with('\u{2026}') || said.ends_with("...");
    let said = said.trim_end_matches(CUT);
    let is_it = |its: &str| its == said || is_cut && !said.is_empty() && its.starts_with(said);
    let Some(its) = told(skill) else {
        return false;
    };
    if is_it(&its) {
        return true;
    }
    let after = said.strip_prefix(&*its);
    let after = after.map(|it| it.trim_start_matches(|it: char| !it.is_alphanumeric()));
    let fields = skill.file.iter().flat_map(|it| it.fields());
    let mut texts = fields.filter_map(|it| match &it.value {
        RoleValue::Text(text) => Some(plain(text)),
        _ => None,
    });
    after.filter(|it| !it.is_empty()).is_some_and(|after| {
        texts.any(|it| {
            let it = it.trim_end_matches(CUT);
            it == after || is_cut && it.starts_with(after)
        })
    })
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
