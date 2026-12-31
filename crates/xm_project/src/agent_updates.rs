//! What is known of the newest version of each coding agent, on this machine: kept between runs of
//! the IDE, so that it is asked for at most once a day, and that a version which the user does not want
//! is not suggested again (decision-158). Beside what they changed of the agents (`agent_options.rs`),
//! with a file for each too:
//!
//! ```toml
//! plugin = "xmide.agents"
//! agent = "claude"
//! source = "@anthropic-ai/claude-code latest"
//! asked = 1798642800
//! newest = "2.1.358"
//! dismissed = "2.1.352"
//! ```
//!
//! One that cannot be read is as if there were none: the worst is that it is asked or said once more.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::file::read_whole;
use crate::history::{remove_leftovers, write_whole};
use crate::platform::create_private_dir;
use crate::session::path_hash;

/// How long an answer counts.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// What is known of one agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentUpdate {
    /// Where it was asked for: with another place it has to be asked again.
    source: String,
    /// When, in seconds since 1970.
    asked: u64,
    /// What came of it. `None` if that was no version.
    #[serde(skip_serializing_if = "Option::is_none")]
    newest: Option<String>,
    /// The version that the user does not want to hear of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dismissed: Option<String>,
}

impl AgentUpdate {
    /// The newest version that `source` said within a day of `now`: `Some(None)` if it said none.
    /// `None` if it is to be asked.
    pub fn newest(&self, source: &str, now: SystemTime) -> Option<Option<&str>> {
        let asked = UNIX_EPOCH.checked_add(Duration::from_secs(self.asked))?;
        // One from the future, as after the clock was wrong, would count for ever.
        let is_fresh = now.duration_since(asked).is_ok_and(|it| it < DAY);
        (is_fresh && self.source == source).then_some(self.newest.as_deref())
    }

    /// `source` was asked `now`, and said this.
    pub fn set_newest(&mut self, source: &str, now: SystemTime, newest: Option<String>) {
        self.source = source.into();
        self.asked = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        self.newest = newest;
    }
}

#[derive(Serialize, Deserialize)]
struct Written {
    plugin: String,
    agent: String,
    #[serde(flatten)]
    update: AgentUpdate,
}

/// Where it is kept.
#[derive(Clone, Debug)]
pub struct KeptAgentUpdates(PathBuf);

impl KeptAgentUpdates {
    /// Those written in the folder `sessions`.
    pub fn new(sessions: &Path) -> Self {
        Self(sessions.join("agent-updates"))
    }

    fn name(plugin: &str, agent: &str) -> String {
        format!("{:016x}.toml", path_hash(Some(plugin), Path::new(agent)))
    }

    /// What is known of the agent `agent` of the plugin `plugin`.
    pub fn read(&self, plugin: &str, agent: &str) -> AgentUpdate {
        let text = read_whole(&self.0.join(Self::name(plugin, agent))).ok();
        let its = text.and_then(|it| toml::from_str::<Written>(&it).ok());
        let its = its.filter(|it| (&*it.plugin, &*it.agent) == (plugin, agent));
        its.map(|it| it.update).unwrap_or_default()
    }

    /// Has `change` change what is known, as it is written at this moment.
    ///
    /// # Errors
    /// If it cannot be written. It is as it was then.
    pub fn change(
        &self,
        plugin: &str,
        agent: &str,
        change: impl FnOnce(&mut AgentUpdate),
    ) -> io::Result<()> {
        let mut update = self.read(plugin, agent);
        change(&mut update);
        let its = Written {
            plugin: plugin.into(),
            agent: agent.into(),
            update,
        };
        let text = toml::to_string(&its).map_err(io::Error::other)?;
        create_private_dir(&self.0)?;
        remove_leftovers(&self.0, SystemTime::now());
        write_whole(&self.0, &Self::name(plugin, agent), &text)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn what_was_said_counts_for_a_day_and_what_was_dismissed_for_longer() {
        let folder = std::env::temp_dir().join(format!("xm-agent-updates-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let kept = KeptAgentUpdates::new(&folder);
        let start = UNIX_EPOCH + Duration::from_secs(1_798_642_800);
        assert_eq!(kept.read("acme", "one").newest("npm one", start), None);

        let say = |version: Option<&str>, now| {
            let version = version.map(str::to_owned);
            let change = |it: &mut AgentUpdate| it.set_newest("npm one", now, version);
            kept.change("acme", "one", change).unwrap();
        };
        say(Some("1.2.3"), start);
        kept.change("acme", "one", |it| it.dismissed = Some("1.2.3".into()))
            .unwrap();
        let its = kept.read("acme", "one");
        let at = |hours: u64| start + Duration::from_secs(hours * 3600);
        assert_eq!(its.newest("npm one", at(23)), Some(Some("1.2.3")));
        assert_eq!(its.newest("npm one", at(24)), None);
        // Before it was asked, or by another place.
        assert_eq!(its.newest("npm one", start - DAY), None);
        assert_eq!(its.newest("npm two", start), None);
        assert_eq!(kept.read("acme", "two"), AgentUpdate::default());
        assert_eq!(kept.read("other", "one"), AgentUpdate::default());
        // It said none, which is not asked again either.
        say(None, at(30));
        let its = kept.read("acme", "one");
        assert_eq!(its.newest("npm one", at(31)), Some(None));
        assert_eq!(its.dismissed.as_deref(), Some("1.2.3"));

        let file = kept.0.join(KeptAgentUpdates::name("acme", "one"));
        let text = fs::read_to_string(&file).unwrap();
        for wrong in ["?".to_owned(), text.replace("acme", "other")] {
            fs::write(&file, wrong).unwrap();
            assert_eq!(kept.read("acme", "one"), AgentUpdate::default());
        }
        // And it can be written again.
        say(Some("2.0.0"), start);
        assert!(kept.read("acme", "one").newest("npm one", start).is_some());
        fs::remove_dir_all(&folder).unwrap();
    }
}
