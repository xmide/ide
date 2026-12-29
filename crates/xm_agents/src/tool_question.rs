//! What xmide itself asks the user before one of its tools does something (decision-127).
//!
//! The question and the calls that wait for it are two things, as an agent waits only so long for
//! one call and the user may be away. A call is told in time that there is no answer yet, and that
//! it can come again; the question stays, and the same call joins it when it comes. So a yes counts
//! once, for however many calls.
//!
//! What came out while no call waited is for the one that comes back at once. Later it would be told
//! of files that the agent has changed since, as tests that passed before that: it is a new question.
//!
//! Who does what is asked for says when time passes: nothing here has a clock.

use std::time::{Duration, Instant};

use crate::content::Content;
use crate::tools::{ToolRequest, ToolRequestId};

/// How long a call waits, whichever way it came. The agent must not give up first, as then its model
/// reads of an error and not of a question. By their documentation Codex waits 60 seconds, and Claude
/// may count 60 until an answer begins. This leaves some of them for the way there and back.
pub const PATIENCE: Duration = Duration::from_secs(45);

/// How many questions of a session and those under it may wait for the user, with those that they said
/// no to since they wrote. Else an agent could ask with one letter more until they give in.
const MAX_QUESTIONS: usize = 5;

/// After so many calls in a turn the model is told to end it: each one costs one more of its answers.
const MAX_CALLS: usize = 3;

const TOO_MANY: &str = "Nothing was done, and the user was not asked: too many questions wait for \
    them, or they said no to as many. End your turn and tell them what you need.";
const REFUSED: &str = "The user said no, so nothing was done. Do not ask for it again \
    unless they tell you to.";
const NOT_YET: &str = "Nothing was done yet: the user has not answered. The question is still \
    there: call again with the same arguments, before you do anything else.";
const STILL_NOT: &str = "Nothing was done yet: the user has not answered. The question is still \
    there. End your turn and tell the user what waits for them.";
const AT_WORK: &str = "The user said yes and it is being done. For what comes out, call again with \
    the same arguments, before you do anything else.";
const EARLIER: &str = "This was started before you called again. What you changed since then may not be \
    in it: if you did, call once more for a new run.";

/// What came out, or why nothing did.
pub(crate) type Answer = Result<Vec<Content>, String>;

/// Whether the user lets a tool do what an agent asks for.
#[derive(Clone, Debug)]
pub struct ToolQuestion {
    /// The first call. The question has its id, also once that call was told to come again.
    request: ToolRequest,
    /// The calls that wait, and since when.
    calls: Vec<(ToolRequestId, Instant)>,
    /// How many were told to come again since the user wrote.
    told: usize,
    /// When the last one was.
    told_at: Option<Instant>,
    state: State,
}

#[derive(Clone, Debug)]
enum State {
    Asked,
    /// The user said yes, and it is being done. Whether a call came since then.
    Allowed {
        is_joined: bool,
    },
    /// What came out, for the next call, as none waited for it.
    Done(Answer),
    /// The user said no, which counts for each call until they write.
    Refused {
        is_told: bool,
    },
}

impl ToolQuestion {
    /// What is asked for. [`ToolRequest::id`] is what the question is answered by.
    pub fn request(&self) -> &ToolRequest {
        &self.request
    }

    fn is_asked(&self) -> bool {
        matches!(self.state, State::Asked)
    }

    /// Whether a call waits for the answer now. One that was told to come again does not.
    pub fn is_waited_for(&self) -> bool {
        !self.calls.is_empty()
    }

    /// Whether what came out is not for a call that comes `now`: the agent did not come back at once.
    fn is_past(&self, now: Instant) -> bool {
        let is_late = self.told_at.is_none_or(|it| it + PATIENCE <= now);
        is_late && matches!(self.state, State::Done(_))
    }

    fn take_calls(&mut self) -> Vec<ToolRequestId> {
        self.calls.drain(..).map(|it| it.0).collect()
    }
}

/// Those of one session, in the order they came.
#[derive(Default)]
pub(crate) struct ToolQuestions(Vec<ToolQuestion>);

impl ToolQuestions {
    /// Those that wait for the user.
    pub fn asked(&self) -> impl Iterator<Item = &ToolQuestion> {
        self.0.iter().filter(|it| it.is_asked())
    }

    /// Those that count for how many there may be.
    pub fn counted(&self) -> impl Iterator<Item = &ToolQuestion> {
        let counts = |it: &State| matches!(it, State::Asked | State::Refused { is_told: true });
        self.0.iter().filter(move |it| counts(&it.state))
    }

    /// A call asks for something now, while `count` questions of its chat are [`Self::counted`]. What it
    /// is told, if it does not wait.
    pub fn ask(&mut self, request: ToolRequest, now: Instant, count: usize) -> Option<Answer> {
        self.0.retain(|it| !it.is_past(now));
        let call = (request.id, now);
        let Some(at) = self.0.iter().position(|it| it.request.is_same(&request)) else {
            if count >= MAX_QUESTIONS {
                return Some(Err(TOO_MANY.into()));
            }
            self.0.push(ToolQuestion {
                request,
                calls: vec![call],
                told: 0,
                told_at: None,
                state: State::Asked,
            });
            return None;
        };
        match &mut self.0[at].state {
            State::Asked => {}
            State::Allowed { is_joined } => *is_joined = true,
            State::Refused { is_told } => {
                *is_told = true;
                return Some(Err(REFUSED.into()));
            }
            State::Done(answer) => {
                let answer = answer.clone();
                self.0.remove(at);
                return Some(answer);
            }
        }
        self.0[at].calls.push(call);
        None
    }

