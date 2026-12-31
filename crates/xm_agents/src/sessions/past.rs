//! The sessions that the agent keeps from before ([`PastSessions`]): listed, opened again, renamed
//! and deleted.
//!
//! One is opened with its conversation where the agent can (`session/load`): it says again all that
//! was said, as updates like any others, and answers when it is done. Until then the session is
//! [`SessionState::Starting`] and [`Session::is_loading`]. What it says then is history, whatever
//! it looks like: nothing of it is a question to the user, nor work that goes on. Where the agent
//! can only go on (`session/resume`) there is no conversation, and [`Session::lacks_history`]: what
//! it says before it answers is then of now, as of a subagent that works.
//!
//! [`SessionState::Starting`]: crate::SessionState::Starting

use std::path::Path;

use serde_json::{Value, json};
use xm_process::rpc::RequestError;

use super::{Change, Kind, News, SessionKey, Sessions};
use crate::content::{take, take_text};
use crate::past::{self, Page, PastAbilities, PastSession, PastSessions, PastWork};
use crate::session::{Failure, Loading, Over, Session};
use crate::user_servers::Given;

/// The code of an answer about something that is not there.
const NOT_FOUND: i64 = -32002;

impl Sessions {
    /// What the agent can do with the sessions it keeps. `None` before it is ready.
    pub fn past_abilities(&self) -> Option<PastAbilities> {
        let details = self.agent.details()?;
        Some(PastAbilities {
            list: details.supports("sessionCapabilities.list"),
            load: details.supports("loadSession"),
            resume: details.supports("sessionCapabilities.resume"),
            delete: details.supports("sessionCapabilities.delete"),
            rename: details.supports("sessionCapabilities.title"),
        })
    }

    /// The sessions the agent keeps, as far as they were asked for.
    pub fn past(&self) -> &PastSessions {
        &self.past
    }

    /// Asks the agent for the sessions of a folder that it keeps, from the start. What was listed
    /// before goes. Returns whether it was asked: only if it can.
    pub fn list_past(&mut self, folder: &Path) -> bool {
        let is_place = folder.is_absolute() && folder.to_str().is_some();
        if !is_place || !self.can(|it| it.list) {
            return false;
        }
        self.stop_listing();
        self.past.start(folder);
        self.ask_for_past();
        true
    }

    /// Asks for that list again, as far as it was found. What was stays until the new one is there,
    /// and if that does not come. Returns whether it was asked: not while anything of it is awaited.
    pub fn list_past_again(&mut self) -> bool {
        let folder = self.past.folder().map(Path::to_owned);
        let is_waited_for = self.past.is_asking() || self.past.is_looking_again();
        let Some(folder) = folder.filter(|_| !is_waited_for && self.can(|it| it.list)) else {
            return false;
        };
        if self.past.never_came() {
            return self.list_past(&folder);
        }
        self.past.start_anew();
        self.ask_for_past();
        true
    }

    /// Asks for the next part of that list, also again after it failed. Returns whether there is
    /// one, and none was asked for.
    pub fn list_more_past(&mut self) -> bool {
        if self.past.is_to_look_again() {
            return self.list_past_again();
        }
        let is_waited_for = self.past.is_asking() || self.past.is_looking_again();
        let can = self.exit.is_none() && self.past.has_more() && !is_waited_for;
        if can {
            self.ask_for_past();
        }
        can
    }

    /// Does not wait any more for a part of the list. What was found stays.
    pub fn stop_listing(&mut self) {
        if let Some(call) = self.past.stop() {
            self.agent.cancel(call);
            self.changes.insert(Change::Past);
        }
    }

