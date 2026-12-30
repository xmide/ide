//! Which other agents read the file of a role (decision-155): two can have the same folder, or a link
//! from one to the other, and then a role of one is a role of both.

use std::path::Path;

use xm_agents::RoleRemoval;

use crate::agent_messages::words;
use crate::agent_roles::{OtherAgent, readers};

/// How many are named in a sentence.
const NAMED: usize = 4;

/// Who else gets a role that is made at `path`, or has the one there, which is changed. With whether one
/// of them is on this machine. It waits for the disk.
pub(super) fn written(
    others: Vec<OtherAgent>,
    path: &Path,
    is_new: bool,
) -> Option<(String, bool)> {
    match is_new {
        true => said(
            readers(others, |it| it.has_place_for(path)),
            ["gets it", "get it"],
        ),
        false => said(
            readers(others, |it| it.reads(path)),
            ["has it changed", "have it changed"],
        ),
    }
}

/// Who else loses the role at `path` when it is removed `how`.
pub(super) fn removed(others: Vec<OtherAgent>, path: &Path, how: RoleRemoval) -> Option<String> {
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
