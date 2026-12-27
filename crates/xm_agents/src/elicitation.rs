//! What an agent asks the user beside whether it may use a tool: to open a page or to fill in a
//! form (`elicitation/create`, with `elicitation/complete` when what is done in the page is
//! finished).
//!
//! The address of a page is as the agent gave it: whoever shows it says what is wrong with it.
//! A form is read and checked in `form.rs`.

use std::fmt;

use serde_json::{Value, json};
use xm_process::rpc::RequestId;

use crate::content::{HELD, take_text};
use crate::form::Form;

/// The agent asks the user for something, and waits for the answer.
#[derive(Clone)]
pub struct Elicitation {
    pub id: ElicitationId,
    /// Why, in the agent's words.
    pub message: String,
    pub wanted: Wanted,
    pub(crate) request: RequestId,
}

/// What the agent wants of the user.
#[derive(Clone)]
pub enum Wanted {
    /// To open a page.
    Page {
        /// Its address. It can be any text.
        url: String,
        /// The agent's name for it, which it says when what is done there is finished.
        name: String,
    },
    Form(Form),
}

/// Unique among the sessions of an agent, and later than those before it, as that of a
/// [`Permission`](crate::Permission) is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ElicitationId(pub(crate) u64);

/// What the user says to an [`Elicitation`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElicitationAnswer {
    /// The page is opened. It says nothing of what is done there. A form is not accepted so, but
    /// with what is in it ([`Sessions::fill`](crate::Sessions::fill)).
    Accept,
    /// No.
    Decline,
    /// Neither yes nor no: it was put away.
    Cancel,
}

/// The address can let whoever has it in, so it is not in what is printed.
impl fmt::Debug for Elicitation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut all = f.debug_struct("Elicitation");
        all.field("id", &self.id);
        match &self.wanted {
            Wanted::Page { url, .. } => all.field("url", &format_args!("{} bytes", url.len())),
            Wanted::Form(form) => all.field("form", form),
        };
        all.finish_non_exhaustive()
    }
}

impl Elicitation {
    /// Reads what is asked with `request`. The error says what is wrong with it.
    pub(crate) fn read(
        id: ElicitationId,
        request: &RequestId,
        mut params: Value,
    ) -> Result<Self, &'static str> {
        let wanted = match params["mode"].as_str() {
            Some("url") => {
                let mut text = |field| take_text(&mut params, field);
                Wanted::Page {
                    url: text("url").ok_or("no url")?,
                    name: text("elicitationId").ok_or("no elicitationId")?,
                }
            }
            Some("form") => Wanted::Form(Form::read(&params["requestedSchema"])?),
            _ => return Err("this client did not say that it knows this mode"),
        };
        Ok(Self {
            id,
            message: take_text(&mut params, "message").ok_or("no message")?,
            wanted,
            request: request.clone(),
        })
    }

    /// Whether it is the page that the agent calls so.
    pub(crate) fn is_page(&self, called: &Value) -> bool {
        matches!(&self.wanted, Wanted::Page { name, .. } if called == name)
    }

    /// What it takes of the size of the conversation while it waits.
    pub(crate) fn size(&self) -> usize {
        let wanted = match &self.wanted {
            Wanted::Page { url, name } => url.len() + name.len(),
            Wanted::Form(form) => form.size(),
        };
        HELD + self.request.to_string().len() + self.message.len() + wanted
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
