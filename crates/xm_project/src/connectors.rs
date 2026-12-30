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
//! An address that is a secret itself, as one with a key in its path, is in the keychain too. In
//! place of `url` is then `url_in_keychain`, with a word of the user to know it by, or `""`. xmide
//! never takes that word from the address, whose host can be the secret.
//!
//! While its secrets are changed in the keychain, and after a save that did not end, it says which
//! can be those of before. No chat is given it then:
//!
//! ```toml
//! half_saved = ["GITHUB_TOKEN"]
//! ```
//!
//! Secrets are in the system's keychain, and here only what they are the values of. All headers are
//! taken for that. What looks like a secret elsewhere is refused, also in a file that was
//! written by hand. It is told by the name before it, or by its place in an address. In what is
//! typed or imported also by how a key begins (`ghp_`), and by a name with more after the word
//! (`DB_PASSWORD_PROD`); not in a file, so that one of before goes on until it is saved in its form.
//! So **these are not noticed**: another key whose name says nothing (`-p`, `--auth`), or that is an
//! argument of its own after one that does not start with `-`; one that is a part of the path of an
//! address, as some services give; and a password in an address with a / that is not written as %2F.
//!
//! The user can overrule it for an argument or a variable. The file then has it once more, whole,
//! so that it is refused again when its value is another:
//!
//! ```toml
//! args_not_secret = ["--sort-key=name", "--group-key city"] # The second is two arguments.
//! env_not_secret = { SORT_KEY = "name" }
//! ```
//!
//! What fits nothing any more is left out when it is written again, as it can have a real secret
//! that was moved to the keychain since. Never overruled are an address with a user or a password,
//! and what has a secret after a name and a `:`, as headers have.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::kept_files::{KeptFiles, not_written, text_of, writing};
use crate::own_agents::is_program_name;
use crate::secret_names::{
    has_key, has_known_key, has_secret_name, looks_like_secret, names_address, secret_in_argument,
    secret_variables_in_argument,
};

const NAME_LENGTH: usize = 40;
/// Stands for the name of a key in an argument, if only the key tells that it is one.
pub const KEY_IN_ARGUMENT: &str = "the beginning of a key";
/// Of the word for an address in the keychain.
const WORD_LENGTH: usize = 100;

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
    /// The secrets that a save was to change, which has not ended: the keychain can have one of now
    /// beside one of before, or for an address of before. Not to be given while there are any.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub half_saved: BTreeSet<String>,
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
        /// Arguments that are no secrets, though they look like it: see [`Connector::overrule`].
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        args_not_secret: BTreeSet<String>,
        /// The same for variables, each with the value for which it is so.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env_not_secret: BTreeMap<String, String>,
    },
    Http(Address),
    /// The older way, which is kept if it was imported, and never offered.
    Sse(Address),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Address {
    /// `None` if it is in the keychain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// If it is there: what the user calls it, which can be empty. In the file as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_in_keychain: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub headers_in_keychain: BTreeSet<String>,
}

/// What looks like a secret in a connector, for its form to ask about. Without any value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenForSecret {
    /// Which argument, the first being 0; `None` for a variable.
    pub argument: Option<usize>,
    /// The variable, or all the names in the argument that look like one of a secret.
    pub name: String,
    pub can_be_overruled: bool,
}

/// How an agent is written in the file of a connector.
pub fn agent_in_file(owner: &str, id: &str) -> String {
    format!("{owner}/{id}")
}

impl Connector {
    pub fn is_for(&self, owner: &str, id: &str) -> bool {
        self.agents.contains(&agent_in_file(owner, id))
    }

    /// All that looks like a secret in the arguments and variables, and was not overruled.
    pub fn taken_for_secrets(&self) -> Vec<TakenForSecret> {
        self.taken(true)
    }

    /// Also what is one `in_doubt`, or only what is refused in a file.
    fn taken(&self, in_doubt: bool) -> Vec<TakenForSecret> {
        let Server::Program {
            args,
            env,
            args_not_secret,
            env_not_secret,
            ..
        } = &self.server
        else {
            return Vec::new();
        };
        let mut all = Vec::new();
        let mut look = |argument, name: Option<String>, text: &str, is_overruled: bool| {
            let can_be_overruled = never_overruled(text).is_none();
            if let Some(name) = name.filter(|_| !is_overruled || !can_be_overruled) {
                all.push(TakenForSecret {
                    argument,
                    name,
                    can_be_overruled,
                });
            }
        };
        for (at, arg) in args.iter().enumerate() {
            let is_overruled = args_not_secret.contains(&with_its_value(args, at));
            look(Some(at), secrets_in(arg, in_doubt), arg, is_overruled);
        }
        for (name, value) in env {
            let is_one =
                is_secret_variable(name, value) || (in_doubt && is_variable_in_doubt(name, value));
            let is_overruled = env_not_secret.get(name) == Some(value);
            look(None, is_one.then(|| name.clone()), value, is_overruled);
        }
        all
    }

