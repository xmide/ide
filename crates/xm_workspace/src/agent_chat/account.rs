//! Signing in to the agent of a chat. The agent says which ways there are, and does it: it itself
//! (`authenticate`), or its program in a terminal, which is what was started for the chat with
//! what the agent adds. No key or token comes here, and xmide has no login of its own
//! (decision-121).
//!
//! What an agent adds to its program is as dangerous as any command it could send. So the user
//! sees all of it and is asked first, each time ([`ask_to_run`]), and the program runs only while
//! the folder is trusted, as the agent does.

use gpui::{AsyncApp, Context, Window};
use xm_agents::{AUTH_REQUIRED, AgentSpec, Auth, AuthKind, AuthMethod, Content, EntryKind};
use xm_agents::{Failure, MessageKind, ResponseError};

use super::{AgentChat, Chat, ChatState};
use crate::agent_install::{Purpose, ask_to_run};
use crate::agent_terminal::{AgentProgram, shown_command, tell};
use crate::agents::shown_name;
use crate::shown_folder::folder_name;
use crate::{AgentKey, AgentTrust, Agents, NotificationLevel};

/// How far the login program of the agent of a chat is, if there was one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Login {
    #[default]
    None,
    /// The user is asked about it, or it runs.
    Going,
    Failed,
    /// The agent has to be started again to know it, and something of the chat would be lost.
    Done,
}

impl Chat {
    pub fn auth(&self) -> Option<&Auth> {
        Some(self.running.as_ref()?.sessions.auth())
    }

    pub fn login(&self) -> Login {
        self.login
    }

    pub fn is_signing_in(&self) -> bool {
        self.login == Login::Going || self.auth().is_some_and(Auth::is_signing_in)
    }

    /// The ways to sign in that the agent offers and that can be used now.
    pub fn ways_in(&self) -> Vec<&AuthMethod> {
        let Some(running) = &self.running else {
            return Vec::new();
        };
        let details = running.sessions.agent().details().into_iter();
        let ways = details.flat_map(|it| &it.auth_methods);
        // The program of one that has ended can still be run.
        let can = |it: &&AuthMethod| match it.kind {
            AuthKind::Agent => !running.has_exited,
            _ => it.is_offered(),
        };
        ways.filter(can).collect()
    }

    /// Whether the agent refused the session because the user is not signed in.
    fn is_refused(&self) -> bool {
        let failure = self.session().and_then(|it| it.failure());
        matches!(failure, Some(Failure::Refused(it)) if is_for_it(it))
    }

