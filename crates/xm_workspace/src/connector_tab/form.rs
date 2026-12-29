//! What the form of a connector has, and the connector that it makes. A list is a line for each: no
//! shell reads them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use xm_project::{Address, Connector, Server};

use crate::agent_chat::{ADDRESS_SECRET, secret_names};
use crate::agent_launch::{lines, read_program};

/// What is written in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    Name,
    Command,
    Args,
    Env,
    Url,
}

impl Part {
    pub const ALL: [Self; 5] = [Self::Name, Self::Command, Self::Args, Self::Env, Self::Url];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Program,
    Http,
    /// The older one, which is never offered.
    Sse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    pub kind: Kind,
    pub folder: Option<PathBuf>,
    /// As the file has them.
    pub agents: BTreeSet<String>,
    pub texts: HashMap<Part, String>,
}

impl Form {
    pub fn new() -> Self {
        Self {
            kind: Kind::Program,
            folder: None,
            agents: BTreeSet::new(),
            texts: Part::ALL.map(|it| (it, String::new())).into(),
        }
    }

    pub fn of(connector: &Connector) -> Self {
        let mut form = Self::new();
        form.folder.clone_from(&connector.folder);
        form.agents.clone_from(&connector.agents);
        form.texts.insert(Part::Name, connector.name.clone());
        match &connector.server {
            Server::Program {
                command, args, env, ..
            } => {
                let env = env.iter().map(|(name, value)| format!("{name}={value}"));
                let env = env.collect::<Vec<_>>().join("\n");
                form.texts.extend([
                    (Part::Command, command.display().to_string()),
                    (Part::Args, args.join("\n")),
                    (Part::Env, env),
                ]);
            }
            Server::Http(it) | Server::Sse(it) => {
                form.kind = match &connector.server {
                    Server::Sse(_) => Kind::Sse,
                    _ => Kind::Http,
                };
                form.texts
                    .insert(Part::Url, it.url.clone().unwrap_or_default());
            }
        }
        form
    }

    /// Whether the form can have all of `connector`: an argument with a line break, or with nothing
    /// in it, is no line.
    pub fn can_have(connector: &Connector) -> bool {
        let names = secret_names(connector);
        let made = Self::of(connector).connector(names, Some(connector));
        made == Ok(connector.clone().tidied())
    }

    pub fn text(&self, part: Part) -> &str {
        self.texts.get(&part).map_or("", |it| it.trim())
    }

    /// The connector that it makes of the one that `was`, with secrets of these `names`.
    ///
    /// # Errors
    /// Why there is none, for the user. Without the value of anything.
    pub fn connector(
        &self,
        names: Vec<String>,
        was: Option<&Connector>,
    ) -> Result<Connector, String> {
        let names = names.into_iter();
        let server = match self.kind {
            Kind::Program => {
                let command = read_program(self.text(Part::Command), true)?;
                let command = command.ok_or("it needs a program, or an address")?;
                let args = lines(self.text(Part::Args)).map(str::to_owned).collect();
                let env = variables(self.text(Part::Env))?;
                match was.map(|it| it.server.clone()) {
                    Some(Server::Program {
                        args_not_secret,
                        env_not_secret,
                        ..
                    }) => Server::Program {
                        command,
                        args,
                        env,
                        env_in_keychain: names.collect(),
                        args_not_secret,
                        env_not_secret,
                    },
                    _ => Server::Program {
                        command,
                        args,
                        env,
                        env_in_keychain: names.collect(),
                        args_not_secret: BTreeSet::new(),
                        env_not_secret: BTreeMap::new(),
                    },
                }
            }
            Kind::Http | Kind::Sse => {
                let mut address = match was.map(|it| it.server.clone()) {
                    Some(Server::Http(it) | Server::Sse(it)) => it,
                    _ => Address {
                        url: None,
                        url_in_keychain: None,
                        headers_in_keychain: BTreeSet::new(),
                    },
                };
                address.headers_in_keychain = names.filter(|it| it != ADDRESS_SECRET).collect();
                if address.url_in_keychain.is_none() {
                    address.url = Some(self.text(Part::Url).to_owned());
                }
                match self.kind {
                    Kind::Sse => Server::Sse(address),
                    _ => Server::Http(address),
                }
            }
        };
        let connector = Connector {
            name: self.text(Part::Name).to_owned(),
            folder: self.folder.clone(),
            agents: self.agents.clone(),
            server,
        };
        connector.check()?;
        Ok(connector.tidied())
    }
}

fn variables(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut all = BTreeMap::new();
    for (at, line) in lines(text).enumerate() {
        // Without what is in the line, which may be a secret.
        let wrong = || format!("variable {} is not written as NAME=value", at + 1);
        let (name, value) = line.split_once('=').ok_or_else(wrong)?;
        let (name, value) = (name.trim_end(), value.trim_start());
        if all.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(format!("{name} is there twice"));
        }
    }
    Ok(all)
}
