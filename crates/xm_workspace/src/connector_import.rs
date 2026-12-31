//! The connectors that a file has under `mcpServers`, as the `.mcp.json` of a project does:
//!
//! ```json
//! {"mcpServers": {
//!     "github": {"command": "npx", "args": ["-y", "server-github"], "env": {"LOG": "1"}},
//!     "mail": {"type": "http", "url": "https://example.com/mcp", "headers": {"X-Key": "..."}}
//! }}
//! ```
//!
//! The one of a project is read too as a chat starts, for an agent that does not read it itself
//! (`agent_chat/project_servers.rs`).
//!
//! Read as <https://code.claude.com/docs/en/mcp> has it on 2026-12-29. The user chooses the file, and
//! somebody else may have written it: it is only read here, once, and each server is shown whole
//! before anything is made of it. A refusal has nothing of the file in it.
//!
//! - What looks like a secret in a variable is one, with the rules of the form, and so is every
//!   header. An address that cannot be in a file for what it has after its `?` is one as a whole.
//!   No value of one is shown. So a variable whose name does not say that it is one, as
//!   `NODE_OPTIONS`, is not taken before the user opened the server in the form: with a word that
//!   looks like a secret in it the file could hide what else is there.
//! - `${NAME}` is what the program that reads the file has as a variable. xmide never fills it in: a
//!   file could send any variable of the user to its own address. So it is for the user to write what
//!   belongs there. Of `${NAME:-other}` the other is taken, and that is told. In an argument
//!   `${NAME}` stays if the server is given that variable, as some fill it in by themselves, and
//!   that is told. `${env:NAME}` and `${input:name}` of other programs are the same.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use serde_json::value::RawValue;
use url::Url;
use xm_project::{
    Address, Connector, KEY_IN_ARGUMENT, RealFolder, Server, check_secret_address,
    looks_like_secret,
};

use crate::agent_chat::{ADDRESS_SECRET, check_secret};
use crate::agent_import::{Table, read_text};
use crate::agent_messages::words;
use crate::secrets::Secret;
use crate::shown_folder::seen;

/// How many servers a file may have, and how many letters what is shown of one.
const MOST: usize = 50;
const LONGEST: usize = 4000;
/// How long all of a server may be in the file, in bytes, before it is looked at.
const LARGEST_SERVER: usize = 64 * 1024;
const NO_SERVERS: &str = "its mcpServers has no servers";
const NO_TABLE: &str = "it has no mcpServers, where the servers are";
const TOO_LONG: &str = "it is too long to be shown whole";

pub(crate) struct ConnectorsFile {
    pub servers: Vec<FoundServer>,
    /// The names of what else it has, which is not taken.
    pub unknown: Vec<String>,
    /// The project that it is of, if it is of one.
    pub folder: Option<PathBuf>,
}

/// A server of a file.
pub(crate) struct FoundServer {
    /// As it is shown.
    pub name: String,
    /// Or why it cannot be imported.
    pub server: Result<Importable, String>,
    /// All that the file has for it, as it is there.
    pub written: Secret,
}

impl FoundServer {
    /// What the file has for it beside what xmide takes, `its`, each with its value: an agent that reads
    /// the file by itself may use that, as a folder to start it in or a command that makes a header.
    ///
    /// # Errors
    /// Why not all of it can be shown, for the user.
    pub fn others(&self, its: &Importable) -> Result<Vec<String>, String> {
        let cannot = |_| "it is not written as a server is".to_owned();
        let all: Table<&RawValue> = serde_json::from_str(self.written.expose()).map_err(cannot)?;
        let known = taken_of(&its.connector.server);
        let others = all.0.iter().filter(|it| !known.contains(&&*it.0));
        let shown = others.map(|(name, its)| {
            let its = serde_json::from_str(its.get()).map_err(cannot)?;
            match has_secret(name, &its) {
                true => Err(format!("{} has what looks like a secret", seen(name))),
                false => Ok(format!("{name}: {its}")),
            }
        });
        shown.collect()
    }
}

