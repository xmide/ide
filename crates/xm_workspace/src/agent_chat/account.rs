//! Signing in to the agent of a chat, and out of it. The agent says which ways there are, and does
//! it: it itself (`authenticate`), or its program in a terminal, which is what was started for the
//! chat with what the agent adds. No key or token comes here, and xmide has no login of its own
//! (decision-121).
//!
//! What an agent adds to its program is as dangerous as any command it could send. So the user
//! sees all of it and is asked first, each time ([`ask_to_run`]), and the program runs only while
//! the folder is trusted, as the agent does.

use std::sync::{Arc, Weak};

use gpui::{AsyncApp, Context, Task, Window};
use xm_agents::{
    AUTH_REQUIRED, Accounts, AgentSpec, Auth, AuthKind, AuthMethod, AuthWork, Content, Entry,
    EntryKind, Failure, Message, MessageKind, Picture, QUOTA_EXCEEDED, ResponseError, SignedIn,
};
use xm_ssh::QuestionKind;

use super::{AgentChat, Chat, ChatState, NAME_LENGTH};
use crate::agent_install::{Purpose, ask_to_run};
use crate::agent_request::one_line;
use crate::agent_terminal::{AgentProgram, shown_command, tell};
use crate::agents::shown_name;
use crate::agents_panel::accounts_in_words;
use crate::shown_folder::{ShownFolder, folder_name};
use crate::ssh_question::{AskedBy, Words, ask_in, withdraw_unheard};
use crate::{AgentKey, AgentTrust, Agents, NotificationLevel};

