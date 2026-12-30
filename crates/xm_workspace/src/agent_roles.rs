//! The roles of a coding agent, as they are on the disk (decision-128): for whoever shows them or
//! starts an agent with one.
//!
//! [`AgentRoles`] looks in the folder of the user and in those of the project of a window, away
//! from the thread that draws, and again every few seconds for as long as it is held. Nothing is
//! looked at before somebody asks for it, nor after they let it go. It looks, and is not told by
//! the system, because a role may be a link to a file anywhere, which the system does not tell of,
//! and a link in a project could have any folder watched.
//!
//! Nothing is run for it and nothing is written, so the user is not asked about the folder: one
//! that is not trusted has its roles listed too (decision-123). Which are of the project is said
//! of each ([`xm_agents::RoleFolder::root`]). Only what the user asks for is written
//! ([`AgentRoles::write`]).
//!
//! The list is to be shown. It is some seconds old, and a file may be written so that it looks as
//! it was: who starts an agent with a role reads its file anew just before (`RoleFile::read`).
//!
//! What else an agent has in files is looked for in the same way: [`AgentFiles`] is for any of it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::channel::oneshot;
use gpui::{App, AppContext, Context, Entity, EntityId, Subscription, Task, WeakEntity};
use xm_agents::{RoleList, RoleRules, RoleWriteError, SetVariables, UserVariables};
use xm_project::{AgentOptions, KeptAgentOptions};

use crate::agents::{Standing, kept_options};
use crate::{AgentKey, AgentSurroundings, Agents, DeclaredAgent, Workspace};

/// How long after a look the next one is.
const LOOK_INTERVAL: Duration = Duration::from_secs(2);

/// Why the roles of an agent, or other files it has, are not listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoRoles {
    /// The agent is not there any more.
    Gone,
    /// Its plugin says nothing of them.
    HasNone,
    /// The folder of the window is on another machine, where no agent works yet. Those of the
    /// user on this one are not for it. Why, for the user.
    Elsewhere(String),
}

/// The roles of an agent for the folders of a window.
pub type AgentRoles = AgentFiles<RoleList>;

/// A kind of files that an agent has, as they were found in a look.
pub trait AgentLook: PartialEq + Send + Sync + Sized + 'static {
    /// Whether the plugin of the agent says where they are.
    fn is_declared(agent: &DeclaredAgent) -> bool;

    /// Looks for them. It waits for the disk. `before` is what the last look found.
    fn look(asked: &Asked, before: Option<&Self>) -> Option<Self>;
}

/// The files of a kind that an agent has, for the folders of a window. Whoever shows them observes
/// it, and holds it only meanwhile.
pub struct AgentFiles<L> {
    key: AgentKey,
    workspace: WeakEntity<Workspace>,
    found: Option<Result<Arc<L>, NoRoles>>,
    /// Whether the window's folder was on another machine when it last said something.
    is_elsewhere: bool,
    /// Whether the disk is being waited for, and whether another look is wanted after it: what it
    /// finds is of before, and is not taken then. A disk may never answer, so looks do not pile up.
    is_waiting: bool,
    is_wanted_again: bool,
    /// The tab that shows them, if they are looked for only while it is in front, and whether that
    /// stopped as it is not: it says when it is drawn again.
    tab: Option<EntityId>,
    is_asleep: bool,
    _workspace: Subscription,
    _looking: Task<()>,
}

/// What a look is made with, taken from the thread that draws.
pub struct Asked {
    pub(crate) agent: DeclaredAgent,
    /// What the user changed of it, if that was read, and where it is read.
    options: Option<Result<AgentOptions, String>>,
    kept: Result<KeptAgentOptions, String>,
    surroundings: Option<AgentSurroundings>,
    pub(crate) roots: Vec<PathBuf>,
}

impl Asked {
    pub(crate) fn home(&self) -> Option<&Path> {
        self.surroundings.as_ref().map(|it| &*it.home)
    }

