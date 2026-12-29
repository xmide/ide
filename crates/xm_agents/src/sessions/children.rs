//! The sessions that the agent makes under others, for its subagents ([`Child`]).
//!
//! The agent says of each child, in the session that started it, that it is there, and what it
//! does (`subagent_update`, in version 1 of the protocol since 2026-11-20). What the child says
//! and asks then comes as of any session. Only an agent that was told that its subagents are
//! followed ([`AgentSpec::subagents`]) is heard.
//!
//! A child is of the session that it was first said to be of, for good. So the sessions are trees,
//! whatever the agent says: a parent is always there before its children, and has a lower key.
//!
//! [`AgentSpec::subagents`]: crate::AgentSpec::subagents

use std::collections::BTreeSet;

use serde_json::Value;

use super::{Change, SessionKey, Sessions};
use crate::child::{ActivityKind, Child};
use crate::content::take_text;
use crate::conversation::SessionMessage;
use crate::session::Session;

/// How many children a session may have at a time, with those under them. One that has nothing to
/// do makes room for another (`let_go.rs`). If there is none the other is left out, which is said
/// ([`Session::leaves_out_children`]).
pub(super) const MAX_CHILDREN: usize = 1000;

/// How long the agent's name for one may be.
const LONGEST_ID: usize = 1000;

/// How much all of the children of an agent may hold, in bytes more or less: as much as one
/// conversation. When it is taken, each may still hold its part of it, a thousandth, so that what
/// one says does not keep the others from asking the user. One that is full then stays so when
/// there is room again, as any conversation does: its texts would go on after a hole.
pub(super) const MAX_SIZE: usize = 256 * 1024 * 1024;

/// Which way a message between sessions goes, seen from the session whose conversation has it. The
/// other session is `None` if the agent did not say it, or if it is not there, or not any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    To(Option<SessionKey>),
    From(Option<SessionKey>),
    /// The agent did not say, or what it said is of others.
    Unknown,
}

impl Sessions {
    /// Which way a message in the conversation of a session goes. It can be known later than the
    /// message. A session that sent one is not always the parent, and nothing here says so.
    pub fn way_of(&self, key: SessionKey, message: &SessionMessage) -> Way {
        let Some(its) = self.get(key).and_then(Session::name) else {
            return Way::Unknown;
        };
        let linked = |id: &str| self.linked(key, id);
        // One that is not named can only be this one if the other is named and is not.
        match (message.sender.as_deref(), message.recipient.as_deref()) {
            (Some(from), Some(to)) if from == its && to != its => Way::To(linked(to)),
            (Some(from), Some(to)) if to == its && from != its => Way::From(linked(from)),
            (Some(from), None) if from == its => Way::To(None),
            (Some(from), None) => Way::From(linked(from)),
            (None, Some(to)) if to == its => Way::From(None),
            (None, Some(to)) => Way::To(linked(to)),
            _ => Way::Unknown,
        }
    }

    /// The session that the agent calls `id` where it speaks of another in the conversation of a
    /// session, to be opened from there: one of the same tree. `None` for one that is not there,
    /// not yet or not any more, was left out, or is of another tree.
    pub fn linked(&self, from: SessionKey, id: &str) -> Option<SessionKey> {
        let found = *self.ids.get(id)?;
        let root = |key| self.with_parents(key).last();
        (root(found) == root(from)).then_some(found)
    }

    /// The children of a session, those of its children not among them, in the order they came. A
    /// copy has none until it is known to be right ([`Self::fork`]).
    pub fn children(&self, key: SessionKey) -> impl Iterator<Item = (SessionKey, &Session)> {
        let sessions = self.sessions.iter().map(|(key, session)| (*key, session));
        let is_seen = self.get(key).is_some_and(|it| it.fork.is_none());
        sessions.filter(move |(_, it)| is_seen && it.child().is_some_and(|it| it.parent == key))
    }

