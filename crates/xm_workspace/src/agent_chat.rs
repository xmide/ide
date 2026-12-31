//! A chat of a window with a coding agent: who starts the agent, hears it, and ends it.
//!
//! [`AgentChat`] owns the `Sessions` of the agent. What the agent says is taken in on this
//! thread, many pieces at a time but never for long, and whoever draws the chat
//! (`agents_panel.rs`) observes the entity.
//!
//! - The user is asked whether agents may work in the folder before the agent is started
//!   ([`Workspace::ask_agent_trust`], decision-123). Whether they still may is looked at before
//!   the agent is told of the folder, before each prompt, and when an answer about a folder
//!   changes: an agent at work is then ended.
//! - Each chat has an agent process of its own, also where a window has several
//!   (`agent_chats.rs`): the end of one, or its being slow, is of no other (decision-140).
//! - What the agent asks, permission for something, to open a page or to fill in a form, waits for
//!   the user (`agent_question.rs`). Stopping it and leaving the chat answer that as cancelled.
//! - What it is paid by, its own account or a key of the user, is in `agent_chat/paid_by.rs`.
//!   Which chats of before were paid by one is in `agent_chat/paid_before.rs`.
//! - What xmide asks before one of its tools does something for the agent is in
//!   `agent_chat/deeds.rs`.
//! - Signing in to it and out is in `agent_chat/account.rs`, and its subagents are in
//!   `agent_chat/children.rs`. The files that they edited are in `agent_chat/edited.rs`, and the
//!   chats of before that it keeps in `agent_chat/past.rs`.
//! - An agent that is left is told to end, and kept until it has. When the window closes or the
//!   application quits, those that are left are ended by force, all at the same time: none outlives
//!   them.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::mem::discriminant;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use async_channel::Receiver;
use gpui::{AppContext, Context, SharedString, Task, WeakEntity};
use xm_agents::{
    AUTH_REQUIRED, AddressKind, Agent, AgentCommands, AgentEvent, AgentSpec, Asked, AuthWork,
    Change, Content, Elicitation, ElicitationAnswer, ElicitationId, EntryKind, Exit, Failure,
    Filled, News, OptionId, Options, Permission, PermissionId, Picture, Provider, QUOTA_EXCEEDED,
    Quota, Session, SessionKey, SessionState, Sessions, StopReason, ToolCall, ToolContent, Usage,
};
use xm_markdown::harmless;

use crate::agent_changes::without_escapes;
use crate::agent_messages::words;
use crate::agent_tools::show_the_door;
use crate::agent_trust::AgentsAsked;
use crate::shown_folder::{folder_name, shortened};
use crate::{AgentKey, AgentTrust, Agents, NoLaunch, Workspace};
use paid_by::PaidBy;

mod account;
mod beside;
mod by_itself;
mod children;
mod connectors;
mod deeds;
mod edit;
mod edited;
mod given;
mod in_terminal;
mod leaving;
mod listed;
mod paid_before;
mod paid_by;
mod past;
mod project_commands;
mod project_rules;
mod project_servers;
mod there_and_back;

pub(crate) use account::Login;
pub(crate) use children::{DESCRIPTION_LENGTH, FAILED, Heading, NAME_LENGTH, Name, Subagent};
use connectors::Looked;
pub(crate) use connectors::{
    ADDRESS_SECRET, LARGEST_SECRET, MOST_CONNECTORS, WhyNotGiven, check_secret, secret_names,
    secret_owner, secrets_saved_for,
};
pub(crate) use edit::{Edit, ToEdit};
pub(crate) use edited::EditedFile;
pub(crate) use given::Sent;
pub(crate) use in_terminal::{Ended, InTerminal, ended_by_force};
pub(crate) use paid_by::{
    KEY_SECRET, NO_KEY_AND_FAR, OR, check_key, given_as, key_owner, key_saved_for, not_accepted,
    offered,
};
pub(crate) use past::{Aim, PastRow, title_of};
pub use project_commands::ProjectCommands;
pub use project_rules::ProjectRules;
pub(crate) use project_rules::Told as ToldRules;
pub(crate) use project_servers::forget_answers;
#[cfg(test)]
pub(crate) use project_servers::forget_run;
pub(crate) use there_and_back::Away;

/// How long what the agent says is taken in before others have their turn on this thread.
const TURN: Duration = Duration::from_millis(5);

/// How much is kept of what the agent printed last, in bytes.
const PRINTED: usize = 4 * 1024;

/// How long an agent may take to be ready before the user is told that it does not answer.
const LATE: Duration = Duration::from_secs(10);

/// How much is shown of what an agent says of what went wrong, in letters.
const SAID: usize = 600;

/// How much of an answer is kept to be shown with the tool call, in letters.
const ANSWER: usize = 200;

/// How the chat is going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChatState {
    /// The user is asked whether agents may work in the folder.
    Asking,
    Starting,
    /// It takes a prompt.
    Ready,
    Working,
    /// It was told to stop what it does, and has not yet.
    Stopping,
    /// The agent failed or ended: [`Chat::problem`] says why.
    Over,
}

/// What went wrong, or is to be known.
#[derive(Clone)]
pub(crate) struct Problem {
    /// In the words of xmide.
    pub text: String,
    /// In those of the agent, if it said something. They can read as ours, so they are drawn
    /// apart.
    pub said: Option<String>,
}

impl Problem {
    /// With what the agent `said`, in one line and not all of it if it is long.
    pub fn said(text: String, said: &str) -> Self {
        // As much as is looked at: it can be of megabytes.
        let start: String = said.chars().take(4 * SAID).collect();
        let words: Vec<&str> = start.split_whitespace().collect();
        let said = shortened(&harmless(&words.join(" ")), SAID);
        Self {
            text,
            said: (!said.is_empty()).then_some(said),
        }
    }
}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        Self { text, said: None }
    }
}

/// An agent that was started.
struct Running {
    /// That of its chat.
    number: u64,
    agent: AgentKey,
    sessions: Sessions,
    /// What was started, but for the provider of models.
    spec: AgentSpec,
    /// `None` until the agent is ready and the folder was looked at again.
    key: Option<SessionKey>,
    has_exited: bool,
    /// When it was asked last for its past chats, and whether it is to be asked for them again.
    listed_at: Option<Instant>,
    looks_again: bool,
}