    /// What `variables` are set to in the environment of the agent. If what the user changed of the
    /// agent cannot be read, why: it is not started then, and where a variable moves its files is not
    /// known.
    pub(crate) fn set(&self, variables: &UserVariables) -> SetVariables {
        let key = &self.agent.key;
        let mut options = self.options.clone().unwrap_or_else(|| match &self.kept {
            Ok(kept) => kept.read(&key.owner, &key.id),
            Err(_) => Ok(AgentOptions::default()),
        })?;
        let env = self.agent.env_with(&mut options);
        let set = variables.names().filter_map(|name| {
            let its = env.get(name).map(OsString::from);
            let its = its.or_else(|| (self.surroundings.as_ref()?.variable)(name));
            Some((name.to_owned(), its?))
        });
        Ok(set.collect())
    }
}

impl AgentLook for RoleList {
    fn is_declared(agent: &DeclaredAgent) -> bool {
        agent.roles.is_some()
    }

    fn look(asked: &Asked, before: Option<&Self>) -> Option<Self> {
        let rules = asked.agent.roles.as_ref()?;
        let user = rules.user_folder(asked.home(), &asked.set(&rules.user_variables));
        Some(Self::look(rules, user, &asked.roots, before))
    }
}

impl DeclaredAgent {
    /// The variables as the user gave them to the agent, or its plugin does, when it is started to
    /// speak the protocol ([`Agents::launch`]). One that is not there it has as the IDE. What only the
    /// files of the user's shell say is in neither.
    fn env_with<'a>(&'a self, options: &'a mut AgentOptions) -> &'a BTreeMap<String, String> {
        self.take_out_others(options);
        options.env.as_ref().unwrap_or(self.declared_env())
    }
}

impl<L: AgentLook> AgentFiles<L> {
    fn new(
        key: AgentKey,
        workspace: &Entity<Workspace>,
        is_elsewhere: bool,
        tab: Option<EntityId>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            key,
            tab,
            workspace: workspace.downgrade(),
            found: None,
            is_elsewhere,
            is_waiting: false,
            is_wanted_again: false,
            is_asleep: false,
            _workspace: cx.observe(workspace, |this, workspace, cx| {
                let is_elsewhere = workspace.read(cx).machine().is_some();
                if is_elsewhere != this.is_elsewhere {
                    this.is_elsewhere = is_elsewhere;
                    // What was found is of the other machine: not for a moment more.
                    this.found = this.asked(cx).err().map(Err);
                    this.look_now(cx);
                    cx.notify();
                }
            }),
            _looking: Self::look_on(cx),
        }
    }

    /// What was found in the last look. `None` until the first one ends.
    pub fn found(&self) -> Option<&Result<Arc<L>, NoRoles>> {
        self.found.as_ref()
    }

    /// Looks now, as after one was written.
    pub fn look_now(&mut self, cx: &mut Context<Self>) {
        self.is_asleep = false;
        match self.is_waiting {
            true => self.is_wanted_again = true,
            false => self._looking = Self::look_on(cx),
        }
    }

    /// Its tab is drawn, so it is in front: looks at once if that had stopped, as what was found is
    /// of when it was last there.
    pub(crate) fn is_seen(&mut self, cx: &mut Context<Self>) {
        if self.is_asleep {
            self.look_now(cx);
        }
    }
}

impl<L: AgentLook> AgentFiles<L> {
    /// Has `then` make something of the files that the agent has for one `folder`, all looked for
    /// anew, away from the thread that draws. `None` if it has none that are listed.
    pub(crate) fn look_once<T: Send + 'static>(
        key: &AgentKey,
        workspace: &WeakEntity<Workspace>,
        folder: PathBuf,
        then: impl FnOnce(&L, &DeclaredAgent) -> Option<T> + Send + 'static,
        cx: &mut App,
    ) -> Task<Option<T>> {
        let Ok(mut asked) = Self::asked_of(key, workspace, cx) else {
            return Task::ready(None);
        };
        asked.roots = vec![folder];
        cx.background_spawn(async move { then(&L::look(&asked, None)?, &asked.agent) })
    }
}

/// Another agent than that of a role, which may read its file too.
pub(crate) struct OtherAgent {
    name: String,
    is_here: bool,
    asked: Asked,
}

/// Those of which `is_its` is so, by the tables of their plugins, each with whether it is on this
/// machine. It waits for the disk.
pub(crate) fn readers(
    others: &[OtherAgent],
    is_its: impl Fn(&RoleList) -> bool,
) -> Vec<(String, bool)> {
    let all = others.iter().filter(|it| {
        let list = <RoleList as AgentLook>::look(&it.asked, None);
        list.is_some_and(|it| is_its(&it))
    });
    all.map(|it| (it.name.clone(), it.is_here)).collect()
}

