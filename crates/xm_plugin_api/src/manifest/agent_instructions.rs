//! `contributes.agents.instructions`: the files with instructions that an agent reads by itself
//! (decision-145).
//!
//! It makes xmide look for files outside the plugin and the project. So one cannot be any: it is
//! in the user's folder or in the project's, and ends in `.md`.

use serde::Deserialize;

use super::agent_roles::{check_list, check_plain_path};
use super::agents::check_variable;
use super::{ManifestError, invalid};

/// How many files a list may name: each is looked for in every folder of the project.
const MOST_FILES: usize = 8;

/// The files are paths with `/`, from the user's folder or from that of a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentInstructionsContribution {
    /// Whether of `user`, and of `project`, only the first that is there is read, in their order.
    /// There is no fallback then.
    pub reads_first: bool,
    /// Those of the user. The agent reads all that are there.
    pub user: Vec<String>,
    /// Those of the user that it reads, all of them too, if none of `user` is there.
    pub user_fallback: Vec<String>,
    /// The variable of the environment of the agent that has the folder of the first of `user`, if it
    /// is set. The others of the user in that folder move too, and those in another stay.
    pub user_variable: Option<String>,
    /// Those of a project, read as `user`.
    pub project: Vec<String>,
    pub project_fallback: Vec<String>,
}

/// Which files of a list the agent reads.
#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Reads {
    #[default]
    All,
    First,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(super) struct RawInstructions {
    #[serde(default)]
    reads: Reads,
    #[serde(default)]
    user: Vec<String>,
    #[serde(default)]
    user_fallback: Vec<String>,
    user_variable: Option<String>,
    #[serde(default)]
    project: Vec<String>,
    #[serde(default)]
    project_fallback: Vec<String>,
}

pub(super) fn check_instructions(
    field: &dyn Fn(&str) -> String,
    raw: RawInstructions,
) -> Result<AgentInstructionsContribution, ManifestError> {
    if raw.user.is_empty() && raw.project.is_empty() {
        let message = "needs the files of the user, those of a project, or both";
        return Err(invalid(field("user"), message));
    }
    let reads_first = raw.reads == Reads::First;
    let fallbacks = [
        ("user", &raw.user_fallback),
        ("project", &raw.project_fallback),
    ];
    if let Some((list, _)) = fallbacks.iter().find(|it| reads_first && !it.1.is_empty()) {
        let message = format!("is not for reads = \"first\": put its files at the end of {list}");
        return Err(invalid(field(&format!("{list}-fallback")), message));
    }
    check_files(field, "user", &raw.user, &raw.user_fallback)?;
    check_files(field, "project", &raw.project, &raw.project_fallback)?;
    for (key, files) in [("user", &raw.user), ("user-fallback", &raw.user_fallback)] {
        if let Some(at) = files.iter().position(|it| !it.contains('/')) {
            let message = "must be in a folder of the user's, as .claude/CLAUDE.md";
            return Err(invalid(format!("{}[{at}]", field(key)), message));
        }
    }
    if let Some(name) = &raw.user_variable {
        check_variable(field("user-variable"), name)?;
        if raw.user.is_empty() {
            let message = "has the folder of the first file of user, and that names none";
            return Err(invalid(field("user-variable"), message));
        }
    }
    Ok(AgentInstructionsContribution {
        reads_first,
        user: raw.user,
        user_fallback: raw.user_fallback,
        user_variable: raw.user_variable,
        project: raw.project,
        project_fallback: raw.project_fallback,
    })
}