/// Whether a text in it has a name that is that of a secret.
fn has_secret(name: &str, its: &serde_json::Value) -> bool {
    use serde_json::Value::{Array, Object, String};
    match its {
        String(it) => !it.is_empty() && looks_like_secret(name),
        Array(all) => all.iter().any(|it| has_secret(name, it)),
        Object(all) => all.iter().any(|(name, it)| has_secret(name, it)),
        _ => false,
    }
}

/// What is taken of what the file has for a server.
fn taken_of(server: &Server) -> &'static [&'static str] {
    match server {
        Server::Program { .. } => &["type", "command", "args", "env"],
        Server::Http(_) | Server::Sse(_) => &["type", "url", "headers"],
    }
}

/// The file in which a project names servers, for several agents.
pub(crate) const PROJECT_FILE: &str = ".mcp.json";

pub(crate) struct Importable {
    /// Given to no agent, and for every folder.
    pub connector: Connector,
    /// Without a value where the file has none, or one that is for the user to write.
    pub secrets: Vec<(String, Option<Secret>)>,
    /// Those of them that are only by their value, which the user has not seen.
    pub unseen: Vec<String>,
    /// Each `${NAME}` that the user has to write something for.
    pub to_fill: Vec<String>,
    /// Those that stay in an argument, as the server has a variable with that name.
    pub stay: Vec<String>,
    /// The names of those that have what the file says to take if there is none.
    pub filled: Vec<String>,
    /// The address as it is shown.
    pub address: Option<String>,
    /// The names of what else it has, which is not taken.
    pub unknown: Vec<String>,
}

impl Importable {
    /// Why it cannot be a connector as it is, though the user can make one of it.
    pub fn why_not(&self) -> Option<String> {
        // Before all else, as nothing in the form says it.
        if let Some(name) = self.unseen.first() {
            return Some(format!(
                "the value of {} is not shown, as it has what looks like a secret in it, and it \
                 can change what the program does. Look at it in the file first",
                seen(name)
            ));
        }
        if let Some(it) = self.to_fill.first() {
            return Some(format!(
                "it has {it}, a variable of the computer that uses the file. xmide does not fill \
                 it in: what belongs there is for you to write"
            ));
        }
        let is_program = matches!(self.connector.server, Server::Program { .. });
        for (name, value) in &self.secrets {
            let checked = match value {
                Some(value) => check_secret(name, value, is_program),
                None => Err(format!("the file has no value for the secret {name}")),
            };
            if let Err(why) = checked {
                return Some(seen(&why));
            }
        }
        self.connector.check().err().map(|it| seen(&it))
    }

    /// Why not all that matters is in what [`Self::shown`] says of it, to an agent that starts it as the
    /// file has it.
    pub fn why_unseen(&self) -> Option<String> {
        if let Some(name) = self.unseen.first() {
            let name = seen(name);
            return Some(format!(
                "the value of {name} has what looks like a secret in it, and it can change what the \
                 program does"
            ));
        }
        let taken = self.connector.taken_for_secrets();
        let one = taken.iter().find(|it| it.argument.is_some())?;
        let name = seen(&one.name);
        Some(format!("{name} in its command looks like a secret"))
    }

    /// The program and each of its arguments, as they are shown.
    pub fn command(&self) -> Vec<String> {
        let Server::Program { command, args, .. } = &self.connector.server else {
            return Vec::new();
        };
        let taken = self.connector.taken_for_secrets();
        let line = |(at, arg): (usize, &String)| {
            let its = |at| taken.iter().find(|it| it.argument == Some(at));
            // Its value can be the next one.
            let is_value = || {
                let before = args.get(at.checked_sub(1)?)?;
                (before.starts_with('-') && !before.contains('=')).then_some(())?;
                its(at - 1)
            };
            match its(at).or_else(is_value) {
                // An option alone, if the key is not in it as in -pKEY.
                Some(it)
                    if arg.starts_with('-')
                        && !arg.contains(['=', ' ', ':'])
                        && !it.name.contains(KEY_IN_ARGUMENT) =>
                {
                    seen(arg)
                }
                Some(it) => format!("(not shown: {} looks like a secret)", seen(&it.name)),
                None => seen(arg),
            }
        };
        let args = args.iter().enumerate().map(line);
        [seen(&command.display().to_string())]
            .into_iter()
            .chain(args)
            .collect()
    }

