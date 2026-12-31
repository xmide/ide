//! The agents that are the user's own (decision-129): one made from an agent of a plugin, to
//! have it twice with other options, or a custom one, which the user wrote whole.
//!
//! They are declared among the others, so whoever lists or starts agents has them too. What one
//! was made from is not copied but followed: when its plugin changes it, what the user did not
//! change in theirs is changed too, and while the plugin is not there it cannot be used, and is
//! kept. They are read from this machine before the first look and at each Look Again
//! ([`xm_project::KeptOwnAgents`]), and its own file again just before a change.

use gpui::{App, AppContext, Context, SharedString, Task};
use xm_project::{AgentOptions, KeptOwnAgents, MadeFrom, OwnAgent};

use super::{AgentKey, Agents, DeclaredAgent, Entry, GONE, GlobalAgents, kept_options};
use crate::SessionStore;
use crate::shown_folder::{seen, shortened};

/// Who the user's own are of. The id of a plugin has a dot.
const MADE: &str = "made-from-another";
const CUSTOM: &str = "custom";

/// How long the name of one can be.
const NAME_LENGTH: usize = 60;

/// Why one that is of another kind than when it was read cannot be used.
const OTHER_KIND: &str = "its file says now that it is made from another agent, or from none: \
                          look again to read it";

impl AgentKey {
    /// Whether it is one of the user's own.
    pub(crate) fn is_own(&self) -> bool {
        matches!(&*self.owner, MADE | CUSTOM)
    }

    /// Whether the user wrote it whole: nothing of it is a plugin's.
    pub(crate) fn is_custom(&self) -> bool {
        &*self.owner == CUSTOM
    }
}

struct Own {
    key: AgentKey,
    /// Or why its file cannot be used.
    agent: Result<OwnAgent, String>,
}

impl Own {
    fn new(id: String, agent: Result<OwnAgent, String>) -> Self {
        let is_made = agent.as_ref().is_ok_and(|it| it.made_from.is_some());
        let key = AgentKey {
            owner: if is_made { MADE } else { CUSTOM }.into(),
            id: id.into(),
        };
        Self { key, agent }
    }
}

#[derive(Default)]
pub(super) struct OwnAgents {
    /// `None` until they were read.
    all: Option<Vec<Own>>,
    reading: Option<Task<()>>,
}

impl OwnAgents {
    pub fn is_known(&self) -> bool {
        self.all.is_some()
    }

    pub fn is_being_read(&self) -> bool {
        self.reading.is_some()
    }

    fn get(&self, key: &AgentKey) -> Option<&Own> {
        self.all.iter().flatten().find(|it| it.key == *key)
    }
}

fn kept(cx: &App) -> Result<KeptOwnAgents, String> {
    let sessions = cx.try_global::<SessionStore>();
    let sessions = sessions.ok_or("there is no folder to keep it in")?;
    Ok(KeptOwnAgents::new(&sessions.0))
}

/// `name`, with a number after it if it is `taken`.
fn distinct(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut names = (2..).map(|number| format!("{name} {number}"));
    match taken(name) {
        true => names.find(|it| !taken(it)).expect("numbers do not end"),
        false => name.to_owned(),
    }
}

/// `text` with one space where it has some.
fn in_words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A name as it is shown: one in a file may have been written by hand. What is not seen has a
/// sign for it, but for what is a part of an emoji.
pub(crate) fn shown_name(name: &str) -> String {
    let letters: Vec<char> = in_words(name).chars().collect();
    let is_emoji = |at: Option<usize>| at.and_then(|at| letters.get(at)).is_some_and(is_emoji);
    let shown = letters.iter().enumerate().map(|(at, &it)| {
        let before = at.checked_sub(1);
        // The one that says that it is in colours goes before a joiner.
        let joined = match before.map(|at| letters[at]) {
            Some(IN_COLOURS) => at.checked_sub(2),
            _ => before,
        };
        let is_part = match it {
            IN_COLOURS => is_emoji(before),
            JOINER => is_emoji(joined) && is_emoji(Some(at + 1)),
            _ => false,
        };
        match is_part {
            true => it.to_string(),
            false => seen(it.encode_utf8(&mut [0; 4])),
        }
    });
    // A letter of another script counts as two.
    shortened(&shown.collect::<String>(), 2 * NAME_LENGTH)
}

/// What an emoji of several characters has that is not seen.
const IN_COLOURS: char = '\u{fe0f}';
const JOINER: char = '\u{200d}';

/// Whether `it` is in the blocks that have the emoji.
fn is_emoji(it: &char) -> bool {
    matches!(it, '\u{2190}'..='\u{27bf}' | '\u{2900}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}')
}

