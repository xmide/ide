//! The connectors: servers of tools (MCP) that the user has once, and gives to the agents of
//! their choice. On this machine only, beside the user's own agents and with the same rules
//! (`own_agents.rs`), a file for each:
//!
//! ```toml
//! name = "github"
//! # Where it counts; without it in every folder.
//! folder = "/work/site"
//! # Those it is given to: who declared the agent, and its id.
//! agents = ["xmide.agents/claude", "custom/0193f0a1b2c3-1f4-0000"]
//!
//! [server.program]
//! command = "npx"
//! args = ["-y", "server-github"]
//! env = { LOG = "1" }
//! env_in_keychain = ["GITHUB_TOKEN"]
//! ```
//!
//! A server that is an address has, in place of that:
//!
//! ```toml
//! [server.http]
//! url = "https://example.com/mcp"
//! headers_in_keychain = ["Authorization"]
//! ```
//!
//! Secrets are in the system's keychain, and here only what they are the values of. All headers are
//! taken for that. What looks like a secret elsewhere is refused, also in a file that was
//! written by hand. It is told by the name before it, or by its place in an address, so **these
//! are not noticed**: a key whose name says nothing (`-p`, `--auth`), or that is an argument of
//! its own after one that does not start with `-`; one that is a part of the path of an address,
//! as some services give; and a password in an address with a / that is not written as %2F.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::kept_files::KeptFiles;
use crate::own_agents::is_program_name;
use crate::secret_names::{looks_like_secret, secret_in_argument};

