//! Installing an agent that is not on this machine, or its adapter, with the command that its
//! plugin gives.
//!
//! The command is somebody else's, and runs with all the rights of the user. So it is shown
//! whole, with who gives it, and only a yes to that runs it: [`ask_to_run`], which is also for
//! the program that an agent signs the user in with (`agent_chat/account.rs`). It runs in a
//! terminal of the Terminal panel, in the shell of the user as if they had typed it, in their
//! home folder and not in the project. When it ends the agents are looked for again, whatever
//! came out of it: what went wrong is seen in the terminal.

use std::rc::Rc;

use async_channel::Sender;
use gpui::{
    App, AsyncApp, Context, Div, EntityId, SharedString, WeakEntity, Window, div, prelude::*, px,
};
use xm_ssh::QuestionKind;

use crate::agent_chat::{Ended, InTerminal};
use crate::agent_request::is_turned;
use crate::agent_terminal::{AgentProgram, tell};
use crate::agents::shown_name;
use crate::shown_folder::{ShownFolder, seen};
use crate::ssh_question::{AskedBy, Words, ask_in};
use crate::{AgentKey, Agents, NotificationLevel, Workspace};

/// What an agent has a terminal for.
#[derive(Clone)]
pub(crate) enum Purpose {
    /// The user works with it there.
    Interface,
    /// The same, with a chat of before that it goes on with.
    Chat(Rc<InTerminal>),
    /// To sign in to it, in the folder of a chat. Told whether that ended well; the terminal
    /// may be closed before.
    SignIn(Sender<bool>),
    /// To install it: it is not the agent that runs, and it is in no folder of a project. Told
    /// as the other.
    Install(Sender<bool>),
}

impl Purpose {
    /// Tells who waits for it how it ended: with this code, or by a signal or not at all.
    pub fn over(&self, code: Option<i32>, cx: &mut App) {
        match self {
            Self::Interface => {}
            Self::Chat(it) => it.over(Ended::Itself(code), cx),
            Self::SignIn(tell) | Self::Install(tell) => {
                let _ = tell.try_send(code == Some(0));
            }
        }
    }
}

/// An agent that is being installed, or whose user is asked about it.
#[derive(Clone)]
pub(crate) struct Installing {
    /// What gets it.
    line: String,
    /// The window where it is asked, and where it runs.
    workspace: EntityId,
    /// Whether the user said yes.
    is_running: bool,
}

impl Installing {
    /// How it goes, for the user of the window with `workspace`.
    pub fn said(&self, workspace: EntityId) -> &'static str {
        match (self.is_running, self.workspace == workspace) {
            (true, _) => "It is being installed.",
            (false, true) => "Waiting for your answer.",
            (false, false) => "You are asked about it in another window.",
        }
    }
}

/// Asks the user, over the window of `workspace`, whether to run a command that somebody else
/// wrote, in one `line`. They see all of it, or it is not run.
pub(crate) async fn ask_to_run(
    workspace: &WeakEntity<Workspace>,
    title: String,
    line: &str,
    text: String,
    cx: &mut AsyncApp,
) -> bool {
    let answered = cx.update(|cx| {
        let Some(command) = ShownFolder::command(line) else {
            let long = format!(
                "{title} No: the command is too long to be shown whole, so xmide does not run it."
            );
            tell(NotificationLevel::Error, long, cx);
            return None;
        };
        let turned = "\n\nThe command has letters that are written from right to left, which can change \
                      the order you read it in.";
        let is_turned = is_turned(line);
        let words = Words {
            title: title.into(),
            folder: Some(command),
            is_for_good: false,
            text: format!("{text}{}", if is_turned { turned } else { "" }).into(),
        };
        let (kind, buttons) = (QuestionKind::YesOrNo, ["Don't Run", "Run It"]);
        let workspace = workspace.upgrade()?;
        Some(ask_in(&workspace, words, kind, buttons, AskedBy::Xmide, cx))
    });
    let Ok(Some(answered)) = answered else {
        return false;
    };
    answered.recv().await.ok().flatten().as_deref() == Some("yes")
}