fn is_same_name(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

/// The name in `text`, if an agent can be called that.
pub(crate) fn read_name(text: &str) -> Result<String, String> {
    let name = in_words(text);
    if name.is_empty() {
        return Err("give it a name".into());
    }
    if name.chars().count() > NAME_LENGTH {
        return Err("the name is too long".into());
    }
    match shown_name(&name) == name {
        true => Ok(name),
        false => Err("the name has a character that is not seen: write it again by hand".into()),
    }
}

impl Agents {
    /// Reads those there are, on another thread, and then looks for them if it matters.
    pub(super) fn read_own(&mut self, cx: &mut Context<Self>) {
        let Ok(kept) = kept(cx) else {
            self.own.all.get_or_insert_default();
            return;
        };
        let read = cx.background_spawn(async move { kept.all() });
        self.own.reading = Some(cx.spawn(async move |this, cx| {
            let all = read.await.into_iter();
            let all = all.map(|(id, agent)| Own::new(id, agent)).collect();
            let _ = this.update(cx, |this, cx| {
                this.own.all = Some(all);
                this.own.reading = None;
                this.settle_own();
                this.look_if_needed(cx);
                cx.notify();
            });
        }));
    }

    /// Declares those that can be used, as they are now, and takes out the others. To be called
    /// when they changed, or the agents of plugins did.
    pub(super) fn settle_own(&mut self) {
        let of_plugins = self.entries.iter().filter(|it| !it.agent.key.is_own());
        let mut names: Vec<_> = of_plugins.map(|it| it.agent.name.clone()).collect();
        let mut declared = Vec::new();
        for own in self.own.all.iter().flatten() {
            let Ok(its) = &own.agent else { continue };
            let Some(mut agent) = self.declared(&own.key, its) else {
                continue;
            };
            // A plugin may have brought one of the same name since it was given.
            let name = shown_name(&its.name);
            let is_taken = |name: &str| names.iter().any(|it| is_same_name(it, name));
            agent.name = distinct(&name, is_taken).into();
            names.push(agent.name.clone());
            declared.push((agent, its.options.clone()));
        }
        self.entries.retain(|entry| {
            let key = &entry.agent.key;
            !key.is_own() || declared.iter().any(|(agent, _)| agent.key == *key)
        });
        let is_looking = self.has_look();
        for (agent, options) in declared {
            let mut entries = self.entries.iter_mut();
            let entry = entries.find(|it| it.agent.key == agent.key);
            let is_same = |it: &Entry| {
                it.agent == agent
                    && it
                        .options
                        .as_ref()
                        .is_some_and(|it| it.as_ref() == Ok(&options))
            };
            if entry.as_ref().is_some_and(|it| is_same(it)) {
                continue;
            }
            self.last_number += 1;
            let number = self.last_number;
            let Some(entry) = entry else {
                self.entries.push(Entry {
                    number,
                    agent,
                    options: Some(Ok(options)),
                    installed: None,
                    interface: None,
                    to_look: true,
                });
                continue;
            };
            if entry.agent != agent || !entry.starts_as(&options) {
                // It may be of another account now.
                self.said.remove(&agent.key);
            }
            let before = entry.programs();
            if entry.agent.own_interface != agent.own_interface {
                entry.interface = None;
            }
            (entry.agent, entry.options, entry.number) = (agent, Some(Ok(options)), number);
            if before != entry.programs() {
                entry.installed = None;
            }
            // What a look that is going on finds is of what it was.
            entry.to_look |= is_looking || entry.installed.is_none();
        }
    }

    /// `own` as an agent, if what it was made from is there. Whether its program may be run
    /// before it is started goes by `key`, so what a file says must not get around that: its
    /// agent is not made from one of the user's own, nor of another kind than when it was read.
    fn declared(&self, key: &AgentKey, own: &OwnAgent) -> Option<DeclaredAgent> {
        if own.made_from.is_none() != key.is_custom() {
            return None;
        }
        let mut agent = match &own.made_from {
            Some(from) => {
                let from = Some(key_of(from)).filter(|it| !it.is_own())?;
                self.agent(&from)?.clone()
            }
            None => {
                let command = own.options.command.as_ref();
                DeclaredAgent {
                    key: key.clone(),
                    owner_name: "".into(),
                    name: "".into(),
                    program: command.map_or_else(String::new, |it| it.display().to_string()),
                    args: Vec::new(),
                    env: Default::default(),
                    roles: None,
                    instructions: None,
                    skills: None,
                    connector_sign_in: None,
                    reads_mcp_json: None,
                    provider: None,
                    unasked: None,
                    updates: None,
                    install: None,
                    install_brings: None,
                    how_to_install: None,
                    adapter: None,
                    // Nobody said what opens it: the program can be a node or an npx, which
                    // without its arguments is something else (decision-132).
                    own_interface: None,
                }
            }
        };
        agent.key = key.clone();
        agent.owner_name = "You".into();
        Some(agent)
    }

    /// The agent of a plugin that this one was made from.
    pub(crate) fn made_from(&self, key: &AgentKey) -> Option<AgentKey> {
        let own = self.own.get(key)?.agent.as_ref().ok()?;
        own.made_from.as_ref().map(key_of)
    }

    /// Whether both can keep their chats in one place: they are one agent, or were made from one. What
    /// both call by one name is then one chat.
    pub(crate) fn may_share_chats(one: &AgentKey, other: &AgentKey, cx: &App) -> bool {
        let agents = cx.try_global::<GlobalAgents>().map(|it| it.0.read(cx));
        let from = |key: &AgentKey| agents?.made_from(key);
        let from = |key: &AgentKey| from(key).unwrap_or_else(|| key.clone());
        one == other || from(one) == from(other)
    }

    /// The user's own that cannot be used now: what each is called, and why.
    pub(crate) fn unusable(&self) -> impl Iterator<Item = (&AgentKey, String, String)> {
        let all = self.own.all.iter().flatten();
        let unusable = all.filter(|own| self.agent(&own.key).is_none());
        unusable.map(|own| match &own.agent {
            Err(why) => (&own.key, "One that cannot be read".into(), why.clone()),
            Ok(agent) => {
                let from = agent.made_from.as_ref();
                let from = from.filter(|_| !own.key.is_custom()).map(|it| {
                    let from = format!("{} of the plugin {}", it.agent, it.plugin);
                    format!(
                        "it was made from {}, which is not there now: the plugin is disabled, \
                         was removed or has no such agent any more",
                        seen(&from)
                    )
                });
                let why = from.unwrap_or_else(|| OTHER_KIND.into());
                let name = shown_name(&agent.name);
                (&own.key, name, why)
            }
        })
    }

    /// Whether an agent other than `but` is called `name`.
    fn is_name_taken(&self, name: &str, but: Option<&AgentKey>) -> bool {
        self.names_but(but).any(|it| is_same_name(&it, name))
    }

    /// What all of them are called, also the user's own that cannot be used. One can be there
    /// twice.
    pub(super) fn names(&self) -> impl Iterator<Item = SharedString> {
        self.names_but(None)
    }

    fn names_but(&self, but: Option<&AgentKey>) -> impl Iterator<Item = SharedString> {
        let all = self.agents().filter(move |it| Some(&it.key) != but);
        let own = self.own.all.iter().flatten();
        let own = own.filter(move |it| Some(&it.key) != but);
        let own = own.filter_map(|it| it.agent.as_ref().ok());
        let own = own.map(|it| it.name.clone().into());
        all.map(|it| it.name.clone()).chain(own)
    }

    /// What one that is added as `name` is called.
    pub(crate) fn free_name(&self, name: &str) -> String {
        distinct(name, |name| self.is_name_taken(name, None))
    }

    /// One of the user's own, if it is there and can be read.
    pub(crate) fn own(&self, key: &AgentKey) -> Option<&OwnAgent> {
        self.own.get(key)?.agent.as_ref().ok()
    }

    /// Keeps one more of the user's own. If its name is taken it gets a number.
    ///
    /// # Errors
    /// Why not, for the user; nothing changes then.
    pub(crate) fn add_own(
        &mut self,
        mut agent: OwnAgent,
        cx: &mut Context<Self>,
    ) -> Result<AgentKey, String> {
        agent.name = self.free_name(&agent.name);
        let id = kept(cx)?.add(&agent).map_err(not_written)?;
        let own = Own::new(id, Ok(agent));
        let key = own.key.clone();
        self.own.all.get_or_insert_default().push(own);
        self.own_changed(cx);
        Ok(key)
    }

    /// Makes one of the user's own from an agent, with what they changed of it until now. From
    /// one of their own, it is another of the same.
    ///
    /// # Errors
    /// As [`Self::add_own`].
    pub(crate) fn duplicate(
        &mut self,
        key: &AgentKey,
        cx: &mut Context<Self>,
    ) -> Result<AgentKey, String> {
        let name = &self.agent(key).ok_or(GONE)?.name;
        let name = shortened(&shown_name(name), NAME_LENGTH - 10);
        let (made_from, mut options) = match key.is_own() {
            true => {
                let own = kept(cx)?.read(&key.id)?;
                (own.made_from, own.options)
            }
            false => {
                let from = MadeFrom {
                    plugin: key.owner.to_string(),
                    agent: key.id.to_string(),
                };
                (Some(from), kept_options(cx)?.read(&key.owner, &key.id)?)
            }
        };
        // Whoever pays for it is asked for this one too.
        options.accepted = None;
        options.accepted_before.clear();
        let own = OwnAgent {
            name: format!("{name} copy"),
            made_from,
            options,
        };
        self.add_own(own, cx)
    }

    /// Calls one of the user's own something else. It is the same agent.
    ///
    /// # Errors
    /// Why it cannot be called that, for the user.
    pub(crate) fn rename(
        &mut self,
        key: &AgentKey,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let name = read_name(name)?;
        if self.is_name_taken(&name, Some(key)) {
            return Err("another agent is called that".into());
        }
        let change = |own: &mut OwnAgent| {
            own.name = name;
            Ok(())
        };
        self.change_own(key, change, cx)
    }

    /// Deletes one of the user's own, also one that cannot be used. What runs of it goes on.
    ///
    /// # Errors
    /// Why not, for the user.
    pub(crate) fn remove_own(
        &mut self,
        key: &AgentKey,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let removed = kept(cx)?.remove(&key.id);
        removed.map_err(|error| error.to_string())?;
        if let Some(all) = &mut self.own.all {
            all.retain(|it| it.key != *key);
        }
        self.own_changed(cx);
        Ok(())
    }

    /// Removes one that was `added`, if it is as it was then, whoever changes it.
    ///
    /// # Errors
    /// Why not, for the user.
    pub(crate) fn undo_add(
        &mut self,
        key: &AgentKey,
        added: &OwnAgent,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match kept(cx)?.read(&key.id)? == *added {
            true => self.remove_own(key, cx),
            false => Err("it was changed since. You can remove it on its page".into()),
        }
    }

    fn read_one(&mut self, key: &AgentKey, cx: &mut Context<Self>) -> Result<OwnAgent, String> {
        kept(cx)?.read(&key.id).inspect_err(|why| {
            // It is not known any more what the user lets it do.
            let mut all = self.own.all.iter_mut().flatten();
            if let Some(own) = all.find(|it| it.key == *key) {
                own.agent = Err(why.clone());
            }
            self.own_changed(cx);
        })
    }

    /// What is written now of one of the user's own. Who pays for it is taken as it is there, for
    /// whoever settles them later: see [`Self::read_provider`].
    pub(super) fn read_own_options(
        &mut self,
        key: &AgentKey,
        cx: &mut Context<Self>,
    ) -> Result<AgentOptions, String> {
        let now = self.read_one(key, cx)?.options;
        let mut all = self.own.all.iter_mut().flatten();
        let own = all.find(|it| it.key == *key);
        if let Some(Ok(its)) = own.map(|it| &mut it.agent) {
            its.options.take_payers_of(&now);
        }
        Ok(now)
    }

    /// Has `change` change one of the user's own, as it is written at this moment.
    pub(super) fn change_own(
        &mut self,
        key: &AgentKey,
        change: impl FnOnce(&mut OwnAgent) -> Result<(), String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut agent = self.read_one(key, cx)?;
        // Another kind since it was read: what is asked is of what it was, and one of this kind
        // may not have it. It is not written, and the agent cannot be used from now on.
        let is_same_kind = agent.made_from.is_none() == key.is_custom();
        if is_same_kind {
            change(&mut agent)?;
            kept(cx)?.write(&key.id, &agent).map_err(not_written)?;
        }
        let mut all = self.own.all.iter_mut().flatten();
        if let Some(own) = all.find(|it| it.key == *key) {
            own.agent = Ok(agent);
        }
        self.own_changed(cx);
        is_same_kind.then_some(()).ok_or(OTHER_KIND.into())
    }

    fn own_changed(&mut self, cx: &mut Context<Self>) {
        // What is being read may be from before this.
        if self.own.is_being_read() {
            self.read_own(cx);
        }
        self.settle_own();
        self.look_if_needed(cx);
        cx.notify();
    }
}

fn key_of(from: &MadeFrom) -> AgentKey {
    AgentKey {
        owner: from.plugin.as_str().into(),
        id: from.agent.as_str().into(),
    }
}

fn not_written(error: std::io::Error) -> String {
    format!("it cannot be written: {error}")
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use gpui::{Entity, TestAppContext};
    use xm_agents::{AgentSpec, SignedIn};
    use xm_project::AcceptedProvider;

    use super::super::tests::{
        agent, agents_of, key, machine, remove_machine, times_asked, wait_for_the_look,
        write_program,
    };
    use super::*;
    use crate::NoLaunch;
    use crate::agent_launch::Part;

    /// The agents of a machine that has `programs`, and `declared` by plugins.
    fn agents(
        folder: &Path,
        programs: &[&str],
        declared: Vec<DeclaredAgent>,
        cx: &mut TestAppContext,
    ) -> Entity<Agents> {
        for program in programs {
            write_program(&folder.join(program), "echo 1.0.0");
        }
        cx.update(|cx| cx.set_global(SessionStore(folder.join("sessions"))));
        let agents = agents_of(folder, cx);
        agents.update(cx, |it, cx| {
            for agent in declared {
                it.register(agent, cx);
            }
            it.look(cx);
        });
        wait_for_the_look(&agents, cx);
        agents
    }

    fn change(
        agents: &Entity<Agents>,
        key: &AgentKey,
        part: Part,
        text: &str,
        cx: &mut TestAppContext,
    ) -> Result<(), String> {
        let changed = agents.update(cx, |it, cx| {
            it.change_options(key, |agent, its| part.change(Some(text), agent, its), cx)
        });
        wait_for_the_look(agents, cx);
        changed
    }

    fn launch(
        agents: &Entity<Agents>,
        key: &AgentKey,
        cx: &mut TestAppContext,
    ) -> Result<AgentSpec, NoLaunch> {
        agents.read_with(cx, |it, _| it.launch(key, Path::new("/work")))
    }

    fn names(agents: &Entity<Agents>, cx: &mut TestAppContext) -> Vec<String> {
        agents.read_with(cx, |it, _| {
            it.agents().map(|it| it.name.to_string()).collect()
        })
    }

    fn own_files(folder: &Path) -> Vec<PathBuf> {
        let files = fs::read_dir(folder.join("sessions/own-agents")).unwrap();
        files.map(|it| it.unwrap().path()).collect()
    }

    #[gpui::test]
    fn a_duplicate_has_options_of_its_own_and_follows_what_it_was_made_from(
        cx: &mut TestAppContext,
    ) {
        let folder = machine("own-duplicate");
        let one = || {
            let mut one = agent("acme.agents", "one");
            one.args = vec!["acp".into()];
            one
        };
        let agents = agents(&folder, &["one", "two"], vec![one()], cx);
        let first = one().key;
        change(&agents, &first, Part::Env, "LOG=1", cx).unwrap();
        let paid = |_: &_, options: &mut AgentOptions| {
            options.provider = Some("work".into());
            options.accepted = Some(AcceptedProvider {
                in_variables: false,
                address: "https://a.example".into(),
                key_saved: None,
            });
            options.accepted_before = [("home".into(), options.accepted.clone().unwrap())].into();
            Ok(())
        };
        let changed = agents.update(cx, |it, cx| it.change_options(&first, paid, cx));
        changed.unwrap();
        let copy = agents.update(cx, |it, cx| it.duplicate(&first, cx).unwrap());
        // The user said yes to the first alone, and also a copy of a copy is asked for.
        let again = agents.update(cx, |it, cx| it.duplicate(&copy, cx).unwrap());
        agents.update(cx, |it, cx| {
            assert!(it.accepted(&first).is_some());
            for key in [&copy, &again] {
                assert_eq!((it.provider(key), it.accepted(key)), (Some("work"), None));
                assert_eq!(it.accepted_of(key, "home"), None);
            }
            it.remove_own(&again, cx).unwrap();
        });
        wait_for_the_look(&agents, cx);
        assert_eq!(names(&agents, cx), ["one", "one copy"]);
        change(&agents, &copy, Part::Env, "LOG=2", cx).unwrap();
        let log = |key: &AgentKey, cx: &mut TestAppContext| {
            let spec = launch(&agents, key, cx).unwrap();
            assert_eq!(spec.program, folder.join("one").to_str().unwrap());
            (spec.args, spec.env.last().unwrap().1.clone())
        };
        let acp = || vec!["acp".to_owned()];
        assert_eq!(log(&first, cx), (acp(), "1".into()));
        assert_eq!(log(&copy, cx), (acp(), "2".into()));

        // Whether the user is signed in is known of each, until it is started in another way. What
        // runs since before that may be of another account.
        let started = launch(&agents, &copy, cx).unwrap();
        let first_started = launch(&agents, &first, cx).unwrap();
        agents.update(cx, |it, cx| {
            it.set_signed_in(&first, &first_started, SignedIn::No, cx);
            it.set_signed_in(&copy, &started, SignedIn::Yes, cx);
            it.set_takes_tools(&copy, &started, true, cx);
            assert_eq!(it.signed_in(&copy), SignedIn::Yes);
            assert_eq!(it.takes_tools(&first), None);
            assert_eq!(it.takes_tools(&copy), Some(true));
            // What it is lent is not of how it is started.
            for key in [&first, &copy] {
                let off = |_: &_, options: &mut xm_project::AgentOptions| {
                    options.tools.insert("a-set".into(), false);
                    Ok(())
                };
                it.change_options(key, off, cx).unwrap();
            }
            assert_eq!(it.signed_in(&first), SignedIn::No);
            assert_eq!(it.signed_in(&copy), SignedIn::Yes);
        });
        change(&agents, &copy, Part::Env, "LOG=3", cx).unwrap();
        agents.update(cx, |it, cx| {
            assert_eq!(it.signed_in(&copy), SignedIn::Unknown);
            it.set_signed_in(&copy, &started, SignedIn::Yes, cx);
            it.set_takes_tools(&copy, &started, true, cx);
            assert_eq!(it.signed_in(&copy), SignedIn::Unknown);
            assert_eq!(it.takes_tools(&copy), None);
            assert_eq!(it.signed_in(&first), SignedIn::No);
        });
        change(&agents, &copy, Part::Env, "LOG=2", cx).unwrap();

        // One of the user's own can be duplicated too, and is of the same agent.
        let third = agents.update(cx, |it, cx| it.duplicate(&copy, cx).unwrap());
        // What the user said no to for one is a no for one that is made from it.
        agents.read_with(cx, |it, _| {
            let options = it.options(&third).unwrap().as_ref().unwrap();
            assert_eq!(options.tools, [("a-set".into(), false)].into());
        });
        wait_for_the_look(&agents, cx);
        assert_eq!(names(&agents, cx)[2], "one copy copy");
        assert_eq!(log(&third, cx), (acp(), "2".into()));
        agents.read_with(cx, |it, _| assert_eq!(it.made_from(&third).unwrap(), first));

        // Called something else, it is the same agent, also after a restart.
        agents.update(cx, |it, cx| it.rename(&copy, " Work ", cx).unwrap());
        agents.update(cx, |it, cx| {
            it.own = OwnAgents::default();
            it.settle_own();
            assert_eq!(it.agents().count(), 1);
            it.look(cx);
        });
        wait_for_the_look(&agents, cx);
        assert_eq!(names(&agents, cx), ["one", "Work", "one copy copy"]);
        assert_eq!(log(&copy, cx), (acp(), "2".into()));

        // Without its plugin it waits, and then it is as the plugin says now.
        agents.update(cx, |it, cx| it.unregister_owner("acme.agents", cx));
        assert_eq!(launch(&agents, &copy, cx).unwrap_err(), NoLaunch::Gone);
        agents.read_with(cx, |it, _| {
            assert_eq!(it.agents().count(), 0);
            let (key, name, why) = it.unusable().next().unwrap();
            assert_eq!((key, &*name), (&copy, "Work"));
            assert!(why.contains("one of the plugin acme.agents"), "{why}");
        });
        let mut changed = one();
        changed.args = vec!["serve".into()];
        agents.update(cx, |it, cx| it.register(changed, cx));
        wait_for_the_look(&agents, cx);
        assert_eq!(log(&copy, cx), (vec!["serve".into()], "2".into()));
        // With another program, what was written for the first is not given to it.
        agents.update(cx, |it, cx| {
            it.unregister_owner("acme.agents", cx);
            let mut changed = one();
            changed.program = "two".into();
            it.register(changed, cx);
        });
        wait_for_the_look(&agents, cx);
        let spec = launch(&agents, &copy, cx).unwrap();
        assert_eq!(spec.program, folder.join("two").to_str().unwrap());
        assert_eq!(spec.env.len(), 1);
        remove_machine(&folder);
    }

    #[gpui::test]
    fn a_custom_agent_is_what_the_user_wrote(cx: &mut TestAppContext) {
        let folder = machine("own-custom");
        let agents = agents(&folder, &["mine", "other"], Vec::new(), cx);
        // There was nothing to look for.
        assert_eq!(times_asked(&folder), 0);
        // Whatever runs one of them leaves a file.
        for program in ["mine", "other"] {
            write_program(
                &folder.join(program),
                "echo run > \"${0%/*}/run\"; echo 1.0.0",
            );
        }
        let was_run = || folder.join("run").exists();
        let new = OwnAgent {
            name: "New".into(),
            ..OwnAgent::default()
        };
        let mine = agents.update(cx, |it, cx| it.add_own(new.clone(), cx).unwrap());
        wait_for_the_look(&agents, cx);
        assert!(matches!(
            launch(&agents, &mine, cx),
            Err(NoLaunch::Options(_))
        ));
        for wrong in ["bin/mine", "./mine", "../mine", "mine --acp"] {
            let told = change(&agents, &mine, Part::Command, wrong, cx).unwrap_err();
            assert!(told.contains("or its name"), "{told}");
        }
        change(&agents, &mine, Part::Command, "mine", cx).unwrap();
        change(&agents, &mine, Part::Args, "--acp\na b", cx).unwrap();
        change(&agents, &mine, Part::Env, "LOG=1", cx).unwrap();
        let told = change(&agents, &mine, Part::Env, "API_KEY=hush", cx).unwrap_err();
        assert!(told.contains("keychain"), "{told}");
        // The arguments stay with another program: both are the user's.
        let other = folder.join("other").display().to_string();
        for (command, program) in [
            ("mine", folder.join("mine")),
            (&other, folder.join("other")),
        ] {
            change(&agents, &mine, Part::Command, command, cx).unwrap();
            let spec = launch(&agents, &mine, cx).unwrap();
            assert_eq!(spec.program, program.to_str().unwrap());
            assert_eq!(spec.args, ["--acp", "a b"]);
            assert_eq!(spec.env.last().unwrap(), &("LOG".into(), "1".into()));
        }

        // It is found, and never run: not when it changes, nor by looking again, nor another
        // made from it.
        let copy = agents.update(cx, |it, cx| it.duplicate(&mine, cx).unwrap());
        agents.update(cx, |it, cx| it.look_again(cx));
        wait_for_the_look(&agents, cx);
        for key in [&mine, &copy] {
            agents.read_with(cx, |it, _| {
                assert!(it.installed(key).unwrap().command.path().is_some());
            });
        }
        assert!(!was_run());
        agents.update(cx, |it, cx| it.remove_own(&copy, cx).unwrap());

        // Another copy of the IDE changed it, and then it is wrong.
        let file = own_files(&folder).remove(0);
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, text.replace("--acp", "--theirs")).unwrap();
        change(&agents, &mine, Part::Env, "LOG=2", cx).unwrap();
        let spec = launch(&agents, &mine, cx).unwrap();
        assert_eq!(spec.args, ["--theirs", "a b"]);
        fs::write(&file, "?").unwrap();
        assert!(change(&agents, &mine, Part::Env, "LOG=3", cx).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "?");
        // What the user lets it do is not known from then on.
        agents.read_with(cx, |it, _| assert!(it.options(&mine).is_none()));
        agents.update(cx, |it, cx| it.look_again(cx));
        wait_for_the_look(&agents, cx);
        assert_eq!(launch(&agents, &mine, cx).unwrap_err(), NoLaunch::Gone);
        let wrong = agents.read_with(cx, |it, _| {
            let (key, _, why) = it.unusable().next().unwrap();
            assert!(why.contains("is not right"), "{why}");
            key.clone()
        });
        agents.update(cx, |it, cx| it.remove_own(&wrong, cx).unwrap());
        assert_eq!(own_files(&folder), Vec::<PathBuf>::new());
        assert!(!was_run());
        remove_machine(&folder);
    }

    #[gpui::test]
    fn a_file_cannot_have_a_custom_program_run(cx: &mut TestAppContext) {
        let folder = machine("own-around");
        let agents = agents(&folder, &[], vec![agent("acme.agents", "one")], cx);
        let run = "echo run > \"${0%/*}/run\"; echo 1.0.0";
        write_program(&folder.join("mine"), run);
        let custom = OwnAgent {
            name: "Mine".into(),
            made_from: None,
            options: xm_project::AgentOptions {
                command: Some("mine".into()),
                ..Default::default()
            },
        };
        let mine = agents.update(cx, |it, cx| it.add_own(custom.clone(), cx).unwrap());
        let made_from = |plugin: &str, agent: &str| OwnAgent {
            name: "Around".into(),
            made_from: Some(MadeFrom {
                plugin: plugin.into(),
                agent: agent.into(),
            }),
            options: Default::default(),
        };
        let kept = KeptOwnAgents::new(&folder.join("sessions"));
        // Made from the custom one.
        let around = kept.add(&made_from(CUSTOM, &mine.id)).unwrap();
        let copy = kept.add(&made_from("acme.agents", "one")).unwrap();
        agents.update(cx, |it, cx| it.look_again(cx));
        wait_for_the_look(&agents, cx);
        assert_eq!(names(&agents, cx), ["one", "Mine", "Around"]);
        let unusable = |cx: &mut TestAppContext| {
            agents.read_with(cx, |it, _| {
                let all = it.unusable();
                all.map(|(key, _, why)| (key.id.to_string(), why))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(unusable(cx)[0].0, around);
        kept.remove(&around).unwrap();

        // Of another kind than when it was read: seen as it is changed.
        let of = |owner: &str, id: &str| key(owner, id);
        for (key, now) in [
            (mine.clone(), made_from("acme.agents", "one")),
            (of(MADE, &copy), custom.clone()),
        ] {
            kept.write(&key.id, &now).unwrap();
            let told = agents.update(cx, |it, cx| it.rename(&key, &key.owner, cx).unwrap_err());
            assert_eq!(told, OTHER_KIND);
            // It is as the user left it.
            assert_eq!(kept.read(&key.id), Ok(now));
            wait_for_the_look(&agents, cx);
            let told = unusable(cx);
            let told = told.iter().find(|(id, _)| **id == *key.id).unwrap();
            assert!(told.1.contains("look again"), "{}", told.1);
            assert_eq!(launch(&agents, &key, cx).unwrap_err(), NoLaunch::Gone);
        }
        agents.update(cx, |it, cx| it.look_again(cx));
        wait_for_the_look(&agents, cx);
        assert_eq!(unusable(cx), []);
        assert!(!folder.join("run").exists());
        remove_machine(&folder);
    }

    #[gpui::test]
    fn what_changes_while_they_are_read_or_looked_for_is_not_lost(cx: &mut TestAppContext) {
        let folder = machine("own-meanwhile");
        let one = agent("acme.agents", "one");
        let agents = agents(&folder, &["one"], vec![one.clone()], cx);
        let new = OwnAgent {
            name: "New".into(),
            ..OwnAgent::default()
        };
        // After any number of steps of the reading, also when they were read and are not here.
        let mut made = 0;
        for steps in 0.. {
            agents.update(cx, |it, cx| it.read_own(cx));
            for _ in 0..steps {
                cx.executor().tick();
            }
            let is_read = !agents.read_with(cx, |it, _| it.own.is_being_read());
            agents.update(cx, |it, cx| it.add_own(new.clone(), cx).unwrap());
            made += 1;
            wait_for_the_look(&agents, cx);
            assert_eq!(names(&agents, cx).len(), 1 + made, "after {steps} steps");
            if is_read {
                break;
            }
        }
        assert!(made > 2, "{made}");

        // What a look finds of an agent that changed meanwhile is not taken: it is done again.
        let copy = agents.update(cx, |it, cx| it.duplicate(&one.key, cx).unwrap());
        wait_for_the_look(&agents, cx);
        fs::write(folder.join("wait"), "").unwrap();
        let state = |cx: &mut TestAppContext| {
            agents.read_with(cx, |it, _| {
                let entry = it.entry(&copy).unwrap();
                (entry.number, entry.to_look)
            })
        };
        agents.update(cx, |it, cx| it.look_again(cx));
        let before = state(cx);
        assert!(!before.1);
        agents.update(cx, |it, cx| it.rename(&copy, "Work", cx).unwrap());
        let after = state(cx);
        assert!(after.0 != before.0 && after.1, "{before:?} {after:?}");
        fs::remove_file(folder.join("wait")).unwrap();
        wait_for_the_look(&agents, cx);
        assert!(!state(cx).1);

        // It has the icon of what it was made from.
        let image = std::sync::Arc::new(gpui::RenderImage::new(Vec::<image::Frame>::new()));
        let icon = crate::OwnerIcon {
            light: image.clone(),
            dark: image.clone(),
        };
        agents.update(cx, |it, cx| {
            assert!(it.icon(&copy).is_none());
            it.set_icon(one.key.clone(), icon, cx);
            let its = it.icon(&copy).unwrap();
            assert!(std::sync::Arc::ptr_eq(&its.light, &image));
        });
        remove_machine(&folder);
    }

    #[gpui::test]
    fn no_agent_of_the_user_is_called_as_another(cx: &mut TestAppContext) {
        let folder = machine("own-names");
        let agents = agents(&folder, &[], vec![agent("acme.agents", "one")], cx);
        let new = |name: &str| OwnAgent {
            name: name.into(),
            ..OwnAgent::default()
        };
        let made = agents.update(cx, |it, cx| {
            let made = it.add_own(new("One"), cx).unwrap();
            it.add_own(new("one"), cx).unwrap();
            for (name, why) in [
                (" ", "give it a name"),
                ("ONE", "is called that"),
                ("one 3", "is called that"),
                ("on\u{200b}e", "not seen"),
                (&"o".repeat(NAME_LENGTH + 1), "too long"),
            ] {
                let told = it.rename(&made, name, cx).unwrap_err();
                assert!(told.contains(why), "{told}");
            }
            let long = "仕".repeat(NAME_LENGTH);
            it.rename(&made, &long, cx).unwrap();
            assert_eq!(it.agent(&made).unwrap().name, long);
            // An emoji of several characters is one that is seen.
            for (name, kept) in [
                ("Work \u{2764}\u{fe0f}", "Work \u{2764}\u{fe0f}"),
                (" a \t b ", "a b"),
                (
                    "\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb} \u{2764}\u{fe0f}\u{200d}\u{1f525}",
                    "\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb} \u{2764}\u{fe0f}\u{200d}\u{1f525}",
                ),
            ] {
                it.rename(&made, name, cx).unwrap();
                assert_eq!(it.agent(&made).unwrap().name, kept);
            }
            for name in [
                "a\u{fe0f}",
                "\u{2764}\u{200d}",
                "a\u{200d}\u{2764}",
                "\u{2800}",
            ] {
                assert!(it.rename(&made, name, cx).unwrap_err().contains("not seen"));
            }
            it.rename(&made, "two", cx).unwrap();
            made
        });
        assert_eq!(names(&agents, cx), ["one", "two", "one 3"]);
        // A plugin brings one of that name later.
        let two = agent("other.agents", "two");
        agents.update(cx, |it, cx| it.register(two, cx));
        agents.read_with(cx, |it, _| {
            assert_eq!(it.agent(&made).unwrap().name, "two 2");
            assert_eq!(it.agent(&key("other.agents", "two")).unwrap().name, "two");
        });
        wait_for_the_look(&agents, cx);
        remove_machine(&folder);
    }
}