    /// The user says that `what` is no secret, for the value that it has now, which will be in the
    /// file as plain text: the form says so before. Nothing is done if it is not there any more.
    pub fn overrule(&mut self, what: &TakenForSecret) {
        if !self.taken_for_secrets().contains(what) {
            return;
        }
        let Server::Program {
            args,
            env,
            args_not_secret,
            env_not_secret,
            ..
        } = &mut self.server
        else {
            return;
        };
        if let Some(at) = what.argument {
            args_not_secret.insert(with_its_value(args, at));
        } else if let Some(value) = env.get(&what.name) {
            env_not_secret.insert(what.name.clone(), value.clone());
        }
    }

    /// Without what was overruled and is not there any more. So it is kept.
    #[must_use]
    pub fn tidied(mut self) -> Self {
        if let Server::Program {
            args,
            env,
            args_not_secret,
            env_not_secret,
            ..
        } = &mut self.server
        {
            let all: Vec<_> = (0..args.len()).map(|at| with_its_value(args, at)).collect();
            args_not_secret.retain(|it| all.contains(it));
            env_not_secret.retain(|name, value| env.get(name) == Some(value));
        }
        self
    }

    /// Whether it can be kept and given to an agent, as the user makes it or a file to import has it.
    ///
    /// # Errors
    /// Why not, for the user, without the value of anything.
    pub fn check(&self) -> Result<(), String> {
        self.checked(true)
    }

    /// The same, or without what is `in_doubt`: one in a file, where nobody can be asked.
    fn checked(&self, in_doubt: bool) -> Result<(), String> {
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
                ..
            } => {
                if !command.is_absolute() && !is_program_name(command) {
                    return Err("its program is neither a whole path nor a name alone".into());
                }
                let command = command.to_string_lossy();
                let options = command.split_whitespace().filter(|it| it.starts_with('-'));
                let mut options = options.filter_map(secret_in_argument);
                if let Some(name) = secret_in(&command).or_else(|| options.next()) {
                    return Err(format!(
                        "its program has what looks like a secret ({name}): arguments are not \
                         written there"
                    ));
                }
                if let Some(one) = self.taken(in_doubt).first() {
                    return Err(one.why_refused());
                }
                if let Some(at) = args.iter().position(|it| it.contains('\0')) {
                    return Err(format!("its argument {} cannot be given", at + 1));
                }
                check_variables(env, env_in_keychain)
            }
            Server::Http(address) | Server::Sse(address) => address.check(),
        }
    }
}

fn check_name(name: &str) -> Result<(), String> {
    let is_letter = |it: char| it.is_ascii_alphanumeric() || "-_".contains(it);
    if name.is_empty() {
        return Err(format!(
            "give it a name, of letters without accents, digits, - and _, at most {NAME_LENGTH}"
        ));
    }
    if name.len() > NAME_LENGTH || !name.chars().all(is_letter) {
        return Err(format!(
            "its name is to be of letters without accents, digits, - and _, at most {NAME_LENGTH}"
        ));
    }
    match known_as(name).starts_with("xmide_") {
        true => Err("names that start with xmide- or xmide_ are of xmide's own tools".into()),
        false => Ok(()),
    }
}

/// Whether agents take two connectors with these names for one, so that only one can be kept.
pub fn is_same_name(one: &str, other: &str) -> bool {
    known_as(one) == known_as(other)
}

/// A name as agents know it: some have `_` for `-` in the names of tools, and one of two names that
/// differ only in that, or in the case, is not given (`folded` in xm_agents).
fn known_as(name: &str) -> String {
    name.to_ascii_lowercase().replace('-', "_")
}

impl TakenForSecret {
    fn why_refused(&self) -> String {
        let name = &self.name;
        match self.argument {
            Some(at) => format!(
                "its argument {} has what looks like a secret ({name}), and all programs of this \
                 computer can read arguments: give it as a variable, if the server takes it so",
                at + 1
            ),
            None => {
                format!("{name} looks like a secret, and the value of one is only in the keychain")
            }
        }
    }
}