impl AgentRoles {
    /// All other agents with roles, those that can be started first.
    pub(crate) fn others(
        key: &AgentKey,
        workspace: &WeakEntity<Workspace>,
        cx: &mut App,
    ) -> Vec<OtherAgent> {
        let agents = Agents::global(cx).read(cx).listed();
        let others = agents.iter().filter(|(_, it)| it.key != *key);
        let others = others.map(|(standing, it)| {
            let is_here = matches!(standing, Standing::Ready | Standing::Incomplete);
            (it.key.clone(), it.name.to_string(), is_here)
        });
        let others: Vec<_> = others.collect();
        let others = others.into_iter().filter_map(|(key, name, is_here)| {
            let asked = Self::asked_of(&key, workspace, cx).ok()?;
            Some(OtherAgent {
                name,
                is_here,
                asked,
            })
        });
        others.collect()
    }

    /// Has `write` make, change or remove a role on the disk ([`RoleRules::create`] and those
    /// beside it), away from the thread that draws, and looks again. Never for a window whose
    /// folder is on another machine, also when the role was listed before it went there. Once asked
    /// for it is done, also if nobody waits for the answer any more.
    pub fn write<T: Send + 'static>(
        &mut self,
        write: impl FnOnce(&RoleRules) -> Result<T, RoleWriteError> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, RoleWriteError>> {
        let rules = match self.asked(cx).map(|asked| asked.agent.roles) {
            Ok(Some(rules)) => rules,
            Err(NoRoles::Elsewhere(why)) => {
                return Task::ready(Err(RoleWriteError::Elsewhere(why)));
            }
            Ok(None) | Err(NoRoles::Gone | NoRoles::HasNone) => {
                let why = "the agent has no roles any more".into();
                return Task::ready(Err(RoleWriteError::Failed(why)));
            }
        };
        let (tell, told) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let done = cx.background_spawn(async move { write(&rules) }).await;
            let _ = this.update(cx, |this, cx| this.look_now(cx));
            let _ = tell.send(done);
        })
        .detach();
        cx.background_spawn(async move {
            let gone = |_| Err(RoleWriteError::Failed("xmide is closing".into()));
            told.await.unwrap_or_else(gone)
        })
    }
}

impl<L: AgentLook> AgentFiles<L> {
    /// Looks, now and every few seconds. What a look needs is asked for each time: the project,
    /// the plugin or the variables of the agent may be others.
    fn look_on(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some((asked, before))) = this.update(cx, |this, cx| {
                    this.is_asleep = this.is_out_of_view(cx);
                    if this.is_asleep {
                        return None;
                    }
                    let before = this.found.clone().and_then(Result::ok);
                    this.is_waiting = true;
                    Some((this.asked(cx), before))
                }) else {
                    return;
                };
                let found = match asked {
                    Err(why) => Some(Err(why)),
                    Ok(asked) => {
                        let look = cx.background_spawn(async move {
                            let list = L::look(&asked, before.as_deref())?;
                            // Compared here: it has all the texts.
                            let is_same = before.is_some_and(|it| *it == list);
                            (!is_same).then(|| Arc::new(list))
                        });
                        look.await.map(Ok)
                    }
                };
                let told = this.update(cx, |this, cx| {
                    this.is_waiting = false;
                    let is_old = std::mem::take(&mut this.is_wanted_again);
                    if !is_old && found.is_some() && this.found != found {
                        this.found = found;
                        cx.notify();
                    }
                    is_old
                });
                match told {
                    Err(_) => return,
                    Ok(true) => continue,
                    Ok(false) => {}
                }
                cx.background_executor().timer(LOOK_INTERVAL).await;
            }
        })
    }

    /// Whether nobody sees them: another tab is in front of the one that shows them.
    fn is_out_of_view(&self, cx: &App) -> bool {
        self.tab.is_some_and(|tab| {
            let workspace = self.workspace.upgrade();
            let pane = workspace.and_then(|it| it.read(cx).pane_of(tab, cx));
            pane.is_some_and(|it| it.read(cx).active_id() != Some(tab))
        })
    }

    fn asked(&self, cx: &mut App) -> Result<Asked, NoRoles> {
        Self::asked_of(&self.key, &self.workspace, cx)
    }

    fn asked_of(
        key: &AgentKey,
        workspace: &WeakEntity<Workspace>,
        cx: &mut App,
    ) -> Result<Asked, NoRoles> {
        let workspace = workspace.upgrade().ok_or(NoRoles::Gone)?;
        let agents = Agents::global(cx);
        let (workspace, agents) = (workspace.read(cx), agents.read(cx));
        let agent = agents.agent(key).ok_or(NoRoles::Gone)?;
        if !L::is_declared(agent) {
            return Err(NoRoles::HasNone);
        }
        if let Some(why) = workspace.not_here("Working with agents") {
            return Err(NoRoles::Elsewhere(why));
        }
        let project = workspace.project();
        let roots = project.iter().flat_map(|project| {
            let folders = project.folders().iter();
            folders.map(|it| project.entry(*it).path().to_path_buf())
        });
        Ok(Asked {
            agent: agent.clone(),
            options: agents.options(key).cloned(),
            kept: kept_options(cx),
            surroundings: agents.surroundings().cloned(),
            roots: roots.collect(),
        })
    }
}