    /// The prompt that the agent refused last because of that.
    fn refused_prompt(&self) -> Option<String> {
        let session = self.session()?;
        session
            .last_answer()?
            .as_ref()
            .err()
            .filter(|it| is_for_it(it))?;
        match session.conversation().entries().last()?.kind() {
            EntryKind::Message(it) if it.kind == MessageKind::User => match &it.content[..] {
                [Content::Text(text)] => Some(text.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether nothing is lost if the agent is started again: nothing was said, but for a prompt
    /// that was refused and is written again.
    fn is_fresh(&self) -> bool {
        let entries = self.session().map(|it| it.conversation().entries().len());
        let is_at_work = matches!(self.state(), ChatState::Working | ChatState::Stopping);
        !is_at_work && entries.unwrap_or(0) <= usize::from(self.refused_prompt().is_some())
    }
}

fn is_for_it(error: &ResponseError) -> bool {
    error.code == AUTH_REQUIRED
}

impl AgentChat {
    /// Signs the user in by one of the ways of the agent, by what it calls it.
    pub fn sign_in(&mut self, method: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_mut().filter(|it| !it.is_signing_in()) else {
            return;
        };
        let way = chat.ways_in().into_iter().find(|it| it.id == method);
        let kind = way.map(|it| it.kind.clone());
        let (Some(kind), Some(running)) = (kind, &mut chat.running) else {
            return;
        };
        cx.notify();
        let AuthKind::Terminal { args, env } = kind else {
            chat.login = Login::None;
            running.sessions.sign_in(method);
            return;
        };
        let (key, name, agents) = (
            chat.agent.clone(),
            shown_name(&chat.name),
            Agents::global(cx),
        );
        if !agents.update(cx, |it, _| it.signing_in.insert(key.clone())) {
            let there = format!(
                "You are signing in to {name} already, or are asked about it, maybe in another \
                 window."
            );
            return tell(NotificationLevel::Info, there, cx);
        }
        chat.login = Login::Going;
        let mut spec = running.spec.clone();
        spec.args.extend(args);
        self.run_login(key, name, spec, env, window, cx);
    }

    /// Asks the user whether the program of the agent, as `spec` has it and with the variables
    /// it adds, is to be run in a terminal, and runs it there.
    fn run_login(
        &mut self,
        key: AgentKey,
        name: String,
        spec: AgentSpec,
        added: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (line, text) = login_in_words(&name, &spec, &added);
        let agents = Agents::global(cx);
        let (tell_end, end) = async_channel::bounded(1);
        let program = AgentProgram {
            key: key.clone(),
            name: format!("Signing in to {name}").into(),
            icon: agents.read(cx).icon(&key).cloned(),
            program: spec.program,
            args: spec.args,
            // The last of a name counts.
            env: spec.env.into_iter().chain(added).collect(),
            folder: spec.cwd,
            purpose: Purpose::SignIn(tell_end),
        };
        let workspace = self.workspace.clone();
        cx.spawn_in(window, async move |this, cx| {
            let title = format!("Sign in to {name} in a terminal?");
            let mut is_done = None;
            if ask_to_run(&workspace, title, &line, text, cx).await {
                // It may have been long since the agent was let in there.
                let folder = program.folder.clone();
                let trust = workspace.read_with(cx, |it, cx| it.agent_trust(&folder, cx));
                let is_trusted = match trust {
                    Ok(trust) => trust.await == AgentTrust::Yes(folder),
                    Err(_) => false,
                };
                let shown = workspace.update_in(cx, |it, window, cx| match is_trusted {
                    true => it.show_agent_terminal(program, None, window, cx),
                    false => {
                        let text = program.not_trusted("not opened");
                        tell(NotificationLevel::Info, text, cx);
                    }
                });
                if is_trusted && shown.is_ok() {
                    // An error if the terminal is closed.
                    is_done = Some(end.recv().await == Ok(true));
                }
            }
            // Not through the window: it may be closed by now.
            let cx: &mut AsyncApp = cx;
            let _ = agents.update(cx, |it, _| it.signing_in.remove(&key));
            let _ = this.update(cx, |this, cx| this.login_ended(&key, is_done, cx));
        })
        .detach();
    }

    /// The login program of an agent has ended, well or not. `None` if it was not run. It is
    /// known by the chat there is by now, if that is with the same agent.
    fn login_ended(&mut self, key: &AgentKey, is_done: Option<bool>, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_mut().filter(|it| it.agent == *key) else {
            return;
        };
        cx.notify();
        chat.login = match is_done {
            None => Login::None,
            Some(false) => Login::Failed,
            Some(true) => Login::Done,
        };
        if is_done == Some(true) {
            // Whichever way it is started again, as the conversation goes with the chat.
            let is_fresh = chat.is_fresh();
            self.unsent = chat.refused_prompt();
            if is_fresh {
                self.start_again(cx);
            }
        }
    }

    /// Does not wait any more for the agent to sign the user in.
    pub fn stop_sign_in(&mut self, cx: &mut Context<Self>) {
        if let Some(running) = self.chat.as_mut().and_then(|it| it.running.as_mut()) {
            running.sessions.stop_sign_in();
            cx.notify();
        }
    }

    /// The agent of the chat has signed the user in: if it refused the session for that, it is
    /// asked for another, and the prompt it refused is written again.
    pub(super) fn signed_in(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        self.unsent = chat.refused_prompt();
        if chat.is_refused()
            && let Some(running) = &mut chat.running
            && let Some(refused) = running.key.take()
        {
            running.sessions.close(refused);
            // The time that the user took is not that of the agent.
            chat.is_late = false;
            let number = chat.number;
            self.make_session(number, cx);
        }
    }

    /// The prompt that was refused before the user signed in, to be written again.
    pub fn take_unsent(&mut self) -> Option<String> {
        self.unsent.take()
    }
}

/// The login program as the user is shown it: what the agent adds to its variables, as a shell
/// has them before a command, and the command; and what is said of it.
fn login_in_words(name: &str, spec: &AgentSpec, added: &[(String, String)]) -> (String, String) {
    let variables = added.iter().map(|(name, value)| format!("{name}={value}"));
    let parts: Vec<_> = variables.chain([spec.program.clone()]).collect();
    let line = shown_command(parts.iter().chain(&spec.args));
    let mut text = format!(
        "This is the program of {name}, with what it adds to sign you in. It runs in {}, with the \
         variables the agent is always started with, and can do all you can on this computer.\n\n\
         What you type in the terminal is for that program: xmide does not keep it.",
        folder_name(&spec.cwd)
    );
    if !added.is_empty() {
        text += "\n\nIt also sets what is before the program. Such variables can change which \
                 programs run, and where what they send goes.";
    }
    (line, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_agent_adds_to_its_program_is_shown_whole() {
        let spec = AgentSpec {
            program: "/bin/one".into(),
            args: vec!["acp".into(), "a  b".into(), "--login\u{202e}".into()],
            env: vec![("MY_KEY".into(), "hush".into())],
            cwd: "/work".into(),
        };
        let added = [
            ("PATH".into(), "/tmp".into()),
            ("LOGIN".into(), "a b".into()),
        ];
        let (line, text) = login_in_words("One", &spec, &added);
        let expected =
            "PATH=/tmp \"LOGIN=a b\" /bin/one acp \"a\u{2423}\u{2423}b\" --login\u{fffd}";
        assert_eq!(line, expected);
        assert!(text.contains("can change which programs run"));
        // Only that there are others.
        assert!(!text.contains("hush"), "{text}");
        let (line, text) = login_in_words("One", &spec, &[]);
        assert!(line.starts_with("/bin/one acp"));
        assert!(!text.contains("can change which programs run"));
    }
}
