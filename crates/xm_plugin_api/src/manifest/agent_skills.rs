//! `contributes.agents.skills`: the folders where an agent looks for skills (decision-153).
//!
//! It makes xmide read files outside the plugin and the project. So a folder cannot be any: it is in
//! the user's or in the project's, and is called `skills`. How a skill is written is not said, as
//! that is one format for all: a folder with a `SKILL.md`.

use serde::Deserialize;

use super::agent_roles::{MOST_FOLDERS, check_folder, check_list};
use super::agents::check_variable;
use super::{AgentRoleId, ManifestError, invalid};

/// How long the command of a skill may be.
const LONGEST_COMMAND: usize = 60;

/// Where an agent looks for skills. The folders are paths with `/`, from that of the user or of a
/// project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentSkillsContribution {
    /// Those of the user. Of two skills with the same id the one of the folder named before counts,
    /// also in `project`.
    pub user: Vec<String>,
    /// The variable of the environment of the agent that has the folder of the first of `user`, if it
    /// is set. The others in that folder move too, and those in another stay.
    pub user_variable: Option<String>,
    pub project: Vec<String>,
    /// What the agent knows one by. Its path is the name of its folder.
    pub id: AgentRoleId,
    /// Which counts when the user and the project have one with the same id. `None` if it is not
    /// known.
    pub first: Option<AgentSkillsFirst>,
    /// What the user writes to have one used, with [`Self::ID`] for its id. `None` if the agent has
    /// no such command.
    pub command: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentSkillsFirst {
    User,
    Project,
    /// The agent has all with the same id, wherever they are.
    Both,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(super) struct RawSkills {
    #[serde(default)]
    user: Vec<String>,
    user_variable: Option<String>,
    #[serde(default)]
    project: Vec<String>,
    id: AgentRoleId,
    first: Option<AgentSkillsFirst>,
    command: Option<String>,
}

impl AgentSkillsContribution {
    pub const ID: &str = "{id}";
}

pub(super) fn check_skills(
    field: &dyn Fn(&str) -> String,
    raw: RawSkills,
) -> Result<AgentSkillsContribution, ManifestError> {
    if raw.user.is_empty() && raw.project.is_empty() {
        let message = "needs the folders of the user, those of a project, or both";
        return Err(invalid(field("user"), message));
    }
    for (key, folders) in [("user", &raw.user), ("project", &raw.project)] {
        if folders.len() > MOST_FOLDERS {
            let message = format!("must be at most {MOST_FOLDERS} folders");
            return Err(invalid(field(key), message));
        }
        check_list(&field(key), folders, |at, it| {
            check_folder(at, it, &["skills"])
        })?;
    }
    if let Some(name) = &raw.user_variable {
        check_variable(field("user-variable"), name)?;
        if raw.user.is_empty() {
            let message = "has the folder of the first of user, and that names none";
            return Err(invalid(field("user-variable"), message));
        }
    }
    if let Some(command) = &raw.command {
        let is_plain = command.chars().all(|it| it.is_ascii_graphic());
        let is_one = command.matches(AgentSkillsContribution::ID).count() == 1;
        if !command.starts_with('/') || !is_plain || !is_one || command.len() > LONGEST_COMMAND {
            let message = format!(
                "must be / and at most {LONGEST_COMMAND} letters and marks, with {} once",
                AgentSkillsContribution::ID
            );
            return Err(invalid(field("command"), message));
        }
    }
    Ok(AgentSkillsContribution {
        user: raw.user,
        user_variable: raw.user_variable,
        project: raw.project,
        id: raw.id,
        first: raw.first,
        command: raw.command,
    })
}

#[cfg(test)]
mod tests {
    use super::super::Manifest;
    use super::*;

    const HEAD: &str = r#"
id = "acme.agents"
name = "Agents"
version = "0.1.0"
api_version = "0.1"
capabilities = ["process"]
[[contributes.agents]]
id = "one"
name = "One"
program = "one"
"#;

    fn parse(text: &str) -> Result<AgentSkillsContribution, ManifestError> {
        let text = format!("{HEAD}[contributes.agents.skills]\nid = 'name'\n{text}");
        Manifest::parse(&text).map(|it| it.agents[0].skills.clone().unwrap())
    }

    /// The key that is wrong in `text`, and why.
    fn refused(text: &str) -> (String, String) {
        match parse(text) {
            Err(ManifestError::Invalid { field, message }) => {
                let key = field.strip_prefix("contributes.agents[0].skills.");
                (key.unwrap_or(&field).to_owned(), message)
            }
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn the_folders_and_what_is_known_of_them_can_be_said() {
        let all = parse(
            r#"
            user = [".one/skills", ".config/two/skills"]
            user-variable = "ONE_HOME"
            project = [".one/skills", ".two/skills"]
            first = "both"
            command = "/${id}"
            "#,
        );
        let all = all.unwrap();
        assert_eq!(all.user, [".one/skills", ".config/two/skills"]);
        assert_eq!(all.user_variable.as_deref(), Some("ONE_HOME"));
        assert_eq!(all.project, [".one/skills", ".two/skills"]);
        assert_eq!(all.id, AgentRoleId::Name);
        assert_eq!(all.first, Some(AgentSkillsFirst::Both));
        assert_eq!(all.command.as_deref(), Some("/${id}"));
        // One of the two is enough. What is not known is not guessed.
        let some = parse("project = ['.one/skills']").unwrap();
        assert!(some.user.is_empty() && some.first.is_none() && some.command.is_none());
        assert!(parse("user = ['.one/skills']").unwrap().project.is_empty());
        let without = Manifest::parse(HEAD).unwrap();
        assert_eq!(without.agents[0].skills, None);
    }

    #[test]
    fn no_other_folder_can_be_named() {
        for folder in [
            "skills",
            ".ssh",
            ".one/agents",
            ".one/skills/x",
            ".one/Skills",
            "../.one/skills",
            ".one/../../skills",
            "/etc/skills",
            "~/skills",
            "$HOME/skills",
            "C:/skills",
            ".one//skills",
            ".one\u{200b}/skills",
            ".one/skills/",
            "",
        ] {
            for key in ["user", "project"] {
                let (field, why) = refused(&format!("{key} = [\"x/skills\", \"{folder}\"]"));
                assert_eq!(field, format!("{key}[1]"), "{folder}: {why}");
            }
        }
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let nine: Vec<_> = (0..9).map(|it| format!("'{it}/skills'")).collect();
        let of_user = |more: &str| format!("user = ['a/skills']\n{more}");
        for (text, field, why) in [
            (String::new(), "user", "needs the folders"),
            (
                "project = ['a/skills', 'a/skills']".into(),
                "project[1]",
                "in the list",
            ),
            (format!("user = [{}]", nine.join(", ")), "user", "at most 8"),
            (
                "project = ['a/skills']\nuser-variable = 'A'".into(),
                "user-variable",
                "names none",
            ),
            (of_user("user-variable = 'A B'"), "user-variable", ""),
            (of_user("command = '{id}'"), "command", "must be /"),
            (of_user("command = '/skill'"), "command", "{id} once"),
            (of_user("command = '/{id}{id}'"), "command", "{id} once"),
            (of_user("command = '/use {id}'"), "command", "marks"),
            (
                of_user(&format!("command = '/{}{{id}}'", "a".repeat(60))),
                "command",
                "at most 60",
            ),
        ] {
            let (its, message) = refused(&text);
            assert_eq!(its, field, "{text}: {message}");
            assert!(message.contains(why), "{text}: {message}");
        }
        // One of a later version is named, as with every key.
        for (text, word) in [
            ("above = true", "above"),
            ("first = 'last'", "last"),
            ("format = 'markdown'", "format"),
        ] {
            let why = parse(&of_user(text)).unwrap_err().to_string();
            assert!(why.contains(word), "{why}");
        }
    }
}
