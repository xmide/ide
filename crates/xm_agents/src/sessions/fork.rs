//! A session that is made as the copy of another one, up to a message of the user or whole, to go on
//! from there in another way (TASK-291). The other one stays as it is, whatever it does meanwhile.
//!
//! Only the agent knows where a copy can end, and says so with its cursors
//! (`conversation/cursors.rs`): [`Sessions::point_before`] is of one that it gave for this session.
//! The copy can be made in another [`Sessions`] of the same agent, as each chat has a process of its
//! own.
//!
//! 1. The agent is asked for the copy (`session/fork`), with the folder and all that a new session is
//!    given: nothing of that is taken from the other one.
//! 2. Its answer has nothing of what was said, so the copy is opened as one of before
//!    (`session/load`). It is told of the same servers: an agent for which it is open already goes
//!    on with what it has.
//! 3. An agent can leave out the point and copy all, without a word, as OpenCode 2.3.2 does with one
//!    that it did not give. So what the user said in the copy is compared with what they said before
//!    the message and after it. No point is given where that would not tell.
//!
//! A whole one is copied only while nothing goes on in it, as agents differ in what they copy of that.
//! The agent is told the place of its end if it named that one, and else none, which is the same. All
//! that the user said has to be in the copy.
//!
//! Until then nothing of the copy is seen, and if anything fails nothing is. The agent is told to
//! close it, and not to delete it: what it named may be something else than a copy.

use std::path::Path;

use serde_json::Value;
use xm_process::rpc::RequestError;

use super::{Kind, News, SessionKey, SessionState, Sessions};
use crate::conversation::{Conversation, Said};
use crate::session::{Failure, Loading, Over, Session};
use crate::user_servers::Given;

const NOT_COPIED: &str =
    "the agent did not copy the chat up to the message, or it cannot be told whether it did";

const NOT_ALL_COPIED: &str = "the agent did not copy all that you said in the chat";

/// Where a session can be forked: before one message of the user, or at its end.
#[derive(Clone)]
pub struct ForkPoint {
    /// How the agent names itself, and its names for the session and for the place.
    agent: Option<String>,
    session: String,
    /// `None` for all of it, if the agent named no place at the end.
    cursor: Option<String>,
    said: Said,
}

impl ForkPoint {
    /// Whether it is at the end.
    pub fn is_whole(&self) -> bool {
        self.said.is_whole()
    }
}

/// A copy that is not there yet, or failed.
pub(crate) struct Fork {
    point: ForkPoint,
    /// What it was asked for with, to be opened with the same.
    asked: Value,
    /// What is seen of it: nothing.
    pub shown: Conversation,
}

impl Sessions {
    /// Where to fork a session so that this entry, a message of the user, and all after it are not in
    /// the copy. `None` if the agent cannot do it there, or if it would not be known for certain that
    /// it did. Nor is there one before the first message, where a new session is the same, before one
    /// that is still being answered, or in a session of which not all is known.
    ///
    /// There can be one once the agent has ended, for another process of it.
    ///
    /// It looks at the whole conversation, so it is not for each frame.
    pub fn point_before(&self, key: SessionKey, entry: usize) -> Option<ForkPoint> {
        let session = self.forked_before(key, entry)?;
        let (cursor, said) = session.conversation.cursor_before(entry)?;
        Some(ForkPoint {
            agent: self.agent_name(),
            session: session.id.clone()?,
            cursor: Some(cursor.to_owned()),
            said,
        })
    }

    /// Whether the agent showed in this session that it can fork it after this entry, a message of
    /// the user: enough for the first one, before which nothing is copied. As [`Self::point_before`],
    /// not while that is answered or if not all is known.
    pub fn has_point_after(&self, key: SessionKey, entry: usize) -> bool {
        let session = self.forked_before(key, entry);
        session.is_some_and(|it| it.conversation.has_cursor_after(entry))
    }

    fn forked_before(&self, key: SessionKey, entry: usize) -> Option<&Session> {
        let session = self.get(key).filter(|_| self.can_fork())?;
        let is_last = session.conversation.is_of_last_turn(entry);
        let is_answered_now = session.turn.is_some() && is_last;
        let is_out = session.child.is_some() || session.lacks_history || is_answered_now;
        (!is_out).then_some(session)
    }

    /// Where to fork a session so that all of it is in the copy. `None` if the agent cannot do it,
    /// while anything goes on in the session, or if it would not be known whether all is there.
    ///
    /// It looks at the whole conversation, so it is not for each frame.
    pub fn point_at_end(&self, key: SessionKey) -> Option<ForkPoint> {
        let session = self.get(key).filter(|_| self.can_fork())?;
        let is_at_rest = session.state() == SessionState::Idle && !session.may_go_on();
        if session.child.is_some() || session.lacks_history || !is_at_rest {
            return None;
        }
        let (cursor, said) = session.conversation.cursor_at_end()?;
        Some(ForkPoint {
            agent: self.agent_name(),
            session: session.id.clone()?,
            cursor: cursor.map(str::to_owned),
            said,
        })
    }

