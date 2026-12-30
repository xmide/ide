//! What the form of a connector has, and the connector that it makes. A list is a line for each: no
//! shell reads them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use xm_project::{Address, Connector, Server, TakenForSecret};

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
    /// What the user calls an address that is in the keychain.
    Word,
}

impl Part {
    pub const ALL: [Self; 6] = [
        Self::Name,
        Self::Command,
        Self::Args,
        Self::Env,
        Self::Url,
        Self::Word,
    ];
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
    /// The address is a secret itself.
    pub is_address_secret: bool,
    /// What the user said is none, though it looks like a secret: as the file has them.
    pub args_not_secret: BTreeSet<String>,
    pub env_not_secret: BTreeMap<String, String>,
}

impl Form {
    pub fn new() -> Self {
        Self {
            kind: Kind::Program,
            folder: None,
            agents: BTreeSet::new(),
            texts: Part::ALL.map(|it| (it, String::new())).into(),
            is_address_secret: false,
            args_not_secret: BTreeSet::new(),
            env_not_secret: BTreeMap::new(),
        }
    }

    pub fn of(connector: &Connector) -> Self {
        let mut form = Self::new();
        form.folder.clone_from(&connector.folder);
        form.agents.clone_from(&connector.agents);
        form.texts.insert(Part::Name, connector.name.clone());
        match &connector.server {
            Server::Program {
                command,
                args,
                env,
                args_not_secret,
                env_not_secret,
                ..
            } => {
                form.args_not_secret.clone_from(args_not_secret);
                form.env_not_secret.clone_from(env_not_secret);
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
                form.is_address_secret = it.url.is_none();
                form.texts.extend([
                    (Part::Url, it.url.clone().unwrap_or_default()),
                    (Part::Word, it.url_in_keychain.clone().unwrap_or_default()),
                ]);
            }
        }
        form
    }

    /// Whether the form can have all of `connector`: an argument with a line break, or with nothing
    /// in it, is no line. That a save did not end is no part of it: the next one ends it.
    pub fn can_have(connector: &Connector) -> bool {
        let names = secret_names(connector);
        // Also one that the form will ask about before it is saved.
        let made = Self::of(connector).unchecked(names);
        let whole = Connector {
            half_saved: BTreeSet::new(),
            ..connector.clone()
        };
        made.map(Connector::tidied) == Ok(whole.tidied())
    }

    /// Whether its arguments and variables are the same once they were lines.
    pub fn fits(connector: &Connector) -> bool {
        let form = Self::of(connector);
        match &connector.server {
            Server::Program { args, env, .. } => {
                lines(form.text(Part::Args)).eq(args.iter().map(String::as_str))
                    && variables(form.text(Part::Env)).as_ref() == Ok(env)
            }
            _ => true,
        }
    }

    pub fn text(&self, part: Part) -> &str {
        self.texts.get(&part).map_or("", |it| it.trim())
    }

    /// The connector that it makes, with secrets of these `names`.
    ///
    /// # Errors
    /// Why there is none, for the user. Without the value of anything.
    pub fn connector(&self, names: Vec<String>) -> Result<Connector, String> {
        let connector = self.unchecked(names)?;
        connector.check()?;
        Ok(connector.tidied())
    }

    fn unchecked(&self, names: Vec<String>) -> Result<Connector, String> {
        let names = names.into_iter();
        let server = match self.kind {
            Kind::Program => {
                let command = read_program(self.text(Part::Command), true)?;
                Server::Program {
                    command: command.ok_or("it needs a program, or an address")?,
                    args: lines(self.text(Part::Args)).map(str::to_owned).collect(),
                    env: variables(self.text(Part::Env))?,
                    env_in_keychain: names.collect(),
                    args_not_secret: self.args_not_secret.clone(),
                    env_not_secret: self.env_not_secret.clone(),
                }
            }
            Kind::Http | Kind::Sse => {
                let is_secret = self.is_address_secret;
                let address = Address {
                    url: (!is_secret).then(|| self.text(Part::Url).to_owned()),
                    url_in_keychain: is_secret.then(|| self.text(Part::Word).to_owned()),
                    headers_in_keychain: names.filter(|it| it != ADDRESS_SECRET).collect(),
                };
                match self.kind {
                    Kind::Sse => Server::Sse(address),
                    _ => Server::Http(address),
                }
            }
        };
        Ok(Connector {
            name: self.text(Part::Name).to_owned(),
            folder: self.folder.clone(),
            agents: self.agents.clone(),
            half_saved: BTreeSet::new(),
            server,
        })
    }

    pub fn variables(&self) -> BTreeMap<String, String> {
        variables(self.text(Part::Env)).unwrap_or_default()
    }

    /// What looks like a secret, and whether the user said that it is none.
    pub fn taken_for_secrets(&self) -> Vec<(TakenForSecret, bool)> {
        let mut connector = self.with_overruled(&[]);
        let all = connector.taken_for_secrets();
        // Also while there is no connector yet, as without a program: nothing is ticked by itself.
        if let Server::Program {
            args_not_secret,
            env_not_secret,
            ..
        } = &mut connector.server
        {
            args_not_secret.clone_from(&self.args_not_secret);
            env_not_secret.clone_from(&self.env_not_secret);
        }
        let left = connector.taken_for_secrets();
        let its = all.into_iter().map(|it| {
            let is_overruled = !left.contains(&it);
            (it, is_overruled)
        });
        its.collect()
    }

    /// Says of `what` that it is no secret for the value that it has now, or takes that back.
    pub fn overrule(&mut self, what: &TakenForSecret, is_none: bool) {
        let all = self.taken_for_secrets().into_iter();
        let overruled = all.filter_map(|(it, was)| {
            let is_overruled = if it == *what { is_none } else { was };
            is_overruled.then_some(it)
        });
        let overruled: Vec<_> = overruled.collect();
        if let Server::Program {
            args_not_secret,
            env_not_secret,
            ..
        } = self.with_overruled(&overruled).server
        {
            (self.args_not_secret, self.env_not_secret) = (args_not_secret, env_not_secret);
        }
    }

    /// Its arguments and variables, with only these overruled.
    fn with_overruled(&self, overruled: &[TakenForSecret]) -> Connector {
        let mut connector = Connector {
            name: String::new(),
            folder: None,
            agents: BTreeSet::new(),
            half_saved: BTreeSet::new(),
            server: Server::Program {
                command: PathBuf::new(),
                args: lines(self.text(Part::Args)).map(str::to_owned).collect(),
                env: self.variables(),
                env_in_keychain: BTreeSet::new(),
                args_not_secret: BTreeSet::new(),
                env_not_secret: BTreeMap::new(),
            },
        };
        overruled.iter().for_each(|it| connector.overrule(it));
        connector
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
