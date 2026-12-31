//! The connectors that a chat is given: the user's own servers of tools (MCP), as xm_project keeps
//! them, with their secrets from the system's keychain (decisions 148 and 149).
//!
//! They are looked at each time that an agent is asked for a session: a new one, one of before, or
//! another after the user signed in. A chat at work keeps what it was given.
//!
//! - One counts if the user gave it to this agent, for every folder or for the one of the chat. Not
//!   for those inside it: a token goes nowhere that the user did not name, and what is in a folder
//!   can be of somebody else.
//! - Nothing is asked of the keychain for one that is left out anyway, as of a kind that the agent
//!   does not take or whose program is not found.
//! - The files and the keychain are read on other threads. The keychain can ask the user something
//!   and wait for minutes, so the chat says that it waits, and can be left. Those that it did not
//!   give in [`PATIENCE`] are left out, and the chat starts.
//! - Then there are those that the project itself names, after a question for each
//!   (`project_servers.rs`).
//! - One that lacks a secret is never given without it. The chat says which were given, and which are
//!   left out and why: over the prompt until the first message is sent, and from then on where the
//!   conversation starts. Never that one works: of that xmide knows nothing, as the agent reaches
//!   them by itself.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::FutureExt;
use futures::future::{Either, Shared, select};
use gpui::{App, AppContext, AsyncApp, Context, Task};
use serde_json::{Value, json};
use xm_agents::{AddressKind, LeftOut, McpJsonRules, Reached, Session, UserServer, WhyLeftOut};
use xm_process::find_program;
use xm_project::{
    AcceptedServers, Address, Connector, KeptConnectors, Server, check_secret_address, is_same_name,
};

use super::by_itself::own_yes;
use super::project_commands::ProjectCommands;
use super::project_rules::{ProjectRules, Untold};
use super::{AgentChat, Aim, Chat};
use crate::agents::quoted;
use crate::secrets::{SavedFor, Secret, SecretError, SecretOwner, Secrets};
use crate::{AgentKey, Agents, SessionStore};

/// How many a chat is given at most: a model reads what all their tools are for.
pub(crate) const MOST_CONNECTORS: usize = 20;
/// How large a secret can be to be given, in bytes. A server refuses a header of more.
pub(crate) const LARGEST_SECRET: usize = 16 * 1024;
/// How long the keychain has for all the secrets of a chat, with the time that the user takes.
pub(super) const PATIENCE: Duration = Duration::from_mins(2);
/// How long it may take before the chat says that it is waited for.
const MOMENT: Duration = Duration::from_secs(1);
/// How many of those given are named, and how many of those left out are told one by one: over the
/// prompt, and where the conversation starts.
const MOST_NAMED: [usize; 2] = [5, usize::MAX];
const MOST_SAID: [usize; 2] = [3, 20];

/// The name of the secret that is an address itself. No header can have it, for the space.
pub(crate) const ADDRESS_SECRET: &str = "the address";

/// The names of what a connector has in the keychain.
pub(crate) fn secret_names(connector: &Connector) -> Vec<String> {
    match &connector.server {
        Server::Program {
            env_in_keychain, ..
        } => env_in_keychain.iter().cloned().collect(),
        Server::Http(it) | Server::Sse(it) => {
            let own = it.url.is_none().then(|| ADDRESS_SECRET.to_owned());
            let headers = it.headers_in_keychain.iter().cloned();
            own.into_iter().chain(headers).collect()
        }
    }
}

/// Whose the secrets of the connector `id` are.
pub(crate) fn secret_owner(id: &str) -> SecretOwner {
    SecretOwner {
        kind: "connector",
        id: id.to_owned(),
    }
}

/// What the secrets of `connector` were saved for: the address that they go to. Whoever changes that
/// in the file does not get them.
///
/// - Of an address that is a secret itself it is only said that it is one, for it and for the headers
///   beside it: they go where the keychain says, and the file cannot change that.
/// - Of a program too it is only said that it is one. Who changes its file has another program run,
///   and that gets the secrets: this does not keep them from it (decision-148).
pub(crate) fn secrets_saved_for(connector: &Connector) -> SavedFor {
    SavedFor::new(match &connector.server {
        Server::Program { .. } => json!({"program": true}),
        // `null` if it is a secret.
        Server::Http(it) | Server::Sse(it) => json!({"address": it.url}),
    })
}