    /// The children of a session and all that are under them, each after its parent.
    pub fn descendants(&self, key: SessionKey) -> BTreeSet<SessionKey> {
        let mut found = BTreeSet::new();
        for (its, session) in self.sessions.range(key..) {
            let parent = session.child().map(Child::parent);
            if parent.is_some_and(|it| it == key || found.contains(&it)) {
                found.insert(*its);
            }
        }
        found
    }

    /// Whether something goes on in a session: in itself, or in a child, which can work on after
    /// the prompt was answered, and wait for the user. Of a child whose agent does not say what it
    /// does this is not known, and it does not count. A session takes a prompt all the same, as
    /// its state says.
    ///
    /// What the agent itself does with what a child brings, once its prompt was answered, is not
    /// said by the protocol.
    pub fn is_busy(&self, key: SessionKey) -> bool {
        let is_at_work = |key: &SessionKey| {
            let kind = self.get(*key).map(|it| it.activity().kind);
            matches!(kind, Some(ActivityKind::Running | ActivityKind::Waiting))
        };
        is_at_work(&key) || self.descendants(key).iter().any(is_at_work)
    }

    /// Whether what the agent does now in a session is of no prompt, and is news: with what a child
    /// brought it can go on after its answer. Not what it still says of what was stopped.
    pub(super) fn goes_on_by_itself(&self, key: SessionKey) -> bool {
        let is_news = |it: &Session| {
            // Also without a prompt before, in one of before that is open again.
            let is_done = it.child.is_none() && it.turn.is_none() && !it.is_loading();
            is_done && !it.is_stopped && !it.goes_on
        };
        self.get(key).is_some_and(is_news) && self.children(key).next().is_some()
    }

    /// Tells the agent to stop a session and each child under it, those that are stopped alone.
    /// [`Self::cancel`] is of the session only: the agent then stops the children that its work
    /// waits for, and the others go on.
    ///
    /// Not all of them stop for sure: one that is not stopped alone may go on, and so may one that
    /// the agent had not said yet. What those ask is refused all the same, now and until the
    /// session is given work again: a prompt, or of a child what the agent gives it.
    pub fn cancel_with_children(&mut self, key: SessionKey) {
        let is_open = !self.is_loading(key);
        let session = self.sessions.get_mut(&key);
        let Some(session) = session.filter(|it| is_open && it.can_stop()) else {
            return;
        };
        session.is_stopped = true;
        self.cancel(key);
        for child in self.descendants(key) {
            self.cancel(child);
            self.drop_asked(child);
        }
    }

    /// Whether a session was stopped, or one that it is under: what it asks is refused.
    pub fn is_stopped(&self, key: SessionKey) -> bool {
        let mut all = self.with_parents(key);
        all.any(|it| self.get(it).is_some_and(Session::was_stopped))
    }

    /// The agent says something of a child of `parent`. Gives back one that is new, with the
    /// agent's name for it.
    pub(super) fn child_said(
        &mut self,
        parent: SessionKey,
        mut update: Value,
    ) -> Option<(SessionKey, String)> {
        let id = take_text(&mut update, "sessionId").filter(|_| self.follows_children)?;
        let known = self.key_of(&id);
        let key = match known {
            Some(key) => key,
            None if self.let_go.has(&id) => self.bring_back(&id)?,
            None => self.adopt(parent, &id)?,
        };
        let is_replaying = self.is_replaying(parent);
        let child = self.sessions.get_mut(&key)?;
        // One of another session, or no child: nothing said here is of it.
        if child.child()?.parent != parent {
            return None;
        }
        if is_replaying {
            // How it was then. The agent says again how it is, once the session is open.
            let said = update.as_object_mut();
            let removed = said.map(|it| (it.remove("capabilities"), it.remove("state")));
            if matches!(removed, Some((_, Some(_)))) {
                child.conversation.start_turn();
            }
        }
        let was_cancelled = child.hear_of_itself(&mut update);
        self.heard_of(key);
        self.share_folders(key);
        self.changes.insert(Change::Session(key));
        if was_cancelled {
            // As if it had been stopped from here.
            self.put_down(key);
        }
        known.is_none().then_some((key, id))
    }

