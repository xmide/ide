//! What the chats of before were paid by. One that is opened again is sent whole to whoever is paid
//! then. So it is paid as before if it can be, whatever is chosen for its agent now: another agent
//! process is started for it, as one has one key. If that key is gone, or is another, or if the user
//! chose who pays where they opened the list, they are asked first (decision-150). That a chat is paid
//! by a key is written as soon as its agent has made it (`xm_project::PaidChats`), for its subagents
//! too, which an agent may list as chats of their own.
//!
//! The same is asked before a chat is copied to go on from an earlier message (`edit.rs`).

use gpui::{App, Context};
use xm_agents::PastSession;
use xm_markdown::harmless;
use xm_project::{KeptProviders, PaidChats, Payer};

use super::{AgentChat, Aim, Chat, offered};
use crate::agent_terminal::tell;
use crate::agents::shown_name;
use crate::ssh_question::Words;
use crate::{AgentKey, Agents, NotificationLevel, SessionStore};

/// Where what is said goes, for the user.
fn in_words(payer: Option<&Payer>, agent: &str, cx: &App) -> String {
    let Some(payer) = payer else {
        return format!("your own account with {agent}");
    };
    let sessions = cx.try_global::<SessionStore>();
    let provider = sessions.and_then(|it| KeptProviders::new(&it.0).read(&payer.provider).ok());
    let address = harmless(&payer.address);
    match provider {
        Some(provider) => {
            let how = match provider.key {
                Some(_) => "paid by the key",
                None => "without a key, by the provider",
            };
            format!("{address}, {how} {}", shown_name(&provider.name))
        }
        None => format!("{address}, paid by a key that is not there any more"),
    }
}

/// Whether a chat with `agent` can be paid by this again and nothing is to be asked: by its own
/// account, or by a key that is as it was when the user said yes to it, at the address of then.
pub(super) fn can_pay_again(agent: &AgentKey, was: Option<&Payer>, cx: &mut App) -> bool {
    let Some(was) = was else {
        return true;
    };
    let sessions = cx.try_global::<SessionStore>();
    let provider = sessions.and_then(|it| KeptProviders::new(&it.0).read(&was.provider).ok());
    let agents = Agents::global(cx).read(cx);
    let now = provider.and_then(|it| offered(&it, agents.is_in_variables(agent)).ok());
    let accepted = agents.accepted_of(agent, &was.provider);
    now.is_some_and(|it| it.address == was.address && accepted.is_some_and(|yes| yes.allows(&it)))
}

/// The question whether to open a chat that `was` paid by something else than the one it is opened in.
fn open_in_words(chat: &Chat, was: Result<Option<Payer>, String>, cx: &App) -> Words {
    let agent = shown_name(&chat.name);
    let was = match was {
        Ok(was) => {
            let was = in_words(was.as_ref(), &agent, cx);
            format!("As far as xmide knows, what was said in it went to {was}.")
        }
        Err(why) => format!(
            "Where what was said in it went is not known: {}.",
            harmless(&why)
        ),
    };
    let now = in_words(chat.payer().as_ref(), &agent, cx);
    let (title, sent) = match chat.begins_from() {
        Some(it) if it.is_whole() => (
            "Copy this chat to another account?",
            format!("If it is copied, {agent} sends all of it"),
        ),
        Some(_) => (
            "Copy this chat to another account?",
            format!("If it is copied, {agent} sends what was said before your message"),
        ),
        None => (
            "Open this past chat with another account?",
            format!("If you open it here, {agent} sends all of it"),
        ),
    };
    let text = format!("{was}\n\n{sent}, with what it read of your files, to {now}.");
    Words {
        title: title.into(),
        folder: None,
        is_for_good: true,
        text: text.into(),
    }
}

