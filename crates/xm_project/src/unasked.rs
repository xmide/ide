//! What the user was told that a coding agent does without asking them, so that a chat does not tell it
//! again and again. A file for each agent, in the folder of the sessions:
//!
//! ```toml
//! plugin = "xmide.agents"
//! agent = "opencode"
//! words = "Runs commands and changes files."
//! ```
//!
//! The words are kept, and not only that they were read: with others it is told once more. This is not
//! in the options of the agent (`agent_options.rs`), which say how it is started: nothing goes wrong
//! without it, and an older xmide would not start the agent with a key that it does not know.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::kept_files::{KeptFiles, text_of, writing};
use crate::session::path_hash;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    plugin: String,
    agent: String,
    words: String,
}

/// Where they are written.
#[derive(Debug, Clone)]
pub struct KnownUnasked(KeptFiles);

impl KnownUnasked {
    /// Those written in the folder `sessions`.
    pub fn new(sessions: &Path) -> Self {
        Self(KeptFiles::new(sessions, "agents-unasked"))
    }

    fn id(plugin: &str, agent: &str) -> String {
        format!("{:016x}", path_hash(Some(plugin), Path::new(agent)))
    }

    /// What was told last of the agent `agent` of the plugin `plugin`. `None` if nothing was, or if
    /// that cannot be read: then it is told once more.
    pub fn read(&self, plugin: &str, agent: &str) -> Option<String> {
        let its: Written = self.0.read(&Self::id(plugin, agent)).ok()?;
        ((&*its.plugin, &*its.agent) == (plugin, agent)).then_some(its.words)
    }

    /// Keeps that the user was told these `words` of it.
    ///
    /// # Errors
    /// If that cannot be written. What is there is as it was then.
    pub fn write(&self, plugin: &str, agent: &str, words: &str) -> io::Result<()> {
        let _alone = writing();
        let text = text_of(&Written {
            plugin: plugin.into(),
            agent: agent.into(),
            words: words.into(),
        });
        let text = text.map_err(io::Error::other)?;
        self.0.write(&Self::id(plugin, agent), &text)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn what_was_told_of_an_agent_is_known_until_it_is_another() {
        let folder = std::env::temp_dir().join(format!("xm-unasked-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        let known = KnownUnasked::new(&folder);
        assert_eq!(known.read("acme", "one"), None);
        known.write("acme", "one", "Runs \"all\".").unwrap();
        // Nothing is said of it, and that was told.
        known.write("acme", "two", "").unwrap();
        assert_eq!(known.read("acme", "one").as_deref(), Some("Runs \"all\"."));
        assert_eq!(known.read("acme", "two").as_deref(), Some(""));
        assert_eq!(known.read("other", "one"), None);
        known.write("acme", "one", "Asks.").unwrap();
        assert_eq!(known.read("acme", "one").as_deref(), Some("Asks."));

        // It is told again rather than not at all.
        let file = known.0.file(&KnownUnasked::id("acme", "one"));
        let of_another = fs::read_to_string(&file).unwrap().replace("one", "six");
        for text in ["", "words = 1", &of_another] {
            fs::write(&file, text).unwrap();
            assert_eq!(known.read("acme", "one"), None, "{text}");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