    fn asked_as(&mut self, id: ToolRequestId) -> Option<&mut ToolQuestion> {
        let mut all = self.0.iter_mut().filter(|it| it.is_asked());
        all.find(|it| it.request.id == id)
    }

    /// The user says yes to `id`: what is to be done. Only once.
    pub fn allow(&mut self, id: ToolRequestId) -> Option<ToolRequest> {
        let question = self.asked_as(id)?;
        question.state = State::Allowed { is_joined: false };
        Some(question.request.clone())
    }

    /// Whether `id` has its yes, and what comes out is not known yet.
    pub fn is_allowed(&self, id: ToolRequestId) -> bool {
        let is_it = |it: &ToolQuestion| it.request.id == id;
        let mut all = self.0.iter().filter(|it| is_it(it));
        all.any(|it| matches!(it.state, State::Allowed { .. }))
    }

    /// The user says no to `id`, which has no yes yet. The calls that wait for it, and what they are
    /// told.
    pub fn refuse(&mut self, id: ToolRequestId) -> Option<(Vec<ToolRequestId>, Answer)> {
        let question = self.asked_as(id)?;
        let calls = question.take_calls();
        let is_told = !calls.is_empty();
        question.state = State::Refused { is_told };
        Some((calls, Err(REFUSED.into())))
    }

    /// What came out of `id`, or why nothing will. The calls that wait for it, and what they are told.
    pub fn settle(
        &mut self,
        id: ToolRequestId,
        answer: &Answer,
    ) -> Option<(Vec<ToolRequestId>, Answer)> {
        let is_open = |it: &State| matches!(it, State::Asked | State::Allowed { .. });
        let mut all = self.0.iter();
        let at = all.position(|it| it.request.id == id && is_open(&it.state))?;
        let mut question = self.0.remove(at);
        let (calls, mut answer) = (question.take_calls(), answer.clone());
        if let State::Allowed { is_joined } = question.state {
            if let Ok(content) = &mut answer
                && (is_joined || calls.is_empty())
            {
                content.insert(0, Content::Text(EARLIER.into()));
            }
            if calls.is_empty() {
                question.state = State::Done(answer.clone());
                self.0.insert(at, question);
            }
        }
        Some((calls, answer))
    }

    /// The calls that waited long enough, which do not wait any more, and what they are told.
    pub fn take_late(&mut self, now: Instant) -> Vec<(ToolRequestId, &'static str)> {
        let mut late = Vec::new();
        for question in &mut self.0 {
            let is_asked = question.is_asked();
            let calls = question.calls.extract_if(.., |it| it.1 + PATIENCE <= now);
            for (call, _) in calls {
                question.told += 1;
                question.told_at = Some(now);
                late.push(match question.told < MAX_CALLS {
                    _ if !is_asked => (call, AT_WORK),
                    true => (call, NOT_YET),
                    false => (call, STILL_NOT),
                });
            }
        }
        late
    }

    /// The calls that wait, and since when.
    pub fn calls(&self) -> impl Iterator<Item = (ToolRequestId, Instant)> {
        self.0.iter().flat_map(|it| it.calls.iter().copied())
    }

    /// The agent does not want the answer to `call` any more. With its last call a question goes, but
    /// not one that has its yes: that is being done.
    pub fn forget_call(&mut self, call: ToolRequestId) {
        self.0.retain_mut(|it| {
            let before = it.calls.len();
            it.calls.retain(|it| it.0 != call);
            it.calls.len() == before || !it.calls.is_empty() || !it.is_asked()
        });
    }

    /// The user writes again: what they said no to may be asked for once more, if the agent knew of
    /// the no, and what came out is of the turn before.
    pub fn start_turn(&mut self) {
        let is_over = |it: &State| matches!(it, State::Refused { is_told: true } | State::Done(_));
        self.0.retain(|it| !is_over(&it.state));
        self.0.iter_mut().for_each(|it| it.told = 0);
    }

    /// Nothing of all that is done any more.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sessions::SessionKey;

    #[test]
    fn only_what_is_the_same_in_all_joins_a_question() {
        let request =
            |id, folder: &str, set: &str, tool: &str, on: serde_json::Value| ToolRequest {
                id: ToolRequestId(id),
                session: SessionKey::default(),
                folder: folder.into(),
                lent_to: SessionKey::default(),
                set: set.into(),
                tool: tool.into(),
                arguments: json!({"on": on, "off": null}).as_object().unwrap().clone(),
            };
        let now = Instant::now();
        let mut all = ToolQuestions::default();
        for (id, folder, set, tool, on, count) in [
            (1, "/a", "s", "act", json!("1"), 1),
            (2, "/a", "s", "act", json!("1"), 1),
            (3, "/b", "s", "act", json!("1"), 2),
            (4, "/a", "t", "act", json!("1"), 3),
            (5, "/a", "s", "do", json!("1"), 4),
            (6, "/a", "s", "act", json!(1), 5),
        ] {
            let told = all.ask(request(id, folder, set, tool, on), now, 0);
            assert_eq!((told, all.asked().count()), (None, count), "{id}");
        }
    }
}