    /// The variables that are kept in a file, as they are shown.
    pub fn variables(&self) -> Vec<String> {
        match &self.connector.server {
            Server::Program { env, .. } => {
                let shown = env.iter().map(|(name, value)| format!("{name}={value}"));
                shown.map(|it| seen(&it)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// All that it starts or reaches, as the file has it: the command with its arguments, then each
    /// variable, or the address with each header. What is not shown is said in place of the value.
    pub fn shown(&self) -> Vec<String> {
        let as_written = |it: &str| match it.is_empty() || it.contains([' ', '"', '\\', '\n']) {
            true => serde_json::Value::from(it).to_string(),
            false => it.to_owned(),
        };
        let secrets = self.secrets.iter();
        let (first, not_shown, open) = match &self.connector.server {
            Server::Program {
                command, args, env, ..
            } => {
                let command = command.to_string_lossy();
                let all = [&*command].into_iter().chain(args.iter().map(|it| &**it));
                let command = all.map(as_written).collect::<Vec<_>>().join(" ");
                let open = env
                    .iter()
                    .map(|it| format!("{}={}", it.0, as_written(it.1)));
                let not_shown = "=(not shown: it looks like a secret)";
                (command, not_shown, open.collect())
            }
            Server::Http(its) | Server::Sse(its) => {
                // As it is reached: a letter of another alphabet can pass for one of this, and one
                // that is not seen goes.
                let is_other = |it: &&String| !it.is_ascii();
                let reached = its.url.as_ref().filter(is_other);
                let reached = reached.and_then(|it| Some(Url::parse(it).ok()?.to_string()));
                let address = reached.or_else(|| self.address.clone());
                (address.unwrap_or_default(), ": (not shown)", Vec::new())
            }
        };
        // An address that is a secret has its own words.
        let secrets = secrets.filter(|it| it.0 != ADDRESS_SECRET);
        let secrets = secrets.map(|it| format!("{}{not_shown}", it.0));
        [first].into_iter().chain(open).chain(secrets).collect()
    }

    /// The names of its secrets, as they are shown.
    pub fn secret_names(&self) -> Vec<String> {
        self.secrets.iter().map(|it| seen(&it.0)).collect()
    }

    /// All that is shown of it.
    pub fn texts(&self) -> String {
        let all = [
            self.command(),
            self.variables(),
            self.address.iter().cloned().collect(),
            self.secret_names(),
            self.to_fill.clone(),
            self.filled.clone(),
            self.unknown.clone(),
        ];
        format!("{} {}", seen(&self.connector.name), all.concat().join(" "))
    }
}

/// The servers in `file`, which the user chose in a window with the folder `here`.
///
/// # Errors
/// Why there are none to be had, for the user.
pub(crate) fn read_file(file: &Path, here: Option<&Path>) -> Result<ConnectorsFile, String> {
    let text = Secret::new(read_text(file, "a list of servers")?);
    let mut found = read_servers(text.expose().trim_start_matches('\u{feff}'))?;
    found.folder = folder_of(file, here);
    Ok(found)
}

/// The one that is open, for a file in it, or else the one that has it as the file of its project.
fn folder_of(file: &Path, here: Option<&Path>) -> Option<PathBuf> {
    let real = |it: &Path| Some(RealFolder::of(it).ok()?.path().to_path_buf());
    let its = real(file.parent()?)?;
    let here = here.and_then(real).filter(|it| its.starts_with(it));
    here.or_else(|| match file.file_name()?.to_str()? {
        ".mcp.json" => Some(its),
        // As Cursor has it.
        "mcp.json" if its.ends_with(".cursor") => Some(its.parent()?.to_path_buf()),
        _ => None,
    })
}

/// The servers that the file of a project names, which is in `folder`: that and no other. None if there
/// is no file, or none in it.
///
/// # Errors
/// Why they cannot be had, for the user.
#[allow(
    clippy::disallowed_methods,
    reason = "no agent works in a folder of another machine: a chat has one of this"
)]
pub(crate) fn read_of_project(folder: &Path) -> Result<Vec<FoundServer>, String> {
    let file = folder.join(PROJECT_FILE);
    let cannot = |error: io::Error| format!("it cannot be read: {error}");
    let is_missing = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    if file.symlink_metadata().is_err_and(|it| is_missing(&it)) {
        return Ok(Vec::new());
    }
    // A project can have it lead to a file of the user, or to what another writes later.
    let real = file.canonicalize().map_err(cannot)?;
    if !real.starts_with(folder.canonicalize().map_err(cannot)?) {
        return Err("it is a link that leads out of the project".into());
    }
    let text = Secret::new(read_text(&real, "a list of servers")?);
    let text = text.expose().trim_start_matches('\u{feff}');
    match read_servers(text) {
        Err(why) if why == NO_SERVERS => Ok(Vec::new()),
        found => Ok(found?.servers),
    }
}

/// The servers that an agent finds that reads the file in `folder` by itself: also behind a link that
/// leads out of the project, which it follows. None if there is no file, or none in it.
///
/// # Errors
/// Why it is not known, for the user. The agent may understand the file all the same.
pub(crate) fn read_as_agent(folder: &Path) -> Result<Vec<FoundServer>, String> {
    let Some(text) = text_for_agent(folder)? else {
        return Ok(Vec::new());
    };
    match read_servers(text.expose()) {
        Err(why) if why == NO_SERVERS => Ok(Vec::new()),
        // The agent may know another form of the file.
        Err(why) if why == NO_TABLE && names_for_agent(folder)?.is_empty() => Ok(Vec::new()),
        found => Ok(found?.servers),
    }
}

/// Every name that such an agent could take for that of a server in the file in `folder`, whatever is
/// wrong with the server. No others: that a name of no server does no harm is not said anywhere.
///
/// # Errors
/// As [`read_as_agent`].
pub(crate) fn names_for_agent(folder: &Path) -> Result<Vec<String>, String> {
    let Some(text) = text_for_agent(folder)? else {
        return Ok(Vec::new());
    };
    let table = |text| serde_json::from_str::<Table<&RawValue>>(text);
    let file = match table(text.expose()) {
        // It is JSON, and no table.
        Err(why) if why.is_data() => return Ok(Vec::new()),
        file => file.map_err(|it| not_json(&it))?,
    };
    let mut tables = Vec::new();
    for (key, its) in file.0 {
        match table(its.get()) {
            Ok(its) => tables.push((key, its)),
            Err(why) if why.is_data() => {}
            // As half of a sign, which others read, with all that is beside it.
            Err(_) => return Err("a name in it is not text".into()),
        }
    }
    let is_all = |it: &(String, _)| it.0 == "mcpServers";
    // Some files have the servers without mcpServers around them.
    if !tables.iter().any(is_all) {
        return Ok(tables.into_iter().map(|it| it.0).collect());
    }
    let its = tables.into_iter().filter(is_all).flat_map(|it| it.1.0);
    Ok(its.map(|it| it.0).collect())
}

/// `None` if there is nothing that a program of this user can read there, or it is empty.
#[allow(
    clippy::disallowed_methods,
    reason = "no agent works in a folder of another machine: a chat has one of this"
)]
fn text_for_agent(folder: &Path) -> Result<Option<Secret>, String> {
    use io::ErrorKind::{NotADirectory, NotFound, PermissionDenied};
    let file = folder.join(PROJECT_FILE);
    match file.metadata() {
        Err(error) if matches!(error.kind(), NotFound | NotADirectory | PermissionDenied) => {
            return Ok(None);
        }
        Ok(its) if its.is_dir() => return Ok(None),
        _ => {}
    }
    let text = read_text(&file, "a list of servers")?;
    let text = text.trim_start_matches('\u{feff}');
    Ok((!text.trim().is_empty()).then(|| Secret::new(text.to_owned())))
}

