//! The own interface of a coding agent, in a terminal: some things are outside the protocol, and
//! some commands of an agent work only there (decision-132).
//!
//! It is a terminal of the Terminal panel ([`TerminalPanel::open_agent`]) with the name and the
//! icon of the agent. What is started is said by [`Agents::own_interface`]; no shell reads it. An
//! agent does in a terminal what it does in a chat, so the user is asked about the folder first,
//! by the same question (decision-123), each time one is started. None is started unless the user
//! asks for it: a window that is opened again has no terminals of before.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, Context, Div, Entity, SharedString, Stateful, Task, WeakEntity, Window, div, prelude::*,
    px,
};
use xm_icons::Icon;
use xm_process::find_program;

use crate::agent_chat::InTerminal;
use crate::agent_install::Purpose;
use crate::agent_launch::{NoLaunch, OwnInterface};
use crate::agents::shown_name;
use crate::agents_tab::{AgentsTab, button, column, section, small};
use crate::icon_button::row_button;
use crate::question_popup::ask_user_in;
use crate::shown_folder::{folder_name, seen};
use crate::{
    AgentKey, AgentTrust, Agents, Answer, Choice, DeclaredAgent, Notification, NotificationLevel,
    OwnerIcon, Question, TerminalPanel, Workspace, notify,
};

/// An agent in a terminal: what is run, in a folder that is trusted.
#[derive(Clone)]
pub(crate) struct AgentProgram {
    pub key: AgentKey,
    pub name: SharedString,
    pub icon: Option<OwnerIcon>,
    /// Its whole path.
    pub program: String,
    pub args: Vec<String>,
    /// Added to the environment of xmide.
    pub env: Vec<(String, String)>,
    pub folder: PathBuf,
    pub purpose: Purpose,
}

impl AgentProgram {
    /// What the user is told when its folder is not trusted any more: what was `done`.
    pub fn not_trusted(&self, done: &str) -> String {
        let folder = folder_name(&self.folder);
        let name = &self.name;
        format!("Agents may not work in {folder} any more, so {name} was {done}.")
    }
}

impl OwnInterface {
    /// The command, as the user reads it.
    pub(crate) fn shown(&self) -> String {
        let program = self.program.display().to_string();
        shown_command(std::iter::once(&program).chain(&self.args))
    }
}

/// A command with its arguments, as the user reads it: it is seen where each starts and ends.
pub(crate) fn shown_command<'a>(parts: impl Iterator<Item = &'a String>) -> String {
    let shown = parts.map(|part| {
        let part = seen(part);
        match part.is_empty() || part.contains([' ', '"', '\u{2423}']) {
            true => format!("{part:?}"),
            false => part,
        }
    });
    shown.collect::<Vec<_>>().join(" ")
}

/// Looks for the agents. The task ends when it is known of each, or only of the one with `key`,
/// whether it can be opened: before their versions are.
fn look(key: Option<AgentKey>, cx: &mut App) -> Task<()> {
    let agents = Agents::global(cx);
    let (tell, told) = async_channel::bounded(1);
    let is_known = move |agents: &Agents| {
        // There may be none yet, and more to come.
        let is_all = agents.is_all_known() && !agents.are_plugins_loading();
        if agents.is_looking() && key.is_none() && !is_all {
            return false;
        }
        let its = agents.agents().map(|it| &it.key);
        !agents.is_looking()
            || its
                .filter(|it| key.as_ref().is_none_or(|key| key == *it))
                .all(|it| agents.own_interface(it) != Err(NoLaunch::NotLooked))
    };
    let learnt = cx.observe(&agents, move |agents, cx| {
        if is_known(agents.read(cx)) {
            let _ = tell.try_send(());
        }
    });
    agents.update(cx, |it, cx| {
        it.look(cx);
        cx.notify();
    });
    cx.spawn(async move |_| {
        let _ = told.recv().await;
        drop(learnt);
    })
}

pub(crate) fn tell(level: NotificationLevel, text: String, cx: &mut App) {
    notify(Notification::new(level, "Agents", text), cx);
}

impl Workspace {
    /// Opens an agent's own interface in a terminal, in the folder of the project, once the user
    /// lets agents work there. With `again` it is started again in the terminal with this id, in
    /// its folder.
    pub(crate) fn open_agent_interface(
        &mut self,
        key: &AgentKey,
        again: Option<(u64, PathBuf)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project();
        let project = project.map(|it| it.entry(it.root()).path().to_path_buf());
        let (terminal, folder) = again.unzip();
        let Some(folder) = folder.or(project) else {
            let text = "Open a folder to work with an agent in it.";
            return tell(NotificationLevel::Info, text.into(), cx);
        };
        self.start_interface(key, folder, terminal, None, window, cx)
            .detach();
    }

