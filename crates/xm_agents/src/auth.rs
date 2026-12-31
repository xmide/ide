//! Whether the user is signed in to an agent, as the agent says it, and signing them in
//! (`authenticate`) or out (`logout`).
//!
//! The agent does all of it. Its tokens are its own: nothing here asks for one, and the
//! protocol has no place for one either. A way to sign in that is a program in a terminal
//! ([`AuthKind::Terminal`](crate::AuthKind)) is not of here: whoever has the terminal runs it,
//! and then starts the agent again.

use std::sync::Arc;

use serde_json::Value;
use xm_process::rpc::{RequestError, ResponseError};

use crate::accounts::Accounts;
use crate::agent::Call;

/// The code an agent refuses something with when the user has to sign in to it first.
pub const AUTH_REQUIRED: i64 = -32000;

/// Whether the user is signed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SignedIn {
    Yes,
    No,
    /// The agent works without, as with a model of this machine.
    NotNeeded,
    /// The agent did not say it, or does not know.
    #[default]
    Unknown,
}

impl SignedIn {
    /// Reads the answer to `auth/status`, or its update.
    pub(crate) fn read(status: &Value) -> Self {
        match status["state"].as_str() {
            Some("authenticated") => Self::Yes,
            Some("unauthenticated") => Self::No,
            Some("not_required") => Self::NotNeeded,
            _ => Self::Unknown,
        }
    }
}

/// What an agent is asked to do about the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthWork {
    SigningIn,
    SigningOut,
}

/// A request to sign the user in or out, with the number that its answer comes with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Attempt {
    pub work: AuthWork,
    pub number: u64,
    pub call: Call,
}

/// What is known of the account of the user with an agent.
#[derive(Debug, Default)]
pub struct Auth {
    said: SignedIn,
    /// Who the user is signed in as, if the agent said it with that.
    accounts: Option<Arc<Accounts>>,
    /// Whether it was said since this was last asked.
    is_said: bool,
    /// The number of the question whose answer is still to count: the last one, while nothing newer
    /// than it is known.
    pub(crate) asked: Option<u64>,
    /// What signs the user in or out now.
    attempt: Option<Attempt>,
    /// Those that the user gave up, which the agent may still answer.
    given_up: Vec<Attempt>,
    failure: Option<(AuthWork, ResponseError)>,
    done: Option<AuthWork>,
    refusals: usize,
}

impl Auth {
    /// What the agent said last.
    pub fn said(&self) -> SignedIn {
        self.said
    }

    /// Who the user is signed in as, if the agent says it. Not to be held by anybody else: see
    /// [`Accounts`].
    pub fn accounts(&self) -> Option<&Arc<Accounts>> {
        self.accounts.as_ref()
    }

    /// What the agent does now. Signing in can take as long as the user does in a browser.
    pub fn work(&self) -> Option<AuthWork> {
        Some(self.attempt?.work)
    }

    /// How many times something was refused as the user was not signed in.
    pub fn refusals(&self) -> usize {
        self.refusals
    }

    /// Why the agent did not do what it was last asked to.
    pub fn failure(&self) -> Option<&(AuthWork, ResponseError)> {
        self.failure.as_ref()
    }

    /// What the agent has done since this was last asked, the last of it.
    pub(crate) fn take_done(&mut self) -> Option<AuthWork> {
        self.done.take()
    }

    /// What the agent said since this was last asked, also if it is the same as before.
    pub(crate) fn take_said(&mut self) -> Option<SignedIn> {
        std::mem::take(&mut self.is_said).then_some(self.said)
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
        let of_given_up = self.given_up.iter().find(|it| it.number == number).copied();
        let awaited = self.attempt.take_if(|it| it.number == number);
        self.given_up.retain(|it| it.number != number);
        let Some(work) = awaited.or(of_given_up).map(|it| it.work) else {
            return;
        };
        match answer {
            Ok(_) => {
                (self.failure, self.asked) = (None, None);
                self.done = Some(work);
                self.hear(match work {
                    AuthWork::SigningIn => SignedIn::Yes,
                    AuthWork::SigningOut => SignedIn::No,
                });
            }
            Err(RequestError::Response(error)) if awaited.is_some() => {
                self.failure = Some((work, error));
            }
            // Nobody waits for that one, or the agent ended, which is told as that.
            Err(_) => {}
        }
    }

    /// The answer to the question with this number, or what the agent tells by itself. Returns
    /// whether it counts: not an answer from before something newer.
    pub(crate) fn told(&mut self, of: Option<u64>, it: SignedIn, who: Option<Accounts>) -> bool {
        let counts = of.is_none() || of == self.asked;
        if counts {
            // An update that says that it is not known, as while the agent looks, is no answer.
            if of.is_some() || it != SignedIn::Unknown {
                self.asked = None;
            }
            self.hear_who(it, who);
        }
        counts
    }

    /// What the agent says now takes the place of all that it said.
    pub(crate) fn hear(&mut self, said: SignedIn) {
        self.hear_who(said, None);
    }

    /// The same, with who the user is signed in as. It stays the same one while nothing of it is
    /// another.
    pub(crate) fn hear_who(&mut self, said: SignedIn, accounts: Option<Accounts>) {
        (self.said, self.is_said) = (said, true);
        let accounts = accounts.filter(|_| said == SignedIn::Yes);
        if self.accounts.as_deref() != accounts.as_ref() {
            self.accounts = accounts.map(Arc::new);
        }
    }

    /// The agent ends: nobody can say any more who the user is signed in as. Returns whether that was
    /// known.
    pub(crate) fn forget_who(&mut self) -> bool {
        self.accounts.take().is_some()
    }

    /// A session or a prompt was refused with `error`. Returns whether that is news of this. With
    /// the number of what was refused: a question that was asked after it is newer.
    pub(crate) fn refused(&mut self, number: u64, error: &ResponseError) -> bool {
        let is_news = error.code == AUTH_REQUIRED;
        if is_news {
            self.refusals += 1;
            self.asked.take_if(|asked| *asked < number);
            self.hear(SignedIn::No);
        }
        is_news
    }

    /// A prompt was answered, so that the user is not signed in is not so any more. It does not
    /// say that they are: the model may need no account.
    pub(crate) fn answered(&mut self) -> bool {
        let is_news = self.said == SignedIn::No;
        if is_news {
            self.hear(SignedIn::Unknown);
        }
        is_news
    }
}