impl Workspace {
    /// The roles of an agent, of the user and of the folders of this window. They are looked at
    /// for as long as this is held.
    pub fn agent_roles(&self, key: &AgentKey, cx: &mut Context<Self>) -> Entity<AgentRoles> {
        self.agent_files(key, None, cx)
    }

    /// The files of a kind that an agent has. If `tab` is given, they are looked for only while
    /// that is in front in its pane, and at once when it comes back there ([`AgentFiles::is_seen`]).
    pub(crate) fn agent_files<L: AgentLook>(
        &self,
        key: &AgentKey,
        tab: Option<EntityId>,
        cx: &mut Context<Self>,
    ) -> Entity<AgentFiles<L>> {
        let (key, workspace) = (key.clone(), cx.entity());
        let is_elsewhere = self.machine().is_some();
        cx.new(|cx| AgentFiles::new(key, &workspace, is_elsewhere, tab, cx))
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use std::fs;

    use gpui::{TestAppContext, VisualTestContext};
    use xm_agents::{FolderState, RoleFormat, RoleId, RoleRemoval, RoleUse};

    use super::*;
    use crate::SessionStore;
    use crate::agents::tests::{agent, key};
    use crate::tests::{TestFolder, open_workspace};

    /// One no program has, as nothing here may be moved by what the tests are run with.
    const MOVED: &str = "XM_TEST_HOME_OF_ONE";

    pub(crate) fn with_roles(id: &str) -> DeclaredAgent {
        let mut agent = agent("acme", id);
        agent.roles = Some(RoleRules {
            format: RoleFormat::Markdown,
            user: Some(".one/agents".into()),
            user_variables: UserVariables::beside(".one/agents", MOVED),
            project: vec![".one/agents".into()],
            has_subfolders: true,
            id: RoleId::Name,
            name_key: Some("name".into()),
            instructions_key: None,
            keys: xm_agents::RoleKeys::default(),
            new: Vec::new(),
            path_separator: "/".into(),
            endings: vec![".md".into()],
            is_user_first: false,
            session_option: None,
        });
        agent
    }

    fn write(path: &Path, name: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("---\nname: {name}\n---\n")).unwrap();
    }

    /// A folder with a home in it, which is the one the agents are told of.
    pub(crate) fn at_home(name: &str, cx: &mut TestAppContext) -> TestFolder {
        let folder = TestFolder::new(name, &["home/x", "site/x", "lib/x"]);
        cx.update(|cx| {
            let agents = Agents::global(cx);
            let surroundings = AgentSurroundings {
                home: folder.0.join("home"),
                variable: |_| None,
            };
            agents.update(cx, |it, _| it.set_surroundings(surroundings));
            cx.set_global(SessionStore(folder.0.join("sessions")));
        });
        folder
    }

    pub(crate) fn next_look(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(LOOK_INTERVAL);
        cx.run_until_parked();
    }

    fn list(roles: &Entity<AgentRoles>, cx: &mut VisualTestContext) -> Arc<RoleList> {
        cx.run_until_parked();
        roles.read_with(cx, |it, _| it.found().unwrap().clone().unwrap())
    }

