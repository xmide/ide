//! `contributes.agents.project-rules`: where a file of a project can have rules by which an agent does things
//! without asking the user, and it counts them though nobody was asked. The IDE says once that they are
//! there. It asks nothing, as the agent can write the user's own answers into the same file.

use serde::Deserialize;

use super::agent_project_commands::{MOST, check_file, check_places};
use super::{ManifestError, invalid};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProjectRulesContribution {
    /// A file of JSON, or of TOML if it ends so, from the folder of the chat.
    pub file: String,
    /// Where in it the rules are, in the form of
    /// [`AgentProjectCommandsContribution::commands`](super::AgentProjectCommandsContribution).
    pub rules: Vec<String>,
    /// It is read from the root of the git repository that the folder is in, if it is in one.
    pub repository: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawProjectRules {
    file: String,
    rules: Vec<String>,
    #[serde(default)]
    repository: bool,
}

pub(super) fn check_project_rules(
    field: &str,
    raw: Vec<RawProjectRules>,
) -> Result<Vec<AgentProjectRulesContribution>, ManifestError> {
    if raw.len() > MOST {
        return Err(invalid(field, format!("has more than {MOST} files")));
    }
    let checked = raw.into_iter().enumerate().map(|(at, raw)| {
        let field = |key: &str| format!("{field}[{at}].{key}");
        check_file(&field("file"), &raw.file)?;
        if raw.rules.is_empty() {
            return Err(invalid(field("rules"), "needs where the rules are"));
        }
        check_places(&field("rules"), &raw.rules)?;
        Ok(AgentProjectRulesContribution {
            file: raw.file,
            rules: raw.rules,
            repository: raw.repository,
        })
    });
    checked.collect()
}

#[cfg(test)]
mod tests {
    use super::super::Manifest;
    use super::*;

    fn parse(its: &str) -> Result<Vec<AgentProjectRulesContribution>, ManifestError> {
        let text = format!(
            "id = 'acme.agents'\nname = 'Agents'\nversion = '0.1.0'\napi_version = '0.1'\n\
             capabilities = ['process']\n[[contributes.agents]]\nid = 'one'\nname = 'One'\n\
             program = 'one'\n{its}"
        );
        Manifest::parse(&text).map(|it| it.agents[0].project_rules.clone())
    }

    #[test]
    fn it_is_said_where_the_rules_of_a_project_are() {
        assert_eq!(parse("").unwrap(), []);
        let its = "[[contributes.agents.project-rules]]\nfile = '.one/settings.json'\n\
                   rules = ['allow.*']\nrepository = true";
        let its = &parse(its).unwrap()[0];
        assert_eq!(its.file, ".one/settings.json");
        assert!(its.rules == ["allow.*"] && its.repository);
        for (its, about) in [
            ("file = '../a.json'\nrules = ['a']", "[0].file"),
            ("file = 'a.json'\nrules = []", "[0].rules"),
            ("file = 'a.json'\nrules = ['a..b']", "[0].rules"),
            ("file = 'a.json'", "rules"),
            (
                "file = 'a.json'\nrules = ['a']\ncommands = ['a']",
                "commands",
            ),
        ] {
            let text = format!("[[contributes.agents.project-rules]]\n{its}");
            let error = parse(&text).unwrap_err().to_string();
            assert!(error.contains(about), "{its}: {error}");
        }
    }
}
