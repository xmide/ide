//! What xmide asks the user before one of its tools does something for the agent of the chat, and
//! what their yes counts for (decision-127). The question and the calls that wait for it are of
//! `xm_agents`; what would be done is a [`Deed`].
//!
//! - A yes is for what was shown. What would be done is looked at again before it is, and if that is
//!   something else by then nothing is done: the card shows it, and that it changed.
//! - One for the chat counts for the same deed, whoever asks for it in the same folder, a subagent
//!   too.
//! - One that comes when no call waits is kept, and it is done when the agent calls again. So what
//!   comes out is of then, and somebody hears it.
//! - All are forgotten when the user stops something or leaves the chat, and with the agent. They are
//!   nowhere but here. What was done for a session and goes on ends then too ([`ForAgent::until`]).

use std::collections::HashMap;

use async_channel::{Receiver, Sender, bounded};
use gpui::{Context, Task};
use xm_agents::{Asked, Content, Session, SessionKey, ToolQuestion, ToolRequest, ToolRequestId};
use xm_project::RealFolder;

use super::{AgentChat, Chat, ChatState};
use crate::NotificationLevel;
use crate::agent_deed::{Deed, DeedAnswer};
use crate::agent_request::Request;
use crate::agent_runs::ForAgent;
use crate::agent_terminal::tell;
use crate::agent_tools::OUTSIDE;
use crate::agents::shown_name;

#[derive(Default)]
pub(super) struct Deeds {
    /// What each question is about, by its id. Of one that is gone it does no harm.
    shown: HashMap<ToolRequestId, Shown>,
    yeses: Vec<Yes>,
    /// Tells the calls that waited long enough to come again.
    late: Option<Task<()>>,
    /// What was done for a session lasts until this is dropped.
    lasts: HashMap<SessionKey, (Sender<()>, Receiver<()>)>,
}

struct Shown {
    deed: Deed,
    /// How many times it was something else since it was asked.
    changes: u64,
    /// What the user saw first, or said yes to before, if that was something else.
    before: Option<Deed>,
}

struct Yes {
    deed: Deed,
    /// What it is for, if it is not for the chat.
    once: Option<ToolRequest>,
    /// Whether it was not done since.
    is_due: bool,
}

impl Yes {
    fn is_for(&self, request: &ToolRequest) -> bool {
        self.once.as_ref().is_none_or(|it| it.is_same(request))
    }
}

impl Deeds {
    fn show(&mut self, id: ToolRequestId, deed: Deed) {
        if let Some(shown) = self.shown.get_mut(&id) {
            if shown.deed != deed {
                let seen = std::mem::replace(&mut shown.deed, deed);
                shown.before.get_or_insert(seen);
                shown.changes += 1;
            }
            return;
        }
        let mut before = self.yeses.iter().map(|it| &it.deed);
        let before = before.find(|it| it.is_about(&deed) && **it != deed);
        let shown = Shown {
            before: before.cloned(),
            deed,
            changes: 0,
        };
        self.shown.insert(id, shown);
    }

    /// Ends what goes on for the sessions of which `is_ended` is so.
    pub fn end_for(&mut self, is_ended: impl Fn(&SessionKey) -> bool) {
        self.lasts.retain(|it, _| !is_ended(it));
    }

    /// What is still asked, as by the chat when only a subagent was stopped, stays.
    pub fn forget_yeses(&mut self) {
        self.yeses.clear();
    }
}

impl Chat {
    fn tool_question(&self, id: ToolRequestId) -> Option<&ToolQuestion> {
        let own = self.session().into_iter();
        let mut all = own
            .chain(self.asking_subagents())
            .flat_map(Session::tool_questions);
        all.find(|it| it.request().id == id)
    }

    /// Whether the agent has ended its turn and does not wait for this answer any more.
    fn is_unheard(&self, id: ToolRequestId) -> bool {
        let is_waited_for = self
            .tool_question(id)
            .is_some_and(ToolQuestion::is_waited_for);
        self.state() == ChatState::Ready && !is_waited_for
    }

    /// Goes up when the card is to say something else.
    pub fn deed_revision(&self, id: ToolRequestId) -> u64 {
        let changes = self.deeds.shown.get(&id).map_or(0, |it| it.changes);
        2 * changes + u64::from(self.is_unheard(id))
    }