    /// The names of the roles in each folder.
    fn names(roles: &Entity<AgentRoles>, cx: &mut VisualTestContext) -> Vec<Vec<String>> {
        let list = list(roles, cx);
        let folders = list.folders.iter();
        let names = folders.map(|it| it.roles.iter().filter_map(|it| it.id.clone()).collect());
        names.collect()
    }

    #[gpui::test]
    fn the_roles_of_the_user_and_of_each_root_are_followed(cx: &mut TestAppContext) {
        let folder = at_home("agent-roles", cx);
        let [home, site, lib] = ["home", "site", "lib"].map(|it| folder.0.join(it));
        // The folders of a project are where they really are.
        let [site, lib] = [site, lib].map(|it| it.canonicalize().unwrap());
        write(&home.join(".one/agents/a.md"), "a");
        write(&site.join(".one/agents/a.md"), "a");
        write(&lib.join(".one/agents/b.md"), "b");
        let (workspace, cx) = open_workspace(cx);
        let one = key("acme", "one");
        let roles = workspace.update(cx, |it, cx| it.agent_roles(&one, cx));
        cx.run_until_parked();
        let found = |cx: &mut VisualTestContext| roles.read_with(cx, |it, _| it.found().cloned());
        assert_eq!(found(cx), Some(Err(NoRoles::Gone)));
        let agents = cx.update(|_, cx| Agents::global(cx));
        agents.update(cx, |it, cx| {
            it.register(with_roles("one"), cx);
            it.register(agent("acme", "none"), cx);
        });
        next_look(cx);
        // Without a project they are the user's.
        assert_eq!(names(&roles, cx), [["a"]]);
        let none = workspace.update(cx, |it, cx| it.agent_roles(&key("acme", "none"), cx));
        cx.run_until_parked();
        none.read_with(cx, |it, _| {
            assert_eq!(it.found(), Some(&Err(NoRoles::HasNone)))
        });

        workspace.update_in(cx, |it, window, cx| {
            it.open_folder(&site, window, cx).unwrap();
            it.add_folder(lib.clone(), window, cx).unwrap();
        });
        next_look(cx);
        assert_eq!(names(&roles, cx), [["a"], ["a"], ["b"]]);
        let its = list(&roles, cx);
        let roots: Vec<_> = its.folders.iter().map(|it| it.root.clone()).collect();
        assert_eq!(roots, [None, Some(site.clone()), Some(lib.clone())]);
        let uses = |root| its.of_root(Some(root)).into_iter().map(|it| it.2.unwrap());
        let hidden = RoleUse::Hidden(site.join(".one/agents/a.md"));
        assert_eq!(uses(&site).collect::<Vec<_>>(), [RoleUse::Used, hidden]);
        assert_eq!(
            uses(&lib).collect::<Vec<_>>(),
            [RoleUse::Used, RoleUse::Used]
        );
        // Nobody was asked about the folder, and nothing was looked for or run.
        workspace.read_with(cx, |it, _| assert!(it.ssh_question_shown().is_none()));
        agents.read_with(cx, |it, _| assert!(it.path().is_none() && !it.is_looking()));

        // It is told only when something changed.
        let told = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = told.clone();
        let watch = cx.update(|_, cx| cx.observe(&roles, move |_, _| count.set(count.get() + 1)));
        next_look(cx);
        next_look(cx);
        assert_eq!(told.get(), 0);
        write(&lib.join(".one/agents/b.md"), "changed");
        fs::remove_file(site.join(".one/agents/a.md")).unwrap();
        next_look(cx);
        assert_eq!(names(&roles, cx), [vec!["a"], vec![], vec!["changed"]]);
        assert_eq!(told.get(), 1);
        // Now, for who has just written one.
        write(&site.join(".one/agents/new.md"), "new");
        roles.update(cx, |it, cx| it.look_now(cx));
        assert_eq!(names(&roles, cx), [["a"], ["new"], ["changed"]]);

        // It ends with who holds it.
        drop(watch);
        let gone = roles.downgrade();
        drop(roles);
        next_look(cx);
        assert!(gone.upgrade().is_none());
    }