    /// The same in this `folder`, with the past `chat` if there is one. The task ends when it is
    /// there or is not opened, with whether it is.
    pub(crate) fn start_interface(
        &mut self,
        key: &AgentKey,
        folder: PathBuf,
        terminal: Option<u64>,
        chat: Option<Rc<InTerminal>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let asked = self.ask_agent_trust(&folder, cx);
        let key = key.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(AgentTrust::Yes(folder)) = asked.recv().await else {
                return false;
            };
            // As it is now: the user may have taken long to answer. What they typed on its page is
            // looked for first.
            let Ok(looked) = cx.update(|_, cx| look(Some(key.clone()), cx)) else {
                return false;
            };
            looked.await;
            let found = cx.update(|_, cx| {
                let agents = Agents::global(cx).read(cx);
                let name = agents.agent(&key).map(|it| shown_name(&it.name));
                let name = SharedString::from(name.unwrap_or_else(|| "The agent".into()));
                let interface = match &chat {
                    Some(chat) => agents.past_interface(&key, chat.past.id()),
                    None => agents.own_interface(&key),
                };
                (name, agents.icon(&key).cloned(), interface)
            });
            let Ok((name, icon, interface)) = found else {
                return false;
            };
            let (its, looked_in) = match interface {
                Ok(it) => (it.clone(), it),
                Err(why) => {
                    let text = format!("{name} cannot be opened in a terminal: {why}.");
                    let _ = cx.update(|_, cx| tell(NotificationLevel::Error, text, cx));
                    return false;
                }
            };
            let path = cx.background_spawn(async move {
                let folders = looked_in.env.first().map(|(_, folders)| folders.as_str());
                let path = find_program(&looked_in.program, folders.unwrap_or_default().as_ref());
                path.and_then(|it| it.into_os_string().into_string().ok())
            });
            let path = path.await;
            // The user may have taken it back meanwhile.
            let Ok(trust) = this.read_with(cx, |it, cx| it.agent_trust(&folder, cx)) else {
                return false;
            };
            let trust = trust.await;
            let shown = this.update_in(cx, |this, window, cx| {
                let Some(program) = path else {
                    let program = seen(&its.program.display().to_string());
                    let text = format!("{name} cannot be opened: {program} is not found.");
                    tell(NotificationLevel::Error, text, cx);
                    return false;
                };
                // The user may have taken the chat back.
                if chat.as_ref().is_some_and(|it| it.ended().is_some()) {
                    return false;
                }
                let (args, env) = (its.args, its.env);
                let agent = AgentProgram {
                    key,
                    name,
                    icon,
                    program,
                    args,
                    env,
                    folder,
                    purpose: chat.map_or(Purpose::Interface, Purpose::Chat),
                };
                if trust != AgentTrust::Yes(agent.folder.clone()) {
                    let text = agent.not_trusted("not opened");
                    tell(NotificationLevel::Info, text, cx);
                    return false;
                }
                this.show_agent_terminal(agent, terminal, window, cx);
                true
            });
            shown.unwrap_or(false)
        })
    }

    /// The Terminal panel, if it was shown once.
    pub(crate) fn terminal_panel(&self) -> Option<Entity<TerminalPanel>> {
        let (_, view) = self.bottom_panel_views.get(TerminalPanel::ID)?;
        view.clone().downcast().ok()
    }

    pub(crate) fn show_agent_terminal(
        &mut self,
        agent: AgentProgram,
        again: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let there = agent.clone();
        if self.in_bottom_dock_window(window, cx, move |this, window, cx| {
            this.show_agent_terminal(there, again, window, cx);
        }) {
            return;
        }
        let id = SharedString::from(TerminalPanel::ID);
        let built = self.bottom_panel_views.contains_key(&id);
        self.show_bottom_panel(&id, window, cx);
        let Some(panel) = self.terminal_panel() else {
            return;
        };
        panel.update(cx, |panel, cx| {
            panel.open_agent(agent, again, cx);
            // The one a new panel comes with has no shell yet: nobody asked for it.
            if !built {
                panel.close(0, cx);
            }
        });
    }

    /// Agents: Open an Agent in a Terminal. The user chooses which of those that can be.
    pub(crate) fn choose_agent_interface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tell_not_here("Working with agents", cx) {
            return;
        }
        let (agents, looked) = (Agents::global(cx), look(None, cx));
        let (workspace, window) = (cx.weak_entity(), window.window_handle());
        cx.spawn(async move |_, cx| {
            looked.await;
            let _ = cx.update(|cx| {
                let agents = agents.read(cx);
                let can = agents
                    .agents()
                    .filter(|it| agents.own_interface(&it.key).is_ok());
                let mut can: Vec<_> = can.map(|it| (shown_name(&it.name), &it.key)).collect();
                can.sort_by_cached_key(|(name, _)| name.to_lowercase());
                if can.is_empty() {
                    let text = "No agent that can be opened in a terminal is on this machine.";
                    return tell(NotificationLevel::Info, text.into(), cx);
                }
                let choices = can.iter().enumerate().map(|(at, (name, _))| Choice {
                    id: at.to_string().into(),
                    label: name.clone().into(),
                    ..Choice::default()
                });
                let question = Question::Choose {
                    title: "The agent to open in a terminal".into(),
                    choices: choices.collect(),
                    several: false,
                };
                let keys: Vec<_> = can.into_iter().map(|(_, key)| key.clone()).collect();
                let asked_in = workspace.clone();
                let answered = move |answer, cx: &mut App| {
                    if let Answer::Chosen(ids) = answer
                        && let Some(at) = ids.first().and_then(|id| id.parse::<usize>().ok())
                    {
                        let _ = window.update(cx, |_, window, cx| {
                            workspace.update(cx, |it, cx| {
                                it.open_agent_interface(&keys[at], None, window, cx);
                            })
                        });
                    }
                };
                // Another window may be in front by now.
                ask_user_in(&asked_in, question, answered, cx);
            });
        })
        .detach();
    }
}

