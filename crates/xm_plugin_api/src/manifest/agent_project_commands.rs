//! `contributes.agents.project-commands`: where the files of a project name commands that an agent runs
//! by itself, as its hooks: without a question in a chat, though somebody else may have written them. The
//! IDE shows them and asks before it starts a chat there. It only reads those places: what is not said
//! here nobody is told of.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use serde::Deserialize;

use super::{ManifestError, invalid};

pub(super) const MOST: usize = 20;
const LONGEST: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProjectCommandsContribution {
    /// A file of JSON, or of TOML if it ends so, from the folder of the chat.
    pub file: String,
    /// Where in it the commands are: keys, each in the one before, with a dot between them. `*` is every
    /// key of a table, or everything in a list.
    pub commands: Vec<String>,
    /// Where it has variables that the agent sets for itself, in the same form.
    pub variables: Vec<String>,
    /// Where it can have the agent ask the user less, or keep it in no bounds, and the values that do: `*`
    /// is any but `false`. Another value is said to nobody.
    pub without_asking: BTreeMap<String, Vec<String>>,
    /// It is read from the root of the git repository that the folder is in, if it is in one.
    pub repository: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawProjectCommands {
    file: String,
    #[serde(default)]
    commands: Vec<String>,
    #[serde(default)]
    variables: Vec<String>,
    #[serde(default, rename = "without-asking")]
    without_asking: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    repository: bool,
}

pub(super) fn check_project_commands(
    field: &str,
    raw: Vec<RawProjectCommands>,
) -> Result<Vec<AgentProjectCommandsContribution>, ManifestError> {
    if raw.len() > MOST {
        return Err(invalid(field, format!("has more than {MOST} files")));
    }
    let checked = raw.into_iter().enumerate().map(|(at, raw)| {
        let field = |key: &str| format!("{field}[{at}].{key}");
        check_file(&field("file"), &raw.file)?;
        let has_none = raw.commands.is_empty() && raw.variables.is_empty();
        if has_none && raw.without_asking.is_empty() {
            let message = "needs where the commands are, or the variables, or without-asking";
            return Err(invalid(field("commands"), message));
        }
        for (key, places) in [("commands", &raw.commands), ("variables", &raw.variables)] {
            check_places(&field(key), places)?;
        }
        let asks_less = field("without-asking");
        let places: Vec<_> = raw.without_asking.keys().cloned().collect();
        check_places(&asks_less, &places)?;
        let mut values = raw.without_asking.values();
        if !values.all(|it| !it.is_empty() && it.len() <= MOST && it.iter().all(|it| is_plain(it)))
        {
            let message = format!("needs 1 to {MOST} values for each place, or * for any");
            return Err(invalid(asks_less, message));
        }
        Ok(AgentProjectCommandsContribution {
            file: raw.file,
            commands: raw.commands,
            variables: raw.variables,
            without_asking: raw.without_asking,
            repository: raw.repository,
        })
    });
    checked.collect()
}

/// Whether `file` is one of a project.
pub(super) fn check_file(field: &str, file: &str) -> Result<(), ManifestError> {
    let is_inside = |it| matches!(it, Component::Normal(_));
    let is_path = Path::new(file).components().all(is_inside);
    if is_path && is_plain(file) && !file.contains('\\') {
        return Ok(());
    }
    let message = format!("must be a path in the project, of 1 to {LONGEST} letters");
    Err(invalid(field, message))
}

/// Whether each of `places` says where something is in a file of JSON.
pub(super) fn check_places(field: &str, places: &[String]) -> Result<(), ManifestError> {
    let is_place = |it: &String| is_plain(it) && it.split('.').all(|key| !key.is_empty());
    // The first is what the user is told it by.
    let is_named = |it: &String| !it.starts_with('*');
    if places.len() <= MOST && places.iter().all(|it| is_place(it) && is_named(it)) {
        return Ok(());
    }
    let message = format!(
        "must be at most {MOST} places, each of keys with a dot between them, as hooks.*.command"
    );
    Err(invalid(field, message))
}

fn is_plain(text: &str) -> bool {
    !text.is_empty() && text.len() <= LONGEST && text.bytes().all(|it| it.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::super::Manifest;
    use super::*;

    fn parse(text: &str) -> Result<Vec<AgentProjectCommandsContribution>, ManifestError> {
        let text = format!(
            r#"
id = "acme.agents"
name = "Agents"
version = "0.1.0"
api_version = "0.1"
capabilities = ["process"]
[[contributes.agents]]
id = "one"
name = "One"
program = "one"
{text}"#
        );
        Manifest::parse(&text).map(|it| it.agents[0].project_commands.clone())
    }

    #[test]
    fn it_is_said_where_the_commands_of_a_project_are() {
        assert_eq!(parse("").unwrap(), []);
        let text = "[[contributes.agents.project-commands]]\nfile = '.one/settings.json'\n\
                    commands = ['hooks.*.*.command', 'helper']\nvariables = ['env.*']\n\
                    [[contributes.agents.project-commands]]\nfile = 'a.json'\n\
                    commands = ['helper']\nrepository = true";
        let all = parse(text).unwrap();
        assert_eq!(all[0].file, ".one/settings.json");
        assert_eq!(all[0].commands, ["hooks.*.*.command", "helper"]);
        assert_eq!(all[0].variables, ["env.*"]);
        assert!(!all[0].repository && all[1].repository && all[1].variables.is_empty());
        let text = "[[contributes.agents.project-commands]]\nfile = 'a.toml'\n\
                    without-asking = { mode = ['never'], 'on.*' = ['*'] }";
        let asks_less = &parse(text).unwrap()[0].without_asking;
        assert!(asks_less["mode"] == ["never"] && asks_less["on.*"] == ["*"]);
    }

    #[test]
    fn what_leads_elsewhere_is_refused() {
        for (its, about) in [
            ("file = '../a.json'\ncommands = ['a']", "[0].file"),
            ("file = '/a.json'\ncommands = ['a']", "[0].file"),
            ("file = ''\ncommands = ['a']", "[0].file"),
            ("file = 'a.json'", "[0].commands"),
            ("file = 'a.json'\ncommands = ['a..b']", "[0].commands"),
            ("file = 'a.json'\ncommands = ['*.b']", "[0].commands"),
            ("file = 'a.json'\nvariables = ['']", "[0].variables"),
            (
                "file = 'a.json'\nwithout-asking = { a = [] }",
                "[0].without-asking",
            ),
            (
                "file = 'a.json'\nwithout-asking = { '*' = ['a'] }",
                "[0].without-asking",
            ),
            ("file = 'a.json'\ncommands = ['a']\nabove = true", "above"),
        ] {
            let text = format!("[[contributes.agents.project-commands]]\n{its}");
            let error = parse(&text).unwrap_err().to_string();
            assert!(error.contains(about), "{its}: {error}");
        }
    }
}