/// The conversation with one agent, from when it is chosen until the user leaves it.
pub(crate) struct Chat {
    /// Its own among those of the window.
    pub number: u64,
    pub agent: AgentKey,
    pub name: SharedString,
    /// Where the agent works. From when it is trusted, where the folder really is.
    pub folder: PathBuf,
    /// What the agent is asked for.
    aim: Aim,
    running: Option<Running>,
    /// Whether the agent takes long to answer what it was asked last to go on, and how many times
    /// it was.
    is_late: bool,
    waits: usize,
    /// Whether a prompt waits for the folder to be looked at.
    is_sending: bool,
    /// What went wrong that the session does not know.
    problem: Option<String>,
    /// The end of what the agent printed.
    printed: String,
    /// What the user answered last to what was asked of a tool call, by its session, which can be that
    /// of a subagent, and its entry there. One is forgotten when the entry says something else than what
    /// was answered.
    pub answers: HashMap<(SessionKey, usize), Answer>,
    /// The entries before this one are of a prompt that failed: what is unfinished in them
    /// stays so.
    failed_before: usize,
    login: Login,
    /// How many times the agent had refused something for that when they last signed in.
    refused_before: usize,
    /// The user signed in from another chat while they were at it in this one, or while its agent
    /// had something to answer, which it may still refuse.
    is_in_elsewhere: bool,
    /// How many times the agent has signed the user in.
    pub sign_ins: usize,
    subagents: children::Subagents,
    edited: edited::Edited,
    given: given::Given,
    past_rows: Vec<PastRow>,
    connectors: connectors::Connectors,
    deeds: deeds::Deeds,
    /// What makes its session, once the agent is ready, or looks for its key before that is started.
    /// It stops with the chat.
    making: Option<Task<()>>,
    paid_by: paid_by::PaidBy,
    /// The sessions of its agent of which it was written that they are paid by a key.
    noted: HashSet<String>,
    /// What is said of others at work in its folder, and of which it was said (`beside.rs`).
    beside: Option<String>,
    said_beside: HashSet<beside::Other>,
    listed: listed::Listed,
    begun: edit::Begun,
    /// How far it is with going on in a terminal, and what is known since it came back.
    gone: Option<there_and_back::Gone>,
    came_back: Option<there_and_back::CameBack>,
    /// Whether the user saw in it what the agent does without asking.
    is_unasked_shown: bool,
    /// What the user can be told of the rules of the project, until they know it.
    untold_rules: Option<project_rules::Untold>,
    /// As if more had been said in it than is kept.
    #[cfg(test)]
    pub seems_full: bool,
}

/// What the user answered to a request.
#[derive(Clone)]
pub(crate) struct Answer {
    /// In the words of the agent.
    pub name: SharedString,
    /// What it was the answer to ([`about`]).
    about: (u64, Option<u64>),
}

/// The tool call that an entry of a session is.
pub(crate) fn tool_call(session: &Session, entry: usize) -> Option<&ToolCall> {
    match session.conversation().entries().get(entry)?.kind() {
        EntryKind::ToolCall(call) => Some(call),
        _ => None,
    }
}

/// What a tool call says that it is about: its title, its kind and what the tool is given; and
/// the changes to files, if it has any, as what comes out of the tool takes their place.
fn about(call: &ToolCall, hash: &RandomState) -> (u64, Option<u64>) {
    let mut all = hash.build_hasher();
    (&call.title, discriminant(&call.kind)).hash(&mut all);
    for it in &call.input {
        (&it.name, &it.text, it.is_whole).hash(&mut all);
    }
    let changes = call.content.iter().filter_map(|it| match it {
        ToolContent::Diff { path, old, new } => Some((path, old, new)),
        ToolContent::Content(_) | ToolContent::Session(_) | ToolContent::Terminal(_) => None,
    });
    let changes: Vec<_> = changes.collect();
    let of_changes = (!changes.is_empty()).then(|| hash.hash_one(changes));
    (all.finish(), of_changes)
}

/// A place for a chat in a window, and the chat if there is one.
pub(crate) struct AgentChat {
    workspace: WeakEntity<Workspace>,
    chat: Option<Chat>,
    /// The chat that went on in a terminal, while that is opened here again.
    before: Option<Box<Chat>>,
    /// Agents that were told to end and have not yet.
    leaving: Vec<Running>,
    last_number: u64,
    /// See [`Self::take_unsent`].
    pub(crate) unsent: Option<(String, Vec<Picture>)>,
    /// Whether the user is asked something before what waited for the agent is sent
    /// (`agent_waiting.rs`).
    pub(crate) is_message_asked: bool,
    /// What asks the user whether to sign out.
    asked_out: Option<account::AskedOut>,
    /// Whether the user is asked whether to delete a chat of before.
    is_past_asked: bool,
    /// Why there is no chat, if the user should know.
    pub notice: Option<String>,
    /// What the user said for a chat alone that is not there, as agents may not work in the folder:
    /// it is still for the next one with that agent.
    pub not_begun: Option<(AgentKey, Option<String>)>,
    /// The version of the index of the project that this window told of last.
    pub(crate) files_version: u64,
}

impl Chat {
    pub fn session(&self) -> Option<&Session> {
        let running = self.running.as_ref()?;
        running.sessions.get(running.key?)
    }

    pub fn state(&self) -> ChatState {
        if self.problem.is_some() || self.gone.is_some() {
            return ChatState::Over;
        }
        if self.running.is_none() {
            return match self.is_key_looked_for() {
                true => ChatState::Starting,
                false => ChatState::Asking,
            };
        }
        let Some(session) = self.session() else {
            return ChatState::Starting;
        };
        match session.state() {
            SessionState::Starting => ChatState::Starting,
            SessionState::Failed | SessionState::Ended => ChatState::Over,
            _ if session.is_cancelling() => ChatState::Stopping,
            // The question stays, and the agent has ended its turn: the user can go on.
            _ if Self::is_only_asked_by_xmide(session) => ChatState::Ready,
            SessionState::Working | SessionState::WaitingForUser => ChatState::Working,
            SessionState::Idle if self.is_choosing_again() => ChatState::Starting,
            SessionState::Idle => ChatState::Ready,
        }
    }

    /// Whether what its agent does without asking has a place in it, if the user does not know it: in
    /// one that is new, until they write. Also while the agent starts: there is time to read then.
    pub fn is_to_tell_unasked(&self) -> bool {
        let is_new = matches!(self.aim, Aim::New) && !self.are_connectors_said();
        is_new && matches!(self.state(), ChatState::Starting | ChatState::Ready)
    }

    /// The session, once the agent has made it and until it is over.
    fn going(&self) -> Option<&Session> {
        let is_going = !matches!(self.state(), ChatState::Starting | ChatState::Over);
        self.session().filter(|_| is_going)
    }

    /// What can be chosen in the session, while there is one.
    pub fn options(&self) -> Option<&Options> {
        self.going().map(Session::options)
    }

