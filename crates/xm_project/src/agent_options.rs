//! What the user changed of how a coding agent is started, and of which tools the IDE lends it, on
//! this machine: kept between runs of the IDE, beside the sessions (`session.rs`). Never in the
//! settings, which a project has too and which may be the same on several machines: whoever wrote
//! the files of a project could then say what is run here, and a path is of one machine
//! (decision-125).
//!
//! Each agent has a file of its own, named after a hash of the ids of its plugin and its own,
//! so that two copies of the IDE that write at once do not undo what the other did. It is
//! there only while something is changed:
//!
//! ```toml
//! plugin = "xmide.agents"
//! agent = "opencode"
//!
//! [options]
//! command = "/work/opencode/bin/opencode"
//! args = ["acp", "--verbose"]
//! given_to = "opencode"
//!
//! [options.env]
//! LOG = "1"
//!
//! [options.tools]
//! xmide-editor = false
//! ```
//!
//! A file has its name when it is whole: a part of one can read as a good one that changes less.
//! One that cannot be read is an error, and not as if there were none: the agent would be
//! started in another way than the user said.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

use serde::{Deserialize, Serialize};

use crate::file::read_whole;
use crate::history::{remove_leftovers, write_whole};
use crate::platform::create_private_dir;
use crate::session::path_hash;

/// What the user changed of an agent. `None` is as its plugin says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentOptions {
    /// The program that is the agent's own command: a whole path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<PathBuf>,
    /// The one that speaks the protocol for it, if it needs one: a whole path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adapter: Option<PathBuf>,
    /// All the arguments of the one that speaks the protocol.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// The program that `args` and `env` were written for, by its plugin's name for it. They
    /// are not for another one that comes to speak the protocol in its place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub given_to: Option<String>,
    /// The id of the provider of models (`providers.rs`) that it uses in place of its own account.
    /// That is paid by use, so nothing but a choice of the user is ever written here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// What the user said yes to when they chose that. It is asked again once it is another.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted: Option<AcceptedProvider>,
    /// The same by the id of a provider, for single chats: those that the user chose it for, and those
    /// of before if it was the one that the agent used then.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub accepted_before: BTreeMap<String, AcceptedProvider>,
    /// All that is added to its environment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    /// Whether it is lent each set of tools (decision-127), by the name of the set: only those that
    /// the user has otherwise than they are at first.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, bool>,
}

/// A provider as it was when the user said that an agent may use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptedProvider {
    pub address: String,
    /// Which key it was: [`crate::ModelProvider::key_saved`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_saved: Option<String>,
    /// They were told that the agent gets the key in a variable, and that nobody sees whether it is
    /// used as it is told.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_variables: bool,
}

impl AcceptedProvider {
    /// Whether the yes to this is one to `now` too. One to a key in variables counts through the
    /// protocol, where less can go wrong, and not the reverse.
    pub fn allows(&self, now: &Self) -> bool {
        let is_told = self.in_variables || !now.in_variables;
        is_told && (&self.address, &self.key_saved) == (&now.address, &now.key_saved)
    }
}

impl AgentOptions {
    /// Has the agent use another provider from now on, that the user said yes to, or its own account.
    /// The yes of the one before stays for its chats.
    pub fn use_provider(&mut self, chosen: Option<(String, AcceptedProvider)>) {
        let (provider, accepted) = chosen.unzip();
        let before = std::mem::replace(&mut self.provider, provider);
        let was = std::mem::replace(&mut self.accepted, accepted);
        if let Some((id, was)) = before.zip(was) {
            // One for a single chat came later.
            self.accepted_before.entry(id).or_insert(was);
        }
        if let Some(id) = &self.provider {
            self.accepted_before.remove(id);
        }
    }

    /// The user said yes to this provider for a single chat, which is none for all that are new.
    pub fn accept(&mut self, id: String, accepted: AcceptedProvider) {
        self.accepted_before.insert(id, accepted);
    }

    /// What the user said yes to last of the provider `id`, for all chats or for a single one.
    pub fn accepted_of(&self, id: &str) -> Option<&AcceptedProvider> {
        let of_all = self.accepted.as_ref();
        let of_all = of_all.filter(|_| self.provider.as_deref() == Some(id));
        self.accepted_before.get(id).or(of_all)
    }

    /// Takes over what pays, and what the user said yes to, of `other`. Whether that was another.
    pub fn take_payers_of(&mut self, other: &Self) -> bool {
        let now = Self {
            provider: other.provider.clone(),
            accepted: other.accepted.clone(),
            accepted_before: other.accepted_before.clone(),
            ..self.clone()
        };
        let is_another = now != *self;
        *self = now;
        is_another
    }