/// An argument as it is overruled: with the next one, if that can be its value.
fn with_its_value(args: &[String], at: usize) -> String {
    let its = args.get(at);
    let has_next = its.is_some_and(|it| it.starts_with('-') && !it.contains('='));
    let its = args.iter().skip(at).take(1 + usize::from(has_next));
    its.cloned().collect::<Vec<_>>().join(" ")
}

/// All the names of secrets in an argument, which can be a whole line of a shell: the user has to
/// see each before saying that it is none.
fn secrets_in(arg: &str, in_doubt: bool) -> Option<String> {
    let mut all = Vec::new();
    if let Some(first) = secret_in(arg) {
        let options = arg.split_whitespace().filter(|it| it.starts_with('-'));
        let options = options.filter_map(secret_in_argument);
        all.push(first);
        all.extend(options.chain(named_secrets(arg, &[':', '='])));
    }
    if in_doubt {
        let key = has_known_key(arg).then_some(KEY_IN_ARGUMENT);
        all.extend(secret_variables_in_argument(arg).chain(key));
    }
    let mut names: Vec<&str> = Vec::new();
    for name in all {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    (!names.is_empty()).then(|| names.join(", "))
}

/// What is a secret whatever the user says: what an address has before its host, and what follows
/// a name and a `:`, as in a header.
fn never_overruled(text: &str) -> Option<&str> {
    secret_in_address(text).or_else(|| named_secrets(text, &[':']).next())
}

/// What looks like a secret in an argument, or in the value of a variable.
fn secret_in(text: &str) -> Option<&str> {
    secret_in_argument(text)
        .or_else(|| named_secrets(text, &[':', '=']).next())
        .or_else(|| secret_in_address(text))
}

/// Whether the value of a variable looks like a secret, by its name or by what is in it.
fn is_secret_variable(name: &str, value: &str) -> bool {
    looks_like_secret(name) || secret_in(value).is_some()
}

/// Whether the form asks about it too, and an import keeps it apart.
fn is_variable_in_doubt(name: &str, value: &str) -> bool {
    has_secret_name(name)
        || has_known_key(value)
        || secret_variables_in_argument(value).next().is_some()
}

/// The same where it is only not shown, so it is one in doubt: also what is called an address, as
/// `DATABASE_URL`, and is not seen to be one of the web, what looks like a key by itself, and an
/// address with a password that has a `/` or the like in it. In the form it would be asked about.
pub fn may_be_secret_variable(name: &str, value: &str) -> bool {
    let is_user = |(before, _): (&str, &str)| before.contains(':');
    let address = value.split_once("://").map(|(_, it)| it.rsplit_once('@'));
    is_secret_variable(name, value)
        || is_variable_in_doubt(name, value)
        || (names_address(name) && web_address(value).is_err())
        || address.flatten().is_some_and(is_user)
        || has_key(value)
}

/// The names of secrets that have their value after one of `marks`, wherever in the text: a header
/// (`Authorization: Bearer ...`), JSON (`"token": "..."`), a part of an address (`?token=...`) or
/// of a line for a database (`;Password=...`). Not where the value is a variable that the
/// program reads, `Authorization:${AUTH}`.
fn named_secrets<'a>(text: &'a str, marks: &'a [char]) -> impl Iterator<Item = &'a str> {
    let is_letter = |it: char| it.is_alphanumeric() || "-_.".contains(it);
    text.match_indices(marks).filter_map(move |(at, mark)| {
        let before = text[..at].trim_end_matches([' ', '"', '\'', '\\']);
        let rest = before.trim_end_matches(is_letter);
        // First, as somebody else can have written a long text with many marks.
        let name = Some(&before[rest.len()..]).filter(|it| looks_like_secret(it))?;
        let value = text[at + 1..].trim_start_matches([' ', '"', '\'', '\\']);
        let value = value.split(['"', '&', ';', ',', '}']).next()?;
        // A file or an image of docker, and what it is there: /run/token:/token, me/token:latest.
        // Or a part of the name that AWS has for a secret: arn:aws:secretsmanager:...:secret:name.
        let is_path = mark == ":" && rest.ends_with(['/', '\\', ':']);
        let has_value = !value.is_empty() && !value.contains("${");
        (has_value && !is_path).then_some(name)
    })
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
        if value.contains('\0') {
            return Err(format!("the value of {name} cannot be given"));
        }
    }
    Ok(())
}