    /// Opens a session that the agent keeps, `given` what a new one would be. The user has
    /// accepted that the agent works in its folder. One that is open already is given back as it
    /// is. `None` if the agent cannot, or if it is being deleted.
    pub fn open_past(&mut self, past: &PastSession, given: impl Into<Given>) -> Option<SessionKey> {
        if let Some(key) = self.key_of(&past.id) {
            // The protocol does not list children, nor may one be opened.
            return self.get(key)?.child.is_none().then_some(key);
        }
        let is_deleted = self.past.works.get(&past.id) == Some(&PastWork::Deleting);
        let is_child = self.let_go.has(&past.id);
        if is_deleted || is_child || !self.can(|it| it.load || it.resume) {
            return None;
        }
        self.last_number += 1;
        let key = SessionKey(self.last_number);
        let mut session = Session::new(&past.folder);
        session.give(key, given.into());
        session.title.clone_from(&past.title);
        session.lacks_history = !self.can(|it| it.load);
        if !session.lacks_history {
            session.conversation.start_replay();
        }
        session.loading = Some(Loading {
            id: past.id.clone(),
            call: None,
        });
        self.sessions.insert(key, session);
        self.ids.insert(past.id.clone(), key);
        // What the agent still says of when it was open before is not of this one.
        if !self.leaving.contains_key(&past.id) {
            self.ask_for(key);
        }
        self.changes.insert(Change::Session(key));
        Some(key)
    }

    /// The session that is open and is this one, if one is.
    pub fn opened(&self, past: &PastSession) -> Option<SessionKey> {
        self.key_of(&past.id)
    }

    /// An open session, or one that is over, as one that the agent keeps: to open it another time.
    /// `None` until the agent has made it.
    pub fn as_past(&self, key: SessionKey) -> Option<PastSession> {
        let session = self.get(key)?;
        Some(PastSession {
            id: session.name()?.clone(),
            folder: session.folder().to_path_buf(),
            title: session.title().map(str::to_owned),
            updated: None,
        })
    }

    /// Whether it is open, or was and is over: until the agent ends it may still write in it.
    pub fn holds(&self, past: &PastSession) -> bool {
        let mut sessions = self.sessions.values();
        sessions.any(|it| it.name() == Some(&past.id))
    }

    /// Asks the agent to delete a session that it keeps. There may be no way back: who calls this
    /// has asked the user. Returns whether it was asked: only if it can, and not for one that is
    /// open, which is to be closed first, nor for a subagent of one. Of what is open in another
    /// [`Sessions`] nothing is known here.
    pub fn delete_past(&mut self, past: &PastSession) -> bool {
        let is_open = self.opened(past).is_some() || self.let_go.has(&past.id);
        !is_open
            && self.can(|it| it.delete)
            && self.change_past(past, PastWork::Deleting, "session/delete", json!({}))
    }

    /// Asks the agent to call a session that it keeps `title`, also one that is open. Returns
    /// whether it was asked. The agent says what it made of the title.
    pub fn rename_past(&mut self, past: &PastSession, title: &str) -> bool {
        let params = json!({"title": title});
        self.can(|it| it.rename)
            && self.change_past(past, PastWork::Renaming, "session/set_title", params)
    }

    fn can(&self, what: impl Fn(PastAbilities) -> bool) -> bool {
        self.exit.is_none() && self.past_abilities().is_some_and(what)
    }

    fn ask_for_past(&mut self) {
        let Some(folder) = self.past.folder().map(Path::to_owned) else {
            return;
        };
        let mut params = json!({"cwd": folder});
        if let Some(cursor) = self.past.next() {
            params["cursor"] = cursor.into();
        }
        self.last_number += 1;
        let (number, send) = (self.last_number, self.send.clone());
        let call = self.agent.request("session/list", params, move |answer| {
            let page = answer.map(|it| Page::read(it, &folder));
            send(News(Kind::Listed(number, page)));
        });
        self.past.ask(number, call);
        self.changes.insert(Change::Past);
    }