    /// Makes a child that was not known, if there may be one more.
    fn adopt(&mut self, parent: SessionKey, id: &str) -> Option<SessionKey> {
        if id.len() > LONGEST_ID {
            self.leave_out(self.with_parents(parent).last()?);
            return None;
        }
        self.make_room(parent)
            .then(|| self.place(id, Child::new(parent)))?
    }

    /// The agent has just said something of a child, or in it.
    pub(super) fn heard_of(&mut self, key: SessionKey) {
        self.last_number += 1;
        let is_history = self.is_replaying(key);
        let child = self.sessions.get_mut(&key).and_then(|it| it.child.as_mut());
        if let Some(child) = child {
            child.heard_at = self.last_number;
            child.is_history = is_history;
        }
    }

    /// The agent said of one more child under `root`, and it is not kept.
    pub(super) fn leave_out(&mut self, root: SessionKey) {
        if let Some(root) = self.sessions.get_mut(&root) {
            root.leaves_out_children = true;
        }
        self.changes.insert(Change::Session(root));
    }

    /// Puts a child under its parent, where there is room for it.
    pub(super) fn place(&mut self, id: &str, child: Child) -> Option<SessionKey> {
        self.last_number += 1;
        let key = SessionKey(self.last_number);
        let parent = self.get(child.parent)?;
        let mut session = Session::new(parent.folder());
        session.secrets = parent.secrets.clone();
        session.id = Some(id.into());
        session.child = Some(child);
        self.sessions.insert(key, session);
        self.ids.insert(id.into(), key);
        self.heard_of(key);
        self.share_folders(key);
        self.changes.insert(Change::Session(key));
        Some(key)
    }

    /// A session, its parent, and so on up to the one that has none.
    pub(super) fn with_parents(&self, key: SessionKey) -> impl Iterator<Item = SessionKey> {
        std::iter::successors(Some(key), |key| Some(self.get(*key)?.child()?.parent))
    }

    /// A child works in the folder of its parent if it has none of its own, wherever that is now.
    fn share_folders(&mut self, key: SessionKey) {
        let is_new = |this: &Self, key| {
            let session = this.get(key)?;
            let child = session.child()?;
            let parent = this.get(child.parent).map(Session::folder);
            let folder = child.folder.as_deref().or(parent)?;
            (folder != session.folder).then(|| folder.to_owned())
        };
        if is_new(self, key).is_none() {
            return;
        }
        // Each comes after its parent.
        for key in std::iter::once(key).chain(self.descendants(key)) {
            if let Some(folder) = is_new(self, key)
                && let Some(session) = self.sessions.get_mut(&key)
            {
                session.folder = folder;
                self.changes.insert(Change::Session(key));
            }
        }
    }

    /// Counts what a child holds now, and leaves it the room that the others do not take. To be
    /// called before something is added to it, and after. Gives back that room, for a child.
    pub(super) fn share_room(&mut self, key: SessionKey) -> Option<usize> {
        let session = self.sessions.get_mut(&key)?;
        let child = session.child.as_mut()?;
        let size = session.conversation.size() + session.options.size();
        self.children_size = self.children_size - child.counted + size;
        child.counted = size;
        let left = self.children_room.saturating_sub(self.children_size);
        let its_own = (self.children_room / MAX_CHILDREN).saturating_sub(size);
        let room = left.max(its_own);
        let conversation = &mut session.conversation;
        conversation.set_room(conversation.size() + room);
        Some(room)
    }
}

#[cfg(all(test, unix))]
pub(super) mod tests {
    use serde_json::json;

    use super::super::{Kind, News};
    use super::*;
    use crate::agent::{AgentEvent, AgentSpec, ELICIT, REQUEST_PERMISSION};
    use crate::conversation::EntryKind;
    use crate::elicitation::ElicitationAnswer;
    use crate::tool_call::ToolStatus;
    use xm_process::rpc::RequestId;

