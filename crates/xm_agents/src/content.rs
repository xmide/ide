//! What a message is made of, and how it is read from the protocol and written to it.

use std::sync::Arc;

use serde_json::{Value, json};

/// What something held takes besides its text, more or less. It is counted so that a great many
/// empty things are not taken for nothing.
pub(crate) const HELD: usize = 128;

/// How large a picture is kept, in bytes. A conversation has room for some ten of these
/// (`conversation.rs`), and for hundreds as large as most are.
const MAX_PICTURE: usize = 16 * 1024 * 1024;

/// A piece of a message, or of what a tool gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// Markdown, of one line or many.
    Text(String),
    /// Where something is that can be read, as a file: not what is in it. Every agent takes one
    /// (`resource_link`).
    Link { name: String, uri: String },
    /// `image`.
    Picture(Picture),
    /// Something that xmide does not show yet, by its name in the protocol: `audio`, `resource`, or
    /// one that came later. What it held is not kept.
    Unsupported(String),
}

/// A picture, as it was given: nothing of it was looked at, and what the agent says that it is
/// is not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// In base64. Empty if there was nothing, or too much.
    pub data: Arc<String>,
    pub is_too_large: bool,
    /// Where the agent says that it is too.
    pub uri: Option<String>,
}

impl Picture {
    fn read(block: &mut Value) -> Option<Self> {
        let (data, uri) = (take_text(block, "data"), take_text(block, "uri"));
        if data.is_none() && uri.is_none() {
            return None;
        }
        let data = data.unwrap_or_default();
        let is_too_large = data.len() / 4 * 3 > MAX_PICTURE;
        Some(Self {
            data: Arc::new(if is_too_large { String::new() } else { data }),
            is_too_large,
            uri,
        })
    }

    /// One that is sent, in base64.
    pub fn new(data: String) -> Self {
        Self {
            data: Arc::new(data),
            is_too_large: false,
            uri: None,
        }
    }

    /// The content block it is in a prompt, with its kind by what its bytes are: these start each
    /// of those that agents take. `None` for any other.
    fn write(&self) -> Option<Value> {
        let kinds = [("iVBORw0KGgo", "png"), ("/9j/", "jpeg")];
        let kind = kinds.iter().find(|it| self.data.starts_with(it.0))?.1;
        let mime = format!("image/{kind}");
        Some(json!({"type": "image", "mimeType": mime, "data": *self.data}))
    }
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
            ("image", _) => match Picture::read(block) {
                Some(picture) => Self::Picture(picture),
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
            Self::Picture(it) => it.write(),
            Self::Unsupported(_) => None,
        }
    }

    /// Its text. Empty for what is none.
    pub(crate) fn text(&self) -> &str {
        match self {
            Self::Text(text) => text,
            Self::Link { .. } | Self::Picture(_) | Self::Unsupported(_) => "",
        }
    }

    pub(crate) fn size(&self) -> usize {
        HELD + match self {
            Self::Text(text) | Self::Unsupported(text) => text.len(),
            Self::Link { name, uri } => name.len() + uri.len(),
            Self::Picture(it) => it.data.len() + it.uri.as_ref().map_or(0, String::len),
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

    #[test]
    fn a_picture_is_kept_as_it_was_given_if_it_is_not_too_large() {
        let read = |mut block: Value| Content::read(&mut block).unwrap();
        let of = |data: &str, is_too_large, uri: Option<&str>| {
            Content::Picture(Picture {
                data: Arc::new(data.into()),
                is_too_large,
                uri: uri.map(Into::into),
            })
        };
        let given = json!({"type": "image", "data": "aGk=", "mimeType": "image/png"});
        assert_eq!(read(given), of("aGk=", false, None));
        let at = read(json!({"type": "image", "uri": "file:///x"}));
        assert_eq!(at, of("", false, Some("file:///x")));
        let none = read(json!({"type": "image"}));
        assert_eq!(none, Content::Unsupported("image".into()));
        // Four letters are three bytes.
        let most = MAX_PICTURE.div_ceil(3) * 4;
        let large = |letters| read(json!({"type": "image", "data": "A".repeat(letters)}));
        assert_eq!(large(most), of("", true, None));
        assert_eq!(large(most - 4).size(), HELD + most - 4, "it takes room");
    }

    #[test]
    fn a_picture_is_sent_with_its_kind_by_its_bytes() {
        let write = |data: &str| Content::Picture(Picture::new(data.into())).write();
        for (data, mime) in [("iVBORw0KGgoAAA", "image/png"), ("/9j/4AAQ", "image/jpeg")] {
            let expected = json!({"type": "image", "mimeType": mime, "data": data});
            assert_eq!(write(data), Some(expected));
        }
        assert_eq!((write(""), write("aGk=")), (None, None));
    }
}