    /// What the agent does for a prompt that starts with `/`, while there is a session.
    pub fn commands(&self) -> Option<&AgentCommands> {
        self.going().map(Session::commands)
    }

    /// Whether the agent takes pictures, once it said what it takes.
    pub fn takes_pictures(&self) -> Option<bool> {
        let details = self.running.as_ref()?.sessions.agent().details()?;
        Some(details.supports("promptCapabilities.image"))
    }

    /// How full the context of the session is and what it cost, while there is one.
    pub fn usage(&self) -> Option<&Usage> {
        self.going().map(Session::usage)
    }

    /// How much of what the account allows is used, as the agent of this chat said it. Nothing if a
    /// key is paid, as that does not count for it.
    pub fn quota(&self) -> Option<&Quota> {
        self.going().filter(|_| !self.has_key())?;
        self.running.as_ref()?.sessions.quota()
    }

    /// The session, if what the agent asks in it can be answered.
    fn asking(&self) -> Option<&Session> {
        // When it is ready only xmide can ask something for it.
        let is_going = matches!(self.state(), ChatState::Working | ChatState::Ready);
        self.session().filter(|_| is_going)
    }

    /// What the agent asks permission for and waits for the answer of, in order.
    pub fn asked(&self) -> &[Permission] {
        self.asking().map_or(&[], Session::permissions)
    }

    /// What the agent asks outside the session, as while it signs the user in.
    fn asked_outside(&self) -> impl Iterator<Item = &Elicitation> {
        let running = self.running.iter().filter(|_| self.problem.is_none());
        running.flat_map(|it| it.sessions.asked_outside())
    }

    /// What it asks first, of any kind, itself or for one of its subagents.
    pub fn asked_first(&self) -> Option<Asked<'_>> {
        let outside = self.asked_outside().next().map(Asked::Elicitation);
        let sessions = self.asking().into_iter().chain(self.asking_subagents());
        let first = sessions.filter_map(Session::asked_first);
        outside.into_iter().chain(first).min_by_key(Asked::number)
    }

    /// How many answers it waits for, with its subagents.
    pub fn waiting(&self) -> usize {
        let sessions = self.asking().into_iter().chain(self.asking_subagents());
        sessions.map(Session::waiting).sum::<usize>() + self.asked_outside().count()
    }

    /// Why it is over, how the last prompt ended if not as it should, or that the agent does not
    /// answer.
    pub fn problem(&self) -> Option<Problem> {
        if let Some(problem) = &self.problem {
            return Some(problem.clone().into());
        }
        match self.away() {
            Some(Away::Failed(why)) => return Some(why.clone()),
            Some(_) => return None,
            None => {}
        }
        if let Some(waits) = self.waits_for_keychain() {
            return Some(waits.into());
        }
        // It may wait for the user.
        let is_late = self.is_late && self.state() == ChatState::Starting;
        if is_late && self.waiting() == 0 && self.is_waited_for() {
            // Also while it says all that was said.
            if self.is_loading() {
                let late = format!(
                    "{} is still opening this chat. You can wait, or leave it with the cross above.",
                    self.name
                );
                return Some(late.into());
            }
            let late = format!(
                "{} has not answered in {} seconds. It is still waited for, and you can leave it \
                 with the cross above.",
                self.name,
                LATE.as_secs()
            );
            return Some(late.into());
        }
        let session = self.session()?;
        // The list is gone, and what was asked of it is said nowhere else.
        let unanswered = self.unanswered(false).map(|it| format!(" {it}"));
        let unanswered = unanswered.unwrap_or_default();
        if let Some(failure) = session.failure() {
            let edit = self.begins_from();
            let copy = edit.map(Edit::copy_in_words);
            let what = match (copy, self.is_of_before()) {
                (Some((what, _)), true) => what,
                (None, true) => "open this chat",
                (_, false) => "start a session",
            };
            let mut problem = self.failed(failure, what);
            if let Some((_, how_it_is)) = copy {
                problem.text += &format!(" {how_it_is}");
            }
            problem.text += &unanswered;
            return Some(problem);
        }
        if session.state() == SessionState::Ended {
            return Some(format!("{} has ended.{unanswered}", self.name).into());
        }
        if self.is_full() {
            let full = match self.is_of_before() {
                true => {
                    "This chat is longer than what xmide can show: its end is missing, and you \
                     cannot go on in it here."
                }
                false => "This chat is full, and what comes is not kept: start another.",
            };
            return Some(full.to_owned().into());
        }
        let last = session.last_answer();
        // Also when the prompt was answered, before Stop or all the same.
        if matches!(last, None | Some(Ok(StopReason::EndTurn)))
            && session.was_stopped()
            && self.may_subagents_go_on()
            && self.state() == ChatState::Ready
        {
            return Some(self.stopped().into());
        }
        let ended = match last? {
            Err(error) if error.code == QUOTA_EXCEEDED => {
                let running = self.running.as_ref()?;
                let at = running.key.and_then(|it| running.sessions.goes_on(it));
                let is_written = self.refused_prompt(QUOTA_EXCEEDED).is_some();
                let when = crate::agent_quota::refused(at, is_written, &crate::agent_quota::now());
                let text = format!(
                    "{} refused the prompt: the quota of {} is used up. {when}",
                    self.name,
                    self.whose_quota()
                );
                return Some(Problem::said(text, &error.to_string()));
            }
            Err(error) => {
                if let Some(problem) = self.refused_with_key(error) {
                    return Some(problem);
                }
                let text = format!("{} did not answer the prompt.", self.name);
                return Some(Problem::said(text, &error.to_string()));
            }
            Ok(StopReason::Other(reason)) => {
                let text = "It stopped, for a reason that xmide does not know.";
                return Some(Problem::said(text.into(), reason));
            }
            Ok(StopReason::EndTurn) => return None,
            Ok(StopReason::Cancelled) => return Some(self.stopped().into()),
            Ok(StopReason::MaxTokens) => "It stopped: the answer is as long as it may be.",
            Ok(StopReason::MaxTurnRequests) => {
                "It stopped: it did as many steps as it may for one prompt."
            }
            Ok(StopReason::Refusal) => {
                "The agent refuses to go on, and will not remember this prompt."
            }
        };
        Some(ended.to_owned().into())
    }

    /// Whether there is no room for more, nor for the end of what was said before.
    pub fn is_full(&self) -> bool {
        #[cfg(test)]
        if self.seems_full {
            return true;
        }
        self.session().is_some_and(|it| it.conversation().is_full())
    }

    /// That the agent did not do `what`.
    fn failed(&self, failure: &Failure, what: &str) -> Problem {
        if let Some(problem) = self.failed_with_key(failure) {
            return problem;
        }
        let name = &self.name;
        match failure {
            Failure::Refused(error) => {
                let mut text = format!("{name} did not {what}.");
                if error.code == AUTH_REQUIRED {
                    text += match self.ways_in().is_empty() {
                        true => {
                            " Sign in to it with its own command in a terminal, and start it again."
                        }
                        false => " Sign in to it first.",
                    };
                }
                Problem::said(text, &error.to_string())
            }
            // The error has what the agent answered to the greeting, if that is what it was.
            Failure::AgentEnded(exit) => {
                let how = Exit {
                    error: None,
                    left: None,
                    ..exit.clone()
                };
                let error = exit.error.as_deref().unwrap_or_default();
                Problem::said(format!("{name}: the agent {how}."), error)
            }
            Failure::Broken(_) | Failure::Disconnected => format!("{name}: {failure}.").into(),
        }
    }

    /// Whether [`Self::problem`] is one, and not only something to know.
    pub fn is_wrong(&self) -> bool {
        let answer = self.session().and_then(Session::last_answer);
        self.state() == ChatState::Over || matches!(answer, Some(Err(_)))
    }

    /// The end of what the agent printed, without what gives it colours, and without the secrets of
    /// its connectors.
    pub fn printed(&self) -> String {
        let printed = without_escapes(&self.printed);
        let printed = match &self.running {
            Some(running) => running.sessions.without_secrets(&printed),
            None => printed,
        };
        printed.trim().to_owned()
    }

    #[cfg(test)]
    pub fn sessions(&self) -> Option<&Sessions> {
        Some(&self.running.as_ref()?.sessions)
    }

    #[cfg(test)]
    pub fn process_id(&self) -> Option<u32> {
        let running = self.running.as_ref()?;
        Some(running.sessions.agent().process_id())
    }

    /// Whether what is unfinished in this entry will stay so.
    pub fn is_given_up(&self, entry: usize) -> bool {
        entry < self.failed_before
    }

    fn print(&mut self, text: &str) {
        self.printed.push_str(text);
        if self.printed.len() > 2 * PRINTED {
            let mut from = self.printed.len() - PRINTED;
            while !self.printed.is_char_boundary(from) {
                from += 1;
            }
            from += self.printed[from..].find('\n').unwrap_or_default();
            // It can have many lines, and a line can be longer than all that is kept.
            if let Some(running) = &self.running {
                from = running.sessions.after_secret(&self.printed, from);
            }
            self.printed.drain(..from);
        }
    }

    /// What the entry of a tool call of a session is about now.
    fn about(&self, key: SessionKey, entry: usize) -> Option<(u64, Option<u64>)> {
        let session = self.running.as_ref()?.sessions.get(key)?;
        Some(about(tool_call(session, entry)?, self.answers.hasher()))
    }

    /// Forgets the answer that is shown with an entry of a session if the entry is about something else
    /// now: it would seem to be the answer to that.
    fn check_answer(&mut self, key: SessionKey, entry: usize) {
        let Some(answer) = self.answers.get(&(key, entry)) else {
            return;
        };
        let (all, changes) = answer.about;
        let is_same = self.about(key, entry).is_some_and(|(now, its_changes)| {
            now == all && (its_changes.is_none() || its_changes == changes)
        });
        if !is_same {
            self.answers.remove(&(key, entry));
        }
    }

    /// What is done as soon as the agent said something.
    fn react(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };
        // One that ends before it has a session: made now, it says why and nothing is sent.
        if running.key.is_none() && running.has_exited && self.problem.is_none() {
            running.key = Some(running.sessions.create(&self.folder));
            self.making = None;
        }
        let Some(key) = running.key else {
            return;
        };
        if let Some(session) = running.sessions.get(key)
            && matches!(session.last_answer(), Some(Err(_)))
        {
            self.failed_before = session.conversation().entries().len();
        }
        self.choose_again();
    }
}

