//! The sessions that the agent keeps from before ([`PastSessions`]): listed and deleted.
//!
//! Nothing is asked for that the agent did not say it can ([`Sessions::past_abilities`]).

use std::path::Path;

use serde_json::{Value, json};
use xm_process::rpc::RequestError;

use super::{Change, Kind, News, SessionKey, Sessions};
use crate::past::{Page, PastAbilities, PastSession, PastSessions, PastWork};
use crate::session::Failure;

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

    /// Asks for the next part of that list, also again after it failed. Returns whether there is
    /// one, and none was asked for.
    pub fn list_more_past(&mut self) -> bool {
        let can = self.exit.is_none() && self.past.has_more() && !self.past.is_asking();
        if can {
            self.ask_for_past();
        }
        can
    }

    /// Does not wait any more for a part of the list. What was found stays.
    pub fn stop_listing(&mut self) {
        if let Some((_, call)) = self.past.asked.take() {
            self.agent.cancel(call);
            self.changes.insert(Change::Past);
        }
    }

    /// The session that is open and is this one, if one is.
    pub fn opened(&self, past: &PastSession) -> Option<SessionKey> {
        self.key_of(&past.id)
    }

    /// Asks the agent to delete a session that it keeps. There may be no way back: who calls this
    /// has asked the user. Returns whether it was asked: only if it can, and not for one that is
    /// open, which is to be closed first, nor for a subagent of one. Of what is open in another
    /// [`Sessions`] nothing is known here.
    pub fn delete_past(&mut self, past: &PastSession) -> bool {
        let is_asked = self.past.works.get(&past.id) == Some(&PastWork::Deleting);
        let is_open = self.opened(past).is_some() || self.let_go.has(&past.id);
        if is_asked || is_open || !self.can(|it| it.delete) {
            return false;
        }
        let (send, id) = (self.send.clone(), past.id.clone());
        self.past.works.insert(id.clone(), PastWork::Deleting);
        self.changes.insert(Change::Past);
        let params = json!({"sessionId": id});
        self.agent.request("session/delete", params, move |answer| {
            send(News(Kind::PastDeleted(id, answer)));
        });
        true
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

    pub(super) fn listed(&mut self, number: u64, page: Result<Option<Page>, RequestError>) {
        let page = match page {
            Ok(page) => {
                let reason = "the agent's list of sessions is not understood";
                page.ok_or_else(|| Failure::Broken(reason.into()))
            }
            Err(error) => Err(self.failed(error)),
        };
        if self.past.answered(number, page) {
            self.changes.insert(Change::Past);
        }
    }

    /// The agent has deleted one, or not.
    pub(super) fn past_deleted(&mut self, id: String, answer: Result<Value, RequestError>) {
        self.changes.insert(Change::Past);
        self.past.works.remove(&id);
        match answer {
            // As the protocol has it: one that is not there is as good as deleted.
            Err(RequestError::Response(error)) if error.code == NOT_FOUND => self.past.remove(id),
            Ok(_) => self.past.remove(id),
            Err(error) => {
                let failure = self.failed(error);
                self.past.works.insert(id, PastWork::Failed(failure));
            }
        }
    }

    fn failed(&mut self, error: RequestError) -> Failure {
        match error {
            RequestError::Response(error) => {
                if self.auth.refused(&error) {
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
}