/// A connector that a chat was not given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NotGiven {
    /// `None` if its file cannot be read. It is not known then for which agents it is, either.
    pub name: Option<String>,
    pub why: WhyNotGiven,
}

/// Nothing here is secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WhyNotGiven {
    /// The agent takes none, says its plugin.
    NoneTaken,
    /// The agent would not take it, or take it for another.
    Agent(WhyLeftOut),
    /// Its file cannot be used, for the reason that is there with its path.
    File(String),
    /// This program was not found.
    Command(PathBuf),
    /// The keychain does not give the secret of this name.
    Secret(String, SecretError),
    /// The keychain did not answer in time.
    NoAnswer,
    /// What the keychain has cannot be used: what is wrong with it.
    Value(String),
    /// Its secrets are being changed, or a save of it did not end.
    HalfSaved,
    /// Of the file of the project it cannot be taken, for this reason.
    InProject(String),
    /// The project has a file with servers, and nobody says whether the agent reads it itself.
    MayReadItself,
    /// These are in the file of a folder above, and the agent is told not to start them.
    Above(Vec<String>),
    /// This agent starts those of the project only after a yes of its own. None was left out by xmide.
    OwnYes(String),
    /// The user said no to it, or did not say anything.
    Refused,
    NotAnswered,
    /// The user changed it, or took it from the agent, while the keychain was asked.
    Changed,
    TooMany,
}

impl WhyNotGiven {
    /// Whether it says itself what it is about.
    fn is_told_alone(&self) -> bool {
        matches!(self, Self::MayReadItself | Self::Above(_) | Self::OwnYes(_))
    }
}

impl fmt::Display for WhyNotGiven {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use WhyLeftOut::{Kind, NameOfXmide, SameName};
        f.write_str(&match self {
            Self::NoneTaken => "The agent takes no connectors.".into(),
            Self::Agent(Kind(AddressKind::Http)) => "The agent takes none with an address.".into(),
            Self::Agent(Kind(AddressKind::Sse)) => {
                "The agent does not take the older kind of address (SSE).".into()
            }
            Self::Agent(SameName(other)) => format!("The agent would take it for {other}."),
            Self::Agent(NameOfXmide) => "Its name is as of xmide's own tools.".into(),
            Self::File(why) => format!("{why}."),
            Self::Command(it) => format!("Its program was not found: {}.", it.display()),
            Self::Secret(name, why) => format!("It needs {name}. {why}"),
            Self::NoAnswer => "The system's keychain did not answer.".into(),
            Self::Value(what) => format!("What the system's keychain has is wrong: {what}."),
            Self::HalfSaved => {
                "It is being saved, or a save of it did not end: see Connectors in the Agents tab. \
                 Another chat is given it once it is saved."
                    .into()
            }
            Self::InProject(why) => format!("In the .mcp.json of this project, {why}"),
            Self::MayReadItself => {
                "The .mcp.json of this project names servers. It is not known whether the agent \
                 reads that file by itself, so xmide gives it none of them: they could be there \
                 twice."
                    .into()
            }
            Self::Above(names) => {
                let names: Vec<_> = names.iter().take(MOST_NAMED[0]).map(|it| quoted(it)).collect();
                format!(
                    "Servers of a .mcp.json in a folder above were left out, as {}. Start a chat in \
                     that folder, or import the file under Connectors in the Agents tab.",
                    names.join(", ")
                )
            }
            Self::OwnYes(agent) => format!(
                "{agent} starts the servers in the .mcp.json of this project only after a yes in its own \
                 interface. If they are missing, open it there once, with Agents: Open an Agent in a \
                 Terminal."
            ),
            Self::Refused => {
                "You said no to it. You are asked again if it changes, or once xmide starts again."
                    .into()
            }
            Self::NotAnswered => {
                "You were asked about it and did not answer. Another chat asks again.".into()
            }
            Self::Changed => {
                "It was changed or removed meanwhile. Another chat is given what there is now."
                    .into()
            }
            Self::TooMany => format!("A chat is given {MOST_CONNECTORS} at most."),
        })
    }
}

