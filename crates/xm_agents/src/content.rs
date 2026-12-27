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
    /// Where something is that can be read, as a file: not what is in it. Every agent takes one
    /// (`resource_link`).
    Link { name: String, uri: String },
    /// Something that xmide does not show yet, by its name in the protocol: `image`, `audio`,
    /// `resource`, or one that came later. What it held is not kept.
    Unsupported(String),
}

impl Content {
    /// Reads a content block. `None` if it is nothing of the kind.
    pub(crate) fn read(block: &mut Value) -> Option<Self> {
        let kind = take_text(block, "type")?;
        Some(match (kind.as_str(), take_text(block, "text")) {
            ("text", Some(text)) => Self::Text(text),
            ("resource_link", _) => match take_text(block, "uri") {
                Some(uri) => Self::Link {
                    name: take_text(block, "name").unwrap_or_default(),
                    uri,
                },
                None => Self::Unsupported(kind),
            },
            _ => Self::Unsupported(kind),
        })
    }

    /// The content block it is in a prompt. `None` for what cannot be sent.
    pub(crate) fn write(&self) -> Option<Value> {
        match self {
            Self::Text(text) => Some(json!({"type": "text", "text": text})),
            Self::Link { name, uri } => {
                Some(json!({"type": "resource_link", "name": name, "uri": uri}))
            }
            Self::Unsupported(_) => None,
        }
    }

    /// Its text. Empty for what is none.
    pub(crate) fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Link { .. } | Self::Unsupported(_) => "",
        }
    }

    pub(crate) fn size(&self) -> usize {
        HELD + match self {
            Self::Text(text) | Self::Unsupported(text) => text.len(),
            Self::Link { name, uri } => name.len() + uri.len(),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_read_as_it_is_written() {
        let link = Content::Link {
            name: "src/a b.rs".into(),
            uri: "file:///x/src/a%20b.rs".into(),
        };
        let written = link.write().unwrap();
        let all = json!({"type": "resource_link", "name": "src/a b.rs",
            "uri": "file:///x/src/a%20b.rs"});
        assert_eq!(written, all);
        assert_eq!(Content::read(&mut written.clone()), Some(link));
        // One that leads nowhere is nothing that can be shown.
        let none = Content::read(&mut json!({"type": "resource_link", "name": "a"}));
        assert_eq!(none, Some(Content::Unsupported("resource_link".into())));
    }
}