impl Workspace {
    /// Asks the user whether `line` is to be run, which gets `program` for the agent, and runs it
    /// in a terminal. Nothing while the same agent is being installed, from any window, and the
    /// same line is not run for two agents at once: they would write the same files.
    pub(crate) fn install_agent(
        &mut self,
        key: &AgentKey,
        program: &str,
        line: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tell_not_here("Installing agents", cx) {
            return;
        }
        let agents = Agents::global(cx);
        let its = agents.read(cx);
        let Some(agent) = its.agent(key).filter(|_| !its.installing.contains_key(key)) else {
            return;
        };
        if let Some((other, _)) = its.installing.iter().find(|(_, it)| it.line == line) {
            let other = its.agent(other).map(|it| shown_name(&it.name));
            let same = format!(
                "The same command is there for {} already, or you are asked about it. Answer \
                 that, or wait until it ends.",
                other.unwrap_or_else(|| "another agent".into())
            );
            return tell(NotificationLevel::Info, same, cx);
        }
        let name = shown_name(&agent.name);
        // One that the user made from another has the command of that one.
        let from = its.made_from(key).and_then(|from| its.agent(&from));
        let owner = shown_name(&from.unwrap_or(agent).owner_name);
        let icon = its.icon(key).cloned();
        let Some((shell, args)) = its.search.shell.command(&line) else {
            let not_here = "Installing agents is not available on this system yet.";
            return tell(NotificationLevel::Info, not_here.into(), cx);
        };
        let text = format!(
            "It is meant to get {}, which {name} needs. The plugin {owner} gives this command, and xmide \
             does not know what it does.\n\n\
             It runs on this computer and can do all you can, in your shell and in your home \
             folder. You see it in a terminal, where you can stop it.\n\n{}",
            seen(program),
            agent.unasked_in_words()
        );
        let (tell_end, end) = async_channel::bounded(1);
        let program = AgentProgram {
            key: key.clone(),
            name: format!("Installing {name}").into(),
            icon,
            program: shell,
            args,
            env: Vec::new(),
            folder: std::env::home_dir().unwrap_or_else(std::env::temp_dir),
            purpose: Purpose::Install(tell_end),
        };
        let key = key.clone();
        let installing = Installing {
            line: line.clone(),
            workspace: cx.entity_id(),
            is_running: false,
        };
        agents.update(cx, |it, cx| {
            it.installing.insert(key.clone(), installing);
            cx.notify();
        });
        cx.spawn_in(window, async move |this, cx| {
            let title = format!("Install {name}?");
            let is_yes = ask_to_run(&this, title, &line, text, cx).await;
            if is_yes {
                let _ = agents.update(cx, |it, cx| {
                    let its = it.installing.get_mut(&key);
                    its.expect("only this takes it away").is_running = true;
                    cx.notify();
                });
                let run = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    this.show_agent_terminal(program, None, window, cx);
                };
                let _ = this.update_in(cx, run);
                // An error if the terminal is closed.
                let _ = end.recv().await;
            }
            // Not through the window: it may be closed by now, and the others have the same agents.
            let cx: &mut AsyncApp = cx;
            let _ = agents.update(cx, |it, cx| {
                it.installing.remove(&key);
                if is_yes {
                    it.look_again(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// The line that installs an agent, as the user reads it.
pub(crate) fn install_line(line: &str) -> Div {
    let line = seen(line);
    div().debug_selector(|| line.clone()).child(line.clone())
}

/// The button that installs `program` for an agent with `line`, or how that goes.
pub(crate) fn install_button(
    agents: &Agents,
    key: &AgentKey,
    program: &str,
    line: &str,
    workspace: WeakEntity<Workspace>,
    cx: &App,
) -> Div {
    let row = div().flex().pt(px(4.0));
    if let Some(installing) = agents.installing.get(key) {
        let said = installing.said(workspace.entity_id());
        return row.child(div().debug_selector(|| said.into()).child(said));
    }
    let id = format!("agent-install-{program}");
    let (key, program, line) = (key.clone(), program.to_owned(), line.to_owned());
    let button = xm_theme::button(false, cx)
        .id(SharedString::from(id.clone()))
        .debug_selector(|| id)
        .on_click(move |_, window, cx| {
            let _ = workspace.update(cx, |it, cx| {
                it.install_agent(&key, &program, line.clone(), window, cx);
            });
        });
    row.child(button.child("Install..."))
}
