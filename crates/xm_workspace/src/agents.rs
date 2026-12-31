//! The coding agents there are, and which of them this machine has.
//!
//! Whoever knows an agent (a plugin, from its manifest, decision-122) declares it in
//! [`Agents`], the same for every window. An agent is known by who declared it and its id
//! ([`AgentKey`]), and is gone when its plugin is.
//!
//! They are looked for in the `PATH` of the user's shell, and those found are asked for their
//! version (`xm_agents::look_for`). That starts the user's shell, and runs the programs of
//! the agents: so nothing is looked for until something needs to know, as when the panel or
//! the screen of the agents is opened, and calls [`Agents::look`]. From then on the agents of
//! plugins that come later are looked for as they come. What was found stays as it is until
//! [`Agents::look_again`], which finds what the user installed meanwhile (decision-124).
//!
//! The user can choose the programs of an agent, and what they are started with
//! ([`AgentOptions`]): what is written of that is read before each look. A program they chose
//! is that one or none. What is started in the end is in `agent_launch.rs`.
//!
//! The user has agents of their own too: declared as the others, by nobody's plugin
//! (`agents/own.rs`).
//!
//! It is all done on other threads, and one look at a time, but that one for agents that nothing
//! is known of does not wait for the versions of others: these can take seconds. What is learnt
//! arrives piece by piece: whoever shows it observes the entity.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use gpui::{App, AppContext, Context, Entity, Global, SharedString, Task};
use xm_agents::{
    Accounts, AgentPrograms, AgentSpec, InstalledAgent, LookNews, ProviderKind, ProviderVariables,
    Search, SearchPath, SignedIn, look_for,
};
use xm_process::find_program;
use xm_project::{AcceptedProvider, AgentOptions, KeptAgentOptions, ModelProvider};

use crate::agent_chat::{ProjectCommands, ProjectRules, given_as};
use crate::agent_install::Installing;
use crate::agent_updates::NewVersions;
use crate::{OwnerIcon, SessionStore};

mod alike;
mod own;
mod unasked;

pub(crate) use own::{read_name, shown_name};
pub(crate) use unasked::quoted;

/// Which agent it is. What is kept for one is kept under both: two plugins may name an agent
/// alike, and what the user gave one of them is not the other's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AgentKey {
    /// Who declared it: a plugin's id, or what no plugin has as its id for one of the user's own.
    pub owner: Arc<str>,
    /// Unique among the owner's agents.
    pub id: Arc<str>,
}

/// A coding agent, as someone declared it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredAgent {
    pub key: AgentKey,
    /// The owner's name for the user.
    pub owner_name: SharedString,
    /// Its name for the user.
    pub name: SharedString,
    /// The agent's own command: a path, or a name looked up in `PATH`.
    pub program: String,
    /// What makes the command speak the protocol; nothing if an adapter does.
    pub args: Vec<String>,
    /// Added to the environment of the command when it speaks the protocol.
    pub env: BTreeMap<String, String>,
    /// Where the files of its roles are, if it has them.
    pub roles: Option<xm_agents::RoleRules>,
    /// Where the files with instructions that it reads by itself are, if that is said.
    pub instructions: Option<xm_agents::InstructionRules>,
    /// Where its skills are, if it has them and that is said.
    pub skills: Option<xm_agents::SkillRules>,
    /// Whether it can sign in by itself to the service of a connector with an address, if that is
    /// said.
    pub connector_sign_in: Option<bool>,
    /// Whether it takes the servers of tools that a chat comes with, if that is said.
    pub takes_connectors: Option<bool>,
    /// Whether it gives itself the servers that the `.mcp.json` of a project names, if that is said.
    pub reads_mcp_json: Option<bool>,
    /// What it does about them, if it does and that is said.
    pub mcp_json: Option<xm_agents::McpJsonRules>,
    /// Where the files of a project name commands that it runs by itself.
    pub project_commands: Vec<ProjectCommands>,
    /// Where they can have rules by which it does things without asking the user.
    pub project_rules: Vec<ProjectRules>,
    /// The variables by which it takes a provider of models, if its plugin names them.
    pub provider: Option<ProviderVariables>,
    /// What it does without asking the user first, if that is said.
    pub unasked: Option<String>,
    /// Where its newest version is found and how it is updated, if that is said.
    pub updates: Option<xm_agents::UpdateRules>,
    /// The command that gets the program.
    pub install: Option<String>,
    /// What that brings or changes besides, if that is said.
    pub install_brings: Option<String>,
    /// Without such a command, how the program is got, if that is said.
    pub how_to_install: Option<HowToInstall>,
    pub adapter: Option<DeclaredAdapter>,
    /// What the user works with in a terminal, if the agent has that.
    pub own_interface: Option<DeclaredInterface>,
}

/// How the user gets an agent that no command of its plugin gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HowToInstall {
    /// In the words of the plugin.
    pub says: String,
    /// The address of the page of its maker, of `https`.
    pub page: Option<String>,
}

/// The command that opens the agent's own interface in a terminal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeclaredInterface {
    /// A path, or a name looked up in `PATH`. `None` if it is the agent's own command.
    pub program: Option<String>,
    pub args: Vec<String>,
    /// In place of `args`, what opens a past chat there, with `{id}` for the agent's name for it.
    pub resume: Option<Vec<String>>,
}

/// How far an agent is from being started, the nearest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Standing {
    /// It can be started.
    Ready,
    /// Its command is on this machine, and something else is missing or wrong.
    Incomplete,
    /// Its command is not on this machine.
    Absent,
    /// It was not looked for yet.
    Unknown,
}