/// Checks the list at `key` and the one for when there is none of it.
fn check_files(
    field: &dyn Fn(&str) -> String,
    key: &str,
    files: &[String],
    fallback: &[String],
) -> Result<(), ManifestError> {
    let other = field(&format!("{key}-fallback"));
    if files.is_empty() && !fallback.is_empty() {
        let message = format!("is for when none of {key} is there, and that names none");
        return Err(invalid(other, message));
    }
    for (field, files) in [(field(key), files), (other.clone(), fallback)] {
        if files.len() > MOST_FILES {
            let message = format!("must be at most {MOST_FILES} files");
            return Err(invalid(field, message));
        }
        check_list(&field, files, check_file)?;
    }
    // On most disks of macOS and Windows they are one also if they are written another way.
    let is_in_files = |it: &String| files.iter().any(|file| file.eq_ignore_ascii_case(it));
    match fallback.iter().position(is_in_files) {
        Some(at) => Err(invalid(
            format!("{other}[{at}]"),
            format!("is in {key} already"),
        )),
        None => Ok(()),
    }
}

fn check_file(field: String, file: &str) -> Result<(), ManifestError> {
    check_plain_path(&field, file)?;
    let name = file.rsplit('/').next().unwrap_or_default();
    if name.len() <= ".md".len() || !name.ends_with(".md") {
        return Err(invalid(field, format!("{file:?} must end in .md")));
    }
    // On some disks macOS keeps what it knows of a file in one of such a name.
    if name.starts_with("._") {
        let message = format!("{file:?} is named as the files that macOS adds");
        return Err(invalid(field, message));
    }
    Ok(())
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

    fn parse(text: &str) -> Result<AgentInstructionsContribution, ManifestError> {
        let text = format!("{HEAD}[contributes.agents.instructions]\n{text}");
        Manifest::parse(&text).map(|it| it.agents[0].instructions.clone().unwrap())
    }

    /// The key that is wrong in `text`, and why.
    fn refused(text: &str) -> (String, String) {
        match parse(text) {
            Err(ManifestError::Invalid { field, message }) => {
                let key = field.strip_prefix("contributes.agents[0].instructions.");
                (key.unwrap_or(&field).to_owned(), message)
            }
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn the_files_of_each_tool_can_be_said() {
        let claude = parse(
            r#"
            user = [".claude/CLAUDE.md"]
            user-variable = "CLAUDE_CONFIG_DIR"
            project = ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"]
            project-fallback = ["AGENTS.md", ".claude/AGENTS.md"]
            "#,
        );
        let claude = claude.unwrap();
        assert_eq!(claude.user, [".claude/CLAUDE.md"]);
        assert!(claude.user_fallback.is_empty());
        assert_eq!(claude.user_variable.as_deref(), Some("CLAUDE_CONFIG_DIR"));
        assert_eq!(claude.project.len(), 3);
        assert_eq!(claude.project_fallback, ["AGENTS.md", ".claude/AGENTS.md"]);
        let codex = parse(
            r#"
            user = [".codex/AGENTS.override.md"]
            user-fallback = [".codex/AGENTS.md"]
            user-variable = "CODEX_HOME"
            project = ["AGENTS.override.md"]
            project-fallback = ["AGENTS.md"]
            "#,
        );
        assert_eq!(codex.unwrap().user_fallback, [".codex/AGENTS.md"]);
        let opencode = parse(
            r#"
            user = [".config/opencode/AGENTS.md"]
            user-fallback = [".claude/CLAUDE.md"]
            user-variable = "OPENCODE_CONFIG_DIR"
            project = ["AGENTS.md"]
            project-fallback = ["CLAUDE.md"]
            "#,
        );
        assert_eq!(opencode.unwrap().project_fallback, ["CLAUDE.md"]);
        let copilot = parse(
            r#"
            user = [".copilot/copilot-instructions.md"]
            user-variable = "COPILOT_HOME"
            project = [".github/copilot-instructions.md", "AGENTS.md", "CLAUDE.md", ".claude/CLAUDE.md", "GEMINI.md"]
            "#,
        );
        let copilot = copilot.unwrap();
        assert!(copilot.project.len() == 5 && !copilot.reads_first);
        let omp = parse(
            r#"
            reads = "first"
            user = [".omp/agent/AGENTS.md", ".agent/AGENTS.md", ".agents/AGENTS.md"]
            user-variable = "PI_CODING_AGENT_DIR"
            project = [".omp/AGENTS.md", ".claude/CLAUDE.md", ".agent/AGENTS.md", ".agents/AGENTS.md", "AGENTS.md", "CLAUDE.md"]
            "#,
        );
        let omp = omp.unwrap();
        assert!(omp.reads_first && omp.user.len() == 3 && omp.project.len() == 6);
        // Those that the variable does not move are named after one that it does.
        let kimi = parse(
            r#"
            reads = "all"
            user = [".kimi-code/AGENTS.md", ".agents/AGENTS.md"]
            user-variable = "KIMI_CODE_HOME"
            "#,
        );
        assert!(!kimi.unwrap().reads_first);
        // One of the two is enough, and without the table there are none.
        assert!(parse("project = ['AGENTS.md']").unwrap().user.is_empty());
        assert!(parse("user = ['.a/B.md']").unwrap().project.is_empty());
        let without = Manifest::parse(HEAD).unwrap();
        assert_eq!(without.agents[0].instructions, None);
    }

    #[test]
    fn no_other_file_can_be_named() {
        for file in [
            "../AGENTS.md",
            "a/../../AGENTS.md",
            "/etc/AGENTS.md",
            "~/AGENTS.md",
            "$HOME/AGENTS.md",
            "C:/AGENTS.md",
            "a\\\\AGENTS.md",
            "a//AGENTS.md",
            ".. /AGENTS.md",
            "AGENTS\u{200b}.md",
            "",
            ".md",
            "a/.md",
            "AGENTS.md/",
            "AGENTS.md ",
            ".ssh/id_rsa",
            "AGENTS",
            "AGENTS.MD",
            "a/._AGENTS.md",
        ] {
            for key in ["user", "project"] {
                let (field, why) = refused(&format!("{key} = [\"x/ok.md\", \"{file}\"]"));
                assert_eq!(field, format!("{key}[1]"), "{file}: {why}");
            }
        }
        // Not loose in the user's folder, where anything may be.
        for key in [
            "user = ['AGENTS.md']",
            "user = ['a/A.md']\nuser-fallback = ['B.md']",
        ] {
            assert!(refused(key).1.contains("in a folder"), "{key}");
        }
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let nine: Vec<_> = (0..9).map(|it| format!("'{it}.md'")).collect();
        for (text, field, why) in [
            ("", "user", "needs the files"),
            ("project-fallback = ['A.md']", "user", "needs the files"),
            (
                "user = ['a/A.md']\nproject-fallback = ['A.md']",
                "project-fallback",
                "names none",
            ),
            (
                "project = ['A.md']\nuser-fallback = ['a/A.md']",
                "user-fallback",
                "names none",
            ),
            ("project = ['A.md', 'A.md']", "project[1]", "in the list"),
            (
                "project = ['A.md']\nproject-fallback = ['B.md', 'a.md']",
                "project-fallback[1]",
                "in project already",
            ),
            (
                &format!("project = [{}]", nine.join(", ")),
                "project",
                "at most 8",
            ),
            (
                "project = ['A.md']\nuser-variable = 'A'",
                "user-variable",
                "names none",
            ),
            (
                "reads = 'first'\nuser = ['a/A.md']\nuser-fallback = ['a/B.md']",
                "user-fallback",
                "at the end of user",
            ),
            (
                "reads = 'first'\nproject = ['A.md']\nproject-fallback = ['B.md']",
                "project-fallback",
                "at the end of project",
            ),
            (
                "user = ['a/A.md']\nuser-variable = 'A B'",
                "user-variable",
                "",
            ),
        ] {
            let (its, message) = refused(text);
            assert_eq!(its, field, "{text}: {message}");
            assert!(message.contains(why), "{text}: {message}");
        }
        // One of a later version is named, as with every key.
        let later = parse("project = ['A.md']\nabove = true").unwrap_err();
        assert!(later.to_string().contains("above"), "{later}");
        let other = parse("project = ['A.md']\nreads = 'last'").unwrap_err();
        assert!(other.to_string().contains("last"), "{other}");
    }
}