    /// As the card shows it. `None` if that is not known yet.
    pub fn deed_in_words(&self, id: ToolRequestId) -> Option<Request> {
        let it = self.deeds.shown.get(&id)?;
        let is_unheard = self.is_unheard(id);
        Some(it.deed.request(&self.name, it.before.as_ref(), is_unheard))
    }

    /// That something the user said yes to waits for the agent, once nothing else goes on.
    pub fn is_due_in_words(&self) -> Option<String> {
        let is_due = self.deeds.yeses.iter().any(|it| it.is_due);
        (is_due && self.state() == ChatState::Ready).then(|| {
            let name = shown_name(&self.name);
            format!("What you said yes to runs when {name} asks again: write to it to go on.")
        })
    }

    /// Whether only xmide asks something, and the agent takes a prompt meanwhile.
    pub(super) fn is_only_asked_by_xmide(session: &Session) -> bool {
        let is_tool = matches!(session.asked_first(), Some(Asked::Tool(_)));
        let is_all = session.tool_questions().count() == session.waiting();
        is_tool && is_all && session.last_answer().is_some()
    }
}

impl AgentChat {
    /// Asks the user about what the agent wants done, or does it if they said yes to that before.
    pub(super) fn ask_first(&mut self, asked: Vec<(ToolRequest, Deed)>, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(chat) = self.chat.as_mut().filter(|_| !asked.is_empty()) else {
            return;
        };
        let (deeds, mut allowed) = (&mut chat.deeds, Vec::new());
        let Some(running) = &mut chat.running else {
            return;
        };
        for (request, deed) in asked {
            running.sessions.ask_user(request.clone(), now);
            let mut yeses = deeds.yeses.iter();
            let yes = yeses.position(|it| it.deed == deed && it.is_for(&request));
            if let Some(at) = yes
                && running.sessions.allow_tool(request.id).is_some()
            {
                deeds.yeses[at].is_due = false;
                deeds.yeses.retain(|it| it.once.is_none() || it.is_due);
                allowed.push((request, deed));
                continue;
            }
            let session = running.sessions.get(request.session);
            let mut questions = session.into_iter().flat_map(Session::tool_questions);
            if let Some(question) = questions.find(|it| it.request().is_same(&request)) {
                deeds.show(question.request().id, deed);
            }
        }
        for (request, deed) in allowed {
            self.act(&request, deed, cx);
        }
        self.tell_late(cx);
        self.refresh(cx);
    }