    /// The sessions of an agent that says nothing by itself.
    pub fn silent() -> (Sessions, SessionKey) {
        let spec = AgentSpec {
            program: "sleep".into(),
            args: vec!["60".into()],
            cwd: std::env::temp_dir(),
            subagents: true,
            ..AgentSpec::default()
        };
        let mut sessions = Sessions::start(&spec, |_| {}).unwrap();
        let key = sessions.create(&std::env::temp_dir());
        (sessions, key)
    }

    pub fn say(sessions: &mut Sessions, session: &str, update: Value) {
        let params = json!({"sessionId": session, "update": update});
        let method = "session/update".into();
        let said = AgentEvent::Notification { method, params };
        sessions.receive(News(Kind::Agent(said)));
    }

    pub fn child(id: &str) -> Value {
        json!({"sessionUpdate": "subagent_update", "sessionId": id})
    }

    pub fn text(length: usize) -> Value {
        json!({"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "x".repeat(length)}})
    }

    pub fn made(sessions: &mut Sessions, key: SessionKey) {
        made_as(sessions, key, "a");
    }

    pub fn made_as(sessions: &mut Sessions, key: SessionKey, id: &str) {
        let answer = Ok(json!({"sessionId": id}));
        sessions.receive(News(Kind::Created(key, answer)));
    }

    /// The child `id`, that says so of itself.
    pub fn state(id: &str, state: &str) -> Value {
        let mut said = child(id);
        said["state"] = json!({"state": state, "stopReason": "cancelled"});
        said
    }

    fn request(sessions: &mut Sessions, id: Value, method: &str, params: Value) {
        let id = RequestId::from_value(id).unwrap();
        let method = method.into();
        let asked = AgentEvent::Request { id, method, params };
        sessions.receive(News(Kind::Agent(asked)));
    }

    /// The session asks for permission: with so long a title, and so long an answer.
    pub fn ask(sessions: &mut Sessions, session: &str, title: usize, answer: usize) {
        let call = json!({"toolCallId": "t", "title": "x".repeat(title)});
        let options = json!([{"optionId": "y", "name": "x".repeat(answer)}]);
        let params = json!({"sessionId": session, "toolCall": call, "options": options});
        request(sessions, json!(1), REQUEST_PERMISSION, params);
    }

    fn elicit(sessions: &mut Sessions, session: &str, length: usize) {
        let params = json!({"sessionId": session, "mode": "url", "elicitationId": "e",
            "url": "https://example.com", "message": "x".repeat(length)});
        request(sessions, json!(1), ELICIT, params);
    }

    /// The session that the agent calls `id`.
    fn of<'a>(sessions: &'a Sessions, id: &str) -> &'a Session {
        &sessions.sessions[&sessions.ids[id]]
    }

    /// What the children hold, which is what was counted.
    pub fn counted(sessions: &Sessions) -> usize {
        let children = sessions.sessions.values();
        let children = children.filter(|it| it.child().is_some());
        let sizes = children.map(|it| it.conversation.size() + it.options.size());
        assert_eq!(sessions.children_size, sizes.sum::<usize>());
        sessions.children_size
    }