/// Whether an address can be put in the keychain: all but the secret in it is as for others.
///
/// # Errors
/// Why not, for the user, without the address.
pub fn check_secret_address(address: &str) -> Result<(), String> {
    check_address(address, false)
}

/// # Errors
/// If it is none of the web, for the user, without the address.
pub(crate) fn web_address(text: &str) -> Result<Url, String> {
    let url = Url::parse(text).ok();
    // What is cut away or put right in reading it would be another address than the one seen.
    let is_plain = !text.contains(|it: char| it.is_whitespace() || it.is_control());
    let is_web = |it: &Url| ["http", "https"].contains(&it.scheme()) && it.has_host();
    let url = url.filter(|it| is_plain && is_web(it));
    url.ok_or_else(|| "its address is not one that starts with https:// or http://".into())
}

fn check_address(text: &str, is_in_file: bool) -> Result<(), String> {
    let url = web_address(text)?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("its address has a user or a password in it: give them in a header".into());
    }
    if url.fragment().is_some() {
        return Err("its address has a #, and what follows is never sent".into());
    }
    match url.query_pairs().find(|it| looks_like_secret(&it.0)) {
        Some((name, _)) if is_in_file => Err(format!(
            "{name} in its address looks like a secret: give it in a header, or keep the whole \
             address in the keychain"
        )),
        _ => Ok(()),
    }
}

/// The word for an address in the keychain, which is in the file for all to read.
fn check_word(word: &str) -> Result<(), String> {
    let is_letter = |it: char| it.is_alphanumeric() || " -._".contains(it);
    match word.chars().count() <= WORD_LENGTH && word.chars().all(is_letter) {
        true => Ok(()),
        false => Err(format!(
            "the word for its address is to be of letters, digits, spaces, -, . and _, at most \
             {WORD_LENGTH}: it is not kept secret, so it cannot be the address"
        )),
    }
}

impl Address {
    fn check(&self) -> Result<(), String> {
        match (&self.url, &self.url_in_keychain) {
            (Some(url), None) => check_address(url, true)?,
            (None, Some(word)) => check_word(word)?,
            (None, None) => return Err("it has no address".into()),
            (Some(_), Some(_)) => {
                return Err("its address is there twice, in the file and in the keychain".into());
            }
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

    /// The file of one, to open it.
    pub fn file(&self, id: &str) -> PathBuf {
        self.0.file(id)
    }

    /// When the file of one was written, which can be again with the same in it.
    pub fn written(&self, id: &str) -> Option<SystemTime> {
        self.0.written(id)
    }

    fn wrong(&self, id: &str, why: &str) -> String {
        format!("{} cannot be used: {why}", self.0.file(id).display())
    }

    fn read(&self, id: &str) -> Result<Connector, String> {
        let read = self.0.read(id);
        let connector: Connector = read.map_err(|why| self.wrong(id, &why))?;
        connector
            .checked(false)
            .map_err(|why| self.wrong(id, &why))?;
        Ok(connector.tidied())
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
        if self.read(id) != Ok(was.clone().tidied()) {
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

    /// Whether the connector `id` is there and is not what it `was`, of those that [`Self::all`] gave.
    pub fn is_another(&self, id: &str, was: &Result<Connector, String>) -> bool {
        self.all().iter().any(|(its, now)| its == id && now != was)
    }

    /// [`Self::remove`], unless it [`Self::is_another`] by now.
    ///
    /// # Errors
    /// Why it is still there, for the user.
    pub fn remove_unchanged(
        &self,
        id: &str,
        was: &Result<Connector, String>,
    ) -> Result<(), String> {
        let _alone = writing();
        if self.is_another(id, was) {
            return Err("it was changed meanwhile".into());
        }
        let not_removed = |error| format!("it cannot be removed: {error}");
        self.0.remove(id).map_err(not_removed)
    }

    /// What is written of one, if it can be kept as `id`, or as a new one.
    fn text_of(&self, id: Option<&str>, connector: &Connector) -> Result<String, String> {
        // Not all that the form asks: one of before can be given to one more agent in the list.
        connector.checked(false)?;
        let known = known_as(&connector.name);
        let all = self.all().into_iter().filter(|it| Some(&*it.0) != id);
        let mut others = all.filter_map(|it| it.1.ok());
        if let Some(other) = others.find(|it| known_as(&it.name) == known) {
            return Err(has_name(&other.name));
        }
        text_of(&connector.clone().tidied())
    }
}

fn has_name(other: &str) -> String {
    format!("another one is called {other}, and agents do not tell the two names apart")
}

#[cfg(test)]
mod tests;
