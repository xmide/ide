//! What an agent asks the user beside whether it may use a tool: to open a page
//! (`elicitation/create`, with `elicitation/complete` when what is done there is finished).
//!
//! Only what xmide shows is declared to the agent (`greeting.rs`): links, and not forms yet. The
//! address is as the agent gave it: whoever shows it says what is wrong with it.

use std::fmt;

use serde_json::{Value, json};
use xm_process::rpc::RequestId;

use crate::content::{HELD, take_text};

/// The agent asks the user to open a page, and waits for the answer.
#[derive(Clone, PartialEq)]
pub struct Elicitation {
    pub id: ElicitationId,
    /// Why, in the agent's words.
    pub message: String,
    /// The address of the page. It can be any text.
    pub url: String,
    /// The agent's name for it, which it says when what is done there is finished.
    pub(crate) name: String,
    pub(crate) request: RequestId,
}

/// Unique among the sessions of an agent, and later than those before it, as that of a
/// [`Permission`](crate::Permission) is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ElicitationId(pub(crate) u64);

/// What the user says to an [`Elicitation`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElicitationAnswer {
    /// The page is opened. It says nothing of what is done there.
    Accept,
    /// No.
    Decline,
    /// Neither yes nor no: it was put away.
    Cancel,
}

/// The address can let whoever has it in, so it is not in what is printed.
impl fmt::Debug for Elicitation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Elicitation")
            .field("id", &self.id)
            .field("url", &format_args!("{} bytes", self.url.len()))
            .finish_non_exhaustive()
    }
}

impl Elicitation {
    /// Reads what is asked with `request`. The error says what is wrong with it.
    pub(crate) fn read(
        id: ElicitationId,
        request: &RequestId,
        mut params: Value,
    ) -> Result<Self, &'static str> {
        if params["mode"] != "url" {
            return Err("this client did not say that it knows this mode");
        }
        let mut text = |field| take_text(&mut params, field);
        Ok(Self {
            id,
            message: text("message").ok_or("no message")?,
            url: text("url").ok_or("no url")?,
            name: text("elicitationId").ok_or("no elicitationId")?,
            request: request.clone(),
        })
    }

    /// What it takes of the size of the conversation while it waits.
    pub(crate) fn size(&self) -> usize {
        HELD + self.message.len() + self.url.len() + self.name.len()
    }
}

impl ElicitationAnswer {
    pub(crate) fn write(self) -> Value {
        json!({"action": match self {
            Self::Accept => "accept",
            Self::Decline => "decline",
            Self::Cancel => "cancel",
        }})
    }
}