/// What the connectors of a chat are.
#[derive(Default)]
pub(super) struct Connectors {
    /// The connector whose secret the keychain takes long to give.
    waits_for: Option<String>,
    /// What of the project the user is asked about, for a sentence, and whether another chat asks first. And
    /// whether they were asked of any.
    asks_about: Option<(String, bool)>,
    was_asked: bool,
    not_given: Vec<NotGiven>,
    /// Whether the user wrote to the agent since that was said.
    is_said: bool,
}

impl Connectors {
    pub(super) fn asks_about(&mut self, name: Option<(String, bool)>) {
        self.was_asked |= name.is_some();
        self.asks_about = name;
    }
}

/// What there is to give, and what is left out.
#[derive(Default)]
pub(super) struct Looked {
    pub(super) servers: Vec<UserServer>,
    pub(super) not_given: Vec<NotGiven>,
    /// What the request for the session has beside them ([`xm_agents::Given::meta`]).
    pub(super) meta: Value,
    /// What the user can be told of the rules of the project.
    pub(super) untold_rules: Option<Untold>,
}

/// What counts for one chat.
pub(super) struct Look {
    pub(super) kept: KeptConnectors,
    /// Nothing is given to an agent that takes none.
    pub(super) takes_none: bool,
    /// The servers of a project that the user said yes to, and whether the agent reads their file
    /// itself.
    pub(super) accepted: AcceptedServers,
    pub(super) reads_mcp_json: Option<bool>,
    /// What it does about them, and whether this program of it can be told not to start some.
    pub(super) mcp_json: Option<McpJsonRules>,
    pub(super) is_leaving_out: bool,
    /// Where the project names commands that it runs by itself.
    pub(super) project_commands: Vec<ProjectCommands>,
    /// And where it can have rules by which that does not ask the user.
    pub(super) project_rules: Vec<ProjectRules>,
    /// Whether that is said of any agent.
    pub(super) is_reading_said: bool,
    /// The folder that is open in the window of the chat.
    pub(super) window_folder: Option<PathBuf>,
    pub(super) agent: AgentKey,
    /// Its name, as it is shown.
    pub(super) agent_name: String,
    pub(super) folder: PathBuf,
    /// The `PATH` of the user's shell.
    path: OsString,
    /// The kinds of address that the agent takes.
    takes: Vec<AddressKind>,
}

/// One that is given if the keychain has its secrets.
pub(super) struct Found {
    id: String,
    /// As it was then.
    connector: Connector,
    /// When its file was written.
    written: Option<SystemTime>,
    pub(super) server: UserServer,
    secrets: Vec<String>,
}

impl Look {
    /// Reads the files, and looks for the programs.
    fn look(&self) -> (Vec<Found>, Vec<NotGiven>) {
        let (mut found, mut not_given) = (Vec::new(), Vec::new());
        for (id, connector) in self.kept.all() {
            let (name, one) = match connector {
                Ok(it) if !self.counts(&it) => continue,
                Ok(it) if self.takes_none => (Some(it.name), Err(WhyNotGiven::NoneTaken)),
                // It may be of another agent, and this one would not get it.
                Err(_) if self.takes_none => continue,
                Ok(it) if !it.half_saved.is_empty() => (Some(it.name), Err(WhyNotGiven::HalfSaved)),
                Ok(it) if found.len() == MOST_CONNECTORS => {
                    (Some(it.name), Err(WhyNotGiven::TooMany))
                }
                Ok(it) => (Some(it.name.clone()), self.find(id, it)),
                Err(why) => (None, Err(WhyNotGiven::File(why))),
            };
            match one {
                Ok(one) => found.push(one),
                Err(why) => not_given.push(NotGiven { name, why }),
            }
        }
        (found, not_given)
    }

    pub(super) fn counts(&self, connector: &Connector) -> bool {
        let is_here = connector
            .folder
            .as_ref()
            .is_none_or(|it| *it == self.folder);
        is_here && connector.is_for(&self.agent.owner, &self.agent.id)
    }