fn not_json(error: &serde_json::Error) -> String {
    match error.is_data() {
        true => NO_TABLE.to_owned(),
        false => {
            let line = error.line();
            format!("it is not JSON: line {line} is not right. Comments are not read")
        }
    }
}

fn read_servers(text: &str) -> Result<ConnectorsFile, String> {
    let file: Table<&RawValue> = serde_json::from_str(text).map_err(|it| not_json(&it))?;
    let servers: Option<Table<&RawValue>> = file.get("mcpServers", "a table of servers")?;
    let servers = servers.ok_or(NO_TABLE)?.0;
    if servers.is_empty() {
        return Err(NO_SERVERS.into());
    }
    if servers.len() > MOST {
        return Err(format!("it has more than {MOST} servers"));
    }
    let found = servers.iter().map(|(name, its)| FoundServer {
        name: words(name, 60),
        server: read_server(name, its),
        written: Secret::new(its.get().to_owned()),
    });
    let mut unknown = file.others(&["mcpServers"]);
    unknown.truncate(MOST);
    Ok(ConnectorsFile {
        servers: found.collect(),
        unknown,
        folder: None,
    })
}

fn read_server(name: &str, its: &RawValue) -> Result<Importable, String> {
    if its.get().len() > LARGEST_SERVER {
        return Err(TOO_LONG.into());
    }
    let its: Table<&RawValue> =
        serde_json::from_str(its.get()).map_err(|_| "it is not written as a server is")?;
    let kind: Option<String> = its.get("type", "a text")?;
    let command: Option<String> = its.get("command", "a text")?;
    let url: Option<String> = its.get("url", "a text")?;
    let mut found = Importable {
        connector: Connector {
            name: name.to_owned(),
            folder: None,
            agents: BTreeSet::new(),
            half_saved: BTreeSet::new(),
            server: Server::Http(Address {
                url: None,
                url_in_keychain: None,
                headers_in_keychain: BTreeSet::new(),
            }),
        },
        secrets: Vec::new(),
        unseen: Vec::new(),
        to_fill: Vec::new(),
        stay: Vec::new(),
        filled: Vec::new(),
        address: None,
        unknown: Vec::new(),
    };
    match (kind.as_deref(), command, url) {
        (_, Some(_), Some(_)) => return Err("it has a command and an address".into()),
        (None | Some("stdio"), Some(command), None) => {
            found.read_program(&command, &its)?;
        }
        (None | Some("http" | "streamable-http" | "sse"), None, Some(url)) => {
            found.read_address(&url, &its)?;
            if kind.as_deref() == Some("sse")
                && let Server::Http(it) = &found.connector.server
            {
                found.connector.server = Server::Sse(it.clone());
            }
        }
        (None | Some("stdio"), ..) => return Err("it does not say what it starts".into()),
        (Some("http" | "streamable-http" | "sse"), ..) => {
            return Err("it does not say its address".into());
        }
        _ => {
            return Err(
                "it is of a kind that xmide does not have: only stdio, http and sse".into(),
            );
        }
    }
    found.unknown = its.others(taken_of(&found.connector.server));
    if found.texts().chars().count() > LONGEST {
        return Err(TOO_LONG.into());
    }
    Ok(found)
}