    /// Whether an agent is started with these as with `other`. The tools are not told it then. Nor is
    /// who pays: what the agent says of itself, and of its own account, is the same with a key.
    pub fn starts_as(&self, other: &Self) -> bool {
        let start = |it: &Self| Self {
            tools: BTreeMap::new(),
            provider: None,
            accepted: None,
            accepted_before: BTreeMap::new(),
            ..it.clone()
        };
        start(self) == start(other)
    }
}

/// The file of an agent.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    plugin: String,
    agent: String,
    options: AgentOptions,
}

/// Where they are written.
#[derive(Debug, Clone)]
pub struct KeptAgentOptions(PathBuf);

impl KeptAgentOptions {
    /// Those written in the folder `sessions`.
    pub fn new(sessions: &Path) -> Self {
        Self(sessions.join("agents"))
    }

    fn name(plugin: &str, agent: &str) -> String {
        format!("{:016x}.toml", path_hash(Some(plugin), Path::new(agent)))
    }

    fn file(&self, plugin: &str, agent: &str) -> PathBuf {
        self.0.join(Self::name(plugin, agent))
    }

    /// What was changed of the agent `agent` of the plugin `plugin`.
    ///
    /// # Errors
    /// Why its file cannot be used, for the user.
    pub fn read(&self, plugin: &str, agent: &str) -> Result<AgentOptions, String> {
        let file = self.file(plugin, agent);
        let text = match read_whole(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(AgentOptions::default());
            }
            Err(error) => return Err(format!("{} cannot be read: {error}", file.display())),
        };
        let wrong = |why: &str| format!("{} is not right: {}", file.display(), why.trim());
        let its: Written = toml::from_str(&text).map_err(|error| wrong(error.message()))?;
        if (&*its.plugin, &*its.agent) != (plugin, agent) {
            return Err(wrong("it is of another agent"));
        }
        // A name would be looked up, and be another program some day.
        let mut programs = its.options.command.iter().chain(&its.options.adapter);
        match programs.all(|it| it.is_absolute()) {
            true => Ok(its.options),
            false => Err(wrong("a program is not a whole path")),
        }
    }

    /// Keeps `options` as all that is changed of that agent. With nothing changed there is no
    /// file.
    ///
    /// # Errors
    /// If the file cannot be written, or taken away. It is as it was then.
    pub fn write(&self, plugin: &str, agent: &str, options: &AgentOptions) -> io::Result<()> {
        if *options == AgentOptions::default() {
            return match fs::remove_file(self.file(plugin, agent)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let its = Written {
            plugin: plugin.into(),
            agent: agent.into(),
            options: options.clone(),
        };
        // A path that is not Unicode cannot be written as TOML.
        let text = toml::to_string(&its).map_err(io::Error::other)?;
        create_private_dir(&self.0)?;
        remove_leftovers(&self.0, SystemTime::now());
        write_whole(&self.0, &Self::name(plugin, agent), &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::PART;

    fn accepted() -> AcceptedProvider {
        AcceptedProvider {
            address: "https://a.example".into(),
            key_saved: Some("1".into()),
            in_variables: false,
        }
    }

    #[test]
    fn a_yes_does_not_count_for_more_than_was_said() {
        let its = accepted();
        let in_variables = AcceptedProvider {
            in_variables: true,
            ..accepted()
        };
        assert!(its.allows(&its) && in_variables.allows(&in_variables));
        assert!(in_variables.allows(&its) && !its.allows(&in_variables));
        for yes in [its, in_variables] {
            let mut other = accepted();
            other.address.push('/');
            assert!(!yes.allows(&other));
            let mut other = accepted();
            other.key_saved = None;
            assert!(!yes.allows(&other));
            // One from before has no word of it, and is of the protocol.
            let text = toml::to_string(&yes).unwrap();
            assert_eq!(text.contains("in_variables"), yes.in_variables, "{text}");
            assert_eq!(toml::from_str(&text), Ok(yes));
        }
    }

    #[test]
    fn what_was_changed_of_an_agent_is_kept_for_it_alone_until_it_is_put_back() {
        let folder = std::env::temp_dir().join(format!("xm-agent-options-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let kept = KeptAgentOptions::new(&folder);
        let nothing = AgentOptions::default();
        assert_eq!(kept.read("acme", "one"), Ok(nothing.clone()));

        let options = AgentOptions {
            command: Some("/work/one".into()),
            adapter: None,
            // None at all is not the same as those of the plugin.
            args: Some(Vec::new()),
            given_to: Some("one".into()),
            provider: Some("019b-1".into()),
            accepted: Some(accepted()),
            accepted_before: [("019b-2".into(), accepted())].into(),
            env: Some([("LOG".into(), "a = \"b\"\n".into())].into()),
            tools: [("a-set".into(), false), ("b-set".into(), true)].into(),
        };
        kept.write("acme", "one", &options).unwrap();
        assert_eq!(kept.read("acme", "one"), Ok(options.clone()));
        assert_eq!(kept.read("other", "one"), Ok(nothing.clone()));
        assert_eq!(kept.read("acme", "two"), Ok(nothing.clone()));

        // What is not right is told, and is not as if nothing were changed.
        let file = kept.file("acme", "one");
        let text = fs::read_to_string(&file).unwrap();
        for (wrong, why) in [
            (text.replace("/work/one", "one"), "whole path"),
            (text.replace("acme", "other"), "another agent"),
            (text.replace("command", "comand"), "unknown field"),
            (text.replace("false", "\"no\""), "boolean"),
            ("plugin = \"acme\"\nagent = \"one\"\n".into(), "options"),
        ] {
            fs::write(&file, wrong).unwrap();
            let told = kept.read("acme", "one").unwrap_err();
            assert!(told.contains(why), "{told}");
        }

        // One that cannot be written leaves the one there was: it is written beside it.
        kept.write("acme", "one", &options).unwrap();
        let mut other = options.clone();
        other.args = None;
        let part = folder.join("agents");
        let part = part.join(format!("{PART}{}", std::process::id()));
        fs::create_dir(&part).unwrap();
        assert!(kept.write("acme", "one", &other).is_err());
        assert_eq!(kept.read("acme", "one"), Ok(options));
        fs::remove_dir(&part).unwrap();
        kept.write("acme", "one", &other).unwrap();
        assert_eq!(kept.read("acme", "one"), Ok(other));
        assert_eq!(fs::read_dir(folder.join("agents")).unwrap().count(), 1);

        kept.write("acme", "one", &nothing).unwrap();
        assert!(!file.exists());
        kept.write("acme", "one", &nothing).unwrap();
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_yes_is_kept_for_each_provider() {
        let mut options = AgentOptions::default();
        let of = |mark: &str| AcceptedProvider {
            key_saved: Some(mark.into()),
            ..accepted()
        };
        options.accept("a".into(), of("1"));
        assert_eq!(
            (options.provider.as_ref(), options.accepted.as_ref()),
            (None, None)
        );
        assert_eq!(options.accepted_of("a"), Some(&of("1")));
        options.use_provider(Some(("a".into(), of("2"))));
        assert_eq!(options.accepted_of("a"), Some(&of("2")));
        // One chat is not all.
        options.accept("a".into(), of("3"));
        assert_eq!(options.accepted, Some(of("2")));
        assert_eq!(options.accepted_of("a"), Some(&of("3")));
        assert_eq!(options.accepted_of("b"), None);
        options.use_provider(Some(("b".into(), of("1"))));
        options.use_provider(None);
        assert_eq!(
            (options.provider.as_ref(), options.accepted.as_ref()),
            (None, None)
        );
        assert_eq!(options.accepted_of("a"), Some(&of("3")));
        assert_eq!(options.accepted_of("b"), Some(&of("1")));
        options.use_provider(Some(("a".into(), of("4"))));
        assert_eq!(options.accepted_of("a"), Some(&of("4")));
        // Chosen and never asked about, as in a copy.
        (options.provider, options.accepted) = (Some("c".into()), None);
        assert_eq!(options.accepted_of("c"), None);

        // Those that were written before there was more than one.
        let text =
            "provider = \"a\"\n[accepted]\naddress = \"https://a.example\"\nkey_saved = \"1\"\n";
        let options: AgentOptions = toml::from_str(text).unwrap();
        assert_eq!(options.accepted_of("a"), Some(&of("1")));
        assert!(options.accepted_before.is_empty());
        assert_eq!(
            toml::to_string(&options).unwrap(),
            text.replace("\n[", "\n\n[")
        );
    }

    #[test]
    fn an_agent_is_started_the_same_with_other_tools_and_with_a_key() {
        let started = AgentOptions {
            args: Some(Vec::new()),
            ..AgentOptions::default()
        };
        let mut other = started.clone();
        other.tools.insert("a-set".into(), false);
        other.provider = Some("019b-1".into());
        other.accepted = Some(accepted());
        other.accept("019b-2".into(), accepted());
        assert!(started.starts_as(&other) && other.starts_as(&started));
        other.args = None;
        assert!(!started.starts_as(&other));
    }
}