    pub(super) fn find(&self, id: String, connector: Connector) -> Result<Found, WhyNotGiven> {
        let as_it_is = connector.clone();
        let (reached, secrets) = match connector.server {
            Server::Program {
                command,
                args,
                mut env,
                env_in_keychain,
                ..
            } => {
                let own = env.get("PATH").map(OsString::from);
                let program = find_program(&command, own.as_ref().unwrap_or(&self.path));
                let program = program.and_then(|it| it.into_os_string().into_string().ok());
                let program = program.ok_or(WhyNotGiven::Command(command))?;
                // What it runs itself, as the `node` of a script, may be nowhere else.
                if own.is_none() && !env_in_keychain.contains("PATH") {
                    env.insert("PATH".into(), self.path.to_string_lossy().into_owned());
                }
                let env = env.into_iter().collect();
                let reached = Reached::Program {
                    command: program,
                    args,
                    env,
                };
                (reached, env_in_keychain.into_iter().collect())
            }
            Server::Http(it) => self.reach(it, AddressKind::Http)?,
            Server::Sse(it) => self.reach(it, AddressKind::Sse)?,
        };
        let name = connector.name;
        Ok(Found {
            // After it was read: if it was written again before this, no secret was read yet.
            written: self.kept.written(&id),
            id,
            connector: as_it_is,
            server: UserServer { name, reached },
            secrets,
        })
    }

    fn reach(
        &self,
        address: Address,
        kind: AddressKind,
    ) -> Result<(Reached, Vec<String>), WhyNotGiven> {
        if !self.takes.contains(&kind) {
            return Err(WhyNotGiven::Agent(WhyLeftOut::Kind(kind)));
        }
        let is_secret = address.url.is_none();
        let own = is_secret.then(|| ADDRESS_SECRET.to_owned());
        let secrets = own.into_iter().chain(address.headers_in_keychain);
        let reached = Reached::Address {
            kind,
            url: address.url.unwrap_or_default(),
            headers: Vec::new(),
            is_secret,
        };
        Ok((reached, secrets.collect()))
    }
}

/// Whether the secret `name` can be given, of a program or of an address.
///
/// # Errors
/// Why not, without its value.
pub(crate) fn check_secret(name: &str, secret: &Secret, is_program: bool) -> Result<(), String> {
    let value = secret.expose();
    let is_wrong = |it: char| it == '\0' || !is_program && it.is_control();
    if value.len() > LARGEST_SECRET {
        let most = LARGEST_SECRET / 1024;
        return Err(format!("{name} is larger than {most} KB"));
    }
    if value.contains(is_wrong) {
        return Err(format!(
            "{name} has a line break, or another letter that it cannot have"
        ));
    }
    match !is_program && name == ADDRESS_SECRET {
        true => check_secret_address(value),
        false => Ok(()),
    }
}

/// Puts the secret `name` where it belongs in `server`.
pub(super) fn put(
    server: &mut UserServer,
    name: String,
    secret: &Secret,
) -> Result<(), WhyNotGiven> {
    let value = secret.expose();
    let is_program = matches!(server.reached, Reached::Program { .. });
    check_secret(&name, secret, is_program).map_err(WhyNotGiven::Value)?;
    match &mut server.reached {
        Reached::Program { env, .. } => env.push((name, value.into())),
        Reached::Address { url, .. } if name == ADDRESS_SECRET => {
            *url = value.into();
        }
        Reached::Address { headers, .. } => headers.push((name, value.into())),
    }
    Ok(())
}

/// Reads a secret, and calls `is_waiting` if the keychain takes long. `None` if it is `late` before
/// that answers.
pub(super) async fn read_secret(
    owner: &SecretOwner,
    name: &str,
    saved_for: &SavedFor,
    late: &Shared<Task<()>>,
    is_waiting: impl FnOnce(&mut AsyncApp),
    cx: &mut AsyncApp,
) -> Option<Result<Secret, SecretError>> {
    let read = cx.update(|cx| Secrets::read(owner, name, saved_for, cx));
    let read = read.unwrap_or_else(|_| Task::ready(Err(SecretError::Other(None))));
    let moment = cx.background_executor().timer(MOMENT);
    match select(read, moment).await {
        Either::Left((read, _)) => Some(read),
        Either::Right((_, read)) => {
            is_waiting(cx);
            match select(read, late.clone()).await {
                Either::Left((read, _)) => Some(read),
                Either::Right(_) => None,
            }
        }
    }
}