impl AgentChat {
    /// Writes of the sessions of the chat that are new that they are paid by a key, if they are.
    pub(super) fn note_payer(&mut self, cx: &mut Context<Self>) {
        let sessions = cx.try_global::<SessionStore>();
        let Some((chat, sessions)) = self.chat.as_mut().zip(sessions) else {
            return;
        };
        let Some((payer, running)) = chat.payer().zip(chat.running.as_ref()) else {
            return;
        };
        let names = running.sessions.names();
        let new = names.filter(|it| !chat.noted.contains(*it));
        let new: Vec<_> = new.map(str::to_owned).collect();
        if new.is_empty() {
            return;
        }
        chat.noted.extend(new.iter().cloned());
        let (kept, name) = (PaidChats::new(&sessions.0), shown_name(&chat.name));
        let write = move || {
            let mut all = new.iter();
            all.try_for_each(|it| kept.write(it, Some(&payer)))
        };
        let written = cx.background_executor().spawn(async move { write() });
        cx.spawn(async move |_, cx| {
            if let Err(error) = written.await {
                let text = format!(
                    "It could not be written that this chat with {name} is paid by a key: {error}. \
                     If you open it again it goes to the agent's own account, and you are not asked."
                );
                let _ = cx.update(|cx| tell(NotificationLevel::Warning, text, cx));
            }
        })
        .detach();
    }

    /// Opens a chat of before if what is said in it goes where it did, or else once the user says so.
    pub(super) fn open_if_paid_so(&mut self, past: PastSession, cx: &mut Context<Self>) {
        let Some(chat) = self.chat() else {
            return;
        };
        let kept = cx.try_global::<SessionStore>();
        let was = kept.map_or(Ok(None), |it| PaidChats::new(&it.0).read(past.id()));
        if was.as_ref() == Ok(&chat.payer()) {
            return self.go_on(Aim::Open(past), cx);
        }
        if let Ok(was) = &was
            && chat.paid_by.said().is_none()
            && can_pay_again(&chat.agent, was.as_ref(), cx)
        {
            let (agent, provider) = (chat.agent.clone(), was.as_ref().map(|it| &*it.provider));
            return self.start_paid_by(agent, Aim::Open(past), provider, cx);
        }
        let (number, words) = (chat.number, open_in_words(chat, was, cx));
        self.ask_of_past(words, ["Do Not Open", "Open It"], cx, move |this, cx| {
            this.open_paid_so(number, &past, cx);
        });
    }

    /// Asks the user before the chat with this number is made as a copy, if what was said goes to
    /// somebody else then. Whether it does: until they say yes there is no copy, and the chat says so.
    pub(super) fn asks_to_copy(&mut self, number: u64, cx: &mut Context<Self>) -> bool {
        let chat = self.chat_mut(number).filter(|it| it.problem.is_none());
        let Some((chat, was)) = chat.and_then(|it| it.goes_elsewhere_than().map(|was| (it, was)))
        else {
            return false;
        };
        let how_it_is = chat.begins_from().map_or("", |it| it.copy_in_words().1);
        chat.problem = Some(format!(
            "The chat was not copied, as {} is paid by another account here and you have not said \
             yes. Start it again to be asked again. {how_it_is}",
            chat.name
        ));
        let words = open_in_words(chat, Ok(was), cx);
        cx.notify();
        self.ask_of_past(words, ["Do Not Copy", "Copy It"], cx, move |this, cx| {
            if let Some(chat) = this.chat_mut(number) {
                (chat.problem, chat.begun.may_go_elsewhere) = (None, true);
                this.expect_answer(number, cx);
                this.make_session(number, cx);
                cx.notify();
            }
        });
        true
    }

    /// The user said yes, maybe long after they were asked. What it is paid by is written before it is
    /// opened, as nobody would be asked the next time.
    fn open_paid_so(&mut self, number: u64, past: &PastSession, cx: &mut Context<Self>) {
        let chat = self.chat().filter(|it| it.number == number);
        let at = chat.and_then(|it| it.past_rows.iter().position(|it| it.past.is(past)));
        let past = at.and_then(|it| self.free_past(it, "open", |it| it.load || it.resume, cx));
        let Some((past, chat)) = past.zip(self.chat()) else {
            return;
        };
        let kept = cx.try_global::<SessionStore>();
        let write =
            |it: &SessionStore| PaidChats::new(&it.0).write(past.id(), chat.payer().as_ref());
        if let Some(Err(error)) = kept.map(write) {
            let text = format!(
                "The chat was not opened, as it could not be written what it is paid by: {error}."
            );
            return tell(NotificationLevel::Warning, text, cx);
        }
        self.go_on(Aim::Open(past), cx);
    }
}
