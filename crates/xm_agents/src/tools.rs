//! What xmide lends to an agent: tools that the agent's model uses by itself, as it does its own
//! (decision-127).
//!
//! They come in sets, and the agent is given each one as a server of its own, so that a set can
//! be there or not without the others. Whoever owns the [`Sessions`](crate::Sessions) says which
//! sets a session has when it is made
//! ([`Sessions::create_with_tools`](crate::Sessions::create_with_tools)), and does what is asked
//! of them ([`Sessions::take_tool_requests`](crate::Sessions::take_tool_requests)). How a set
//! reaches the agent is not known to either.

use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::sessions::SessionKey;

/// Tools that are given together or not at all.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSet {
    /// What the agent knows it by, and shows with each of its tools: letters of ASCII, digits,
    /// `-` and `_`. Different from those of the other sets of the session.
    pub name: String,
    pub tools: Vec<Tool>,
}

/// Something an agent can ask xmide to do or to say.
#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    /// Of the same characters as the name of its set.
    pub name: String,
    /// Its name for a person.
    pub title: String,
    /// What it does and what it gives back, for the model to know when to use it.
    pub description: String,
    /// The JSON Schema of its arguments, an object. The names of the arguments are checked here,
    /// those that are missing too. What they hold is checked by whoever does it.
    pub input: Value,
    /// Whether it changes nothing. The agent may ask the user less often about one that does not.
    pub only_reads: bool,
}

/// An agent uses a tool, and waits for what comes out:
/// [`Sessions::answer_tool`](crate::Sessions::answer_tool).
#[derive(Clone, Debug, PartialEq)]
pub struct ToolRequest {
    pub id: ToolRequestId,
    /// The session that asks: the one that was lent the set, or one under it. It is of an agent
    /// that says so, or that made no session under it.
    pub session: SessionKey,
    /// The folder that it worked in when it asked. That of a child is what the agent says, and can
    /// be any: whoever answers looks whether it may be told of that one.
    pub folder: PathBuf,
    /// The session that was lent the set.
    pub lent_to: SessionKey,
    /// The name of the set.
    pub set: String,
    /// The name of the tool, which is one of the set.
    pub tool: String,
    /// They come from a model: nothing is known of them but that their names are right.
    pub arguments: Map<String, Value>,
}

impl ToolRequest {
    /// Whether the same session asks for the same with `other`.
    pub fn is_same(&self, other: &Self) -> bool {
        (self.session, &self.set, &self.tool) == (other.session, &other.set, &other.tool)
            && (&self.folder, &self.arguments) == (&other.folder, &other.arguments)
    }
}

/// Unique among the sessions of an agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ToolRequestId(pub(crate) u64);
