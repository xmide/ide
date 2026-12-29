//! The coding agents that are the user's own: made from one of a plugin, to have it with other
//! options, or written whole. On this machine only, beside what is changed of the others and
//! for the same reasons (`agent_options.rs`), with a file for each:
//!
//! ```toml
//! name = "OpenCode at work"
//!
//! [made_from]
//! plugin = "xmide.agents"
//! agent = "opencode"
//!
//! [options]
//! args = ["acp", "--verbose"]
//! given_to = "opencode"
//! ```
//!
//! One that is made from another has what is changed of that one, and the rest is as its plugin
//! says. Without `made_from` all it is is in `options`. The name of the file is the id of the
//! agent, which stays when it is called something else.

use std::io;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::AgentOptions;
use crate::file::read_whole;
use crate::kept_files::KeptFiles;

/// An agent of the user's own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnAgent {
    /// What the user calls it.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_from: Option<MadeFrom>,
    /// Of one that is not made from another, the command may be a name too: see
    /// [`is_program_name`].
    pub options: AgentOptions,
}

/// The agent of a plugin that another was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MadeFrom {
    pub plugin: String,
    pub agent: String,
}

/// Whether `program` is only a name, which is looked up in `PATH`. With a folder that is not
/// whole it would be another program in each place.
pub fn is_program_name(program: &Path) -> bool {
    let mut parts = program.components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// Where they are written.
#[derive(Debug, Clone)]
pub struct KeptOwnAgents(KeptFiles);

impl KeptOwnAgents {
    /// Those written in the folder `sessions`.
    pub fn new(sessions: &Path) -> Self {
        Self(KeptFiles::new(sessions, "own-agents"))
    }

    /// The ids of all there are, the oldest first, each with what it is or why its file cannot
    /// be used. A folder that cannot be read is told as an agent with no id.
    pub fn all(&self) -> Vec<(String, Result<OwnAgent, String>)> {
        self.0.all(|id| self.read(id))
    }

    /// # Errors
    /// Why its file cannot be used, for the user, as when it is not there any more.
    pub fn read(&self, id: &str) -> Result<OwnAgent, String> {
        let file = self.0.file(id);
        let text = read_whole(&file)
            .map_err(|error| format!("{} cannot be read: {error}", file.display()))?;
        let wrong = |why: &str| format!("{} is not right: {}", file.display(), why.trim());
        let agent: OwnAgent = toml::from_str(&text).map_err(|error| wrong(error.message()))?;
        let is_custom = agent.made_from.is_none();
        let is_right = |it: &PathBuf| it.is_absolute() || (is_custom && is_program_name(it));
        let mut programs = agent.options.command.iter().chain(&agent.options.adapter);
        match programs.all(is_right) {
            true => Ok(agent),
            false => Err(wrong("a program is not a whole path")),
        }
    }

    /// Keeps one more, and gives its id, which no other has or had.
    ///
    /// # Errors
    /// If it cannot be written.
    pub fn add(&self, agent: &OwnAgent) -> io::Result<String> {
        self.0.add(&text_of(agent)?)
    }

    /// # Errors
    /// If it cannot be written. It is as it was then.
    pub fn write(&self, id: &str, agent: &OwnAgent) -> io::Result<()> {
        self.0.write(id, &text_of(agent)?)
    }

    /// # Errors
    /// If its file cannot be taken away.
    pub fn remove(&self, id: &str) -> io::Result<()> {
        self.0.remove(id)
    }
}

fn text_of(agent: &OwnAgent) -> io::Result<String> {
    // A path that is not Unicode cannot be written as TOML.
    toml::to_string(agent).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn each_own_agent_is_a_file_that_keeps_its_id_and_a_wrong_one_says_why() {
        let folder = std::env::temp_dir().join(format!("xm-own-agents-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let kept = KeptOwnAgents::new(&folder);
        assert_eq!(kept.all(), []);

        let custom = OwnAgent {
            name: "Mine \"1\"".into(),
            made_from: None,
            options: AgentOptions {
                command: Some("mine".into()),
                args: Some(vec!["--acp".into()]),
                env: Some([("LOG".into(), "1".into())].into()),
                ..AgentOptions::default()
            },
        };
        let copy = OwnAgent {
            name: "Copy".into(),
            made_from: Some(MadeFrom {
                plugin: "acme.agents".into(),
                agent: "one".into(),
            }),
            options: AgentOptions::default(),
        };
        let first = kept.add(&custom).unwrap();
        let second = kept.add(&copy).unwrap();
        let both = |custom: &OwnAgent| {
            let custom = (first.clone(), Ok(custom.clone()));
            vec![custom, (second.clone(), Ok(copy.clone()))]
        };
        assert_eq!(kept.all(), both(&custom));
        let mut renamed = custom.clone();
        renamed.name = "Other".into();
        kept.write(&first, &renamed).unwrap();
        assert_eq!(kept.all(), both(&renamed));

        // A name is a program only of one that is not made from another.
        let file = kept.0.file(&first);
        let text = fs::read_to_string(&file).unwrap();
        let from = "\n[made_from]\nplugin = \"a.b\"\nagent = \"c\"\n\n[options]";
        for (wrong, why) in [
            (text.replace("\"mine\"", "\"bin/mine\""), "whole path"),
            (text.replace("\"mine\"", "\"../mine\""), "whole path"),
            (text.replace("[options]", from), "whole path"),
            (text.replace("command", "comand"), "unknown field"),
            ("name = \"Other\"\n".into(), "options"),
        ] {
            fs::write(&file, wrong).unwrap();
            let told = kept.all()[0].1.clone().unwrap_err();
            assert!(told.contains(why), "{told}");
        }

        kept.remove(&first).unwrap();
        kept.remove(&first).unwrap();
        assert!(kept.read(&first).is_err());
        assert_eq!(kept.all().len(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }
}