    /// One thing at a time is asked of each.
    fn change_past(
        &mut self,
        past: &PastSession,
        work: PastWork,
        method: &str,
        mut params: Value,
    ) -> bool {
        if self.past.is_changing(&past.id) {
            return false;
        }
        params["sessionId"] = past.id.clone().into();
        self.past.works.insert(past.id.clone(), work);
        self.changes.insert(Change::Past);
        self.last_number += 1;
        let (number, send, id) = (self.last_number, self.send.clone(), past.id.clone());
        self.agent.request(method, params, move |answer| {
            send(News(Kind::PastChanged(number, id, answer)));
        });
        true
    }

    pub(super) fn listed(&mut self, number: u64, page: Result<Option<Page>, RequestError>) {
        let page = match page {
            Ok(page) => {
                let reason = "the agent's list of sessions is not understood";
                page.ok_or_else(|| Failure::Broken(reason.into()))
            }
            Err(error) => Err(self.failed(number, error)),
        };
        if self.past.answered(number, page) {
            if self.past.is_anew_short() {
                self.ask_for_past();
            }
            self.changes.insert(Change::Past);
        }
    }

    /// The agent has deleted or renamed one, or not.
    pub(super) fn past_changed(
        &mut self,
        number: u64,
        id: String,
        answer: Result<Value, RequestError>,
    ) {
        self.changes.insert(Change::Past);
        let is_deleted = self.past.works.remove(&id) == Some(PastWork::Deleting);
        let failure = match answer {
            Ok(_) if is_deleted => return self.past.remove(id),
            // As the protocol has it: one that is not there is as good as deleted.
            Err(RequestError::Response(error)) if is_deleted && error.code == NOT_FOUND => {
                return self.past.remove(id);
            }
            Ok(mut answer) => match take_text(&mut answer, "title") {
                Some(title) => return self.renamed(&id, Some(title)),
                None => Failure::Broken("the agent did not say the name of the session".into()),
            },
            Err(error) => self.failed(number, error),
        };
        let failed = match is_deleted {
            true => PastWork::NotDeleted(failure),
            false => PastWork::NotRenamed(failure),
        };
        self.past.works.insert(id, failed);
    }

    /// The request with this number was not done.
    pub(super) fn failed(&mut self, number: u64, error: RequestError) -> Failure {
        match error {
            RequestError::Response(error) => {
                if self.auth.refused(number, &error) {
                    self.changes.insert(Change::Auth);
                }
                Failure::Refused(error)
            }
            RequestError::Closed => {
                self.disconnected();
                Failure::Disconnected
            }
        }
    }

    /// The agent says what a session is called now: where it is listed, and where it is open.
    fn renamed(&mut self, id: &str, title: Option<String>) {
        let title = title.and_then(|it| past::title(it, id));
        if self.past.change(id, |it| it.title.clone_from(&title)) {
            self.changes.insert(Change::Past);
        }
        if let Some(key) = self.key_of(id)
            && let Some(session) = self.sessions.get_mut(&key)
            && session.title != title
        {
            session.title = title;
            self.changes.insert(Change::Session(key));
        }
    }

    /// The agent says of a session, in it, what it is called and when it was last used. A field
    /// that is not there is as it was, and one that is null is taken away.
    pub(super) fn informed(&mut self, key: SessionKey, mut update: Value) {
        let Some(id) = self.get(key).and_then(Session::name).cloned() else {
            return;
        };
        match take(&mut update, "title") {
            Some(Value::String(title)) => self.renamed(&id, Some(title)),
            Some(Value::Null) => self.renamed(&id, None),
            _ => {}
        }
        if let Some(updated) = update.get("updatedAt") {
            let updated = updated.as_str().and_then(past::time);
            if self.past.change(&id, |it| it.updated = updated) {
                self.changes.insert(Change::Past);
            }
        }
    }