/// The small button that opens an agent in a terminal, if it can be: in a row, whose own click is
/// another thing.
pub(crate) fn terminal_button(
    agents: &Agents,
    key: &AgentKey,
    workspace: WeakEntity<Workspace>,
    cx: &App,
) -> Option<Stateful<Div>> {
    agents.own_interface(key).ok()?;
    let title = match agents.provider(key) {
        Some(_) => "Open in a Terminal, with Its Own Sign-in",
        None => "Open in a Terminal",
    };
    let key = key.clone();
    let id = format!("agent-terminal-{}-{}", key.owner, key.id);
    let button = row_button(id, title.into(), Icon::Terminal, cx);
    Some(button.on_click(move |_, window, cx| {
        cx.stop_propagation();
        let _ = workspace.update(cx, |it, cx| {
            it.open_agent_interface(&key, None, window, cx);
        });
    }))
}

/// What the Agents tab has for it.
impl AgentsTab {
    pub(crate) fn render_open_interface(
        &self,
        key: &AgentKey,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let agents = self.agents.read(cx);
        agents.agent(key)?.own_interface.as_ref()?;
        // It stays while the agent is looked for: a press on it takes what was typed, which may
        // be another command, and it would be gone before the button of the mouse is up.
        if !matches!(agents.own_interface(key), Ok(_) | Err(NoLaunch::NotLooked)) {
            return None;
        }
        let key = key.clone();
        let open = cx.listener(move |this, _, window, cx| {
            // What was typed is taken first, as it is started with that.
            if this.may_leave(cx) {
                let _ = this.workspace.update(cx, |it, cx| {
                    it.open_agent_interface(&key, None, window, cx);
                });
            }
        });
        Some(button("agent-open-terminal", "Open in a Terminal", cx).on_click(open))
    }