impl Importable {
    fn read_program(&mut self, command: &str, its: &Table<&RawValue>) -> Result<(), String> {
        let args: Option<Vec<String>> = its.get("args", "a list of texts")?;
        let variables: Option<Table<String>> = its.get("env", "a table of texts")?;
        let variables = variables.map(|it| it.0).unwrap_or_default();
        let own: Vec<_> = variables.iter().map(|it| it.0.clone()).collect();
        let command = self.fill(command, &[]);
        let args = args.unwrap_or_default();
        // Also those that are not shown: they are looked at each time that the page is drawn.
        if args.iter().map(|it| it.chars().count()).sum::<usize>() > LONGEST {
            return Err(TOO_LONG.into());
        }
        let args: Vec<_> = args.iter().map(|it| self.fill(it, &own)).collect();
        let is_given = |own: &&String| args.iter().any(|it| it.contains(&format!("${{{own}}}")));
        self.stay = own.iter().filter(is_given).cloned().collect();
        let (mut env, mut to_fill) = (BTreeMap::new(), BTreeMap::new());
        for (name, value) in variables {
            let (value, left) = filled_in(&value, &[], &mut self.filled);
            to_fill.insert(name.clone(), left);
            if env.insert(name, value).is_some() {
                return Err("one of its variables is there twice".into());
            }
        }
        self.connector.server = Server::Program {
            command: command.into(),
            args,
            env,
            env_in_keychain: BTreeSet::new(),
            args_not_secret: BTreeSet::new(),
            env_not_secret: BTreeMap::new(),
        };
        let taken = self.connector.taken_for_secrets().into_iter();
        for one in taken.filter(|it| it.argument.is_none()) {
            if let Server::Program {
                env,
                env_in_keychain,
                ..
            } = &mut self.connector.server
                && let Some(value) = env.remove(&one.name)
            {
                let is_whole = to_fill.remove(&one.name).is_none_or(|it| it.is_empty());
                let value = Some(value).filter(|it| is_whole && !it.is_empty());
                env_in_keychain.insert(one.name.clone());
                if value.is_some() && !looks_like_secret(&one.name) {
                    self.unseen.push(one.name.clone());
                }
                self.secrets.push((one.name, value.map(Secret::new)));
            }
        }
        self.to_fill.extend(to_fill.into_values().flatten());
        Ok(())
    }