    /// Tells the agent in time that the user has not answered, now and when that is next.
    fn tell_late(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(chat) = &mut self.chat else {
            return;
        };
        let next = chat
            .running
            .as_mut()
            .and_then(|it| it.sessions.tell_late(now));
        chat.deeds.late = next.map(|next| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(next - now).await;
                let _ = this.update(cx, Self::tell_late);
            })
        });
        cx.notify();
    }

    /// Looks again at all that the user is asked about: whether it may still be done, and is what they
    /// are shown.
    pub(super) fn look_at_deeds(&mut self, cx: &mut Context<Self>) {
        let chat = self.chat.as_mut();
        let Some(chat) = chat.filter(|it| !it.deeds.shown.is_empty()) else {
            return;
        };
        let ids: Vec<_> = chat.deeds.shown.keys().copied().collect();
        for id in ids {
            let Some(request) = chat.tool_question(id).map(|it| it.request().clone()) else {
                chat.deeds.shown.remove(&id);
                continue;
            };
            let Some(running) = &mut chat.running else {
                return;
            };
            let (agent, sessions) = (&running.agent, &mut running.sessions);
            let planned = self
                .workspace
                .update(cx, |it, cx| it.plan_deed(agent, sessions, &request, cx));
            match planned {
                Ok(Ok(deed)) => chat.deeds.show(id, deed),
                Ok(Err(why)) => drop(sessions.answer_tool(id, Err(why))),
                Err(_) => return,
            }
        }
        cx.notify();
    }

    /// The user takes back what they said yes to and what was not done since.
    pub fn take_back_due(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = &mut self.chat {
            chat.deeds.yeses.retain(|it| !it.is_due);
            cx.notify();
        }
    }

    /// The user answers what xmide asks with this id. A yes counts for what was shown then.
    pub fn answer_deed(&mut self, id: ToolRequestId, answer: DeedAnswer, cx: &mut Context<Self>) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        let Some(shown) = chat.deeds.shown.get(&id) else {
            return;
        };
        if answer == DeedAnswer::No {
            chat.deeds.yeses.retain(|it| !it.deed.is_about(&shown.deed));
            if let Some(running) = &mut chat.running {
                running.sessions.refuse_tool(id);
            }
            return self.refresh(cx);
        }
        let (changes, is_for_chat) = (shown.changes, answer == DeedAnswer::ForChat);
        let is_asked = |it: &Self| it.chat().is_some_and(|it| it.tool_question(id).is_some());
        if !is_asked(self) {
            return;
        }
        self.look_at_deeds(cx);
        if !is_asked(self) {
            let text = "Nothing was run: what you said yes to is not there any more, or the agent may \
                not use it now.";
            tell(NotificationLevel::Warning, text.into(), cx);
        }
        let Some(chat) = &mut self.chat else {
            return;
        };
        let shown = chat.deeds.shown.get(&id);
        let Some(shown) = shown.filter(|it| it.changes == changes) else {
            return self.refresh(cx);
        };
        let deed = shown.deed.clone();
        // With one for the chat, all that ask for the same.
        let all = chat.deeds.shown.iter();
        let all = all.filter(|(its, it)| **its == id || is_for_chat && it.deed == deed);
        let all: Vec<_> = all.map(|it| *it.0).collect();
        let mut yes = Yes {
            deed: deed.clone(),
            once: None,
            is_due: false,
        };
        let mut done = Vec::new();
        for id in all {
            let Some(question) = chat.tool_question(id) else {
                continue;
            };
            let (request, is_waited_for) = (question.request().clone(), question.is_waited_for());
            let Some(running) = &mut chat.running else {
                return;
            };
            if is_waited_for {
                done.extend(running.sessions.allow_tool(id));
            } else {
                // Nobody hears this: the question goes, and the yes is kept.
                running.sessions.answer_tool(id, Err(String::new()));
                yes.is_due = true;
                yes.once = (!is_for_chat).then_some(request);
            }
        }
        chat.deeds.yeses.retain(|it| !it.deed.is_about(&deed));
        let is_due = yes.is_due;
        if is_for_chat || is_due {
            chat.deeds.yeses.push(yes);
        }
        if is_due {
            self.look_at_trust(cx);
        }
        for request in done {
            self.act(&request, deed.clone(), cx);
        }
        self.refresh(cx);
    }

    /// Does it if agents may still work here and the one that asks does, wherever links lead, and tells
    /// the agent what came out.
    fn act(&mut self, request: &ToolRequest, deed: Deed, cx: &mut Context<Self>) {
        let id = request.id;
        let Some(chat) = &mut self.chat else {
            return;
        };
        let (number, folder) = (chat.number, chat.folder.clone());
        let lasts = chat.deeds.lasts.entry(request.session);
        let asks = ForAgent {
            name: chat.name.clone(),
            chat: (cx.entity_id(), number),
            until: lasts.or_insert_with(|| bounded(1)).1.clone(),
        };
        let workspace = self.workspace.clone();
        cx.spawn(async move |this, cx| {
            let looked = workspace.read_with(cx, |it, cx| it.agent_trust(&folder, cx));
            let trust = looked.ok()?.await;
            let asked_in = deed.asked_in.clone();
            let its = cx.background_executor();
            let its = its.spawn(async move { RealFolder::of(&asked_in) }).await;
            let is_inside = its.is_ok_and(|it| it.path().starts_with(&folder));
            let acting = this.update(cx, |this, cx| {
                this.keep_if_trusted(number, &trust, cx);
                let chat = this.chat_mut(number).filter(|it| it.problem.is_none())?;
                // Not if it was stopped meanwhile.
                let running = chat.running.as_ref();
                let running = running.filter(|it| it.sessions.is_tool_allowed(id))?;
                if !is_inside {
                    return Some(Task::ready(Err(OUTSIDE.into())));
                }
                let agent = &running.agent;
                workspace
                    .update(cx, |it, cx| it.do_deed(agent, &deed, &asks, cx))
                    .ok()
            });
            let answer = acting.ok()??.await.map(|text| vec![Content::Text(text)]);
            this.update(cx, |this, cx| {
                let running = this.chat_mut(number)?.running.as_mut()?;
                running.sessions.answer_tool(id, answer);
                this.refresh(cx);
                Some(())
            })
            .ok()?
        })
        .detach();
    }
}