/// Reads the secrets of one, and calls `is_waiting` if the keychain takes long. One after the other:
/// it can ask the user about each, and nothing more is asked once nobody waits for this.
async fn fill(
    found: Found,
    late: &Shared<Task<()>>,
    is_waiting: impl Fn(&str, &mut AsyncApp),
    cx: &mut AsyncApp,
) -> Result<UserServer, WhyNotGiven> {
    let mut server = found.server;
    let owner = secret_owner(&found.id);
    let saved_for = secrets_saved_for(&found.connector);
    for name in found.secrets {
        // The user did not answer one question: they are not asked another.
        if late.clone().now_or_never().is_some() {
            return Err(WhyNotGiven::NoAnswer);
        }
        let is_waiting = |cx: &mut AsyncApp| is_waiting(&server.name, cx);
        let read = read_secret(&owner, &name, &saved_for, late, is_waiting, cx).await;
        let read = read.ok_or(WhyNotGiven::NoAnswer)?;
        let secret = read.map_err(|why| WhyNotGiven::Secret(name.clone(), why))?;
        put(&mut server, name, &secret)?;
    }
    Ok(server)
}

impl AgentChat {
    /// Looks which connectors the chat with this number is given; or why there can be no chat, as its
    /// agent would start something that the user did not say yes to.
    pub(super) fn look_for_connectors(
        &self,
        number: u64,
        cx: &mut Context<Self>,
    ) -> Task<Result<Looked, String>> {
        let Some(chat) = self.chat.as_ref().filter(|it| it.aim != Aim::Past) else {
            return Task::ready(Ok(Looked::default()));
        };
        let Some(mut look) = chat.connectors_look(cx) else {
            let its = Agents::global(cx).read(cx).agent(&chat.agent);
            // It would start what nobody looked at.
            let is_unseen = its.is_some_and(|it| {
                let asks_itself = it.mcp_json.as_ref().is_some_and(|it| it.own_yes);
                let has_commands = !it.project_commands.is_empty();
                it.reads_mcp_json == Some(true) && !asks_itself || has_commands
            });
            return Task::ready(match is_unseen {
                true => Err(format!(
                    "{} was not started here, as xmide could not look what of the project it would \
                     start.",
                    chat.name
                )),
                false => Ok(Looked::default()),
            });
        };
        let workspace = self.workspace.upgrade();
        look.window_folder = workspace.and_then(|it| {
            let project = it.read(cx).project()?;
            Some(project.entry(project.root()).path().to_path_buf())
        });
        cx.spawn(async move |this, cx| {
            let look = Arc::new(look);
            // First those of the project, as the user may take long to answer.
            Self::clear_commands(&this, number, &look, cx).await?;
            Self::clear_started(&this, number, &look, cx).await?;
            let its = look.clone();
            let looked = cx.background_spawn(async move { its.in_project() });
            let (of_project, mut left_out) = looked.await;
            let (of_project, refused) =
                Self::ask_about(&this, number, &look.accepted, of_project, cx).await;
            left_out.extend(refused);
            left_out.extend(own_yes(&look, cx).await);
            let (its, kept) = (look.clone(), look.kept.clone());
            let looked = cx.background_spawn(async move { its.look() });
            let (found, mut not_given) = looked.await;
            // One can be new since the user was asked: agents refuse a session with two of one name.
            let own = found.iter().map(|it| it.server.name.clone());
            let own = own.chain(not_given.iter().filter_map(|it| it.name.clone()));
            let own: Vec<_> = own.collect();
            not_given.extend(left_out);
            let late = cx.background_executor().timer(PATIENCE).shared();
            let is_waiting = |name: &str, cx: &mut AsyncApp| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(chat) = this.chat_mut(number) {
                        chat.connectors.waits_for = Some(name.to_owned());
                        cx.notify();
                    }
                });
            };
            let mut filled = Vec::new();
            for one in found {
                let its = (one.id.clone(), one.connector.clone(), one.written);
                filled.push((its, fill(one, &late, is_waiting, cx).await));
            }
            // The user had time to change one, or to take it from the agent, and the secret can be
            // for the address that it has now. That can be another with the file as it was, if the
            // address is a secret too: a file that was written again is another one.
            let is_same = cx.background_spawn(async move {
                let all = kept.all();
                let is_same = move |(id, connector, when): (String, Connector, _)| {
                    when == kept.written(&id) && all.contains(&(id, Ok(connector)))
                };
                let looked = filled.into_iter();
                let looked = looked.map(|(its, server)| (its.1.name.clone(), is_same(its), server));
                looked.collect::<Vec<_>>()
            });
            let mut servers = Vec::new();
            for (name, is_same, server) in is_same.await {
                let name = Some(name);
                let why = match server {
                    _ if !is_same => WhyNotGiven::Changed,
                    Ok(server) => {
                        servers.push(server);
                        continue;
                    }
                    Err(why) => why,
                };
                not_given.push(NotGiven { name, why });
            }
            // What the user said yes to is given only if the file has it still, after all of this.
            let is_same = cx.background_spawn(async move {
                let looked = of_project.into_iter().map(|it| (it.is_there(), it.server));
                let looked = looked.filter_map(|(is_there, server)| Some((is_there, server?)));
                looked.collect::<Vec<_>>()
            });
            for (is_same, server) in is_same.await {
                let why = match is_same {
                    _ if own.iter().any(|it| is_same_name(it, &server.name)) => continue,
                    true if servers.len() < MOST_CONNECTORS => {
                        servers.push(server);
                        continue;
                    }
                    true => WhyNotGiven::TooMany,
                    false => WhyNotGiven::Changed,
                };
                let name = Some(server.name);
                not_given.push(NotGiven { name, why });
            }
            // And what the agent starts by itself is what the user saw, or nothing.
            Self::clear_commands(&this, number, &look, cx).await?;
            Self::clear_started(&this, number, &look, cx).await?;
            let left =
                cx.background_spawn(async move { (look.left_to_us(), look.rules_to_tell()) });
            let (left, untold_rules) = left.await;
            let (meta, above) = left?;
            not_given.extend(above);
            Ok(Looked {
                servers,
                not_given,
                meta,
                untold_rules,
            })
        })
    }
}