impl AgentChat {
    pub fn new(workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        // An answer about a folder is another.
        cx.observe_global::<AgentsAsked>(Self::look_at_trust)
            .detach();
        Self::join_all(cx);
        cx.observe_global::<in_terminal::InTerminals>(|this, cx| {
            this.look_if_over(cx);
            cx.notify();
        })
        .detach();
        let agents = Agents::global(cx);
        cx.observe(&agents, |this, _, cx| {
            this.follow_agent(cx);
            // Its tools may be switched off now.
            this.look_at_deeds(cx);
        })
        .detach();
        // Quitting drops nothing. The first that hears of it ends them all.
        cx.on_app_quit(|this, cx| {
            this.end_all(cx);
            async {}
        })
        .detach();
        Self {
            workspace,
            chat: None,
            before: None,
            leaving: Vec::new(),
            last_number: 0,
            unsent: None,
            is_message_asked: false,
            asked_out: None,
            is_past_asked: false,
            notice: None,
            not_begun: None,
            files_version: 0,
        }
    }

    /// The chat that is seen. While one is opened again that was in a terminal, it is as it was: until
    /// its agent has opened it, or it is to be known what that waits for.
    pub fn chat(&self) -> Option<&Chat> {
        let is_quiet = |it: &Chat| it.waiting() == 0 && it.problem().is_none();
        let before = self.before.as_deref();
        let before = before.filter(|_| self.chat.as_ref().is_none_or(is_quiet));
        before.or(self.chat.as_ref())
    }

    /// The user sees what the agent does without asking: it is known once they write.
    pub fn shows_unasked(&mut self) {
        if let Some(chat) = &mut self.chat {
            chat.is_unasked_shown = true;
        }
    }

    /// The user can read what rules the project has.
    pub fn shows_rules(&mut self) {
        if let Some(chat) = &mut self.chat {
            chat.shows_rules();
        }
    }

    /// The one that is opened again, or else the one there is.
    #[cfg(test)]
    pub fn coming(&self) -> Option<&Chat> {
        self.chat.as_ref()
    }

    /// Whether all in each chat that was left was told to stop.
    #[cfg(test)]
    pub fn left_nobody_at_work(&self) -> bool {
        let session = |it: &Running| it.sessions.get(it.key?).map(Session::was_stopped);
        !self.leaving.is_empty() && self.leaving.iter().all(|it| session(it) == Some(true))
    }

    /// Whether every agent that was left has ended.
    pub fn is_alone(&self) -> bool {
        self.leaving.is_empty()
    }