    /// The agent has said all that it says of a session it opened again, or cannot open it.
    pub(super) fn loaded(
        &mut self,
        key: SessionKey,
        id: String,
        answer: Result<Value, RequestError>,
    ) {
        if !self.sessions.contains_key(&key) {
            // Closed meanwhile, and the agent told so.
            return self.left(&id);
        }
        let answer = answer.map_err(|error| self.failed(key.0, error));
        let answer = answer.and_then(|it| self.check_copy(key).map(|()| it));
        let Some(session) = self.sessions.get_mut(&key) else {
            return;
        };
        if session.over.is_some() {
            return;
        }
        session.loading = None;
        let (has_failed, was_replay) = (answer.is_err(), !session.lacks_history);
        match answer {
            Ok(mut said) => {
                session.id = Some(id.clone());
                session.options.start(&mut said);
            }
            Err(failure) => {
                session.over = Some(Over::Failed(failure));
                let mut served = std::mem::take(&mut session.served);
                self.stop_serving(&mut served);
            }
        }
        // No tool of that time is still at work, nor in a subagent. Those of one that is not open
        // are not either.
        for key in std::iter::once(key).chain(self.descendants(key)) {
            let Some(session) = self.sessions.get_mut(&key) else {
                continue;
            };
            if has_failed && session.over.is_none() {
                session.end(Over::Ended);
            }
            if has_failed || was_replay {
                let entries = session.conversation.end_replay();
                self.changed(key, entries);
            }
        }
        self.end_fork(key, &id, has_failed);
        self.forget_early();
    }

    /// Whether a session of before is not open yet, or the one that this is under.
    pub(super) fn is_loading(&self, key: SessionKey) -> bool {
        self.root_of(key).is_some_and(Session::is_loading)
    }

    /// Whether the agent is still saying what was said in it before, or makes it as a copy.
    pub(super) fn is_replaying(&self, key: SessionKey) -> bool {
        let root = self.root_of(key);
        root.is_some_and(|it| it.fork.is_some() || it.is_loading() && !it.lacks_history())
    }

    fn root_of(&self, key: SessionKey) -> Option<&Session> {
        self.get(self.with_parents(key).last()?)
    }

    /// The agent has answered something that ends what it says of a session that was closed here.
    /// When that was the last, one that waits to be opened again is asked for.
    pub(super) fn left(&mut self, id: &str) {
        let Some(count) = self.leaving.get_mut(id) else {
            return;
        };
        *count -= 1;
        if *count > 0 {
            return;
        }
        self.leaving.remove(id);
        if let Some(key) = self.key_of(id).filter(|it| self.is_loading(*it)) {
            self.ask_for(key);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use serde_json::Value;

    use super::super::children::tests::{made, say, silent, text};
    use super::*;

    #[test]
    fn what_a_closed_session_still_says_takes_no_room() {
        let (mut sessions, _) = silent();
        sessions.leaving.insert("a".into(), 1);
        say(&mut sessions, "a", text(1));
        say(&mut sessions, "b", text(1));
        assert_eq!(["a", "b"].map(|id| sessions.early.take(id).len()), [0, 1]);
    }

    #[test]
    fn one_that_waited_for_nothing_is_not_asked_for_when_another_of_its_name_has_left() {
        let (mut sessions, key) = silent();
        made(&mut sessions, key);
        sessions.leaving.insert("a".into(), 1);
        let ask = |it: &Sessions| it.agent.request("_echo", Value::Null, |_| {}).0;
        let before = ask(&sessions);
        sessions.left("a");
        assert!(sessions.leaving.is_empty());
        assert_eq!(ask(&sessions), before + 1);
    }

    #[test]
    fn the_name_of_one_that_was_not_opened_is_free_when_it_is_closed() {
        let (mut sessions, key) = silent();
        sessions.sessions.get_mut(&key).unwrap().loading = Some(Loading {
            id: "a".into(),
            call: None,
        });
        sessions.ids.insert("a".into(), key);
        assert!(sessions.close(key).is_some());
        assert!(sessions.ids.is_empty());
    }
}