impl Chat {
    fn connectors_look(&self, cx: &mut App) -> Option<Look> {
        let sessions = cx.try_global::<SessionStore>()?;
        let kept = KeptConnectors::new(&sessions.0);
        let accepted = AcceptedServers::new(&sessions.0);
        let agents = Agents::global(cx).read(cx);
        let its = agents.agent(&self.agent);
        let reads_mcp_json = its.and_then(|it| it.reads_mcp_json);
        let mcp_json = its.and_then(|it| it.mcp_json.clone());
        let takes_none = agents.takes_no_connectors(&self.agent);
        let project_commands = its
            .map(|it| it.project_commands.clone())
            .unwrap_or_default();
        let project_rules = its.map(|it| it.project_rules.clone());
        let mut listed = agents.listed().into_iter();
        let is_reading_said = listed.any(|it| it.1.reads_mcp_json.is_some());
        let path = Agents::global(cx).read(cx).path()?.folders.clone();
        let agent = self.running.as_ref()?.sessions.agent();
        let takes = |kind: &AddressKind| agent.details().is_some_and(|it| kind.is_taken_by(it));
        let kinds = [AddressKind::Http, AddressKind::Sse].into_iter();
        let leave_out = mcp_json.as_ref().and_then(|it| it.leave_out.as_ref());
        let details = agent.details();
        // What it is told to leave to xmide would come from nobody.
        let leave_out = leave_out.zip(details).filter(|_| !takes_none);
        let is_leaving_out = leave_out.is_some_and(|(it, its)| it.is_done_by(its));
        Some(Look {
            kept,
            takes_none,
            accepted,
            reads_mcp_json,
            mcp_json,
            is_leaving_out,
            project_commands,
            project_rules: project_rules.unwrap_or_default(),
            is_reading_said,
            window_folder: None,
            agent: self.agent.clone(),
            agent_name: self.name.to_string(),
            folder: self.folder.clone(),
            path,
            takes: kinds.filter(takes).collect(),
        })
    }

    /// How many a chat with this agent would be given now, if the keychain has their secrets, which it
    /// is not asked for.
    pub(super) fn count_connectors(&self, cx: &mut App) -> Task<usize> {
        match self.connectors_look(cx) {
            Some(look) => {
                cx.background_spawn(async move { look.look().0.len() + look.count_accepted() })
            }
            None => Task::ready(0),
        }
    }