    /// Leaves the chat there is, and starts one with `agent` in the folder of the window, once
    /// the user lets agents work there: a new one, or with the list of those of before.
    pub fn start(&mut self, agent: AgentKey, aim: Aim, cx: &mut Context<Self>) {
        self.leave(cx);
        let agents = Agents::global(cx);
        let name = agents.read(cx).agent(&agent).map(|it| it.name.clone());
        let workspace = self.workspace.upgrade();
        let folder = workspace.as_ref().and_then(|it| {
            let project = it.read(cx).project()?;
            Some(project.entry(project.root()).path().to_path_buf())
        });
        let (Some(name), Some(workspace), Some(folder)) = (name, workspace, folder) else {
            return;
        };
        let asked = workspace.update(cx, |it, cx| it.ask_agent_trust(&folder, cx));
        self.last_number += 1;
        let number = self.last_number;
        self.chat = Some(Chat {
            number,
            agent,
            name,
            folder,
            aim,
            running: None,
            is_late: false,
            waits: 0,
            is_sending: false,
            problem: None,
            printed: String::new(),
            answers: HashMap::new(),
            failed_before: 0,
            login: Login::None,
            refused_before: 0,
            is_in_elsewhere: false,
            sign_ins: 0,
            subagents: children::Subagents::default(),
            edited: edited::Edited::default(),
            given: given::Given::default(),
            past_rows: Vec::new(),
            connectors: connectors::Connectors::default(),
            deeds: deeds::Deeds::default(),
            making: None,
            paid_by: PaidBy::Account,
            noted: HashSet::new(),
            beside: None,
            said_beside: HashSet::new(),
            listed: listed::Listed::default(),
            begun: edit::Begun::default(),
            gone: None,
            came_back: None,
            is_unasked_shown: false,
            untold_rules: None,
            #[cfg(test)]
            seems_full: false,
        });
        self.follow_agent(cx);
        cx.spawn(async move |this, cx| {
            let trust = asked.recv().await.unwrap_or(AgentTrust::NotAsked);
            let _ = this.update(cx, |this, cx| this.answered(number, trust, cx));
        })
        .detach();
        cx.notify();
    }

    /// The same agent again, in a new conversation. One of before is in its list, which is of the
    /// agent that runs: that is asked for again. If the agent is gone the chat stays and says so.
    ///
    /// What it is paid by is what is chosen for the agent now. What the user said for the chat alone
    /// counts again if nothing was said in it, or if they signed in to its own account for that.
    pub fn start_again(&mut self, cx: &mut Context<Self>) {
        let agents = Agents::global(cx);
        if let Some(chat) = &self.chat {
            if agents.read(cx).agent(&chat.agent).is_none() {
                return self.say_gone(cx);
            }
            let aim = match chat.is_of_before() {
                // The same again, as nothing was said in it.
                _ if chat.is_begun_again() => chat.aim.clone(),
                true => Aim::Past,
                false => Aim::New,
            };
            // A list has nothing that was said.
            let is_same = chat.aim == Aim::Past || aim != Aim::Past && chat.is_fresh();
            let is_own = matches!(chat.paid_by, PaidBy::AccountHere) && chat.login == Login::Done;
            let said = chat.paid_by.said().filter(|_| is_same || is_own);
            let (agent, said) = (chat.agent.clone(), said.map(|it| it.map(str::to_owned)));
            match said {
                Some(provider) => self.start_paid_by(agent, aim, provider.as_deref(), cx),
                None => self.start(agent, aim, cx),
            }
        }
    }

    /// The chat with this number, if it was not left.
    fn chat_mut(&mut self, number: u64) -> Option<&mut Chat> {
        self.chat.as_mut().filter(|it| it.number == number)
    }

    /// The user answered whether agents may work in the folder.
    fn answered(&mut self, number: u64, trust: AgentTrust, cx: &mut Context<Self>) {
        let Some(chat) = self.chat_mut(number) else {
            return;
        };
        match trust {
            AgentTrust::Yes(folder) => {
                chat.folder = folder;
                self.run(None, cx);
            }
            AgentTrust::No | AgentTrust::NotAsked => {
                // What pays for one of before, or for a copy, is nothing for a new one.
                let is_chosen = matches!(chat.aim, Aim::New | Aim::Past);
                let said = chat.paid_by.said().filter(|_| is_chosen);
                let not_begun = said.map(|it| (chat.agent.clone(), it.map(str::to_owned)));
                self.notice = (trust == AgentTrust::No).then(|| {
                    let name = folder_name(&chat.folder);
                    format!("You did not let agents work in {name}. Choose one to be asked again.")
                });
                self.not_begun = not_begun;
                self.chat = None;
            }
        }
        self.look_if_back(cx);
        cx.notify();
    }

    /// Starts the agent of the chat, whose folder is trusted. It is told of the folder when it is
    /// ready ([`Self::make_session`]). Here and not on another thread,
    /// as a language server is: it takes some milliseconds, and an agent is so never on its
    /// way when the application quits.
    ///
    /// If a key is chosen for it, it is not started without: that is looked for first, and this is
    /// called again with the `provider` that has it.
    fn run(&mut self, provider: Option<Provider>, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        let agents = Agents::global(cx);
        let (send, news) = async_channel::unbounded();
        if provider.is_none() {
            agents.update(cx, |it, cx| {
                it.read_provider(&chat.agent, cx);
                it.read_told_unasked(&chat.agent, cx);
            });
        }
        let spec = agents.read(cx).launch(&chat.agent, &chat.folder);
        let chosen = agents.read(cx).provider(&chat.agent);
        // Its own account is worth no word where it is what is chosen anyway. In the list it is, as
        // those of before are opened with it then.
        let is_said = chosen.is_some() || chat.aim == Aim::Past;
        if match chat.paid_by {
            PaidBy::Account => true,
            PaidBy::AccountHere => !is_said,
            PaidBy::Key(_) => false,
        } {
            chat.paid_by = PaidBy::of(chosen);
        }
        if chat.has_key() && provider.is_none() && spec.is_ok() {
            return self.look_for_key(cx);
        }
        let is_gone = matches!(spec, Err(NoLaunch::Gone));
        let spec = spec.map_err(|error| match error {
            // The chat says why.
            NoLaunch::Gone => format!("{} was not started.", chat.name),
            _ => format!("{}: {error}.", chat.name),
        });
        let started = spec.and_then(|spec| {
            let send = move |news| drop(send.try_send(news));
            let paid = AgentSpec {
                provider,
                ..spec.clone()
            };
            let mut sessions = Sessions::start(&paid, send).map_err(|error| error.to_string())?;
            show_the_door(&mut sessions, cx);
            Ok((spec, sessions))
        });
        let (spec, sessions) = match started {
            Ok(started) => started,
            Err(problem) => {
                chat.problem = Some(problem);
                if is_gone {
                    self.say_gone(cx);
                }
                return;
            }
        };
        let number = chat.number;
        chat.running = Some(Running {
            number,
            agent: chat.agent.clone(),
            key: None,
            sessions,
            spec,
            has_exited: false,
            listed_at: None,
            looks_again: false,
        });
        self.expect_answer(number, cx);
        self.look_for_new_version(cx);
        cx.spawn(async move |this, cx| {
            while let Ok(first) = news.recv().await {
                let heard = this.update(cx, |this, cx| this.hear(number, first, &news, cx));
                if heard.is_err() {
                    return;
                }
                // Back in the queue of this thread, behind what waits there, as a frame.
                cx.background_spawn(async {}).await;
            }
        })
        .detach();
    }