const NAME_LENGTH: usize = 40;
/// How large a file can be, in bytes.
const LARGEST: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connector {
    /// What the agents call it too. No two differ only in the case, or in - and _.
    pub name: String,
    /// The one folder it counts in, as [`crate::RealFolder::path`] has it: neither through a link
    /// nor in another case. `None` for all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    /// The agents it is given to, as [`agent_in_file`] writes them. One that is gone stays, as its
    /// plugin may come back: who counts them counts the agents there are, with [`Self::is_for`].
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub agents: BTreeSet<String>,
    pub server: Server,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Server {
    Program {
        /// A whole path, or a name that is looked up in `PATH`.
        command: PathBuf,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: BTreeMap<String, String>,
        /// The variables whose values are secret.
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        env_in_keychain: BTreeSet<String>,
    },
    Http(Address),
    /// The older way, which is kept if it was imported, and never offered.
    Sse(Address),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Address {
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub headers_in_keychain: BTreeSet<String>,
}

/// How an agent is written in the file of a connector.
pub fn agent_in_file(owner: &str, id: &str) -> String {
    format!("{owner}/{id}")
}

impl Connector {
    pub fn is_for(&self, owner: &str, id: &str) -> bool {
        self.agents.contains(&agent_in_file(owner, id))
    }

    /// Whether it can be kept and given to an agent.
    ///
    /// # Errors
    /// Why not, for the user, without the value of anything.
    pub fn check(&self) -> Result<(), String> {
        check_name(&self.name)?;
        if self.folder.as_ref().is_some_and(|it| !it.is_absolute()) {
            return Err("its folder is not a whole path".into());
        }
        let is_agent = |it: &String| {
            let parts = it.split_once('/');
            parts.is_some_and(|(owner, id)| !owner.is_empty() && !id.is_empty())
        };
        if let Some(agent) = self.agents.iter().find(|it| !is_agent(it)) {
            return Err(format!("\u{201c}{agent}\u{201d} is not an agent"));
        }
        match &self.server {
            Server::Program {
                command,
                args,
                env,
                env_in_keychain,
            } => {
                if !command.is_absolute() && !is_program_name(command) {
                    return Err("its program is neither a whole path nor a name alone".into());
                }
                check_args(args)?;
                check_variables(env, env_in_keychain)
            }
            Server::Http(address) | Server::Sse(address) => address.check(),
        }
    }
}

fn check_name(name: &str) -> Result<(), String> {
    let is_letter = |it: char| it.is_ascii_alphanumeric() || "-_".contains(it);
    if name.is_empty() || name.len() > NAME_LENGTH || !name.chars().all(is_letter) {
        return Err(format!(
            "its name is to be of letters without accents, digits, - and _, at most {NAME_LENGTH}"
        ));
    }
    match known_as(name).starts_with("xmide_") {
        true => Err("names that start with xmide- or xmide_ are of xmide's own tools".into()),
        false => Ok(()),
    }
}

/// A name as agents know it: some have `_` for `-` in the names of tools, and one of two names that
/// differ only in that, or in the case, is not given (`folded` in xm_agents).
fn known_as(name: &str) -> String {
    name.to_ascii_lowercase().replace('-', "_")
}

fn check_args(args: &[String]) -> Result<(), String> {
    for (at, arg) in args.iter().enumerate() {
        if let Some(what) = secret_in(arg) {
            return Err(format!(
                "its argument {} has what looks like a secret ({what}), and all programs of this \
                 computer can read arguments: give it as a variable, if the server takes it so",
                at + 1
            ));
        }
        if arg.contains('\0') {
            return Err(format!("its argument {} cannot be given", at + 1));
        }
    }
    Ok(())
}

/// What looks like a secret in an argument, or in the value of a variable.
fn secret_in(text: &str) -> Option<&str> {
    secret_in_argument(text)
        .or_else(|| named_secret(text))
        .or_else(|| secret_in_address(text))
}

/// The name of a secret that has its value after it, wherever in the text: a header
/// (`Authorization: Bearer ...`), JSON (`"token": "..."`), a part of an address (`?token=...`) or
/// of a line for a database (`;Password=...`). Not where the value is a variable that the
/// program reads, `Authorization:${AUTH}`.
fn named_secret(text: &str) -> Option<&str> {
    let is_letter = |it: char| it.is_alphanumeric() || "-_.".contains(it);
    let mut names = text.match_indices([':', '=']).filter_map(|(at, mark)| {
        let before = text[..at].trim_end_matches([' ', '"', '\'', '\\']);
        let rest = before.trim_end_matches(is_letter);
        let value = text[at + 1..].trim_start_matches([' ', '"', '\'', '\\']);
        let value = value.split(['"', '&', ';', ',', '}']).next()?;
        // A file or an image of docker, and what it is there: /run/token:/token, me/token:latest.
        let is_path = mark == ":" && rest.ends_with(['/', '\\']);
        let has_value = !value.is_empty() && !value.contains("${");
        (has_value && !is_path).then_some(&before[rest.len()..])
    });
    names.find(|it| looks_like_secret(it))
}

/// The user or password of an address that is in a text.
fn secret_in_address(text: &str) -> Option<&'static str> {
    let has_secret = |(at, _)| {
        // Alone it can be a token on the web, and elsewhere it is a name: ssh://git@host.
        let is_web = text[..at].ends_with("http") || text[..at].ends_with("https");
        let mut parts = text[at + 3..].split(|it: char| it.is_whitespace() || "/?\"".contains(it));
        let user = parts.next().and_then(|it| it.rsplit_once('@'));
        user.is_some_and(|(user, _)| match user.split_once(':') {
            Some((name, password)) => !password.is_empty() || (is_web && !name.is_empty()),
            None => is_web && !user.is_empty(),
        })
    };
    let has_one = text.match_indices("://").any(has_secret);
    has_one.then_some("the user or password of an address")
}

fn check_variables(
    env: &BTreeMap<String, String>,
    in_keychain: &BTreeSet<String>,
) -> Result<(), String> {
    let is_wrong = |it: &&String| {
        it.is_empty() || it.contains(|it: char| it == '=' || it.is_whitespace() || it.is_control())
    };
    if env.keys().chain(in_keychain).any(|it| is_wrong(&it)) {
        return Err("the name of one of its variables has a space or an =, or is empty".into());
    }
    if let Some(name) = in_keychain.iter().find(|it| env.contains_key(*it)) {
        return Err(format!("{name} is there twice"));
    }
    for (name, value) in env {
        if looks_like_secret(name) || secret_in(value).is_some() {
            return Err(format!(
                "{name} looks like a secret, and the value of one is only in the keychain"
            ));
        }
        if value.contains('\0') {
            return Err(format!("the value of {name} cannot be given"));
        }
    }
    Ok(())
}

impl Address {
    fn check(&self) -> Result<(), String> {
        let url = Url::parse(&self.url).ok();
        // What is cut away or put right in reading it would be another address than the one seen.
        let is_plain = !self
            .url
            .contains(|it: char| it.is_whitespace() || it.is_control());
        let is_web = |it: &Url| ["http", "https"].contains(&it.scheme()) && it.has_host();
        let Some(url) = url.filter(|it| is_plain && is_web(it)) else {
            return Err("its address is not one that starts with https:// or http://".into());
        };
        if !url.username().is_empty() || url.password().is_some() {
            return Err("its address has a user or a password in it: give them in a header".into());
        }
        if url.fragment().is_some() {
            return Err("its address has a #, and what follows is never sent".into());
        }
        if let Some((name, _)) = url.query_pairs().find(|it| looks_like_secret(&it.0)) {
            return Err(format!(
                "{name} in its address looks like a secret: give it in a header"
            ));
        }
        let mut names = HashSet::new();
        for name in &self.headers_in_keychain {
            let is_letter = |it: char| it.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(it);
            if name.is_empty() || !name.chars().all(is_letter) {
                return Err(
                    "the name of one of its headers has a letter that none can have".into(),
                );
            }
            if !names.insert(name.to_ascii_lowercase()) {
                return Err(format!("the header {name} is there twice"));
            }
        }
        Ok(())
    }
}

/// Where they are written.
#[derive(Debug, Clone)]
pub struct KeptConnectors(KeptFiles);

impl KeptConnectors {
    /// Those written in the folder `sessions`.
    pub fn new(sessions: &Path) -> Self {
        Self(KeptFiles::new(sessions, "connectors"))
    }

    /// The ids of all there are, the oldest first, each with what it is or why its file cannot
    /// be used. Of two with one name, as two windows can write them at once, the oldest has it.
    /// A folder that cannot be read is told as a connector with no id.
    pub fn all(&self) -> Vec<(String, Result<Connector, String>)> {
        let mut all = self.0.all(|id| self.read(id));
        let mut names: HashMap<_, String> = HashMap::new();
        for (id, its) in &mut all {
            let Ok(connector) = its else { continue };
            let known = known_as(&connector.name);
            if let Some(other) = names.get(&known) {
                *its = Err(self.wrong(id, &has_name(other)));
            } else {
                names.insert(known, connector.name.clone());
            }
        }
        all
    }

    fn wrong(&self, id: &str, why: &str) -> String {
        format!("{} cannot be used: {why}", self.0.file(id).display())
    }

    fn read(&self, id: &str) -> Result<Connector, String> {
        let file = self.0.file(id);
        let not_read = |error| self.wrong(id, &format!("it cannot be read: {error}"));
        // A link can lead to what somebody else writes, and a pipe never ends.
        if !fs::symlink_metadata(&file).map_err(not_read)?.is_file() {
            return Err(self.wrong(id, "it is a link or a folder, and not a file"));
        }
        let mut text = String::new();
        let mut file = fs::File::open(&file)
            .map_err(not_read)?
            .take(LARGEST as u64 + 1);
        file.read_to_string(&mut text).map_err(not_read)?;
        if text.len() > LARGEST {
            return Err(self.wrong(id, "it is too large"));
        }
        let connector: Connector =
            toml::from_str(&text).map_err(|error| self.wrong(id, &why_not_read(&error, &text)))?;
        connector.check().map_err(|why| self.wrong(id, &why))?;
        Ok(connector)
    }

    /// Keeps one more, and gives its id, which no other has or had.
    ///
    /// # Errors
    /// Why not, for the user.
    pub fn add(&self, connector: &Connector) -> Result<String, String> {
        let _alone = writing();
        let text = self.text_of(None, connector)?;
        self.0.add(&text).map_err(not_written)
    }

    /// Writes what the user made of the connector `id`, which was `was` when they began.
    ///
    /// # Errors
    /// Why not, for the user, as when another window changed or removed it since. It is as it was
    /// then.
    pub fn write(&self, id: &str, was: &Connector, connector: &Connector) -> Result<(), String> {
        let _alone = writing();
        let text = self.text_of(Some(id), connector)?;
        if self.read(id).as_ref() != Ok(was) {
            return Err("it was changed or removed meanwhile, in another window or by hand".into());
        }
        self.0.write(id, &text).map_err(not_written)
    }

    /// Its secrets are not here, and stay in the keychain.
    ///
    /// # Errors
    /// Why its file cannot be taken away, for the user.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let _alone = writing();
        let not_removed = |error| format!("it cannot be removed: {error}");
        self.0.remove(id).map_err(not_removed)
    }

    /// What is written of one, if it can be kept as `id`, or as a new one.
    fn text_of(&self, id: Option<&str>, connector: &Connector) -> Result<String, String> {
        connector.check()?;
        let known = known_as(&connector.name);
        let all = self.all().into_iter().filter(|it| Some(&*it.0) != id);
        let mut others = all.filter_map(|it| it.1.ok());
        if let Some(other) = others.find(|it| known_as(&it.name) == known) {
            return Err(has_name(&other.name));
        }
        // A path that is not Unicode cannot be written as TOML.
        let text = toml::to_string(connector).map_err(|error| not_written(&error))?;
        match text.len() > LARGEST {
            true => Err("it is too large".into()),
            false => Ok(text),
        }
    }
}

/// One at a time in this xmide, so that what was looked at is still so when it is written. Another
/// xmide can come between, in the instant that it takes.
fn writing() -> MutexGuard<'static, ()> {
    static WRITING: Mutex<()> = Mutex::new(());
    WRITING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn has_name(other: &str) -> String {
    format!("another one is called {other}, and agents do not tell the two names apart")
}

fn not_written(error: impl std::fmt::Display) -> String {
    format!("it cannot be written: {error}")
}

/// Where a file is wrong, and what is if that can be said without a value: somebody may have
/// written a secret there by hand.
fn why_not_read(error: &toml::de::Error, text: &str) -> String {
    let at = error.span().map_or(0, |it| it.start);
    let line = text.bytes().take(at).filter(|it| *it == b'\n').count() + 1;
    let names = ["unknown field", "missing field"];
    let why = error.message().trim();
    match names.iter().any(|it| why.starts_with(it)) {
        true => format!("line {line}: {why}"),
        false => format!("line {line} is not right"),
    }
}

#[cfg(test)]
mod tests;