/// The program that speaks the protocol for an agent whose own command does not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredAdapter {
    /// A path, or a name looked up in `PATH`.
    pub program: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// The variable that tells it where the agent's own command is. It is not started without
    /// (decision-122).
    pub command_env: String,
    /// The command that gets the adapter.
    pub install: Option<String>,
    /// As that of the agent, of this command.
    pub install_brings: Option<String>,
}

impl DeclaredAgent {
    /// What is looked for: what the user chose, and nothing else in its place, or else what
    /// was declared.
    fn programs(&self, options: &AgentOptions) -> AgentPrograms {
        let chosen = |chosen: &Option<_>, declared: &str| {
            let chosen = chosen.clone();
            chosen.unwrap_or_else(|| declared.into())
        };
        let adapter = self.adapter.as_ref();
        AgentPrograms {
            command: chosen(&options.command, &self.program),
            adapter: adapter.map(|it| chosen(&options.adapter, &it.program)),
            // One the user added may be any program, which does not know the question: it runs
            // when they start it, and not before (decision-129).
            ask_versions: !self.key.is_custom(),
        }
    }
}

/// What is learnt in a look.
enum News {
    /// What the user changed of each of the agents, or why that cannot be read.
    Options(Vec<Result<AgentOptions, String>>),
    Found(LookNews),
    /// Where the program of the own interface of an agent is, when it is another.
    Interface(usize, Option<PathBuf>),
}

/// An agent, and what is known of it.
struct Entry {
    /// Its own among all there ever were: one declared again is another, and so is one that
    /// the user changed, for what a look that is going on finds is of what it was.
    number: u64,
    agent: DeclaredAgent,
    /// What the user changed of it, or why that cannot be read. `None` until it was read.
    options: Option<Result<AgentOptions, String>>,
    /// What was found the last time. `None` until it was looked for.
    installed: Option<InstalledAgent>,
    /// Where the program of its own interface was, if that is another than its command.
    interface: Option<PathBuf>,
    /// Whether the next look is for it too.
    to_look: bool,
}

impl Entry {
    /// Takes `options` as what the user changed. What was found is forgotten if it is of other
    /// programs than they say: it would be started with what is for these.
    fn set_options(&mut self, options: Result<AgentOptions, String>) {
        let before = self.programs();
        self.options = Some(options);
        if before.is_none() || before != self.programs() {
            self.installed = None;
        }
    }

    /// Whether it is started with `options` as it is with what the user changed until now.
    fn starts_as(&self, options: &AgentOptions) -> bool {
        let now = self.options.as_ref().and_then(|it| it.as_ref().ok());
        now.is_some_and(|it| it.starts_as(options))
    }

    /// What is looked for, if it is known what the user changed.
    fn programs(&self) -> Option<AgentPrograms> {
        let options = self.options.as_ref()?.as_ref().ok()?;
        Some(self.agent.programs(options))
    }
}

const GONE: &str = "there is no such agent any more";

/// Where what the user changed is written.
pub(crate) fn kept_options(cx: &App) -> Result<KeptAgentOptions, String> {
    let sessions = cx.try_global::<SessionStore>();
    let sessions = sessions.ok_or("there is no folder to keep it in")?;
    Ok(KeptAgentOptions::new(&sessions.0))
}

/// What an agent finds around it when it is started, and its roles depend on.
#[derive(Clone, Debug)]
pub struct AgentSurroundings {
    /// The user's own folder.
    pub home: PathBuf,
    /// What a variable is in the environment of the IDE.
    pub variable: fn(&str) -> Option<OsString>,
}

/// The agents that were declared, in that order. One for the application: [`Self::global`].
#[derive(Default)]
pub struct Agents {
    entries: Vec<Entry>,
    icons: HashMap<AgentKey, OwnerIcon>,
    /// The number given last.
    last_number: u64,
    pub(crate) search: Search,
    /// Where the roles of the user are looked for: see [`Self::set_surroundings`].
    surroundings: Option<AgentSurroundings>,
    /// The `PATH` of the user's shell, as it was at the last look.
    path: Option<SearchPath>,
    /// Whether something needed to know what is installed.
    needed: bool,
    /// The look that is going on: it brings what is learnt to this thread.
    looking: Option<Task<()>>,
    /// Those that found all of theirs and wait for versions, each by its number.
    asking: HashMap<u64, Task<()>>,
    /// Whether plugins are being loaded, which may bring agents.
    are_plugins_loading: bool,
    /// Those that are being installed, or whose user is asked about it (`agent_install.rs`).
    pub(crate) installing: HashMap<AgentKey, Installing>,
    /// Those whose login program runs, or whose user is asked about it, in any window
    /// (`agent_chat/account.rs`).
    pub(crate) signing_in: HashSet<AgentKey>,
    /// What each said of itself last, while xmide runs.
    said: HashMap<AgentKey, Said>,
    /// What the user was told that each does without asking, once that was looked for
    /// (`agents/unasked.rs`).
    pub(crate) told_unasked: HashMap<AgentKey, Option<String>>,
    /// What is known of newer versions of them (`agent_updates.rs`).
    pub(crate) new_versions: NewVersions,
    own: own::OwnAgents,
}

#[derive(Clone, Default, PartialEq)]
struct Said {
    /// Whether the user is signed in to it.
    signed_in: SignedIn,
    /// As who, if it says it.
    accounts: SaidAccounts,
    /// Whether it takes the tools that xmide lends.
    takes_tools: Option<bool>,
    /// Whether it starts the program for them by itself, or when it needs them.
    starts_tools: Option<bool>,
    /// Whether it takes a connector with an address.
    takes_addresses: Option<bool>,
    /// The kinds of providers of models that it takes.
    takes_providers: Option<Vec<ProviderKind>>,
}

/// Who the user is signed in to an agent as. All that run and said the same last are here, and it is
/// gone with them: they hold it, and this does not.
#[derive(Clone, Default)]
struct SaidAccounts(Vec<Weak<Accounts>>);