    #[gpui::test]
    fn the_variables_the_user_gives_an_agent_move_its_folder(cx: &mut TestAppContext) {
        let folder = at_home("agent-roles-moved", cx);
        write(&folder.0.join("home/.one/agents/a.md"), "usual");
        write(&folder.0.join("mine/agents/a.md"), "mine");
        write(&folder.0.join("plugin/agents/a.md"), "plugin");
        let (workspace, cx) = open_workspace(cx);
        let one = key("acme", "one");
        let agents = cx.update(|_, cx| Agents::global(cx));
        let moved = |to: &str| (MOVED.to_owned(), to.to_owned());
        let its = folder.0.join("plugin").display().to_string();
        agents.update(cx, |it, cx| {
            let mut agent = with_roles("one");
            agent.env = [moved(&its)].into();
            it.register(agent, cx);
        });
        let roles = workspace.update(cx, |it, cx| it.agent_roles(&one, cx));
        assert_eq!(names(&roles, cx), [["plugin"]]);

        let give = |env: Vec<(String, String)>, for_program: &str, cx: &mut VisualTestContext| {
            let options = AgentOptions {
                env: Some(env.into_iter().collect()),
                given_to: Some(for_program.into()),
                ..AgentOptions::default()
            };
            let sessions = folder.0.join("sessions");
            // As the file has it: nobody looked for the agent.
            KeptAgentOptions::new(&sessions)
                .write("acme", "one", &options)
                .unwrap();
            next_look(cx);
        };
        let mine = folder.0.join("mine").display().to_string();
        give(vec![moved(&mine)], "one", cx);
        assert_eq!(names(&roles, cx), [["mine"]]);
        // What was given for another program is not used, as when it is started.
        give(vec![moved(&mine)], "another", cx);
        assert_eq!(names(&roles, cx), [["plugin"]]);
        // All of the plugin's are taken away.
        give(vec![], "one", cx);
        assert_eq!(names(&roles, cx), [["usual"]]);
        give(vec![moved("mine")], "one", cx);
        let state = list(&roles, cx).folders[0].state.clone();
        assert_eq!(
            state,
            FolderState::Wrong(format!("{MOVED} does not have a whole path"))
        );

        // It cannot be read, so it is not known where it is. The usual folder is not taken for it.
        let file = fs::read_dir(folder.0.join("sessions/agents"))
            .unwrap()
            .next();
        fs::write(file.unwrap().unwrap().path(), "?").unwrap();
        next_look(cx);
        let its = list(&roles, cx);
        assert!(
            matches!(&its.folders[0].state, FolderState::Wrong(why) if why.contains("is not right"))
        );
        assert!(its.folders[0].roles.is_empty());
    }

    #[gpui::test]
    fn nothing_of_this_machine_is_listed_for_a_folder_on_another(cx: &mut TestAppContext) {
        let folder = at_home("agent-roles-there", cx);
        write(&folder.0.join("home/.one/agents/a.md"), "a");
        let mine = folder.0.join("site/.one/agents/a.md");
        write(&mine, "a");
        let (workspace, cx) = open_workspace(cx);
        let agents = cx.update(|_, cx| Agents::global(cx));
        agents.update(cx, |it, cx| it.register(with_roles("one"), cx));
        workspace.update_in(cx, |it, window, cx| {
            it.open_folder(folder.0.join("site"), window, cx).unwrap();
        });
        let one = key("acme", "one");
        let before = workspace.update(cx, |it, cx| it.agent_roles(&one, cx));
        assert_eq!(names(&before, cx), [["a"], ["a"]]);
        let listed = list(&before, cx).folders[1].clone();
        // One that waits for the disk of this machine when the window goes to the other.
        let waiting = workspace.update(cx, |it, cx| it.agent_roles(&one, cx));
        waiting.update(cx, |it, _| it.is_waiting = true);
        workspace.update(cx, |it, cx| {
            it.machine = Some("there".into());
            cx.notify();
        });
        // At once: no time went by.
        let after = workspace.update(cx, |it, cx| it.agent_roles(&one, cx));
        cx.run_until_parked();
        for roles in [&before, &waiting, &after] {
            roles.read_with(cx, |it, _| match it.found() {
                Some(Err(NoRoles::Elsewhere(why))) => assert!(why.contains("there"), "{why}"),
                other => panic!("{other:?}"),
            });
        }
        // Nor is anything written here, though the role was listed before.
        let done = before.update(cx, |it, cx| {
            it.write(
                move |_| listed.roles[0].remove(&listed, RoleRemoval::ForGood, |_| Ok(())),
                cx,
            )
        });
        let done = cx.executor().block_test(done);
        assert!(
            matches!(done, Err(RoleWriteError::Elsewhere(_))),
            "{done:?}"
        );
        assert!(mine.exists());
    }