    /// What is started then.
    pub(crate) fn render_own_interface(&self, agent: &DeclaredAgent, cx: &App) -> Option<Div> {
        let title = "In a terminal";
        if agent.own_interface.is_none() {
            let none = "It has no interface of its own that xmide knows of.";
            return Some(section(title, none, cx));
        }
        let agents = self.agents.read(cx);
        let its = agents.own_interface(&agent.key).ok()?;
        let has_key = agents.provider(&agent.key).is_some();
        let what = "The agent's own interface, in the folder of the project. It gets the variables \
                    you added or changed. The arguments, and the variables of the plugin, are for \
                    talking to xmide: it does not get them.";
        let line = |name: &'static str, its: &OwnInterface| {
            div()
                .debug_selector(move || name.into())
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .bg(xm_theme::colors(cx).input_background)
                .child(its.shown())
        };
        let past = agents.past_interface(&agent.key, "{id}").ok().map(|its| {
            let what = "A past chat is opened with this, where {id} is the agent's name for it:";
            let line = line("agent-interface-past", &its);
            column(4.0).child(small(cx).child(what)).child(line)
        });
        let given = (!its.given.is_empty()).then(|| {
            let names = its.given.iter().map(|it| seen(it)).collect::<Vec<_>>();
            small(cx).child(format!("With your {}.", names.join(", ")))
        });
        let own = has_key.then(|| {
            let own =
                "It uses the agent's own sign-in, and not the key that is chosen for its chats.";
            let line = small(cx).debug_selector(|| "agent-interface-own".into());
            line.child(own)
        });
        let line = column(4.0).child(line("agent-interface", &its));
        let line = line.children(given).children(own).children(past);
        Some(section(title, what, cx).child(line))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};

    use xm_project::{RealFolder, TrustOfRun, TrustedFolders};

    use super::*;
    use crate::agent_trust::stop_trusting;
    use crate::agents::tests::{
        agent, agents_of, key, machine, remove_machine, wait_for_the_look, write_program,
    };
    use crate::agents_panel::AgentsPanel;
    use crate::agents_tab::tests::write;
    use crate::tests::{open_new_window, open_workspace, told, wait_until};
    use crate::{
        BottomPanelRegistry, DeclaredInterface, OpenAgentInTerminal, OpenAgents,
        SecondarySidePanelRegistry, SessionStore, ShowAgents, StopTrustingFolder,
    };

    /// Says how it was started in the file `log` beside it, and ends when a line is written.
    const AGENT: &str = r#"
        [ "$1" = --version ] && { echo 1.0.0; exit; }
        log="${0%/*}/log"
        echo "$PWD|$#|$1|$2|$ONE_HOME|${PATH##*:}|$$" >> "$log"
        printf '\033]0;another name\007'
        echo "hello from ${0##*/}"
        read line
        exit 3"#;

    /// Ends only by force, as the one it starts. It says both in `log`, as the other.
    const STUBBORN: &str = r#"
        [ "$1" = --version ] && { echo 1.0.0; exit; }
        trap '' HUP INT TERM
        /bin/sleep 120 &
        echo "stubborn|$$ $!" >> "${0%/*}/log"
        echo "hello from ${0##*/}"
        while kill -0 $!; do wait; done"#;

    struct Room<'a> {
        folder: PathBuf,
        agents: Entity<Agents>,
        workspace: Entity<Workspace>,
        cx: &'a mut VisualTestContext,
    }

    /// A window with the folder `work`, and the agents `one`, which was found, `two`, whose
    /// interface is another program, and `none`, which has no interface.
    fn open<'a>(name: &str, cx: &'a mut TestAppContext) -> Room<'a> {
        let folder = machine(name).canonicalize().unwrap();
        fs::create_dir(folder.join("work")).unwrap();
        for program in ["one", "two", "none"] {
            write_program(&folder.join(program), AGENT);
        }
        let agents = agents_of(&folder, cx);
        cx.update(|cx| cx.set_global(SessionStore(folder.join("sessions"))));
        let mut one = agent("acme", "one");
        one.name = "The\u{202e} one".into();
        one.own_interface = Some(DeclaredInterface {
            program: None,
            args: vec!["a  $(echo b) \"c\"".into(), "*".into()],
            resume: None,
        });
        let mut two = agent("acme", "two");
        two.own_interface = Some(DeclaredInterface {
            program: Some("two-ui".into()),
            args: Vec::new(),
            resume: Some(vec!["--chat={id}".into()]),
        });
        let mut none = agent("acme", "none");
        none.own_interface = None;
        agents.update(cx, |it, cx| {
            for agent in [one, two, none] {
                it.register(agent, cx);
            }
        });
        let (workspace, cx) = open_workspace(cx);
        cx.simulate_resize(size(px(1200.0), px(1500.0)));
        cx.update(|window, cx| {
            window.activate_window();
            let build = TerminalPanel::build();
            let registry = cx.default_global::<BottomPanelRegistry>();
            let id = TerminalPanel::ID;
            registry
                .register(id, "Terminal", Icon::Terminal, build)
                .unwrap();
            registry.set_focus(id, TerminalPanel::focus());
            let registry = cx.default_global::<SecondarySidePanelRegistry>();
            let build = AgentsPanel::build();
            registry
                .register(AgentsPanel::ID, "Agents", Icon::Terminal, build)
                .unwrap();
        });
        workspace.update_in(cx, |it, window, cx| {
            // Hidden, the panel is not built until it is needed.
            if it.bottom_dock.is_visible() {
                it.toggle_bottom_dock(cx);
            }
            it.open_folder(folder.join("work"), window, cx).unwrap();
        });
        Room {
            folder,
            agents,
            workspace,
            cx,
        }
    }

    impl Room<'_> {
        fn click(&mut self, name: &'static str) {
            self.cx.run_until_parked();
            let at = self
                .cx
                .debug_bounds(name)
                .unwrap_or_else(|| panic!("no {name}"));
            self.cx.simulate_click(at.center(), Modifiers::default());
            self.cx.run_until_parked();
        }

        /// Answers the question about the folder, once it was there for a moment.
        fn answer(&mut self, button: &'static str) {
            self.cx.run_until_parked();
            self.cx.executor().advance_clock(Duration::from_millis(500));
            self.click(button);
        }

        fn is_asked(&mut self) -> bool {
            self.cx.run_until_parked();
            let asked = |it: &Workspace, _: &App| it.ssh_question_shown().is_some();
            self.workspace.read_with(self.cx, asked)
        }

        /// What the agents said of how they were started, without their processes.
        fn started(&self) -> Vec<String> {
            let log = fs::read_to_string(self.folder.join("log")).unwrap_or_default();
            let lines = log.lines().map(|it| it.rsplit_once('|').unwrap().0);
            lines.map(str::to_owned).collect()
        }

        /// As if the user had said yes before.
        fn trust(&self) {
            let trusted = TrustedFolders::new(Some(&self.folder.join("sessions")));
            let folder = RealFolder::of(&self.folder.join("work")).unwrap();
            trusted.trust(&folder, &TrustOfRun::default()).unwrap();
        }

        fn stop_trusting(&mut self) {
            let folder = self.folder.join("work");
            self.cx.update(|_, cx| stop_trusting(folder, cx));
        }

        fn open_one(&mut self) {
            self.workspace.update_in(self.cx, |it, window, cx| {
                it.open_agent_interface(&key("acme", "one"), None, window, cx);
            });
        }

        fn at_work(&mut self) -> usize {
            let panel = panel(&self.workspace, self.cx);
            panel.map_or(0, |it| it.read_with(self.cx, |it, _| it.agents_at_work()))
        }

        fn last_process(&self) -> String {
            let log = fs::read_to_string(self.folder.join("log")).unwrap();
            log.trim_end().rsplit_once('|').unwrap().1.to_owned()
        }

        fn until(&mut self, what: &str, done: impl Fn(&Path, &TerminalPanel) -> bool) {
            let folder = self.folder.clone();
            wait_until(&self.workspace, what, self.cx, &|cx| {
                let panel = panel(&self.workspace, cx);
                panel.is_some_and(|it| it.read_with(cx, |it, _| done(&folder, it)))
            });
        }

        fn until_started(&mut self, count: usize) {
            self.until("the agent", |folder, panel| {
                let log = fs::read_to_string(folder.join("log")).unwrap_or_default();
                log.lines().count() == count && panel.text().contains("hello from")
            });
        }

        fn titles(&mut self) -> Vec<String> {
            let panel = panel(&self.workspace, self.cx).expect("the panel is there");
            panel.read_with(self.cx, |it, _| it.titles())
        }
    }

    fn panel(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Option<Entity<TerminalPanel>> {
        let id = SharedString::from(TerminalPanel::ID);
        workspace.read_with(cx, |it, _| {
            let (_, view) = it.bottom_panel_views.get(&id)?;
            view.clone().downcast::<TerminalPanel>().ok()
        })
    }

    #[gpui::test]
    fn an_agent_is_opened_in_a_terminal_in_a_trusted_folder_and_started_again(
        cx: &mut TestAppContext,
    ) {
        let mut room = open("terminal", cx);
        room.cx.dispatch_action(OpenAgents);
        wait_for_the_look(&room.agents.clone(), room.cx);
        room.click("agents-row-acme-none");
        assert!(room.cx.debug_bounds("agent-open-terminal").is_none());
        // How a past chat is opened is there only for one whose plugin says it.
        write_program(&room.folder.join("two-ui"), AGENT);
        room.click("agents-row-acme-two");
        assert!(room.cx.debug_bounds("agent-interface-past").is_some());
        room.click("agents-row-acme-one");
        room.agents.clone().update(room.cx, |it, cx| {
            let give = |_: &DeclaredAgent, it: &mut xm_project::AgentOptions| {
                it.env = Some([("ONE_HOME".into(), "/a b".into())].into());
                it.given_to = Some("one".into());
                Ok(())
            };
            it.change_options(&key("acme", "one"), give, cx).unwrap();
        });
        room.cx.run_until_parked();
        assert!(room.cx.debug_bounds("agent-interface").is_some());
        // It gets no key that is chosen for the chats, and says so.
        let own = "agent-interface-own";
        assert!(room.cx.debug_bounds(own).is_none());
        room.agents.clone().update(room.cx, |it, cx| {
            let give = |_: &DeclaredAgent, it: &mut xm_project::AgentOptions| {
                it.provider = Some("work".into());
                Ok(())
            };
            it.change_options(&key("acme", "one"), give, cx).unwrap();
        });
        room.cx.run_until_parked();
        assert!(room.cx.debug_bounds(own).is_some());

        // Not before the user lets agents work there.
        room.click("agent-open-terminal");
        assert!(room.is_asked());
        assert!(panel(&room.workspace, room.cx).is_none());
        room.answer("ssh-no");
        assert!(panel(&room.workspace, room.cx).is_none());
        room.click("agent-open-terminal");
        room.answer("ssh-yes");
        room.until_started(1);

        // As it was written, with the PATH of the user's shell and the variable of the user.
        let (folder, work) = (room.folder.clone(), room.folder.join("work"));
        let (folder, work) = (folder.display(), work.display());
        let expected = format!("{work}|2|a  $(echo b) \"c\"|*|/a b|{folder}");
        assert_eq!(room.started(), std::slice::from_ref(&expected));
        // Alone, with no shell beside it, and with its name whatever the program says.
        assert_eq!(room.titles(), ["The\u{fffd} one"]);
        assert!(room.cx.debug_bounds("terminal-agent-0").is_some());

        // The keyboard is there. When it ends, Enter starts it again.
        room.cx.simulate_keystrokes("enter");
        room.until("its end", |_, it| it.ended() == Some(Some(3)));
        assert!(room.cx.debug_bounds("terminal-message").is_some());
        room.cx.simulate_keystrokes("enter");
        room.until_started(2);
        assert_eq!(room.started(), [expected.clone(), expected]);
        assert_eq!(room.titles().len(), 1);

        // Another terminal is of a shell.
        room.click("terminal-new");
        assert_eq!(room.titles().len(), 2);
        assert!(room.cx.debug_bounds("terminal-agent-1").is_none());
        room.click("terminal-tab-0");

        // Not trusted any more, it is ended, and asks before it is started again.
        let process = room.last_process();
        room.cx.dispatch_action(StopTrustingFolder);
        room.cx.run_until_parked();
        room.cx.simulate_keystrokes("enter");
        wait_until(&room.workspace, "its end", room.cx, &|_| {
            let mut kill = std::process::Command::new("kill");
            !kill
                .args(["-0", &process])
                .output()
                .unwrap()
                .status
                .success()
        });
        // It is let go before the next.
        crate::tests::let_go_of_enter(room.cx);
        room.click("terminal-panel");
        room.cx.simulate_keystrokes("enter");
        assert!(room.is_asked());
        assert_eq!(room.started().len(), 2);
        room.answer("ssh-yes");
        room.until_started(3);
        remove_machine(&room.folder);
    }

    #[gpui::test]
    fn an_agent_is_opened_from_the_panel_and_by_a_command(cx: &mut TestAppContext) {
        let mut room = open("terminal-command", cx);
        // Nothing was looked for yet: the command does it.
        room.cx.dispatch_action(OpenAgentInTerminal);
        let rows = |it: &Workspace, cx: &App| -> Option<Vec<String>> {
            let popup = it.question.as_ref()?.0.read(cx);
            Some(popup.rows().map(|it| it.to_string()).collect())
        };
        wait_until(&room.workspace, "the question", room.cx, &|cx| {
            let is_asked = |it: &Workspace, cx: &App| rows(it, cx).is_some();
            room.workspace.read_with(cx, is_asked) || !told(cx).is_empty()
        });
        let path = room.agents.read_with(room.cx, |it, _| it.path().cloned());
        assert_eq!(told(room.cx), Vec::<String>::new(), "{path:?}");
        // Only those that have one.
        let listed = room.workspace.read_with(room.cx, rows);
        assert_eq!(listed.unwrap(), ["The\u{fffd} one", "two"]);
        room.cx.simulate_keystrokes("down enter");
        room.answer("ssh-yes");
        // Its program is another, which is not there.
        wait_until(&room.workspace, "the news", room.cx, &|cx| {
            told(cx).concat().contains("two-ui is not found")
        });
        assert!(panel(&room.workspace, room.cx).is_none());

        write_program(&room.folder.join("two-ui"), AGENT);
        wait_for_the_look(&room.agents.clone(), room.cx);
        room.cx.dispatch_action(ShowAgents);
        room.cx.run_until_parked();
        assert!(room.cx.debug_bounds("agent-terminal-acme-none").is_none());
        // At the end of the row: a click in the middle of it starts a chat.
        let mut at = |name| room.cx.debug_bounds(name).unwrap();
        let (row, button) = (at("agent-acme-two"), at("agent-terminal-acme-two"));
        assert!(
            row.right() - button.right() < px(12.0),
            "{row:?} {button:?}"
        );
        room.click("agent-terminal-acme-two");
        room.until_started(1);
        assert_eq!(room.titles(), ["two"]);
        // Its row was not clicked: there is no chat.
        assert!(room.cx.debug_bounds("agent-acme-two").is_some());

        // Not on another machine.
        room.workspace
            .update(room.cx, |it, _| it.machine = Some("ana@build".into()));
        room.workspace.update_in(room.cx, |it, window, cx| {
            it.open_agent_interface(&key("acme", "two"), None, window, cx);
        });
        room.cx.run_until_parked();
        assert_eq!(room.titles().len(), 1);
        room.workspace.update(room.cx, |it, _| it.machine = None);
        remove_machine(&room.folder);
    }

    #[gpui::test]
    fn the_command_waits_for_the_plugins_that_bring_agents(cx: &mut TestAppContext) {
        let room = open("terminal-loading", cx);
        room.agents.update(room.cx, |it, cx| {
            it.unregister_owner("acme", cx);
            it.set_plugins_loading(true, cx);
        });
        room.cx.dispatch_action(OpenAgentInTerminal);
        wait_until(&room.workspace, "the user's own agents", room.cx, &|cx| {
            room.agents.read_with(cx, |it, _| it.is_all_known())
        });
        room.agents.update(room.cx, |_, cx| cx.notify());
        room.cx.run_until_parked();
        assert_eq!(told(room.cx), Vec::<String>::new());
        // Now it is known that there are none.
        room.agents
            .update(room.cx, |it, cx| it.set_plugins_loading(false, cx));
        wait_until(&room.workspace, "the news", room.cx, &|cx| {
            told(cx).concat().contains("No agent that can be opened")
        });
        remove_machine(&room.folder);
    }

    #[gpui::test]
    fn none_is_left_when_trust_is_taken_back_while_one_is_opened(cx: &mut TestAppContext) {
        let mut room = open("terminal-taken-back", cx);
        room.agents.update(room.cx, |it, cx| it.look(cx));
        wait_for_the_look(&room.agents.clone(), room.cx);
        let (mut not_opened, mut stopped) = (0, 0);
        // Each time a step later, until it was there before.
        for steps in 0..60 {
            room.trust();
            room.open_one();
            for _ in 0..steps {
                room.cx.executor().tick();
            }
            let before = told(room.cx).len();
            room.stop_trusting();
            room.cx.run_until_parked();
            if room.is_asked() {
                room.answer("ssh-no");
                // Or the no would count for all the steps after it.
                room.stop_trusting();
                room.cx.run_until_parked();
                continue;
            }
            assert_eq!(room.at_work(), 0, "after {steps} steps");
            let news = told(room.cx).split_off(before);
            match news.iter().any(|it| it.contains("one was not opened")) {
                true => not_opened += 1,
                false => stopped += 1,
            }
        }
        assert!(not_opened > 0 && stopped > 0, "{not_opened}, {stopped}");
        remove_machine(&room.folder);
    }

    #[gpui::test]
    fn one_that_goes_on_when_it_is_told_to_end_is_ended_by_force(cx: &mut TestAppContext) {
        let mut room = open("terminal-force", cx);
        write_program(&room.folder.join("one"), STUBBORN);
        room.agents.update(room.cx, |it, cx| it.look(cx));
        wait_for_the_look(&room.agents.clone(), room.cx);
        let is_there = |process: &str| {
            let asked = std::process::Command::new("kill")
                .args(["-0", process])
                .output();
            asked.unwrap().status.success()
        };
        for (at, how) in ["trust", "tab", "window", "quit"].into_iter().enumerate() {
            room.trust();
            room.open_one();
            room.until_started(at + 1);
            let processes = room.last_process();
            let (first, second) = processes.split_once(' ').unwrap();
            assert!(is_there(first) && is_there(second), "{how}: {processes}");
            match how {
                "trust" => room.stop_trusting(),
                "tab" => {
                    let panel = panel(&room.workspace, room.cx).unwrap();
                    panel.update(room.cx, |it, cx| it.close(1, cx));
                    // It has a moment, and none if the tab is closed again.
                    assert!(is_there(first));
                    let started = std::time::Instant::now();
                    panel.update(room.cx, |it, cx| it.close(1, cx));
                    wait_until(&room.workspace, "the news", room.cx, &|cx| {
                        told(cx).concat().contains("one did not end")
                    });
                    assert!(started.elapsed() < xm_process::STOP_TIMEOUT);
                }
                // Nobody waits for it.
                "window" => {
                    room.cx.simulate_close();
                    assert!(is_there(first));
                }
                _ => {
                    TestAppContext::update(room.cx, |cx| cx.shutdown());
                    assert!(is_there(first));
                }
            }
            room.cx.run_until_parked();
            let started = std::time::Instant::now();
            while is_there(first) || is_there(second) {
                assert!(started.elapsed() < Duration::from_secs(60), "{how}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        remove_machine(&room.folder);
    }

    #[gpui::test]
    fn what_was_typed_on_the_page_is_what_is_opened(cx: &mut TestAppContext) {
        let mut room = open("terminal-typed", cx);
        room.trust();
        write_program(&room.folder.join("mine"), AGENT);
        room.cx.dispatch_action(OpenAgents);
        wait_for_the_look(&room.agents.clone(), room.cx);
        room.click("agents-row-acme-one");
        room.cx.simulate_resize(gpui::size(px(1200.0), px(1600.0)));
        // It is refused, and says so before anything is opened.
        write("agent-field-Command", "no path", room.cx);
        room.click("agent-open-terminal");
        assert!(room.cx.debug_bounds("agent-refused-Command").is_some());
        assert_eq!(room.at_work(), 0);

        // It is looked for first.
        let mine = room.folder.join("mine").display().to_string();
        write("agent-field-Command", &mine, room.cx);
        room.click("agent-open-terminal");
        wait_until(&room.workspace, "the agent", room.cx, &|cx| {
            let panel = panel(&room.workspace, cx);
            let text = panel.map(|it| it.read_with(cx, |it, _| it.text()));
            text.is_some_and(|it| it.contains("hello from mine")) || !told(cx).is_empty()
        });
        assert_eq!(told(room.cx), [""; 0]);
        remove_machine(&room.folder);
    }

    #[gpui::test]
    fn the_questions_are_asked_in_the_window_of_the_command(cx: &mut TestAppContext) {
        let mut room = open("terminal-windows", cx);
        let its = room.workspace.clone();
        // The look ends, and the question comes, once the other window is in front.
        let wait = room.folder.join("wait");
        fs::write(&wait, "").unwrap();
        room.cx.dispatch_action(OpenAgentInTerminal);
        let main = room.cx.update(|window, _| window.window_handle());
        let (other, other_cx) = open_new_window(room.cx);
        other_cx.update(|window, _| window.activate_window());
        assert!(its.read_with(other_cx, |it, _| it.question.is_none()));
        fs::remove_file(wait).unwrap();
        wait_until(&its, "the question", other_cx, &|cx| {
            let is_asked = |it: &Workspace, _: &App| it.question.is_some();
            assert!(!other.read_with(cx, is_asked));
            its.read_with(cx, is_asked)
        });
        room.cx = other_cx;
        assert!(room.cx.update(|_, cx| cx.active_window()) == Some(main));
        remove_machine(&room.folder);
    }

    #[gpui::test]
    fn what_is_started_is_shown_as_it_is(cx: &mut TestAppContext) {
        let its = |program: &str, args: &[&str]| OwnInterface {
            program: program.into(),
            args: args.iter().map(ToString::to_string).collect(),
            env: vec![("MY_KEY".into(), "hush".into())],
            given: vec!["MY_KEY".into()],
        };
        let hidden = its("/a b/one\u{202e}", &["", "x\u{200b}y", "say \"it\"", "acp"]);
        let shown = "\"/a b/one\u{fffd}\" \"\" x\u{fffd}y \"say \\\"it\\\"\" acp";
        assert_eq!(hidden.shown(), shown);
        let debug = format!("{hidden:?}");
        assert!(debug.contains("MY_KEY") && !debug.contains("hush"));

        // Another program is shown by where it is, once that is known.
        let Room {
            folder, agents, cx, ..
        } = open("terminal-shown", cx);
        let shown = |cx: &mut VisualTestContext| {
            let its = |it: &Agents, _: &App| it.own_interface(&key("acme", "two")).unwrap();
            agents.read_with(cx, its).shown()
        };
        agents.update(cx, |it, cx| it.look(cx));
        wait_for_the_look(&agents, cx);
        assert_eq!(shown(cx), "two-ui");
        write_program(&folder.join("two-ui"), AGENT);
        agents.update(cx, |it, cx| it.look_again(cx));
        wait_for_the_look(&agents, cx);
        let path = folder.join("two-ui").display().to_string();
        assert_eq!(shown(cx), path);
        remove_machine(&folder);
    }
}