/// What asks the user whether to sign out, and the account that it shows them, if any.
pub(super) type AskedOut = (Task<()>, Option<Weak<Accounts>>);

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
    /// Nothing if a key is paid, which has no part in the account.
    pub fn auth(&self) -> Option<&Auth> {
        if self.has_key() {
            return None;
        }
        Some(self.running.as_ref()?.sessions.auth())
    }

    pub fn login(&self) -> Login {
        self.login
    }

    /// Whether the user is being signed in or out.
    pub fn is_at_account(&self) -> bool {
        self.login == Login::Going || self.auth().is_some_and(|it| it.work().is_some())
    }

    /// Whether the user has a login with the agent. `None` if that is not known.
    fn has_login(&self) -> Option<bool> {
        match self.auth()?.said() {
            // Its program said so, and the agent does not know it yet.
            _ if self.login == Login::Done => Some(true),
            SignedIn::Yes => Some(true),
            SignedIn::No => Some(false),
            SignedIn::NotNeeded | SignedIn::Unknown => None,
        }
    }

    /// That signing in can take the place of a login that is there, or may be. The protocol does not
    /// say what a way to sign in does with that one, and an agent can keep a single one for all that
    /// use it on this computer.
    pub fn login_replaced_in_words(&self) -> Option<String> {
        let name = shown_name(&self.name);
        match self.has_login() {
            Some(true) => Some(format!(
                "Signing in again can replace the login that {name} has, also outside xmide."
            )),
            Some(false) => None,
            None => Some(format!(
                "Signing in can replace a login that {name} may have, also outside xmide."
            )),
        }
    }

    pub fn can_sign_out(&self) -> bool {
        let running = self.running.as_ref();
        let running = running.filter(|it| !it.has_exited && !self.has_key());
        let details = running.and_then(|it| it.sessions.agent().details());
        details.is_some_and(|it| it.supports("auth.logout"))
    }

    /// The ways to sign in that the agent offers and that can be used now.
    pub fn ways_in(&self) -> Vec<&AuthMethod> {
        let Some(running) = self.running.as_ref().filter(|_| !self.has_key()) else {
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

    /// The same of the list of its past chats.
    pub(super) fn is_list_refused(&self) -> bool {
        let list = self.past().and_then(|it| it.failure());
        matches!(list, Some(Failure::Refused(it)) if is_for_it(it))
    }

    fn refusals(&self) -> usize {
        self.auth().map_or(0, Auth::refusals)
    }

    /// Whether the agent refused something because the user is not signed in, they did not sign in
    /// since, and that is all that is missing. Not if the agent has ended: to start it could take a
    /// question about the folder, which nobody waits for.
    fn waits_for_sign_in(&self) -> bool {
        let is_refused = self.is_list_refused() || self.is_refused();
        let is_there = self.running.as_ref().is_some_and(|it| !it.has_exited);
        self.problem.is_none()
            && is_there
            && self.refusals() > self.refused_before
            && (is_refused || self.refused_prompt(AUTH_REQUIRED).is_some())
    }

    /// Whether its agent has something to answer that it may refuse.
    fn may_be_refused(&self) -> bool {
        match self.session() {
            Some(_) => matches!(
                self.state(),
                ChatState::Starting | ChatState::Working | ChatState::Stopping
            ),
            None => self.is_waited_for(),
        }
    }

    /// Whether its agent was started like this, in whichever folder: another way can be to
    /// another account.
    fn is_started_as(&self, spec: &AgentSpec) -> bool {
        self.running.as_ref().is_some_and(|it| {
            let its = &it.spec;
            (&its.program, &its.args, &its.env) == (&spec.program, &spec.args, &spec.env)
        })
    }

    /// The prompt that the agent refused last with this code, and did nothing of: some say in the
    /// chat too why they refuse it.
    pub(super) fn refused_prompt(&self, code: i64) -> Option<(String, Vec<Picture>)> {
        let session = self.session()?;
        let error = session.last_answer()?.as_ref().err();
        let error = error.filter(|it| it.code == code)?;
        let says_why = |it: &Message| {
            let text =
                |it: &Content| matches!(it, Content::Text(it) if error.message.contains(it.trim()));
            it.kind == MessageKind::Agent && it.content.iter().all(text)
        };
        let entries = session.conversation().entries().iter().rev();
        let mut kinds = entries.map(Entry::kind).skip_while(|it| match it {
            EntryKind::Notice(_) | EntryKind::Compaction(_) => true,
            EntryKind::Message(it) => says_why(it),
            _ => false,
        });
        let EntryKind::Message(it) = kinds.next()? else {
            return None;
        };
        if it.kind != MessageKind::User {
            return None;
        }
        let (mut text, mut pictures) = (String::new(), Vec::new());
        for it in &it.content {
            match it {
                Content::Text(it) => text.push_str(it),
                Content::Picture(it) => pictures.push(it.clone()),
                // The files that went with it are named in the text.
                Content::Link { .. } | Content::Unsupported(_) => {}
            }
        }
        Some((text, pictures))
    }

    /// Whether nothing is lost if the agent is started again: nothing was said, but for a prompt
    /// that was refused and is written again. Of one of before that is not known: the agent does
    /// not always say it.
    pub(super) fn is_fresh(&self) -> bool {
        let entries = self.session().map(|it| it.conversation().entries().len());
        let is_at_work = matches!(self.state(), ChatState::Working | ChatState::Stopping);
        !is_at_work
            && !self.lacks_history()
            && entries.unwrap_or(0) <= usize::from(self.refused_prompt(AUTH_REQUIRED).is_some())
    }
}

fn is_for_it(error: &ResponseError) -> bool {
    error.code == AUTH_REQUIRED
}

impl AgentChat {
    /// Signs the user in by one of the ways of the agent, by what it calls it. If they are signed in
    /// they are asked first: before its program is run they are in any case.
    pub fn sign_in(&mut self, method: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_mut().filter(|it| !it.is_at_account()) else {
            return;
        };
        let way = chat.ways_in().into_iter().find(|it| it.id == method);
        let Some(way) = way.cloned() else {
            return;
        };
        let replaced = chat.login_replaced_in_words();
        let AuthKind::Terminal { args, env } = way.kind else {
            let number = chat.number;
            let Some(replaced) = replaced.filter(|_| chat.has_login() == Some(true)) else {
                return self.start_sign_in(number, method, cx);
            };
            let words = Words {
                title: format!("Sign in to {} again?", shown_name(&chat.name)).into(),
                folder: ShownFolder::command(&one_line(&way.name, NAME_LENGTH).0),
                is_for_good: true,
                text: format!("{replaced} xmide cannot bring that one back.").into(),
            };
            let buttons = ["Keep the Login", "Sign In"];
            return self.ask_of_past(words, buttons, cx, move |this, cx| {
                this.start_sign_in(number, &way.id, cx);
            });
        };
        let Some(running) = &chat.running else {
            return;
        };
        cx.notify();
        let (key, name, agents) = (
            chat.agent.clone(),
            shown_name(&chat.name),
            Agents::global(cx),
        );
        if !agents.update(cx, |it, _| it.signing_in.insert(key.clone())) {
            let there = format!(
                "You are signing in to {name} already, or are asked about it, maybe in another \
                 chat or window."
            );
            return tell(NotificationLevel::Info, there, cx);
        }
        chat.login = Login::Going;
        let mut spec = running.spec.clone();
        spec.args.extend(args);
        self.run_login((key, name, replaced), spec, env, window, cx);
    }

    /// The agent signs the user in itself. They may have said yes to that long after they were asked.
    fn start_sign_in(&mut self, number: u64, method: &str, cx: &mut Context<Self>) {
        let mut chat = self.chat_mut(number).filter(|it| !it.is_at_account());
        let running = chat.as_mut().and_then(|it| it.running.as_mut());
        if !running.is_some_and(|it| it.sessions.sign_in(method)) {
            let text = "You were not signed in: that chat is over, or is at it already.";
            tell(NotificationLevel::Info, text.into(), cx);
        } else if let Some(chat) = chat {
            chat.login = Login::None;
        }
        cx.notify();
    }

    /// Asks the user whether the program of the agent, as `spec` has it and with the variables
    /// it adds, is to be run in a terminal, and runs it there.
    fn run_login(
        &mut self,
        (key, name, replaced): (AgentKey, String, Option<String>),
        spec: AgentSpec,
        added: Vec<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (line, mut text) = login_in_words(&name, &spec, &added);
        if let Some(replaced) = replaced {
            text += &format!("\n\n{replaced}");
        }
        let started = self.chat.as_ref().and_then(|it| it.running.as_ref());
        let started = started.map(|it| it.spec.clone());
        let agents = Agents::global(cx);
        let (tell_end, end) = async_channel::bounded(1);
        let program = AgentProgram {
            key: key.clone(),
            name: format!("Signing in to {name}").into(),
            icon: self.chat().and_then(Chat::icon).cloned(),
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
            let _ = agents.update(cx, |it, cx| {
                it.signing_in.remove(&key);
                // Also when the chat was left meanwhile.
                if let Some(started) = started.as_ref().filter(|_| is_done == Some(true)) {
                    it.set_signed_in(&key, started, SignedIn::Yes, cx);
                }
            });
            let _ = this.update(cx, |this, cx| this.login_ended(&key, is_done, cx));
            if let Some(started) = started.filter(|_| is_done == Some(true)) {
                let _ = cx.update(|cx| {
                    for it in Self::all(cx) {
                        it.update(cx, |it, cx| it.signed_in_elsewhere(&key, &started, cx));
                    }
                });
            }
        })
        .detach();
    }

    /// The login program of an agent has ended, well or not. `None` if it was not run. It is
    /// known by the chat there is by now, if that is with the same agent. One with a key has no part
    /// in it.
    fn login_ended(&mut self, key: &AgentKey, is_done: Option<bool>, cx: &mut Context<Self>) {
        let is_its = |it: &&mut Chat| it.agent == *key && !it.has_key();
        let Some(chat) = self.chat.as_mut().filter(is_its) else {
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
            chat.refused_before = chat.refusals();
            self.unsent = chat.refused_prompt(AUTH_REQUIRED);
            if is_fresh {
                self.start_again(cx);
            }
        }
        self.go_on_if_in(cx);
    }

    /// The agent of the chat has signed the user in, or out: the other chats with it, in whichever
    /// window, have agents of their own that do not hear of it.
    pub(super) fn tell_account(&mut self, work: AuthWork, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        chat.is_in_elsewhere = false;
        let Some(started) = chat.running.as_ref().map(|it| it.spec.clone()) else {
            return;
        };
        let key = chat.agent.clone();
        for other in self.others(cx) {
            other.update(cx, |it, cx| match work {
                AuthWork::SigningIn => it.signed_in_elsewhere(&key, &started, cx),
                AuthWork::SigningOut => it.ask_if_same(&key, &started),
            });
        }
    }

    /// The user has signed in to the agent `key`, `started` like this, from another chat. If this
    /// one waits for that it goes on as after its own login program: its agent is started again, or
    /// the user is told that it has to be. Nothing is sent.
    fn signed_in_elsewhere(&mut self, key: &AgentKey, started: &AgentSpec, cx: &mut Context<Self>) {
        let is_same = |it: &&mut Chat| it.agent == *key && it.is_started_as(started);
        let Some(chat) = self.chat.as_mut().filter(is_same) else {
            return;
        };
        if chat.is_at_account() {
            // Not taken from under their hands. It counts if that comes to nothing.
            chat.is_in_elsewhere = true;
        } else if chat.waits_for_sign_in() {
            chat.is_in_elsewhere = true;
            self.go_on_if_in(cx);
        } else {
            chat.is_in_elsewhere = chat.may_be_refused();
            self.ask_auth_status();
        }
    }

    /// Has the agent say anew whether the user is signed in, if it is this one.
    fn ask_if_same(&mut self, key: &AgentKey, started: &AgentSpec) {
        let is_same = |it: &Chat| it.agent == *key && it.is_started_as(started);
        if self.chat().is_some_and(is_same) {
            self.ask_auth_status();
        }
    }

    /// Goes on if the user signed in from another chat, and nothing came of doing it in this one, or
    /// its agent refused what it was asked before. Whether the folder is still trusted
    /// is looked at first: started again, the agent would have the user asked about one that is
    /// not. That the agent has ended is no sign to go by, as the chat hears it a little later.
    pub(super) fn go_on_if_in(&mut self, cx: &mut Context<Self>) {
        let is_over = |it: &Chat| it.is_in_elsewhere && !it.is_at_account() && !it.may_be_refused();
        let Some(number) = self.chat().filter(|it| is_over(it)).map(|it| it.number) else {
            return;
        };
        self.look_and(cx, move |this, cx| {
            // What the user or the agent did meanwhile counts, and of another chat nothing is known.
            let Some(chat) = this.chat_mut(number).filter(|it| is_over(it)) else {
                return;
            };
            chat.is_in_elsewhere = false;
            if chat.waits_for_sign_in() {
                let key = chat.agent.clone();
                this.login_ended(&key, Some(true), cx);
            }
        });
    }

    /// Does not wait any more for the agent to sign the user in or out.
    pub fn stop_auth(&mut self, cx: &mut Context<Self>) {
        if let Some(running) = self.chat.as_mut().and_then(|it| it.running.as_mut()) {
            running.sessions.stop_auth();
            cx.notify();
        }
        self.go_on_if_in(cx);
    }

    /// Asks the user, and then the agent, to sign them out.
    pub fn ask_to_sign_out(&mut self, cx: &mut Context<Self>) {
        let can = |it: &&Chat| it.can_sign_out() && !it.is_at_account();
        // Asked once, however many times the button is pressed.
        let is_asked = self.asked_out.is_some();
        let Some(chat) = self.chat.as_ref().filter(|it| can(it) && !is_asked) else {
            return;
        };
        let (number, name) = (chat.number, shown_name(&chat.name));
        let who = chat.auth().and_then(Auth::accounts);
        let shown = who.map(|it| ShownFolder::said(&accounts_in_words(it)));
        let who = who.map(Arc::downgrade);
        let workspace = self.workspace.clone();
        let asking = cx.spawn(async move |this, cx: &mut AsyncApp| {
            let answered = cx.update(|cx| {
                let whose = match shown.is_some() {
                    true => format!("Above is what {name} says of your account. "),
                    false => String::new(),
                };
                let text = format!(
                    "{whose}{name} is asked to do it, for all that uses its account on this \
                     computer, also outside xmide. Chats with it, here and in other windows, may \
                     stop in the middle of what they do, or be refused until you sign in again."
                );
                let words = Words {
                    title: format!("Sign out of {name}?").into(),
                    folder: shown,
                    is_for_good: false,
                    text: text.into(),
                };
                let (kind, buttons) = (QuestionKind::YesOrNo, ["Stay Signed In", "Sign Out"]);
                let workspace = workspace.upgrade()?;
                Some(ask_in(&workspace, words, kind, buttons, AskedBy::Xmide, cx))
            });
            let answer = match answered {
                Ok(Some(answered)) => answered.recv().await.ok().flatten(),
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.asked_out = None;
                if answer.as_deref() != Some("yes") {
                    return;
                }
                // It may have been long since it was asked.
                let chat = this.chat_mut(number).filter(|it| can(&&**it));
                let running = chat.and_then(|it| it.running.as_mut());
                if !running.is_some_and(|it| it.sessions.sign_out()) {
                    let text = format!(
                        "You were not signed out of {name}: you are signing in to it, or its chat \
                         is over."
                    );
                    tell(NotificationLevel::Info, text, cx);
                }
                cx.notify();
            });
        });
        self.asked_out = Some((asking, who));
    }

    /// Who the user is signed in as may be another now, or not known any more. What showed it does
    /// not: the Agents screen, and the question to sign out, which the user would answer for another
    /// account. They are told of that one, unless the chat is over: it says why itself.
    pub(super) fn follow_accounts(&mut self, cx: &mut Context<Self>) {
        cx.defer(|cx| Agents::global(cx).update(cx, |it, cx| it.forget_accounts(cx)));
        let is_gone = |it: &mut AskedOut| it.1.as_ref().is_some_and(|it| it.strong_count() == 0);
        if self.asked_out.take_if(is_gone).is_none() {
            return;
        }
        // What waited for the answer is dropped by the executor, in its turn before this.
        cx.spawn(async |_, cx| cx.update(withdraw_unheard)).detach();
        // The pipe of an agent that ends can close before its end is known.
        let can = |it: &&Chat| it.can_sign_out() && it.state() != ChatState::Over;
        if let Some(chat) = self.chat.as_ref().filter(can) {
            let name = shown_name(&chat.name);
            let text = format!(
                "You were not signed out of {name}: what it says of your account is not the same \
                 any more. Ask for it again."
            );
            tell(NotificationLevel::Info, text, cx);
        }
    }

    /// Asks the agent of the chat whether the user is signed in, for who looks at it now.
    pub fn ask_auth_status(&mut self) {
        let chat = self.chat.as_mut().filter(|it| !it.has_key());
        if let Some(running) = chat.and_then(|it| it.running.as_mut()) {
            running.sessions.ask_auth_status();
        }
    }

    /// Asks the agent of the chat how much of what the account allows is used.
    pub fn ask_quota(&mut self) {
        let chat = self.chat.as_mut().filter(|it| !it.has_key());
        if let Some(running) = chat.and_then(|it| it.running.as_mut()) {
            running.sessions.ask_quota();
        }
    }

    /// The prompt that was just refused because nothing is left is written again: when it is sent
    /// is of the user.
    pub(super) fn write_what_the_quota_refused(&mut self) {
        if let Some(chat) = &mut self.chat
            && let Some(running) = &mut chat.running
            && running.sessions.take_quota_refused()
        {
            self.unsent = chat.refused_prompt(QUOTA_EXCEEDED);
        }
    }

    /// Keeps what the agent of the chat said of the account, for the Agents screen.
    pub(super) fn keep_signed_in(&self, said: SignedIn, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat.as_ref().filter(|it| !it.has_key())
            && let Some(running) = &chat.running
        {
            Agents::global(cx).update(cx, |it, cx| {
                it.set_signed_in(&chat.agent, &running.spec, said, cx);
                let who = running.sessions.auth().accounts();
                it.set_accounts(&chat.agent, &running.spec, who, cx);
            });
        }
    }

    /// The agent of the chat has signed the user in: if it refused the session for that, it is
    /// asked for another, and the prompt it refused is written again.
    pub(super) fn signed_in(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        chat.sign_ins += 1;
        chat.login = Login::None;
        chat.refused_before = chat.refusals();
        self.unsent = chat.refused_prompt(AUTH_REQUIRED);
        let is_listing = chat.is_listing() && chat.past_problem().is_some();
        if is_listing {
            self.list_more(cx);
        } else if chat.is_refused()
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
    pub fn take_unsent(&mut self) -> Option<(String, Vec<Picture>)> {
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
            subagents: false,
            provider: None,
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