    /// Takes in what the agent of the chat with this number said, `first` and what is there
    /// after it.
    fn hear(&mut self, number: u64, first: News, news: &Receiver<News>, cx: &mut Context<Self>) {
        let mut chat = self.chat.as_mut().filter(|it| it.number == number);
        let asked = chat.as_ref().map_or(Vec::new(), |it| it.asked_before());
        let running = match &mut chat {
            Some(chat) => chat.running.as_mut(),
            None => self.leaving.iter_mut().find(|it| it.number == number),
        };
        let Some(running) = running else {
            return;
        };
        let started = Instant::now();
        let (mut printed, mut is_ready) = (String::new(), false);
        let mut wanted = Vec::new();
        let mut next = Some(first);
        while let Some(it) = next {
            match running.sessions.receive(it) {
                Some(AgentEvent::Stderr(text)) => printed.push_str(&text),
                Some(AgentEvent::BrokenLine { line, .. }) => printed.extend([&*line, "\n"]),
                Some(AgentEvent::Ready) => is_ready = true,
                Some(AgentEvent::Exited(_)) => running.has_exited = true,
                _ => {}
            }
            next = match started.elapsed() < TURN {
                true => news.try_recv().ok(),
                false => None,
            };
        }
        let is_over = running.has_exited;
        match chat {
            Some(chat) => {
                if is_over {
                    chat.deeds = deeds::Deeds::default();
                }
                chat.print(&printed);
                chat.react();
                // What the agent asked of the tools it was lent (decision-127).
                if let Some(running) = &mut chat.running {
                    let (agent, sessions) = (&running.agent, &mut running.sessions);
                    let of = (cx.entity_id(), number);
                    let later = self
                        .workspace
                        .update(cx, |it, cx| it.answer_agent_tools(agent, sessions, of, cx));
                    let (later, deeds) = later.unwrap_or_default();
                    wanted = deeds;
                    for asked in later {
                        cx.spawn(async move |this, cx| {
                            let known = asked.known.await;
                            let _ = this.update(cx, |this, cx| {
                                let workspace = this.workspace.clone();
                                let running = this.chat_mut(number)?.running.as_mut()?;
                                let (agent, sessions) = (&running.agent, &mut running.sessions);
                                let answer = |it: &mut Workspace, cx: &mut Context<Workspace>| {
                                    let known = (asked.id, known);
                                    it.answer_agent_later(agent, sessions, of, known, cx)
                                };
                                let wanted = workspace.update(cx, answer).ok()?;
                                this.ask_first(wanted.into_iter().collect(), cx);
                                Some(())
                            });
                        })
                        .detach();
                    }
                    if let Some(why) = sessions.take_tools_problem() {
                        let text =
                            format!("{} has no tools from xmide in this chat: {why}.", chat.name);
                        crate::agent_terminal::tell(crate::NotificationLevel::Warning, text, cx);
                    }
                    if sessions.take_refused_tools() {
                        // It can also be another program of the user that read the secret.
                        let name = &chat.name;
                        let text = format!(
                            "A program came for the tools that xmide lends {name} in this chat, and \
                             was not let in: {name} did not start it, or what started it has ended."
                        );
                        crate::agent_terminal::tell(crate::NotificationLevel::Warning, text, cx);
                    }
                    let session = running.key.and_then(|it| sessions.get(it));
                    if let Some(starts) = session.and_then(Session::starts_tools) {
                        Agents::global(cx).update(cx, |it, cx| {
                            it.set_starts_tools(agent, &running.spec, starts, cx);
                        });
                    }
                    if is_ready {
                        let takes = sessions.takes_tools();
                        let details = sessions.agent().details();
                        let web = details.is_some_and(|it| AddressKind::Http.is_taken_by(it));
                        Agents::global(cx).update(cx, |it, cx| {
                            it.set_takes_tools(agent, &running.spec, takes, cx);
                            it.set_takes_addresses(agent, &running.spec, web, cx);
                        });
                    }
                    if let Some(kinds) = sessions.take_provider_kinds() {
                        Agents::global(cx).update(cx, |it, cx| {
                            it.set_takes_providers(agent, &running.spec, kinds, cx);
                        });
                    }
                }
                let sessions = chat.running.as_mut().map(|it| &mut it.sessions);
                let (changes, done, said) = sessions
                    .map(|it| (it.take_changes(), it.take_auth_done(), it.take_auth_said()))
                    .unwrap_or_default();
                if chat.take_changes(&changes) || !printed.is_empty() {
                    cx.notify();
                }
                for it in asked.iter().filter_map(|it| chat.refused(it)) {
                    crate::agent_terminal::tell(crate::NotificationLevel::Warning, it, cx);
                }
                if let Some(said) = said {
                    self.keep_signed_in(said, cx);
                }
                if changes.contains(&Change::Auth) {
                    self.follow_accounts(cx);
                }
                if done == Some(AuthWork::SigningIn) {
                    self.signed_in(cx);
                }
                self.look_at_edited(cx);
                self.note_payer(cx);
                match done {
                    Some(work) => self.tell_account(work, cx),
                    None => self.go_on_if_in(cx),
                }
                self.write_what_the_quota_refused();
                if is_ready || done.is_some() {
                    // The panel and the Agents screen say it. After signing out too: a key in a
                    // variable of the agent is another way to be signed in.
                    self.ask_auth_status();
                }
                if is_ready {
                    self.make_session(number, cx);
                }
            }
            None => {
                self.leaving.retain(|it| !it.has_exited);
                // What it had open can be used now.
                cx.notify();
            }
        }
        self.ask_first(wanted, cx);
        self.open_there(cx);
        self.look_if_back(cx);
    }