    #[test]
    fn a_child_that_fills_the_room_leaves_the_others_what_they_ask() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        let noisy = sessions.create(&std::env::temp_dir());
        made_as(&mut sessions, noisy, "z");
        sessions.children_room = 1_000_000;
        for (parent, id) in [("z", "b"), ("a", "c"), ("a", "d"), ("a", "e")] {
            say(&mut sessions, parent, child(id));
        }
        ask(&mut sessions, "c", 1, 1);
        for _ in 0..1000 {
            say(&mut sessions, "b", text(1000));
        }
        assert!(of(&sessions, "b").conversation().is_full());
        assert!(counted(&sessions) > 990_000);
        // Told of, asked again, and asked by one that said nothing before.
        let since = json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "title": "new"});
        say(&mut sessions, "c", since);
        ask(&mut sessions, "c", 1, 1);
        elicit(&mut sessions, "d", 1);
        assert_eq!(["c", "d"].map(|id| of(&sessions, id).waiting()), [2, 1]);
        // That is its own part, and no more.
        say(&mut sessions, "e", text(1000));
        assert!(of(&sessions, "e").conversation().is_full());
        assert!(counted(&sessions) < 1_003_000);
        // There is room again, but not for one that had to leave something out.
        assert!(sessions.close(noisy).is_some());
        for id in ["c", "e"] {
            say(&mut sessions, id, text(5000));
        }
        ask(&mut sessions, "e", 1, 1);
        let is_full = |id| of(&sessions, id).conversation().is_full();
        assert_eq!(["c", "e"].map(is_full), [false, true]);
        assert_eq!(of(&sessions, "e").waiting(), 0);
    }

    #[test]
    fn all_that_a_child_holds_is_counted_and_let_go() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        sessions.children_room = 100_000;
        for id in ["b", "c", "d", "e", "f", "g"] {
            say(&mut sessions, "a", child(id));
        }
        let c = sessions.ids["c"];
        ask(&mut sessions, "c", 10_000, 20_000);
        // The call in the conversation, its copy, and the answers.
        assert!(counted(&sessions) > 40_000);
        let asked = of(&sessions, "c").permissions()[0].id;
        sessions.answer(c, asked, None);
        assert!((10_000..11_000).contains(&counted(&sessions)));
        elicit(&mut sessions, "c", 30_000);
        assert!(counted(&sessions) > 40_000);
        let asked = of(&sessions, "c").elicitations()[0].id;
        sessions.answer_elicitation(c, asked, ElicitationAnswer::Decline);
        assert!((10_000..11_000).contains(&counted(&sessions)));

        // The agent can call a request what it likes, and that is kept to answer it.
        let long = || json!("x".repeat(5000));
        let params = json!({"sessionId": "c", "toolCall": {"toolCallId": "u"},
            "options": [{"optionId": "y"}]});
        request(&mut sessions, long(), REQUEST_PERMISSION, params);
        let page = json!({"sessionId": "c", "mode": "url", "elicitationId": "e", "url": "",
            "message": ""});
        for size in [15_000, 20_000] {
            assert!((size..size + 2000).contains(&counted(&sessions)));
            request(&mut sessions, long(), ELICIT, page.clone());
        }
        sessions.put_down(c);

        let options = json!({"sessionUpdate": "config_option_update", "configOptions": [
            {"id": "mode", "category": "mode", "type": "select", "currentValue": "one",
                "options": [{"value": "one"}]}]});
        let mode = |length: usize| {
            let mode = "x".repeat(length);
            json!({"sessionUpdate": "current_mode_update", "currentModeId": mode})
        };
        say(&mut sessions, "b", options);
        say(&mut sessions, "b", mode(20_000));
        assert!(counted(&sessions) > 30_000);
        assert!(of(&sessions, "b").options().news().is_empty());
        say(&mut sessions, "b", mode(90_000));
        let current = &of(&sessions, "b").options().iter().next().unwrap().current;
        assert_eq!(current.len(), 20_000);

        // The others are told how much there is when it is their turn, whatever they do.
        say(&mut sessions, "g", text(1));
        say(&mut sessions, "b", text(60_000));
        say(&mut sessions, "d", text(20_000));
        ask(&mut sessions, "e", 1, 20_000);
        elicit(&mut sessions, "f", 20_000);
        say(&mut sessions, "g", text(20_000));
        assert!(!of(&sessions, "b").conversation().is_full());
        for id in ["d", "e", "f", "g"] {
            let session = of(&sessions, id);
            assert!(session.conversation().is_full(), "{id}");
            assert_eq!(session.waiting(), 0, "{id}");
        }
        assert!(counted(&sessions) < 100_000);
    }

    #[test]
    fn the_commands_of_a_child_are_not_kept() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        say(&mut sessions, "a", child("b"));
        sessions.take_changes();
        let commands = json!({"sessionUpdate": "available_commands_update",
            "availableCommands": [{"name": "test"}]});
        say(&mut sessions, "b", commands.clone());
        assert!(sessions.take_changes().is_empty());
        say(&mut sessions, "a", commands);
        let kept = ["a", "b"].map(|id| of(&sessions, id).commands().list().len());
        assert_eq!(kept, [1, 0]);
    }

    #[test]
    fn whoever_draws_is_told_of_each_session_that_is_another() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        say(&mut sessions, "a", child("b"));
        say(&mut sessions, "b", child("c"));
        sessions.take_changes();
        let mut moved = child("b");
        moved["cwd"] = "/elsewhere".into();
        say(&mut sessions, "a", moved);
        let all = [key, sessions.ids["b"], sessions.ids["c"]].map(Change::Session);
        assert_eq!(sessions.take_changes(), all.into());
        // There is one more that is not kept.
        say(&mut sessions, "b", child(&"x".repeat(LONGEST_ID + 1)));
        assert_eq!(sessions.take_changes(), [Change::Session(key)].into());
    }

    #[test]
    fn work_that_waited_for_the_user_is_the_same_work() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        say(&mut sessions, "a", state("b", "running"));
        let call = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "Build"});
        say(&mut sessions, "b", call);
        for word in ["requires_action", "running", "idle"] {
            say(&mut sessions, "a", state("b", word));
        }
        let entries = of(&sessions, "b").conversation().entries();
        let EntryKind::ToolCall(call) = entries[0].kind() else {
            panic!("not a tool call");
        };
        assert_eq!(call.status, ToolStatus::Cancelled);
    }

    #[test]
    fn what_comes_after_the_agent_is_gone_is_of_nobody() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        say(&mut sessions, "a", state("b", "running"));
        sessions.disconnected();
        sessions.take_changes();
        say(&mut sessions, "b", text(1));
        say(&mut sessions, "a", child("c"));
        assert!(sessions.take_changes().is_empty());
        assert!(of(&sessions, "b").conversation().entries().is_empty());
        assert_eq!(sessions.descendants(key).len(), 1);
    }

    #[test]
    fn the_children_share_one_room_that_is_not_that_of_their_parent() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        sessions.children_room = 10_000;
        for id in ["b", "c"] {
            say(&mut sessions, "a", child(id));
        }
        let is_full = |sessions: &Sessions| {
            let children = sessions.children(key);
            children
                .map(|(_, it)| it.conversation().is_full())
                .collect::<Vec<_>>()
        };
        say(&mut sessions, "b", text(3000));
        say(&mut sessions, "c", text(3000));
        assert_eq!(is_full(&sessions), [false, false]);
        // There is room for this in what one may hold, and not in what both may.
        say(&mut sessions, "c", text(4000));
        assert_eq!(is_full(&sessions), [false, true]);
        let options = json!({"sessionUpdate": "config_option_update", "configOptions": [
            {"id": "model", "type": "select", "currentValue": "x".repeat(2500), "options": []}]});
        // The options count too, and there are none once the room is taken.
        say(&mut sessions, "b", options.clone());
        say(&mut sessions, "c", options);
        let options = sessions.children(key).map(|(_, it)| it.options().size());
        let options: Vec<_> = options.collect();
        assert!(options[0] > 2500 && options[1] == 0, "{options:?}");
        say(&mut sessions, "a", text(20_000));
        assert!(!sessions.get(key).unwrap().conversation().is_full());
        // What they held is let go with them.
        assert!(sessions.close(key).is_some());
        assert_eq!((sessions.children_size, sessions.ids.len()), (0, 0));
    }

    #[test]
    fn what_is_said_of_children_before_their_parent_is_made_is_not_lost() {
        let (mut sessions, key) = silent();
        say(&mut sessions, "a", child("b"));
        say(&mut sessions, "b", child("c"));
        say(&mut sessions, "c", text(1));
        assert!(sessions.descendants(key).is_empty());
        made(&mut sessions, key);
        let under: Vec<_> = sessions.descendants(key).into_iter().collect();
        assert_eq!(under.len(), 2);
        let last = sessions.get(under[1]).unwrap();
        assert_eq!(last.child().unwrap().parent(), under[0]);
        assert_eq!(last.conversation().entries().len(), 1);
    }

    fn between(from: Value, to: Value, text: &str) -> Value {
        json!({"sessionUpdate": "session_message", "messageId": "m", "senderSessionId": from,
            "recipientSessionId": to, "content": [{"type": "text", "text": text}]})
    }

    fn way(sessions: &Sessions, id: &str) -> Way {
        let entries = of(sessions, id).conversation().entries();
        let Some(EntryKind::SessionMessage(message)) = entries.last().map(|it| it.kind()) else {
            panic!("no message");
        };
        sessions.way_of(sessions.ids[id], message)
    }

    #[test]
    fn a_session_is_opened_from_another_only_if_it_is_there_and_of_the_same_tree() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        let other = sessions.create(&std::env::temp_dir());
        made_as(&mut sessions, other, "z");
        say(&mut sessions, "a", child("b"));
        say(&mut sessions, "z", child("y"));
        // It is told of later than the message, without another word on that.
        say(&mut sessions, "b", between("late".into(), "b".into(), "x"));
        assert_eq!(way(&sessions, "b"), Way::From(None));
        say(&mut sessions, "b", child("late"));
        let late = sessions.ids["late"];
        assert_eq!(way(&sessions, "b"), Way::From(Some(late)));
        // One that said it is named, and this one is not.
        for (from, to, expected) in [
            (json!("a"), Value::Null, Way::From(Some(key))),
            (Value::Null, json!("late"), Way::To(Some(late))),
            (json!("b"), Value::Null, Way::To(None)),
            (Value::Null, json!("b"), Way::From(None)),
            (Value::Null, Value::Null, Way::Unknown),
            (json!("b"), json!("b"), Way::Unknown),
            (json!("a"), json!("late"), Way::Unknown),
            // Of another tree.
            (json!("y"), json!("b"), Way::From(None)),
            (json!("b"), json!("z"), Way::To(None)),
        ] {
            say(&mut sessions, "b", between(from.clone(), to.clone(), "x"));
            assert_eq!(way(&sessions, "b"), expected, "{from} {to}");
        }
        let b = sessions.ids["b"];
        assert_eq!(sessions.linked(b, "a"), Some(key));
        assert_eq!(sessions.linked(b, "y"), None);
        assert_eq!(sessions.linked(other, "y"), Some(sessions.ids["y"]));
        // It can be read after the agent is gone, and not once it was closed.
        sessions.disconnected();
        assert_eq!(sessions.linked(b, "late"), Some(late));
        sessions.close(key);
        assert_eq!(
            [sessions.linked(b, "late"), sessions.linked(other, "b")],
            [None; 2]
        );
    }

    #[test]
    fn messages_between_sessions_count_where_they_are_and_are_heard_only_if_followed() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        sessions.children_room = 10_000;
        for id in ["b", "c"] {
            say(&mut sessions, "a", child(id));
        }
        let task = |length| between("a".into(), "b".into(), &"x".repeat(length));
        // In the parent it takes nothing from the children.
        say(&mut sessions, "a", task(4000));
        assert_eq!(counted(&sessions), 0);
        say(&mut sessions, "b", task(4000));
        assert!((4000..5000).contains(&counted(&sessions)));
        let piece = json!({"sessionUpdate": "session_message_chunk", "messageId": "m",
            "content": {"type": "text", "text": "x".repeat(4000)}});
        say(&mut sessions, "b", piece.clone());
        let held = counted(&sessions);
        assert!((8000..9000).contains(&held));
        say(&mut sessions, "c", task(4000));
        let is_full = |id| of(&sessions, id).conversation().is_full();
        assert_eq!(["a", "b", "c"].map(is_full), [false, false, true]);
        // One of a session that is not known is of nobody.
        say(&mut sessions, "unknown", task(1));
        // An agent that was not told that it may is not heard.
        sessions.follows_children = false;
        sessions.take_changes();
        say(&mut sessions, "a", piece);
        say(&mut sessions, "a", task(1));
        assert!(sessions.take_changes().is_empty());
        assert_eq!(counted(&sessions), held);
    }
}