    fn read_address(&mut self, url: &str, its: &Table<&RawValue>) -> Result<(), String> {
        let headers: Option<Table<String>> = its.get("headers", "a table of texts")?;
        let url = self.fill(url, &[]);
        let mut address = Address {
            url: Some(url.clone()),
            url_in_keychain: None,
            headers_in_keychain: BTreeSet::new(),
        };
        let probe = |address: &Address| {
            let connector = Connector {
                name: "a".into(),
                server: Server::Http(address.clone()),
                ..self.connector.clone()
            };
            connector.check().is_ok()
        };
        self.address = Some(seen(&url));
        // It is right as an address, and not for a file.
        if self.to_fill.is_empty() && !probe(&address) && check_secret_address(&url).is_ok() {
            (address.url, address.url_in_keychain) = (None, Some(String::new()));
            self.address = Url::parse(&url).ok().map(|url| without_values(&url));
            self.secrets
                .push((ADDRESS_SECRET.to_owned(), Some(Secret::new(url))));
        }
        for (name, value) in headers.map(|it| it.0).unwrap_or_default() {
            let (value, left) = filled_in(&value, &[], &mut self.filled);
            let value = Some(value).filter(|it| left.is_empty() && !it.is_empty());
            if !address.headers_in_keychain.insert(name.clone()) {
                return Err("one of its headers is there twice".into());
            }
            self.secrets.push((name, value.map(Secret::new)));
        }
        self.connector.server = Server::Http(address);
        Ok(())
    }

    fn fill(&mut self, text: &str, own: &[String]) -> String {
        let (text, left) = filled_in(text, own, &mut self.filled);
        self.to_fill.extend(left);
        text
    }
}

/// An address with the names of what is after its `?`, and not the values.
fn without_values(url: &Url) -> String {
    let names = url.query_pairs().map(|it| format!("{}=(secret)", it.0));
    let names = names.collect::<Vec<_>>().join("&");
    let before = &url[..url::Position::AfterPath];
    seen(&format!("{before}?{names}"))
}

/// `text` with what it says itself for a variable that is not there, whose names go to `filled`; and
/// each `${NAME}` that is left. Those in `own` stay, and are not told.
fn filled_in(text: &str, own: &[String], filled: &mut Vec<String>) -> (String, Vec<String>) {
    let (mut all, mut left, mut rest) = (String::new(), Vec::new(), text);
    let is_letter = |it: char| it.is_ascii_alphanumeric() || it == '_';
    let is_name = |it: &str| !it.is_empty() && it.chars().all(is_letter);
    while let Some((before, after)) = rest.split_once("${") {
        let Some((inside, after)) = after.split_once('}') else {
            break;
        };
        all.push_str(before);
        rest = after;
        let (name, other) = match inside.split_once(":-") {
            Some((name, other)) => (name, Some(other)),
            None => (inside, None),
        };
        // One in the other would be cut in two.
        let other = other.filter(|it| is_name(name) && !it.contains("${"));
        let is_left = match name.split_once(':') {
            Some(("env" | "input", it)) => is_name(&it.replace('-', "_")),
            _ => is_name(name) && !own.iter().any(|it| it == name),
        };
        match other {
            Some(other) => {
                filled.push(name.to_owned());
                all.push_str(other);
            }
            None => {
                let its = format!("${{{inside}}}");
                all.push_str(&its);
                if is_left {
                    left.push(its);
                }
            }
        }
    }
    all.push_str(rest);
    (all, left)
}

#[cfg(all(test, unix))]
mod tests;