    /// Asks the agent for its session once it is ready, or for the list of those of before, if the
    /// folder is still trusted: it may have taken long since the user was asked.
    fn make_session(&mut self, number: u64, cx: &mut Context<Self>) {
        let Some(folder) = self.chat_mut(number).map(|it| it.folder.clone()) else {
            return;
        };
        if self.asks_to_copy(number, cx) {
            return;
        }
        let workspace = self.workspace.clone();
        let connectors = self.look_for_connectors(number, cx);
        let making = cx.spawn(async move |this, cx| {
            let looked = connectors.await;
            // After them: the keychain may have asked the user something, for minutes.
            let trust = workspace.read_with(cx, |it, cx| it.agent_trust(&folder, cx));
            let Ok(trust) = trust else {
                return;
            };
            let trust = trust.await;
            let _ = this.update(cx, |this, cx| {
                this.keep_if_trusted(number, &trust, cx);
                let Looked {
                    servers,
                    not_given,
                    meta,
                    untold_rules,
                } = match looked {
                    Ok(it) => it,
                    Err(why) => return this.stop_before_session(number, why, cx),
                };
                if let Some(chat) = this.chat_mut(number).filter(|it| it.problem.is_none())
                    && let Some(running) = &mut chat.running
                    && running.key.is_none()
                {
                    running.key = running.ask_for(&chat.aim, &folder, servers, meta, cx);
                    chat.untold_rules = untold_rules;
                    // After it, as an agent may do one thing after the other.
                    running.sessions.ask_provider_kinds();
                    let cannot = match &chat.aim {
                        Aim::Edit(edit) => Some(edit.copy_in_words()),
                        Aim::Open(_) => Some(("open the chat", "It is as it was.")),
                        Aim::New | Aim::Past => None,
                    };
                    if let Some((what, how_it_is)) = cannot.filter(|_| running.key.is_none()) {
                        let problem = format!("{} cannot {what} any more. {how_it_is}", chat.name);
                        chat.problem = Some(problem);
                    }
                    if chat.has_connectors(not_given) {
                        this.expect_answer(number, cx);
                    }
                    cx.notify();
                }
                this.look_if_back(cx);
            });
        });
        if let Some(chat) = self.chat_mut(number) {
            chat.making = Some(making);
        }
    }

    /// There is no chat: the agent, which was asked for nothing yet, would start what it may not.
    fn stop_before_session(&mut self, number: u64, why: String, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat_mut(number).filter(|it| it.problem.is_none()) {
            if let Some(running) = &chat.running {
                running.sessions.agent().end();
            }
            chat.problem = Some(why);
            cx.notify();
        }
        self.look_if_back(cx);
    }

    /// Sends what the user says to the agent, with links to files, if it takes a prompt now and
    /// the folder is still trusted. Whether it was sent.
    pub fn send(&mut self, content: Vec<Content>, cx: &mut Context<Self>) -> Task<bool> {
        let is_ready = |it: &Chat| it.state() == ChatState::Ready && !it.is_full();
        let can = |it: &&mut Chat| is_ready(it) && !it.is_sending;
        let Some(chat) = self.chat.as_mut().filter(can) else {
            return Task::ready(false);
        };
        chat.is_sending = true;
        let (number, folder) = (chat.number, chat.folder.clone());
        let workspace = self.workspace.clone();
        cx.spawn(async move |this, cx| {
            let looked = workspace.read_with(cx, |it, cx| it.agent_trust(&folder, cx));
            let trust = match looked {
                Ok(looked) => looked.await,
                Err(_) => return false,
            };
            let sent = this.update(cx, |this, cx| {
                this.keep_if_trusted(number, &trust, cx);
                let Some(chat) = this.chat_mut(number) else {
                    return false;
                };
                chat.is_sending = false;
                let told_of = chat.is_unasked_shown.then(|| chat.agent.clone());
                let Some(running) = chat.running.as_mut().filter(|_| chat.problem.is_none()) else {
                    return false;
                };
                let key = running.key;
                let sent = key.is_some_and(|key| running.sessions.prompt(key, content));
                if sent {
                    chat.has_told_rules(cx);
                    chat.has_said_connectors();
                    chat.is_used();
                    if let Some(agent) = told_of {
                        Agents::global(cx).update(cx, |it, cx| it.has_told_unasked(&agent, cx));
                    }
                    this.look_beside(cx);
                }
                // What the subagents ask is not refused any more.
                this.refresh(cx);
                sent
            });
            sent.unwrap_or(false)
        })
    }

    /// Answers what the agent of the chat asks with one of the options it gave, by its place
    /// among them. Nothing if it does not ask that any more.
    pub fn answer(&mut self, id: PermissionId, option: usize, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        let subagent = chat.subagent_that(|it| it.permissions().iter().any(|it| it.id == id));
        let (subagent, all) = match subagent {
            Some((key, session)) => (Some(key), session.permissions()),
            None => (None, chat.asked()),
        };
        let asked = all.iter().find(|it| it.id == id);
        let answer = asked.and_then(|it| {
            let about = about(&it.call, chat.answers.hasher());
            Some((it.entry, about, it.options.get(option)?.clone()))
        });
        if let Some((entry, about, option)) = answer
            && let Some(running) = &mut chat.running
            && let Some(key) = subagent.or(running.key)
        {
            running.sessions.answer(key, id, Some(&option.id));
            let name = words(&option.name, ANSWER).into();
            chat.answers.insert((key, entry), Answer { name, about });
            // The entry has what the agent said last, also with another request.
            chat.check_answer(key, entry);
            match subagent {
                Some(_) => self.refresh(cx),
                None => cx.notify(),
            }
        }
    }

    /// Answers a page that the agent of the chat asks to open, or a form. Whether it still waited
    /// for that: only then is the page to be opened.
    pub fn answer_elicitation(
        &mut self,
        id: ElicitationId,
        answer: ElicitationAnswer,
        cx: &mut Context<Self>,
    ) -> bool {
        let asking = self.asking_in(id, cx);
        let was_asked = asking.is_some_and(|(it, key)| it.answer_elicitation(key, id, answer));
        self.refresh(cx);
        was_asked
    }

    /// Sends the agent of the chat the form that it asks for.
    pub fn send_form(&mut self, id: ElicitationId, filled: Filled, cx: &mut Context<Self>) {
        if let Some((sessions, key)) = self.asking_in(id, cx) {
            sessions.fill(key, id, filled);
        }
        self.refresh(cx);
    }

    /// Where this is asked, to be answered. Without a session it is outside them.
    fn asking_in(
        &mut self,
        id: ElicitationId,
        cx: &mut Context<Self>,
    ) -> Option<(&mut Sessions, Option<SessionKey>)> {
        let chat = self.chat.as_mut().filter(|it| it.waiting() > 0)?;
        let has_it = |it: &Session| it.elicitations().iter().any(|it| it.id == id);
        let subagent = chat.subagent_that(has_it).map(|it| it.0);
        let running = chat.running.as_mut()?;
        cx.notify();
        Some((&mut running.sessions, subagent.or(running.key)))
    }