    /// The session is asked for, without these. Whether the keychain was waited for, which is not the
    /// time of the agent.
    pub(super) fn has_connectors(&mut self, not_given: Vec<NotGiven>) -> bool {
        let waited = self.connectors.waits_for.is_some() || self.connectors.was_asked;
        self.connectors = Connectors {
            not_given,
            ..Connectors::default()
        };
        waited
    }

    /// The user knows what was given and left out, and goes on.
    pub(super) fn has_said_connectors(&mut self) {
        self.connectors.is_said = true;
    }

    /// That the keychain is waited for, if it takes long.
    pub(super) fn waits_for_keychain(&self) -> Option<String> {
        if let Some(waits) = self.waits_for_key() {
            return Some(waits);
        }
        if let Some((name, is_next)) = &self.connectors.asks_about {
            let who = match is_next {
                true => "Another chat asks you something first. This one waits to ask",
                false => "You are asked, over the window,",
            };
            return Some(format!(
                "{who} about {name}. The chat starts after your answer."
            ));
        }
        let name = self.connectors.waits_for.as_ref();
        let name = name.filter(|_| self.session().is_none())?;
        Some(format!(
            "Waiting for the system's keychain, which has a secret of the connector {name}. It may \
             be asking you, in a window of its own. After {} minutes the chat starts without it, and \
             you can leave the chat with the cross above.",
            PATIENCE.as_secs() / 60
        ))
    }

    /// The connectors that the user has for this agent and folder, and that it was not given.
    pub(crate) fn not_given(&self) -> impl Iterator<Item = NotGiven> {
        let by_agent = self.session().map_or(&[][..], Session::left_out);
        let by_agent = by_agent
            .iter()
            .cloned()
            .map(|LeftOut { name, why }| NotGiven {
                name: Some(name),
                why: WhyNotGiven::Agent(why),
            });
        self.connectors.not_given.iter().cloned().chain(by_agent)
    }

    /// The names of those that the agent was told of, once it made the session, also when that is
    /// over.
    pub(crate) fn given_connectors(&self) -> &[String] {
        let made = self.session().filter(|it| it.was_made());
        made.map_or(&[], Session::told_servers)
    }

    /// Whether the user wrote to the agent since it was told of them, so that they are said where the
    /// conversation starts and not over the prompt.
    pub(crate) fn are_connectors_said(&self) -> bool {
        self.connectors.is_said
    }

    pub(crate) fn has_connectors_to_say(&self) -> bool {
        !self.given_connectors().is_empty() || self.not_given().next().is_some()
    }

    /// How many were left out, for a line that stays: once the chat does not say it over the prompt.
    /// Nothing while a subagent is read.
    pub(crate) fn left_out_in_words(&self) -> Option<String> {
        let is_there = self.connectors.is_said && self.open_subagent().is_none();
        let is_out = |it: &NotGiven| !matches!(it.why, WhyNotGiven::OwnYes(_));
        match self.not_given().filter(|it| is_there && is_out(it)).count() {
            0 => None,
            1 => Some("1 connector left out".into()),
            count => Some(format!("{count} connectors left out")),
        }
    }

    /// Those given in words.
    pub(crate) fn given_in_words(&self) -> Option<String> {
        let names = self.given_connectors();
        let most = MOST_NAMED[usize::from(self.connectors.is_said)];
        let named: Vec<_> = names.iter().take(most).map(String::as_str).collect();
        let more = names.len() - named.len();
        let names = match named.split_last()? {
            (one, []) => format!(" {one}"),
            _ if more > 0 => format!("s {} and {more} more", named.join(", ")),
            (last, others) => format!("s {} and {last}", others.join(", ")),
        };
        Some(format!("The agent was given the connector{names}."))
    }

    /// Those left out in words.
    pub(crate) fn left_out(&self) -> Vec<String> {
        let mut said: Vec<_> = self
            .not_given()
            .map(|NotGiven { name, why }| match name {
                Some(name) => format!("The connector {name} was left out. {why}"),
                None if why.is_told_alone() => why.to_string(),
                None => format!("A connector was left out. {why}"),
            })
            .collect();
        let most = MOST_SAID[usize::from(self.connectors.is_said)];
        let more = said.split_off(said.len().min(most)).len();
        said.extend((more > 0).then(|| format!("{more} more were left out.")));
        said
    }
}
