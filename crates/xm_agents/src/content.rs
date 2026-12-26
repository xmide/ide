//! What a message is made of, and how it is read from the protocol and written to it.

use serde_json::{Value, json};

/// What something held takes besides its text, more or less. It is counted so that a great many
/// empty things are not taken for nothing.
pub(crate) const HELD: usize = 128;

/// A piece of a message, or of what a tool gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// Markdown, of one line or many.
    Text(String),
    /// Something that xmide does not show yet, by its name in the protocol: `image`, `audio`,
    /// `resource_link`, `resource`, or one that came later. What it held is not kept.
    Unsupported(String),
}

impl Content {
    /// Reads a content block. `None` if it is nothing of the kind.
    pub(crate) fn read(block: &mut Value) -> Option<Self> {
        let kind = take_text(block, "type")?;
        Some(match (kind.as_str(), take_text(block, "text")) {
            ("text", Some(text)) => Self::Text(text),
            _ => Self::Unsupported(kind),
        })
    }

    /// The content block it is in a prompt. `None` for what cannot be sent.
    pub(crate) fn write(&self) -> Option<Value> {
        match self {
            Self::Text(text) => Some(json!({"type": "text", "text": text})),
            Self::Unsupported(_) => None,
        }
    }

    /// Its text. Empty for what is none.
    pub(crate) fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Unsupported(_) => "",
        }
    }

    pub(crate) fn size(&self) -> usize {
        let (Self::Text(text) | Self::Unsupported(text)) = self;
        HELD + text.len()
    }
}

/// Takes a text out of a message without copying it: it can be long.
pub(crate) fn take_text(value: &mut Value, field: &str) -> Option<String> {
    match take(value, field)? {
        Value::String(text) => Some(text),
        _ => None,
    }
}

/// Takes a list out of a message. `None` if there is none, which is not the same as an empty one.
pub(crate) fn take_list(value: &mut Value, field: &str) -> Option<Vec<Value>> {
    match take(value, field)? {
        Value::Array(items) => Some(items),
        _ => None,
    }
}

/// Takes anything out of a message.
pub(crate) fn take(value: &mut Value, field: &str) -> Option<Value> {
    value.get_mut(field).map(Value::take)
}