    /// Asks the agent of the chat with this number for another value of an option.
    pub fn set_option(&mut self, number: u64, id: &OptionId, value: &str, cx: &mut Context<Self>) {
        let chat = self.chat_mut(number).filter(|it| it.options().is_some());
        if let Some(running) = chat.and_then(|it| it.running.as_mut())
            && let Some(key) = running.key
        {
            running.sessions.set_option(key, id, value);
            cx.notify();
        }
    }

    /// The user has seen which options changed, or were refused.
    pub fn forget_option_news(&mut self, cx: &mut Context<Self>) {
        if let Some(running) = self.chat.as_mut().and_then(|it| it.running.as_mut())
            && let Some(key) = running.key
        {
            running.sessions.forget_option_news(key);
            cx.notify();
        }
    }

    /// Tells the agent to stop what it does, and what its subagents do.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let running = self.chat.as_ref().and_then(|it| it.running.as_ref());
        if let Some(key) = running.and_then(|it| it.key) {
            self.stop_session(key, cx);
        }
    }

    /// Leaves the chat. Its agent is told to end, and has a moment to.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.notice = self.chat.as_ref().and_then(|it| it.unanswered(true));
        let running = self.chat.take().and_then(|it| it.running);
        if let Some(mut running) = running.filter(|it| !it.has_exited) {
            running.close();
            self.leaving.push(running);
        }
        self.before = None;
        self.follow_accounts(cx);
        cx.notify();
    }

    /// The agents that have not ended: that of the chat, and those that were left.
    fn agents(&self) -> impl Iterator<Item = &Agent> {
        let current = self.chat.iter().filter_map(|it| it.running.as_ref());
        let all = current.chain(&self.leaving).filter(|it| !it.has_exited);
        all.map(|it| it.sessions.agent())
    }

    /// Ends every agent now, those of the other chats too, in whichever window: the application
    /// quits.
    pub(crate) fn end_all(&self, cx: &Context<Self>) {
        let others = self.others(cx);
        let others = others.iter().flat_map(|it| it.read(cx).agents());
        at_once(self.agents().chain(others), Agent::end);
    }

    #[cfg(test)]
    pub fn end(&self) {
        self.agents().for_each(Agent::end);
    }

    /// Looks whether the agent may still work in its folder.
    fn look_at_trust(&mut self, cx: &mut Context<Self>) {
        self.look_and(cx, |_, _| {});
    }

    /// The same, and does `then` once it is known: an agent that may not was stopped.
    fn look_and(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let Some(chat) = self.chat.as_ref().filter(|it| it.running.is_some()) else {
            return;
        };
        let (number, folder) = (chat.number, chat.folder.clone());
        let workspace = self.workspace.clone();
        cx.spawn(async move |this, cx| {
            let looked = workspace.read_with(cx, |it, cx| it.agent_trust(&folder, cx));
            if let Ok(looked) = looked {
                let trust = looked.await;
                let _ = this.update(cx, |this, cx| {
                    this.keep_if_trusted(number, &trust, cx);
                    then(this, cx);
                });
            }
        })
        .detach();
    }

    /// Ends the agent of the chat with this number, unless it may work where it does.
    pub(crate) fn keep_if_trusted(
        &mut self,
        number: u64,
        trust: &AgentTrust,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.chat_mut(number) else {
            return;
        };
        let is_trusted = matches!(trust, AgentTrust::Yes(folder) if *folder == chat.folder);
        let Some(running) = chat.running.as_mut().filter(|it| !it.has_exited) else {
            return;
        };
        if is_trusted || chat.problem.is_some() {
            return;
        }
        chat.making = None;
        chat.deeds = deeds::Deeds::default();
        // Nothing that it asked can be answered any more.
        if let Some(key) = running.key {
            running.sessions.cancel_with_children(key);
        }
        running.sessions.leave_outside();
        running.sessions.take_tools_back();
        running.sessions.agent().end();
        let folder = folder_name(&chat.folder);
        chat.problem = Some(format!(
            "Agents may not work in {folder} any more, so {} was stopped.",
            chat.name
        ));
        // It does not go to a terminal any more. One that is there is ended with its terminal.
        chat.gone = None;
        self.look_if_back(cx);
        cx.notify();
    }
}

/// Does `work` with each at the same time, and returns once all of it is done: to end an agent
/// takes some milliseconds, but up to half a second if its processes take their time to go.
fn at_once<'a, T: Sync + 'a>(all: impl Iterator<Item = &'a T>, work: impl Fn(&T) + Sync) {
    let work = &work;
    thread::scope(|scope| {
        for it in all {
            let started = thread::Builder::new().spawn_scoped(scope, move || work(it));
            // Too many threads: here, then.
            if started.is_err() {
                work(it);
            }
        }
    });
}

impl Workspace {
    /// The folder is left: so are the chats in it.
    pub(crate) fn leave_agent_chats(&mut self, cx: &mut Context<Self>) {
        let chats: Vec<_> = self.all_agent_chats(cx).cloned().collect();
        for chat in chats {
            chat.update(cx, |it, cx| it.leave(cx));
        }
    }

    /// The window closes. What is not there cannot start an agent either, as an answer that
    /// comes now would.
    pub(crate) fn end_agents(&mut self, cx: &mut Context<Self>) {
        let chats: Vec<_> = self.all_agent_chats(cx).cloned().collect();
        let agents = chats.iter().flat_map(|it| it.read(cx).agents());
        at_once(agents, Agent::end);
        for chat in chats {
            chat.update(cx, |it, cx| {
                (it.chat, it.before, it.leaving) = (None, None, Vec::new());
                it.follow_accounts(cx);
            });
        }
        if let Some(terminals) = self.terminal_panel() {
            terminals.update(cx, |it, cx| it.end_agents(cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn what_takes_its_time_is_done_at_the_same_time() {
        let all: Vec<_> = (0..10).map(|_| channel::<()>()).collect();
        let starts: Vec<_> = all.iter().map(|it| it.0.clone()).collect();
        let heard: Vec<_> = all
            .into_iter()
            .map(|it| std::sync::Mutex::new(it.1))
            .collect();
        let done = std::sync::atomic::AtomicUsize::new(0);
        // Each waits for all the others to have started.
        at_once(heard.iter(), |it| {
            starts.iter().for_each(|it| it.send(()).unwrap());
            let its = it.lock().unwrap();
            for _ in 0..10 {
                its.recv_timeout(crate::tests::PATIENCE).unwrap();
            }
            done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        assert_eq!(done.into_inner(), 10);
    }
}
