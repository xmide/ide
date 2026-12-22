//! What ssh asks while it connects: a password, the passphrase of a key, a code, whether
//! to trust a machine it does not know.
//!
//! ssh asks a program for it, the one `SSH_ASKPASS` names, with the question as its
//! argument, and reads the answer from what the program prints. That program is xmide
//! itself (decision-54): started so, it does nothing but carry the question to the xmide
//! that connects ([`answer_ssh`]), which asks the user ([`Asker`]).
//!
//! What the user types goes from one to the other over a socket that only this user can
//! reach, and to ssh over a pipe. It is never an argument nor in the environment of a
//! process, where others could read it, and nothing here keeps it or writes it down.

use std::path::{Path, PathBuf};

use crate::Destination;
use crate::platform::ask;

/// The variable that tells an xmide that it was started by ssh to ask, and where.
pub(crate) const SOCKET: &str = "XMIDE_ASKPASS_SOCKET";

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

/// What kind of answer a question wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionKind {
    /// A password, a passphrase, a code: what is typed is to be hidden.
    Secret,
    /// `yes` or `no`: whether to go on connecting to a machine that is not known.
    YesOrNo,
}

/// Who answers the questions of ssh while a connection is made.
pub struct Asker<'a> {
    /// The xmide that ssh is to start to ask: this program itself, in the IDE.
    pub program: PathBuf,
    /// Asks the user, and waits. `None` gives up the connection. To a question of yes or
    /// no the answer is `yes` or `no`, and `no` ends the connection too, by ssh.
    pub answer: &'a mut (dyn FnMut(&Question) -> Option<String> + Send),
}

/// ssh does not say what it asks for: it can give a hint, which was empty whenever it was
/// tried, so the text tells. When in doubt it is a secret, which shows the least.
pub(crate) fn kind_of(hint: &str, text: &str) -> QuestionKind {
    match hint == "confirm" || text.to_lowercase().contains("(yes/no") {
        true => QuestionKind::YesOrNo,
        false => QuestionKind::Secret,
    }
}

/// If this program was started by ssh to ask something: asks it of the xmide that
/// connects, prints the answer for ssh, and gives the code to end with. `None` if it was
/// not: the program is then the IDE.
///
/// To be called first thing in `main`.
pub fn answer_ssh() -> Option<i32> {
    let socket = std::env::var_os(SOCKET)?;
    let text = std::env::args().nth(1).unwrap_or_default();
    let hint = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    match ask(Path::new(&socket), &hint, &text) {
        Ok(Some(answer)) => {
            println!("{answer}");
            Some(0)
        }
        // ssh takes any other end for no answer.
        Ok(None) | Err(_) => Some(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_a_secret_unless_it_plainly_asks_yes_or_no() {
        let unknown = "The authenticity of host '[127.0.0.1]:2222 ([127.0.0.1]:2222)' can't be \
                       established.\nED25519 key fingerprint is SHA256:abc.\nAre you sure you \
                       want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(kind_of("", unknown), QuestionKind::YesOrNo);
        assert_eq!(
            kind_of("confirm", "Allow use of the key?"),
            QuestionKind::YesOrNo
        );
        for secret in [
            "Enter passphrase for key '/home/ana/.ssh/id_ed25519': ",
            "ana@example.org's password: ",
            "Verification code: ",
            "",
        ] {
            assert_eq!(kind_of("", secret), QuestionKind::Secret);
        }
        assert_eq!(
            kind_of("none", "Confirm user presence"),
            QuestionKind::Secret
        );
    }
}