    #[gpui::test]
    fn a_role_is_written_and_then_listed(cx: &mut TestAppContext) {
        let folder = at_home("agent-roles-write", cx);
        let (workspace, cx) = open_workspace(cx);
        let agents = cx.update(|_, cx| Agents::global(cx));
        agents.update(cx, |it, cx| it.register(with_roles("one"), cx));
        let one = key("acme", "one");
        let roles = workspace.update(cx, |it, cx| it.agent_roles(&one, cx));
        let home = list(&roles, cx).folders[0].clone();
        let done = roles.update(cx, |it, cx| {
            let make = move |rules: &RoleRules| {
                let new = rules.new_role("qa", &[], "Do it.\n")?;
                rules.create(&home, "qa", &new)
            };
            it.write(make, cx)
        });
        cx.run_until_parked();
        // At once: no time went by.
        assert_eq!(names(&roles, cx), [["qa"]]);
        let path = cx.executor().block_test(done).unwrap();
        assert_eq!(path, folder.0.join("home/.one/agents/qa.md"));

        // Whoever asked for it can be gone before it begins, with the list too.
        let gone = path.clone();
        let remove = move |_: &RoleRules| Ok(fs::remove_file(gone)?);
        drop(roles.update(cx, |it, cx| it.write(remove, cx)));
        drop(roles);
        cx.run_until_parked();
        assert!(!path.exists());
    }

    #[gpui::test]
    fn one_look_at_a_time_and_an_old_one_is_not_taken(cx: &mut TestAppContext) {
        let folder = at_home("agent-roles-wait", cx);
        let file = folder.0.join("home/.one/agents/a.md");
        write(&file, "a");
        let (workspace, cx) = open_workspace(cx);
        let agents = cx.update(|_, cx| Agents::global(cx));
        agents.update(cx, |it, cx| it.register(with_roles("one"), cx));
        let one = key("acme", "one");
        let roles = workspace.update(cx, |it, cx| it.agent_roles(&one, cx));
        cx.run_until_parked();
        // As if the disk did not answer.
        roles.update(cx, |it, cx| {
            it.is_waiting = true;
            it._looking = Task::ready(());
            it.look_now(cx);
            it.look_now(cx);
        });
        write(&file, "b");
        next_look(cx);
        assert_eq!(names(&roles, cx), [["a"]]);
        // It answers: that was of before, and there is one more.
        roles.update(cx, |it, cx| it._looking = AgentRoles::look_on(cx));
        assert_eq!(names(&roles, cx), [["b"]]);
        roles.read_with(cx, |it, _| assert!(!it.is_waiting && !it.is_wanted_again));
    }

    #[gpui::test]
    fn nothing_of_the_user_is_read_before_it_is_said_where_it_is(cx: &mut TestAppContext) {
        let (workspace, cx) = open_workspace(cx);
        let agents = cx.update(|_, cx| Agents::global(cx));
        assert!(agents.read_with(cx, |it, _| it.surroundings().is_none()));
        // PATH is there for every program, and says of no folder with roles.
        let mut agent = with_roles("one");
        agent.roles.as_mut().unwrap().user_variables = UserVariables::beside(".one/agents", "PATH");
        agents.update(cx, |it, cx| it.register(agent, cx));
        let one = key("acme", "one");
        let roles = workspace.update(cx, |it, cx| it.agent_roles(&one, cx));
        let user = list(&roles, cx).folders[0].clone();
        assert_eq!(user.path, Path::new(".one/agents"));
        let why = "the folder of the user is not known";
        assert_eq!(user.state, FolderState::Wrong(why.into()));

        // The variable is the one that is given with the home, not that of the tests.
        agents.update(cx, |it, _| {
            it.set_surroundings(AgentSurroundings {
                home: "/no/home".into(),
                variable: |name| (name == "PATH").then(|| "/no/moved".into()),
            });
        });
        next_look(cx);
        let user = list(&roles, cx).folders[0].clone();
        assert_eq!(user.path, Path::new("/no/moved/agents"));
    }
}
