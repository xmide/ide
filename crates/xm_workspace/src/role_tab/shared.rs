//! Which other agents read the file of a role (decision-155): two can have the same folder, or a link
//! from one to the other, and then a role of one is a role of both.

use std::path::Path;

use xm_agents::{RoleList, RolePlan, RoleRemoval};

use crate::agent_messages::words;
use crate::agent_roles::{OtherAgent, readers};

/// How many are named in a sentence.
const NAMED: usize = 4;

/// Who else gets the role that is made by `plan`, or has the one that is changed. With whether one of them
/// is on this machine. It waits for the disk.
pub(super) fn written(others: &[OtherAgent], plan: &RolePlan) -> Vec<(String, bool)> {
    let now = plan.path();
    let Some((_, moved)) = plan.before() else {
        let all = readers(others, |it| it.has_place_for(now));
        return said(all, ["gets it", "get it"]).into_iter().collect();
    };
    // By the name it has: that is the file they know.
    let path = moved.unwrap_or(now);
    // If the role is a link itself, the file keeps its name.
    let is_moved = moved.is_some() && plan.leads_to().is_none();
    let is_lost = |it: &RoleList| is_moved && !it.has_place_for(now);
    let changed = readers(others, |it| it.reads(path) && !is_lost(it));
    let lost = match is_moved {
        true => readers(others, |it| it.reads(path) && is_lost(it)),
        false => Vec::new(),
    };
    let ends = [
        "loses it, as its link leads to the old name",
        "lose it, as their links lead to the old name",
    ];
    let all = [
        said(changed, ["has it changed", "have it changed"]),
        said(lost, ends),
    ];
    all.into_iter().flatten().collect()
}

/// Who else loses the role at `path` when it is removed `how`.
pub(super) fn removed(others: &[OtherAgent], path: &Path, how: RoleRemoval) -> Option<String> {
    let all = readers(others, |it| match how {
        // Whoever reads the file it leads to still does.
        RoleRemoval::LinkOnly => it.has_place_for(path),
        RoleRemoval::ToTrash | RoleRemoval::ForGood => it.reads(path),
    });
    said(all, ["loses it", "lose it"]).map(|it| it.0)
}

/// The tables do not say all: an agent can pass over a file that is where it looks, and one that is not
/// named here can read it. So it is not said for certain, nor that these are all.
fn said(all: Vec<(String, bool)>, [one, several]: [&str; 2]) -> Option<(String, bool)> {
    let is_here = all.iter().any(|it| it.1);
    let names = all.iter().take(NAMED).map(|(name, is_here)| {
        let name = words(name, 24);
        match is_here {
            true => name,
            false => format!("{name} (not installed)"),
        }
    });
    let mut names: Vec<_> = names.collect();
    if all.len() > NAMED {
        names.push(format!("{} more", all.len() - NAMED));
    }
    let last = names.pop()?;
    let said = match names.is_empty() {
        true => format!("{last} may read this file too, and then {one}."),
        false => format!(
            "{} and {last} may read this file too, and then {several}.",
            names.join(", ")
        ),
    };
    Some((said, is_here))
}

#[cfg(all(test, unix))]
mod tests;