    /// Makes a session as the copy of another up to this point, in `folder` and `given` what a new
    /// one would be. The user has accepted that the agent works there. Until it is there and was
    /// compared it is [`SessionState::Starting`] and has nothing in its conversation, and if it fails
    /// it stays so and is over. `None` if this agent cannot do it, is not ready or is not the one that
    /// gave the point.
    ///
    /// [`SessionState::Starting`]: crate::SessionState::Starting
    pub fn fork(
        &mut self,
        point: &ForkPoint,
        folder: &Path,
        given: impl Into<Given>,
    ) -> Option<SessionKey> {
        let is_place = folder.is_absolute() && folder.to_str().is_some();
        let can = self.can_fork() && self.exit.is_none();
        if !is_place || !can || self.agent_name() != point.agent {
            return None;
        }
        let key = self.create_as(folder, given.into(), |it| {
            it.fork = Some(Fork {
                point: point.clone(),
                asked: Value::Null,
                shown: Conversation::default(),
            });
        });
        Some(key)
    }

    /// Whether the agent can copy a session, and open the copy.
    pub fn can_fork(&self) -> bool {
        let details = self.agent.details();
        details
            .is_some_and(|it| it.supports("sessionCapabilities.fork") && it.supports("loadSession"))
    }

    fn agent_name(&self) -> Option<String> {
        let info = self.agent.details()?.info.as_ref()?;
        Some(info.name.clone())
    }

    /// `params` are the folder and the servers.
    pub(super) fn ask_to_fork(&mut self, key: SessionKey, mut params: Value) {
        let Some(session) = self.sessions.get_mut(&key) else {
            return;
        };
        let secrets = session.secrets.clone();
        let Some(fork) = &mut session.fork else {
            return;
        };
        fork.asked = params.clone();
        let source = fork.point.session.clone();
        params["sessionId"] = source.clone().into();
        if let Some(cursor) = &fork.point.cursor {
            params["cursorId"] = cursor.clone().into();
        }
        let send = self.send.clone();
        self.agent.request("session/fork", params, move |answer| {
            send(News(Kind::Forked(key, source, secrets.hide_in(answer))));
        });
    }

    /// The agent has made the copy, or not. `source` is its name for the session that was forked.
    pub(super) fn forked(
        &mut self,
        key: SessionKey,
        source: &str,
        answer: Result<Value, RequestError>,
    ) {
        let made = answer.map_err(|error| self.failed(key.0, error));
        // That one is not to be opened twice, nor closed. It may be open in another process only.
        let made = made.and_then(|mut answer| match answer["sessionId"] == source {
            true => Err(Failure::Broken("the agent did not make a copy".into())),
            false => self.name_in(&mut answer),
        });
        let Some(session) = self.sessions.get_mut(&key) else {
            // Closed before it was there.
            if let Ok(id) = made {
                self.leave(&id);
            }
            return;
        };
        if session.over.is_some() {
            return;
        }
        match made {
            Ok(id) => {
                session.conversation.start_replay();
                let asked = session.fork.as_mut().map(|it| it.asked.take());
                session.loading = Some(Loading {
                    id: id.clone(),
                    call: None,
                });
                self.ids.insert(id, key);
                self.ask_to_open(key, asked.unwrap_or_default());
            }
            Err(failure) => {
                session.over = Some(Over::Failed(failure));
                let mut served = std::mem::take(&mut session.served);
                self.stop_serving(&mut served);
            }
        }
        self.changed(key, None);
        self.forget_early();
    }

    /// Whether what was opened is what was asked for, if that is a copy.
    pub(super) fn check_copy(&self, key: SessionKey) -> Result<(), Failure> {
        let session = self.get(key);
        let fork = session.and_then(|it| Some((it, it.fork.as_ref()?)));
        match fork {
            Some((it, fork)) if !it.conversation.is_copy(&fork.point.said) => {
                let is_whole = fork.point.is_whole();
                let why = if is_whole { NOT_ALL_COPIED } else { NOT_COPIED };
                Err(Failure::Broken(why.into()))
            }
            _ => Ok(()),
        }
    }

    /// The copy that the agent calls `id` was opened and is right, or not. It is no copy any more
    /// then: it is seen, or it is gone but for why.
    pub(super) fn end_fork(&mut self, key: SessionKey, id: &str, has_failed: bool) {
        let Some(session) = self.sessions.get_mut(&key).filter(|it| it.fork.is_some()) else {
            return;
        };
        if !has_failed {
            session.fork = None;
            let entries = 0..session.conversation.entries().len();
            return self.changed(key, entries);
        }
        session.conversation = Conversation::default();
        for child in self.descendants(key) {
            self.remove(child);
        }
        self.forget_changes();
        self.ids.remove(id);
        self.leave(id);
    }
}
