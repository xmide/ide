//! What ssh asks while it connects: a password, the passphrase of a key, a code, whether
//! to trust a machine it does not know.
//!
//! How the question reaches this program, and the answer goes back, is in `xm_process::ask`.

use std::path::PathBuf;

pub use xm_process::ask::QuestionKind;

use crate::Destination;

/// Something ssh asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// In the words of ssh. For a machine it does not know, they have the fingerprint of
    /// its key.
    pub text: String,
    /// The machine being connected to.
    pub machine: Destination,
    pub kind: QuestionKind,
}

/// Who answers the questions of ssh while a connection is made.
pub struct Asker<'a> {
    /// The xmide that ssh is to start to ask: this program itself, in the IDE.
    pub program: PathBuf,
    /// Asks the user, and waits. `None` gives up the connection. To a question of yes or
    /// no the answer is `yes` or `no`, and `no` ends the connection too, by ssh.
    pub answer: &'a mut (dyn FnMut(&Question) -> Option<String> + Send),
}