impl SaidAccounts {
    fn get(&self) -> Option<Arc<Accounts>> {
        self.0.iter().find_map(Weak::upgrade)
    }

    /// One of them says this now. Of those that said something else nobody knows whether it is still
    /// so.
    fn hear(&mut self, said: Option<&Arc<Accounts>>) {
        let is_same = |it: &Weak<Accounts>| {
            let its = it.upgrade();
            its.is_some_and(|it| said.is_some_and(|said| it == *said && !Arc::ptr_eq(&it, said)))
        };
        self.0.retain(is_same);
        self.0.extend(said.map(Arc::downgrade));
    }

    /// Whether it is not known any more, which it was.
    fn is_gone(&self) -> bool {
        !self.0.is_empty() && self.get().is_none()
    }
}

impl PartialEq for SaidAccounts {
    fn eq(&self, other: &Self) -> bool {
        let pairs = self.0.iter().zip(&other.0);
        self.0.len() == other.0.len() && pairs.into_iter().all(|(one, two)| one.ptr_eq(two))
    }
}

/// Why an agent does not get a key.
const NO_MODEL: &str =
    "The agent has to be told a model, and this has none: write it in Model Providers";

struct GlobalAgents(Entity<Agents>);

impl Global for GlobalAgents {}

impl Agents {
    /// The agents of the application, created the first time they are asked for.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(agents) = cx.try_global::<GlobalAgents>() {
            return agents.0.clone();
        }
        let agents = cx.new(|_| Self::default());
        cx.set_global(GlobalAgents(agents.clone()));
        agents
    }

    /// The same if they were asked for.
    pub(crate) fn try_global(cx: &App) -> Option<&Entity<Self>> {
        cx.try_global::<GlobalAgents>().map(|it| &it.0)
    }

    /// Says where the user's own folder is. Only the application does, with the real one: nothing
    /// of the user is read without it, so no test of any crate comes to what a developer has.
    pub fn set_surroundings(&mut self, surroundings: AgentSurroundings) {
        self.surroundings = Some(surroundings);
    }

    pub fn surroundings(&self) -> Option<&AgentSurroundings> {
        self.surroundings.as_ref()
    }

    pub fn register(&mut self, agent: DeclaredAgent, cx: &mut Context<Self>) {
        self.last_number += 1;
        self.entries.push(Entry {
            number: self.last_number,
            agent,
            options: None,
            installed: None,
            interface: None,
            to_look: true,
        });
        self.settle_own();
        // Once for all those that a plugin brings.
        let this = cx.weak_entity();
        cx.defer(move |cx| drop(this.update(cx, Self::look_if_needed)));
        cx.notify();
    }

    /// Says whether plugins are being loaded. Until they are, it is not known which agents
    /// there are.
    pub fn set_plugins_loading(&mut self, are_loading: bool, cx: &mut Context<Self>) {
        self.are_plugins_loading = are_loading;
        cx.notify();
    }

    pub(crate) fn are_plugins_loading(&self) -> bool {
        self.are_plugins_loading
    }

    /// Gives an agent its icon, which may come before the agent does.
    pub fn set_icon(&mut self, key: AgentKey, icon: OwnerIcon, cx: &mut Context<Self>) {
        self.icons.insert(key, icon);
        cx.notify();
    }

    /// Removes the agents of `owner` and their icons, as when a plugin is unloaded. What runs
    /// of them goes on.
    pub fn unregister_owner(&mut self, owner: &str, cx: &mut Context<Self>) {
        self.entries.retain(|it| &*it.agent.key.owner != owner);
        self.icons.retain(|key, _| &*key.owner != owner);
        self.settle_own();
        cx.notify();
    }

    /// The agents there are, in the order they were declared.
    pub fn agents(&self) -> impl Iterator<Item = &DeclaredAgent> {
        self.entries.iter().map(|it| &it.agent)
    }

    /// The agents there are, in the order of every list of them: those that can be started go
    /// first, and those of the same [`Standing`] are by name.
    pub(crate) fn listed(&self) -> Vec<(Standing, &DeclaredAgent)> {
        let standing = |agent: &DeclaredAgent| match self.installed(&agent.key) {
            None => Standing::Unknown,
            Some(it) if it.command.path().is_none() => Standing::Absent,
            // As in any folder.
            Some(_) => match self.launch(&agent.key, Path::new("")) {
                Ok(_) => Standing::Ready,
                Err(_) => Standing::Incomplete,
            },
        };
        let mut all: Vec<_> = self.agents().map(|it| (standing(it), it)).collect();
        all.sort_by_cached_key(|(standing, it)| (*standing, it.name.to_lowercase()));
        all
    }

    /// Whether it was read which agents the user has, and all there are were looked for. Their
    /// versions may still be asked.
    pub(crate) fn is_all_known(&self) -> bool {
        self.own.is_known() && self.entries.iter().all(|it| it.installed.is_some())
    }

    /// Whether the user made it, or changed how it is started.
    pub(crate) fn is_of_the_user(&self, agent: &DeclaredAgent) -> bool {
        let is_changed = |options: &Result<AgentOptions, _>| {
            let options = options.as_ref();
            !options.is_ok_and(|it| it.starts_as(&AgentOptions::default()))
        };
        agent.key.is_own() || self.options(&agent.key).is_some_and(is_changed)
    }

    pub fn agent(&self, key: &AgentKey) -> Option<&DeclaredAgent> {
        self.entry(key).map(|it| &it.agent)
    }

    /// The icon of an agent that has one, or of the one it was made from.
    pub fn icon(&self, key: &AgentKey) -> Option<&OwnerIcon> {
        self.icons.get(self.made_from(key).as_ref().unwrap_or(key))
    }

    /// What was found of an agent. `None` if it was not looked for yet: see [`Self::look`].
    pub fn installed(&self, key: &AgentKey) -> Option<&InstalledAgent> {
        self.entry(key)?.installed.as_ref()
    }

    /// Where the program of an agent's own interface was found, if that is another than its
    /// command.
    pub(crate) fn interface(&self, key: &AgentKey) -> Option<&Path> {
        self.entry(key)?.interface.as_deref()
    }

    /// Whether the user is signed in to an agent, as it said last.
    pub(crate) fn signed_in(&self, key: &AgentKey) -> SignedIn {
        self.said
            .get(key)
            .map_or_else(SignedIn::default, |it| it.signed_in)
    }

    /// As who, if one that runs says it.
    pub(crate) fn accounts(&self, key: &AgentKey) -> Option<Arc<Accounts>> {
        let said = self.said.get(key)?;
        (said.signed_in == SignedIn::Yes)
            .then(|| said.accounts.get())
            .flatten()
    }

    /// An agent has ended, or was told to: takes away who the user is signed in as if nobody says it
    /// any more.
    pub(crate) fn forget_accounts(&mut self, cx: &mut Context<Self>) {
        for said in self.said.values_mut() {
            if said.accounts.is_gone() {
                said.accounts = SaidAccounts::default();
                cx.notify();
            }
        }
    }

    /// Whether an agent takes the tools that xmide lends, if it said it while xmide runs.
    pub(crate) fn takes_tools(&self, key: &AgentKey) -> Option<bool> {
        self.said.get(key)?.takes_tools
    }

    /// An agent that was `started` said whether the user is signed in to it.
    pub(crate) fn set_signed_in(
        &mut self,
        key: &AgentKey,
        started: &AgentSpec,
        said: SignedIn,
        cx: &mut Context<Self>,
    ) {
        self.keep_said(key, started, |it| it.signed_in = said, cx);
    }

    /// The same of as who, or that it does not say it.
    pub(crate) fn set_accounts(
        &mut self,
        key: &AgentKey,
        started: &AgentSpec,
        said: Option<&Arc<Accounts>>,
        cx: &mut Context<Self>,
    ) {
        self.keep_said(key, started, |it| it.accounts.hear(said), cx);
    }

    /// The same of whether it takes the tools that xmide lends.
    pub(crate) fn set_takes_tools(
        &mut self,
        key: &AgentKey,
        started: &AgentSpec,
        takes: bool,
        cx: &mut Context<Self>,
    ) {
        self.keep_said(key, started, |it| it.takes_tools = Some(takes), cx);
    }

    /// Whether an agent starts the program for those tools by itself, if a chat showed it.
    pub(crate) fn starts_tools(&self, key: &AgentKey) -> Option<bool> {
        self.said.get(key)?.starts_tools
    }

    /// Keeps it: see [`Self::set_takes_tools`]. One that did it once only when it needed them is one
    /// of those from then on.
    pub(crate) fn set_starts_tools(
        &mut self,
        key: &AgentKey,
        started: &AgentSpec,
        starts: bool,
        cx: &mut Context<Self>,
    ) {
        let known = self.starts_tools(key);
        if known != Some(false) && known != Some(starts) {
            self.keep_said(key, started, |it| it.starts_tools = Some(starts), cx);
        }
    }

    /// Whether its plugin says that an agent takes no servers of tools in a chat: no connector, and
    /// nothing that xmide lends.
    pub(crate) fn takes_no_connectors(&self, key: &AgentKey) -> bool {
        let its = self.agent(key);
        its.is_some_and(|it| it.takes_connectors == Some(false))
    }

    /// Whether an agent takes a connector with an address, if one of its chats said so.
    pub(crate) fn takes_addresses(&self, key: &AgentKey) -> Option<bool> {
        self.said.get(key)?.takes_addresses
    }

    /// Keeps it: see [`Self::set_takes_tools`].
    pub(crate) fn set_takes_addresses(
        &mut self,
        key: &AgentKey,
        started: &AgentSpec,
        takes: bool,
        cx: &mut Context<Self>,
    ) {
        self.keep_said(key, started, |it| it.takes_addresses = Some(takes), cx);
    }

    /// The kinds of providers of models that an agent takes, if one of its chats said so: none if it
    /// takes no provider.
    pub(crate) fn takes_providers(&self, key: &AgentKey) -> Option<Vec<ProviderKind>> {
        if let Some(its) = self.provider_variables(key) {
            return Some(its.kinds.iter().map(|it| it.0).collect());
        }
        self.said.get(key)?.takes_providers.clone()
    }

    /// The variables that an agent is given a provider in, if its plugin names them and it did not say
    /// that it takes one through the protocol.
    pub(crate) fn provider_variables(&self, key: &AgentKey) -> Option<&ProviderVariables> {
        let its = self.agent(key)?.provider.as_ref()?;
        let said = self
            .said
            .get(key)
            .and_then(|it| it.takes_providers.as_ref());
        said.is_none_or(Vec::is_empty).then_some(its)
    }

    pub(crate) fn is_in_variables(&self, key: &AgentKey) -> bool {
        self.provider_variables(key).is_some()
    }

    pub(crate) fn takes_in_variables(key: &AgentKey, cx: &App) -> bool {
        let agents = cx.try_global::<GlobalAgents>().map(|it| it.0.read(cx));
        agents.is_some_and(|it| it.is_in_variables(key))
    }

    /// Why it does not take this one, for the user, as far as that is known.
    pub(crate) fn takes_not(
        &self,
        key: &AgentKey,
        provider: &ModelProvider,
    ) -> Option<&'static str> {
        let its = self.provider_variables(key);
        let ways = match given_as(provider, its.is_some()) {
            Ok((ways, _)) => ways,
            Err(why) => return Some(why),
        };
        let kinds = self.takes_providers(key);
        let is_taken = |kind| kinds.as_ref().is_none_or(|all| all.contains(&kind));
        let Some((kind, _)) = ways.iter().find(|it| is_taken(it.0)) else {
            return Some(match its {
                Some(_) => "The agent takes no key of this kind, says its plugin",
                None => "The agent says that it takes no key of this kind",
            });
        };
        let its = its.and_then(|its| its.kinds.iter().find(|it| it.0 == *kind));
        let is_to_be_told = its.is_some_and(|it| it.1.model.is_some());
        (is_to_be_told && provider.model.is_none()).then_some(NO_MODEL)
    }

    /// Whether it takes this one, as far as that is known.
    pub(crate) fn may_take(&self, key: &AgentKey, provider: &ModelProvider) -> bool {
        self.takes_not(key, provider).is_none()
    }

    /// Keeps it: see [`Self::set_takes_tools`].
    pub(crate) fn set_takes_providers(
        &mut self,
        key: &AgentKey,
        started: &AgentSpec,
        kinds: Vec<ProviderKind>,
        cx: &mut Context<Self>,
    ) {
        self.keep_said(key, started, |it| it.takes_providers = Some(kinds), cx);
    }

    /// Keeps what an agent that was `started` said. Not of one that would be started in another way
    /// by now: it may be of another account, or another program.
    fn keep_said(
        &mut self,
        key: &AgentKey,
        started: &AgentSpec,
        change: impl FnOnce(&mut Said),
        cx: &mut Context<Self>,
    ) {
        let is_so_now = self
            .launch(key, &started.cwd)
            .is_ok_and(|it| it == *started);
        if is_so_now {
            let said = self.said.entry(key.clone()).or_default();
            let before = said.clone();
            change(said);
            if *said != before {
                cx.notify();
            }
        }
    }

    /// What the user changed of how an agent is started, or why that cannot be read. `None` if
    /// it was not read yet, which [`Self::look`] does first.
    pub fn options(&self, key: &AgentKey) -> Option<&Result<AgentOptions, String>> {
        self.entry(key)?.options.as_ref()
    }

    /// The id of the provider of models that the user chose for an agent, if they did.
    pub(crate) fn provider(&self, key: &AgentKey) -> Option<&str> {
        let options = self.options(key)?.as_ref().ok()?;
        options.provider.as_deref()
    }

    /// What of that they said yes to.
    pub(crate) fn accepted(&self, key: &AgentKey) -> Option<&AcceptedProvider> {
        self.options(key)?.as_ref().ok()?.accepted.as_ref()
    }

    /// The same of this provider for a single chat.
    pub(crate) fn accepted_of(&self, key: &AgentKey, id: &str) -> Option<&AcceptedProvider> {
        self.options(key)?.as_ref().ok()?.accepted_of(id)
    }

    /// Reads again what the user chose to pay with, for a chat that starts: another copy of the IDE
    /// may have written it since. What else it wrote is not taken, as it may be of a program that was
    /// not looked for.
    pub(crate) fn read_provider(&mut self, key: &AgentKey, cx: &mut Context<Self>) {
        // What cannot be read is told already, and read again when it is looked for.
        if !matches!(self.options(key), Some(Ok(_))) {
            return;
        }
        let options = match (key.is_own(), kept_options(cx)) {
            (true, _) => self.read_own_options(key, cx),
            (false, Ok(kept)) => {
                let options = kept.read(&key.owner, &key.id);
                options.inspect_err(|why| self.cannot_be_read(key, why, cx))
            }
            (false, Err(why)) => Err(why),
        };
        let entry = self.entries.iter_mut().find(|it| it.agent.key == *key);
        let its = entry.and_then(|it| it.options.as_mut()?.as_mut().ok());
        if let (Ok(now), Some(its)) = (options, its)
            && its.take_payers_of(&now)
        {
            cx.notify();
        }
    }

    /// Has `change` change what the user changed of an agent, for what is started from now on.
    /// It is given what is written at this moment: another copy of the IDE may have changed
    /// something else meanwhile.
    ///
    /// # Errors
    /// Why not, for the user, as when `change` says so; nothing changes then.
    pub fn change_options(
        &mut self,
        key: &AgentKey,
        change: impl FnOnce(&DeclaredAgent, &mut AgentOptions) -> Result<(), String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if key.is_own() {
            let agent = self.agent(key).ok_or(GONE)?.clone();
            return self.change_own(key, |own| change(&agent, &mut own.options), cx);
        }
        let options = kept_options(cx)?.read(&key.owner, &key.id);
        let mut options = options.inspect_err(|why| self.cannot_be_read(key, why, cx))?;
        let agent = self.agent(key).ok_or(GONE)?;
        change(agent, &mut options)?;
        self.keep_options(key, options, cx)
    }

    /// What was changed of an agent of a plugin could be read before, and cannot now: it is not known
    /// any more what the user lets it do.
    fn cannot_be_read(&mut self, key: &AgentKey, why: &str, cx: &mut Context<Self>) {
        self.last_number += 1;
        let entry = self.entries.iter_mut().find(|it| it.agent.key == *key);
        if let Some(entry) = entry {
            entry.set_options(Err(why.to_owned()));
            // As at the start: its programs are looked for all the same.
            (entry.number, entry.to_look) = (self.last_number, true);
        }
        self.look_if_needed(cx);
        cx.notify();
    }

    /// Takes away all that the user changed of an agent of a plugin, also what cannot be read.
    ///
    /// # Errors
    /// Why not, for the user; nothing changes then.
    pub fn forget_options(&mut self, key: &AgentKey, cx: &mut Context<Self>) -> Result<(), String> {
        self.keep_options(key, AgentOptions::default(), cx)
    }

    /// Writes `options`. The agent is looked for again if they say which programs it is.
    fn keep_options(
        &mut self,
        key: &AgentKey,
        options: AgentOptions,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let is_looking = self.has_look();
        let mut entries = self.entries.iter_mut();
        let entry = entries.find(|it| it.agent.key == *key).ok_or(GONE)?;
        kept_options(cx)?
            .write(&key.owner, &key.id, &options)
            .map_err(|error| format!("it cannot be written: {error}"))?;
        if !entry.starts_as(&options) {
            // It may be of another account now.
            self.said.remove(key);
        }
        entry.set_options(Ok(options));
        entry.to_look |= is_looking || entry.installed.is_none();
        self.last_number += 1;
        entry.number = self.last_number;
        self.look_if_needed(cx);
        cx.notify();
        Ok(())
    }

    /// The `PATH` the agents were looked for in, and what is wrong with the user's shell if
    /// it did not say all of its own. An agent is started with it: what it runs itself may be found
    /// nowhere else.
    pub fn path(&self) -> Option<&SearchPath> {
        self.path.as_ref()
    }

    /// Whether there may be more to know: they are being looked for or asked for their
    /// versions, or the plugins that bring them are being loaded.
    pub fn is_looking(&self) -> bool {
        self.has_look() || self.own.is_being_read() || self.are_plugins_loading
    }

    fn has_look(&self) -> bool {
        self.looking.is_some() || !self.asking.is_empty()
    }

    /// Has an agent as if it was looked for in `folders`, and this was found: nothing is run.
    #[cfg(test)]
    pub(crate) fn pretend(
        &mut self,
        agent: DeclaredAgent,
        installed: InstalledAgent,
        folders: &str,
        cx: &mut Context<Self>,
    ) {
        self.path = Some(SearchPath {
            folders: folders.into(),
            problem: None,
        });
        self.register(agent, cx);
        let entry = self.entries.last_mut().expect("it was registered");
        (entry.installed, entry.to_look) = (Some(installed), false);
        // What the user changed of it, as if it was read.
        if entry.options.is_none() {
            entry.options = Some(Ok(AgentOptions::default()));
        }
    }

    /// Has an agent whose plugin names these variables for a provider.
    #[cfg(test)]
    pub(crate) fn pretend_variables(&mut self, key: &AgentKey, its: ProviderVariables) {
        let mut entries = self.entries.iter_mut();
        let entry = entries.find(|it| it.agent.key == *key).unwrap();
        entry.agent.provider = Some(its);
    }

    /// Has an agent whose plugin says this of connectors.
    #[cfg(test)]
    pub(crate) fn pretend_takes(
        &mut self,
        key: &AgentKey,
        takes: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let mut entries = self.entries.iter_mut();
        let entry = entries.find(|it| it.agent.key == *key).unwrap();
        entry.agent.takes_connectors = takes;
        cx.notify();
    }

    /// Has the changes of an agent as if they were read.
    #[cfg(test)]
    pub(crate) fn pretend_options(
        &mut self,
        key: &AgentKey,
        options: Result<AgentOptions, String>,
    ) {
        let mut entries = self.entries.iter_mut();
        let entry = entries.find(|it| it.agent.key == *key).unwrap();
        entry.set_options(options);
    }

    /// Looks for the agents that were not looked for yet, now and whenever one is declared.
    /// To be called by what needs to know: it runs the user's shell, and each program found
    /// but those of the agents the user wrote (decision-129).
    pub fn look(&mut self, cx: &mut Context<Self>) {
        self.needed = true;
        if !self.own.is_known() && !self.own.is_being_read() {
            self.read_own(cx);
        }
        self.look_if_needed(cx);
    }

    /// Looks for all of them again, in the `PATH` the user's shell has now. What is known
    /// stays until there is something newer. During a look, it is done after it.
    pub fn look_again(&mut self, cx: &mut Context<Self>) {
        for entry in &mut self.entries {
            entry.to_look = true;
        }
        self.read_own(cx);
        self.look(cx);
    }

    fn entry(&self, key: &AgentKey) -> Option<&Entry> {
        self.entries.iter().find(|it| it.agent.key == *key)
    }

    /// `None` if its plugin went meanwhile, or the user changed it.
    fn entry_numbered(&mut self, number: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|it| it.number == number)
    }

    /// Starts a look for the agents that are to be looked for, if it matters to somebody, and
    /// no other is going on. While one only waits for versions, it is for those that nothing is
    /// known of.
    fn look_if_needed(&mut self, cx: &mut Context<Self>) {
        if !self.needed || self.looking.is_some() || !self.own.is_known() {
            return;
        }
        let mut numbers = Vec::new();
        let mut agents = Vec::new();
        let is_asking = !self.asking.is_empty();
        let is_next = |it: &&mut Entry| it.to_look && !(is_asking && it.installed.is_some());
        for entry in self.entries.iter_mut().filter(is_next) {
            entry.to_look = false;
            numbers.push(entry.number);
            // Of the user's own they are read with the agent.
            let known = entry.options.clone().filter(|_| entry.agent.key.is_own());
            agents.push((entry.agent.clone(), known));
        }
        if agents.is_empty() {
            return;
        }
        let kept = kept_options(cx);
        let search = self.search.clone();
        let (tell, news) = async_channel::unbounded();
        // A thread of its own: it waits for other programs, for seconds.
        std::thread::spawn(move || {
            type Asked = (DeclaredAgent, Option<Result<AgentOptions, String>>);
            let read = |(agent, known): &Asked| match (known, &kept) {
                (Some(known), _) => known.clone(),
                (None, Ok(kept)) => kept.read(&agent.key.owner, &agent.key.id),
                (None, Err(_)) => Ok(AgentOptions::default()),
            };
            let options: Vec<_> = agents.iter().map(read).collect();
            let programs = agents.iter().zip(&options);
            let programs: Vec<_> = programs
                .map(|((agent, _), options)| match options {
                    Ok(options) => agent.programs(options),
                    Err(_) => agent.programs(&AgentOptions::default()),
                })
                .collect();
            // Nobody hears it when the IDE is quitting.
            drop(tell.send_blocking(News::Options(options)));
            let interfaces: Vec<_> = agents
                .iter()
                .map(|(it, _)| it.own_interface.as_ref()?.program.as_ref())
                .collect();
            look_for(&search, &programs, |it| {
                // Before the agents, which are known then.
                if let LookNews::Path(path) = &it {
                    let interfaces = interfaces.iter().enumerate();
                    for (index, program) in interfaces.filter_map(|(at, it)| Some((at, (*it)?))) {
                        let found = find_program(program.as_ref(), &path.folders);
                        drop(tell.send_blocking(News::Interface(index, found)));
                    }
                }
                drop(tell.send_blocking(News::Found(it)));
            });
        });
        self.last_number += 1;
        let look = self.last_number;
        self.looking = Some(cx.spawn(async move |this, cx| {
            let last = numbers.len() - 1;
            let mut is_all_found = false;
            while let Ok(first) = news.recv().await {
                let told = this.update(cx, |this, cx| {
                    let mut next = Some(first);
                    // Many come at the same moment: shown at once.
                    while let Some(it) = next {
                        // They are found in their order, and versions come after that.
                        let is_last =
                            matches!(&it, News::Found(LookNews::Agent(at, _)) if *at == last);
                        this.learn(it, &numbers);
                        if is_last && !is_all_found {
                            is_all_found = true;
                            this.asking.extend(this.looking.take().map(|it| (look, it)));
                            this.look_if_needed(cx);
                        }
                        next = news.try_recv().ok();
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                // One that found them all is not the one that is looking now.
                if this.asking.remove(&look).is_none() {
                    this.looking = None;
                }
                this.look_if_needed(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Keeps what a look for the agents with these `numbers` found.
    fn learn(&mut self, news: News, numbers: &[u64]) {
        match news {
            News::Options(all) => {
                for (number, options) in numbers.iter().zip(all) {
                    if let Some(entry) = self.entry_numbered(*number) {
                        entry.set_options(options);
                    }
                }
            }
            News::Interface(index, found) => {
                if let Some(entry) = self.entry_numbered(numbers[index]) {
                    entry.interface = found;
                }
            }
            News::Found(LookNews::Path(path)) => self.path = Some(path),
            News::Found(LookNews::Agent(index, installed)) => {
                if let Some(entry) = self.entry_numbered(numbers[index]) {
                    entry.installed = Some(installed);
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use std::fs;
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use gpui::TestAppContext;
    use xm_agents::UserShell;

    use super::*;

    /// More than anything here takes.
    const LONG: Duration = Duration::from_secs(60);

    pub(crate) fn write_program(path: &Path, script: &str) {
        fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A folder for the test called `name`, which is all there is in the `PATH` of the shell
    /// in it. The shell leaves a line in `asked` each time, and waits while there is a `wait`:
    /// not for ever, if the test ended before it took that away.
    pub(crate) fn machine(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("xm-ws-{name}-{}", std::process::id()));
        crate::tests::assert_no_other_has(&folder);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let script = "cd \"${0%/*}\"; echo asked >> asked; PATH=$PWD; for it; do :; done; \
                      while [ -e wait ] && kill -0 $PPID; do /bin/sleep 0.01; done; \
                      export PATH; eval \"$it\"";
        write_program(&folder.join("shell"), script);
        folder
    }

    /// Removes the folder of `machine`. Its shell may still write there, for a look that nobody
    /// waits for any more, and a folder that is given a file meanwhile is not removed.
    pub(crate) fn remove_machine(folder: &Path) {
        let started = Instant::now();
        while let Err(error) = fs::remove_dir_all(folder) {
            if error.kind() == ErrorKind::NotFound {
                return;
            }
            assert!(started.elapsed() < LONG, "{folder:?}: {error}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_folder_is_removed_also_while_its_shell_writes_there() {
        let folder = machine("removed-while-written");
        let shell = folder.clone();
        let writing = std::thread::spawn(move || {
            let mut written = 0;
            // Ends once the folder is gone.
            while fs::write(shell.join(written.to_string()), "").is_ok() && written < 20_000 {
                written += 1;
            }
        });
        let started = Instant::now();
        while !folder.join("50").exists() {
            assert!(started.elapsed() < LONG, "nothing was written");
        }
        remove_machine(&folder);
        writing.join().unwrap();
        assert!(!folder.exists());
    }

    pub(crate) fn agents_of(folder: &Path, cx: &mut TestAppContext) -> Entity<Agents> {
        let agents = cx.update(Agents::global);
        let search = Search {
            shell: UserShell::new(folder.join("shell"), LONG),
            version_time: LONG,
        };
        agents.update(cx, |agents, _| agents.search = search);
        agents
    }

    pub(crate) fn key(owner: &str, id: &str) -> AgentKey {
        AgentKey {
            owner: owner.into(),
            id: id.into(),
        }
    }

    /// An agent whose command has its id as its name.
    pub(crate) fn agent(owner: &str, id: &str) -> DeclaredAgent {
        DeclaredAgent {
            key: key(owner, id),
            owner_name: owner.to_owned().into(),
            name: id.to_owned().into(),
            program: id.into(),
            args: Vec::new(),
            env: BTreeMap::new(),
            roles: None,
            instructions: None,
            skills: None,
            connector_sign_in: None,
            takes_connectors: None,
            reads_mcp_json: None,
            mcp_json: None,
            project_commands: Vec::new(),
            project_rules: Vec::new(),
            provider: None,
            unasked: None,
            updates: None,
            install: None,
            install_brings: None,
            how_to_install: None,
            adapter: None,
            own_interface: Some(DeclaredInterface::default()),
        }
    }

    /// Waits until no look is going on: they run on real threads.
    pub(crate) fn wait_for_the_look(agents: &Entity<Agents>, cx: &mut TestAppContext) {
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if !agents.read_with(cx, |it, _| it.is_looking()) {
                return;
            }
            assert!(started.elapsed() < LONG, "the look does not end");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The version of the command of each agent asked about, or why there is none.
    fn versions(agents: &Entity<Agents>, ids: &[&str], cx: &mut TestAppContext) -> Vec<String> {
        agents.read_with(cx, |agents, _| {
            let version = |id: &&str| match agents.installed(&key("acme", id)) {
                None => "not looked for".to_owned(),
                Some(found) if found.command.path().is_none() => "not found".to_owned(),
                Some(found) => found.command.version().unwrap_or("unknown").to_owned(),
            };
            ids.iter().map(version).collect()
        })
    }

    pub(crate) fn times_asked(folder: &Path) -> usize {
        fs::read_to_string(folder.join("asked")).map_or(0, |it| it.lines().count())
    }

    #[gpui::test]
    fn agents_are_looked_for_when_something_needs_it_and_then_as_they_come(
        cx: &mut TestAppContext,
    ) {
        let folder = machine("needed");
        let agents = agents_of(&folder, cx);
        write_program(&folder.join("one"), "echo one 1.0.0");
        let told = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = told.clone();
        let _told = cx.update(|cx| cx.observe(&agents, move |_, _| count.set(count.get() + 1)));

        agents.update(cx, |it, cx| it.register(agent("acme", "one"), cx));
        cx.run_until_parked();
        assert_eq!(versions(&agents, &["one"], cx), ["not looked for"]);
        assert_eq!(times_asked(&folder), 0);

        // This thread is not kept: the shell waits for the file to go.
        fs::write(folder.join("wait"), "").unwrap();
        agents.update(cx, |it, cx| it.look(cx));
        assert!(agents.read_with(cx, |it, _| it.is_looking()));
        // Another plugin comes in the middle of it.
        agents.update(cx, |it, cx| it.register(agent("acme", "two"), cx));
        fs::remove_file(folder.join("wait")).unwrap();
        told.set(0);
        wait_for_the_look(&agents, cx);
        assert_eq!(
            versions(&agents, &["one", "two"], cx),
            ["1.0.0", "not found"]
        );
        assert_eq!(times_asked(&folder), 2);
        assert!(told.get() > 0);
        let path = agents.read_with(cx, |it, _| it.path().unwrap().clone());
        assert_eq!(path.problem, None);
        let expected = fs::canonicalize(&folder).unwrap();
        assert_eq!(fs::canonicalize(&path.folders).unwrap(), expected);

        // It is known: asked again, nothing is run.
        agents.update(cx, |it, cx| it.look(cx));
        assert!(!agents.read_with(cx, |it, _| it.is_looking()));
        remove_machine(&folder);
    }

    #[gpui::test]
    fn looking_again_finds_what_was_installed_also_when_asked_during_a_look(
        cx: &mut TestAppContext,
    ) {
        let folder = machine("again");
        let agents = agents_of(&folder, cx);
        write_program(&folder.join("one"), "echo 1.0.0");
        agents.update(cx, |it, cx| {
            it.register(agent("acme", "one"), cx);
            it.register(agent("acme", "two"), cx);
            it.look(cx);
        });
        wait_for_the_look(&agents, cx);
        assert_eq!(
            versions(&agents, &["one", "two"], cx),
            ["1.0.0", "not found"]
        );

        write_program(&folder.join("one"), "echo 1.1.0");
        write_program(&folder.join("two"), "echo 2.0.0");
        agents.update(cx, |it, cx| {
            it.look_again(cx);
            // Impatient: one more look follows, and not one for each.
            it.look_again(cx);
            it.look_again(cx);
            // What was known is there meanwhile.
            let one = it.installed(&key("acme", "one")).unwrap();
            assert_eq!(one.command.version(), Some("1.0.0"));
        });
        wait_for_the_look(&agents, cx);
        assert_eq!(versions(&agents, &["one", "two"], cx), ["1.1.0", "2.0.0"]);
        assert_eq!(times_asked(&folder), 3);
        remove_machine(&folder);
    }

    #[gpui::test]
    fn what_was_found_of_an_agent_that_went_is_not_given_to_the_one_that_came(
        cx: &mut TestAppContext,
    ) {
        let folder = machine("went");
        let agents = agents_of(&folder, cx);
        write_program(&folder.join("one"), "echo 1.0.0");
        fs::write(folder.join("wait"), "").unwrap();
        agents.update(cx, |it, cx| {
            it.register(agent("acme", "one"), cx);
            it.register(agent("other", "one"), cx);
            it.look(cx);
            // Reloaded, the plugin names another program.
            it.unregister_owner("acme", cx);
            let mut changed = agent("acme", "one");
            changed.program = "none".into();
            it.register(changed, cx);
        });
        fs::remove_file(folder.join("wait")).unwrap();
        wait_for_the_look(&agents, cx);
        assert_eq!(versions(&agents, &["one"], cx), ["not found"]);
        agents.read_with(cx, |it, _| {
            let other = it.installed(&key("other", "one")).unwrap();
            assert_eq!(other.command.version(), Some("1.0.0"));
        });
        remove_machine(&folder);
    }
}
