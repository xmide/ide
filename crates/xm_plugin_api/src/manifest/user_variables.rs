//! `user-variable` of the roles, the instructions and the skills of an agent: the variables of its
//! environment that move what it has in the folder of the user (decision-155).
//!
//! It never says what is read: the last name of a path stays as the manifest has it, so one variable
//! alone does not make any folder of the user one of an agent.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::agent_roles::check_plain_path;
use super::agents::check_variable;
use super::{ManifestError, invalid};

/// How many folders may have a variable.
const MOST: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(
    untagged,
    expecting = "expected the name of a variable, or a table with one for each folder"
)]
pub enum AgentUserVariables {
    /// The one that has the folder that the first of the user's is in.
    First(String),
    /// By the folder that each has: a path with `/` from the user's folder, or [`Self::HOME`]. Of those
    /// that are set the one of the deepest folder counts.
    Folders(BTreeMap<String, String>),
}

impl AgentUserVariables {
    /// The folder of the user itself.
    pub const HOME: &str = "~";
}

/// `all` are the paths of the user that can be moved, the first one first.
pub(super) fn check_user_variables(
    field: String,
    its: &AgentUserVariables,
    all: &[&String],
) -> Result<(), ManifestError> {
    if all.is_empty() {
        let message = "moves what is in the folder of the user, and user names none";
        return Err(invalid(field, message));
    }
    let folders = match its {
        AgentUserVariables::First(name) => return check_variable(field, name),
        AgentUserVariables::Folders(folders) => folders,
    };
    if folders.is_empty() || folders.len() > MOST {
        let message = format!("must have 1 to {MOST} folders, each with its variable");
        return Err(invalid(field, message));
    }
    for (folder, name) in folders {
        let at = format!("{field}.{folder:?}");
        let is_home = folder == AgentUserVariables::HOME;
        if !is_home {
            check_plain_path(&at, folder)?;
        }
        check_variable(at.clone(), name)?;
        if folders.values().filter(|it| *it == name).count() > 1 {
            let message = format!("{name} is there for another folder too");
            return Err(invalid(at, message));
        }
        let is_in = |it: &&String| {
            let rest = it.strip_prefix(&**folder);
            is_home || rest.is_some_and(|it| it.starts_with('/'))
        };
        if !all.iter().any(is_in) {
            return Err(invalid(at, "has nothing of user in it"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Manifest;
    use super::*;

    /// The three tables with this `user-variable`, each alone in a manifest.
    fn parse(value: &str) -> [Result<AgentUserVariables, ManifestError>; 3] {
        let tables = [
            ("roles", "user = '.x/one/agents'\nformat = 'markdown'"),
            ("instructions", "user = ['.y/A.md', '.x/one/A.md']"),
            ("skills", "user = ['.y/skills', '.x/one/skills']"),
        ];
        tables.map(|(table, user)| {
            let id = match table {
                "instructions" => "",
                "roles" => "id = 'path'",
                _ => "id = 'name'",
            };
            let text = format!(
                "id = 'acme.agents'\nname = 'Agents'\nversion = '0.1.0'\napi_version = '0.1'\n\
                 capabilities = ['process']\n[[contributes.agents]]\nid = 'one'\nname = 'One'\n\
                 program = 'one'\n[contributes.agents.{table}]\n{user}\n{id}\nuser-variable = {value}"
            );
            let agent = Manifest::parse(&text)?.agents.remove(0);
            let its = [
                agent.roles.and_then(|it| it.user_variables),
                agent.instructions.and_then(|it| it.user_variables),
                agent.skills.and_then(|it| it.user_variables),
            ];
            Ok(its.into_iter().flatten().next().unwrap())
        })
    }

    #[test]
    fn it_is_one_variable_or_one_for_each_folder() {
        for its in parse("'ONE'") {
            assert_eq!(its, Ok(AgentUserVariables::First("ONE".into())));
        }
        let folders = [("~", "ALL"), (".x", "X"), (".x/one", "ONE")];
        let all = folders.map(|(folder, name)| (folder.into(), name.into()));
        for its in parse("{ '~' = 'ALL', '.x' = 'X', '.x/one' = 'ONE' }") {
            assert_eq!(its, Ok(AgentUserVariables::Folders(all.clone().into())));
        }
    }

    #[test]
    fn what_makes_no_sense_is_refused_in_each_table() {
        for (value, at, why) in [
            ("'A=B'", "", "the name of a variable"),
            ("{}", "", "1 to 4"),
            (
                "{ '~' = 'A', '.x' = 'B', '.x/one' = 'C', '.y' = 'D', '.z' = 'E' }",
                "",
                "1 to 4",
            ),
            ("{ '~' = '' }", ".\"~\"", "the name of a variable"),
            ("{ '.x' = 'A', '~' = 'A' }", ".\".x\"", "another folder too"),
            ("{ '.z' = 'A' }", ".\".z\"", "nothing of user"),
            // Only by whole names, and never all of a path.
            ("{ '.x/on' = 'A' }", ".\".x/on\"", "nothing of user"),
            ("{ '~/.x' = 'A' }", ".\"~/.x\"", "U+007E"),
            ("{ '../x' = 'A' }", ".\"../x\"", ".. for a name"),
            ("{ '/etc' = 'A' }", ".\"/etc\"", "one /"),
            ("{ '' = 'A' }", ".\"\"", "one /"),
        ] {
            for its in parse(value) {
                let Err(ManifestError::Invalid { field, message }) = its else {
                    panic!("{value}: {its:?}");
                };
                assert!(field.ends_with(&format!("user-variable{at}")), "{field}");
                assert!(message.contains(why), "{value}: {message}");
            }
        }
        let [all, ..] = parse("{ '.x/one/agents' = 'A' }");
        assert!(all.unwrap_err().to_string().contains("nothing of user"));
        for value in ["3", "['A']", "{ '~' = 3 }"] {
            for its in parse(value) {
                let why = its.unwrap_err().to_string();
                assert!(why.contains("or a table with one"), "{why}");
            }
        }
    }
}
