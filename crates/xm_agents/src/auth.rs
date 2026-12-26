//! Whether the user is signed in to an agent, as the agent says it, and signing them in
//! (`authenticate`).
//!
//! The agent does all of it. Its tokens are its own: nothing here asks for one, and the
//! protocol has no place for one either. A way to sign in that is a program in a terminal
//! ([`AuthKind::Terminal`](crate::AuthKind)) is not of here: whoever has the terminal runs it,
//! and then starts the agent again.

use serde_json::Value;
use xm_process::rpc::{RequestError, ResponseError};

use crate::agent::Call;

/// The code an agent refuses something with when the user has to sign in to it first.
pub const AUTH_REQUIRED: i64 = -32000;

/// Whether the user is signed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SignedIn {
    Yes,
    No,
    /// The agent did not say it.
    #[default]
    Unknown,
}

/// A request to sign the user in, with the number that its answer comes with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Attempt {
    pub number: u64,
    pub call: Call,
}

/// What is known of the account of the user with an agent.
#[derive(Debug, Default)]
pub struct Auth {
    said: SignedIn,
    /// What signs the user in now.
    attempt: Option<Attempt>,
    /// Those that the user gave up, which the agent may still answer.
    given_up: Vec<Attempt>,
    failure: Option<ResponseError>,
    is_done: bool,
}

impl Auth {
    /// What the agent said last.
    pub fn said(&self) -> SignedIn {
        self.said
    }

    /// Whether the agent signs the user in now, which can take as long as they do in a browser.
    pub fn is_signing_in(&self) -> bool {
        self.attempt.is_some()
    }

    /// Why the agent did not sign the user in when it was last asked to.
    pub fn failure(&self) -> Option<&ResponseError> {
        self.failure.as_ref()
    }

    /// Whether the agent has signed the user in since this was last asked.
    pub(crate) fn take_done(&mut self) -> bool {
        std::mem::take(&mut self.is_done)
    }

    pub(crate) fn start(&mut self, attempt: Attempt) {
        (self.attempt, self.failure) = (Some(attempt), None);
    }

    /// The user does not wait for it any more: what is to be cancelled.
    pub(crate) fn give_up(&mut self) -> Option<Call> {
        let attempt = self.attempt.take()?;
        self.given_up.push(attempt);
        Some(attempt.call)
    }

    pub(crate) fn is_given_up(&self, call: Call) -> bool {
        self.given_up.iter().any(|it| it.call == call)
    }

    /// The answer to the attempt with this number. What was given up can still have been done,
    /// and then counts.
    pub(crate) fn finish(&mut self, number: u64, answer: Result<Value, RequestError>) {
        self.given_up.retain(|it| it.number != number);
        let is_awaited = self.attempt.take_if(|it| it.number == number).is_some();
        match answer {
            Ok(_) => (self.said, self.is_done, self.failure) = (SignedIn::Yes, true, None),
            Err(RequestError::Response(error)) if is_awaited => self.failure = Some(error),
            // Nobody waits for that one, or the agent ended, which is told as that.
            Err(_) => {}
        }
    }

    /// A session or a prompt was refused with `error`. Returns whether that is news of this.
    pub(crate) fn refused(&mut self, error: &ResponseError) -> bool {
        let is_news = error.code == AUTH_REQUIRED;
        if is_news {
            self.said = SignedIn::No;
        }
        is_news
    }

    /// A prompt was answered, so that the user is not signed in is not so any more. It does not
    /// say that they are: the model may need no account.
    pub(crate) fn answered(&mut self) -> bool {
        let is_news = self.said == SignedIn::No;
        if is_news {
            self.said = SignedIn::Unknown;
        }
        is_news
    }
}
