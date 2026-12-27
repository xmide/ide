//! What one session of an agent says to another: the work that a session gives a child, and what
//! that answers (`session_message`, stable in version 1 of the protocol since 2026-11-20).
//!
//! It is an entry of its own kind and no [`Message`](super::Message): nobody but the agent wrote
//! it, whatever it says, and it is not to be taken for a prompt of the user.
//!
//! The agent says it in the conversation of who sends it, in that of who gets it, or in both, each
//! time with an id of that conversation. It is only where it was said: nothing is put in one
//! conversation because of what is in another.

use serde_json::Value;

use super::{Conversation, EntryKind, append, has_room};
use crate::content::{Content, HELD, take, take_text};

/// A message between two sessions, as one of them has it. `Sessions::way_of` says who the other is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionMessage {
    /// The agent's, unique among those in the conversation.
    pub id: String,
    /// The agent's names for the two sessions, as far as it said them, which can be later than the
    /// message: they may be of sessions that are not there, or not any more.
    pub sender: Option<String>,
    pub recipient: Option<String>,
    /// Empty if the agent does not say what was told, as when it cannot read that itself.
    pub content: Vec<Content>,
}

/// What is said of one: only what it names changes.
#[derive(Default)]
struct Update {
    sender: Option<Option<String>>,
    recipient: Option<Option<String>>,
    content: Option<Vec<Content>>,
}

impl Update {
    fn read(said: &mut Value) -> Self {
        let mut name = |field| match take(said, field)? {
            Value::Null => Some(None),
            Value::String(id) => Some(Some(id)),
            _ => None,
        };
        Self {
            sender: name("senderSessionId"),
            recipient: name("recipientSessionId"),
            content: match take(said, "content") {
                Some(Value::Null) => Some(Vec::new()),
                Some(Value::Array(blocks)) => {
                    let blocks = blocks.into_iter();
                    Some(blocks.filter_map(|mut it| Content::read(&mut it)).collect())
                }
                _ => None,
            },
        }
    }

    /// Whether `message` is so already.
    fn is_in(&self, message: &SessionMessage) -> bool {
        self.sender.as_ref().is_none_or(|it| *it == message.sender)
            && (self.recipient.as_ref()).is_none_or(|it| *it == message.recipient)
            && (self.content.as_ref()).is_none_or(|it| *it == message.content)
    }

    /// Puts what it names in `message`, and has what was there. Twice is as before.
    fn swap(&mut self, message: &mut SessionMessage) {
        fn swap<T>(new: &mut Option<T>, field: &mut T) {
            if let Some(new) = new {
                std::mem::swap(new, field);
            }
        }
        swap(&mut self.sender, &mut message.sender);
        swap(&mut self.recipient, &mut message.recipient);
        swap(&mut self.content, &mut message.content);
    }
}

impl SessionMessage {
    fn size(&self) -> usize {
        let names = [&self.sender, &self.recipient].into_iter().flatten();
        let content = self.content.iter().map(Content::size);
        2 * (HELD + self.id.len()) + names.map(String::len).sum::<usize>() + content.sum::<usize>()
    }
}

impl Conversation {
    /// A message between sessions is there, or another than it was. Returns its index if so.
    pub(super) fn session_message(&mut self, mut said: Value) -> Option<usize> {
        let id = take_text(&mut said, "messageId")?;
        let mut update = Update::read(&mut said);
        let Some(index) = self.session_messages.get(&id).copied() else {
            let message = SessionMessage {
                id,
                sender: update.sender.flatten(),
                recipient: update.recipient.flatten(),
                content: update.content.unwrap_or_default(),
            };
            let says_nothing = message.sender.is_none() && message.recipient.is_none();
            // It may be about one that was left out.
            if says_nothing && message.content.is_empty() {
                return None;
            }
            return self.add_session_message(message);
        };
        let EntryKind::SessionMessage(message) = &mut self.entries[index].kind else {
            return None;
        };
        if update.is_in(message) {
            return None;
        }
        let rest = self.size - message.size();
        update.swap(message);
        if !has_room(rest, message.size(), self.max_size, &mut self.full) {
            update.swap(message);
            return None;
        }
        self.size = rest + message.size();
        Some(self.changed(index))
    }

    /// A piece of one, which goes at its end. It can come before anything else is said of it.
    pub(super) fn session_message_piece(&mut self, mut piece: Value) -> Option<usize> {
        let id = take_text(&mut piece, "messageId")?;
        let content = Content::read(&mut take(&mut piece, "content")?)?;
        if content == Content::Text(String::new()) {
            return None;
        }
        let Some(index) = self.session_messages.get(&id).copied() else {
            return self.add_session_message(SessionMessage {
                id,
                sender: None,
                recipient: None,
                content: vec![content],
            });
        };
        let EntryKind::SessionMessage(message) = &mut self.entries[index].kind else {
            return None;
        };
        let held = &mut message.content;
        append(held, content, &mut self.size, self.max_size, &mut self.full)
            .then(|| self.changed(index))
    }

    fn add_session_message(&mut self, message: SessionMessage) -> Option<usize> {
        if !has_room(self.size, message.size(), self.max_size, &mut self.full) {
            return None;
        }
        self.size += message.size();
        let index = self.entries.len();
        self.session_messages.insert(message.id.clone(), index);
        Some(self.add(EntryKind::SessionMessage(message)))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn said(id: &str, mut fields: Value) -> Value {
        fields["sessionUpdate"] = "session_message".into();
        fields["messageId"] = id.into();
        fields
    }

    fn piece(id: Value, text: &str) -> Value {
        json!({"sessionUpdate": "session_message_chunk", "messageId": id,
            "content": {"type": "text", "text": text}})
    }

    fn text(text: &str) -> Value {
        json!([{"type": "text", "text": text}])
    }

    /// Who sends a message, who gets it, and what it says.
    fn at(conversation: &Conversation, index: usize) -> [String; 3] {
        let EntryKind::SessionMessage(message) = conversation.entries[index].kind() else {
            panic!("another entry");
        };
        let name = |it: &Option<String>| it.clone().unwrap_or("?".into());
        let texts = message.content.iter().map(Content::text);
        [
            name(&message.sender),
            name(&message.recipient),
            texts.collect::<Vec<_>>().join("|"),
        ]
    }

    #[test]
    fn a_message_is_put_together_by_its_id_whatever_comes_between() {
        let mut conversation = Conversation::default();
        let mut say = |it| conversation.apply(it);
        let from = |id: &str| json!({"senderSessionId": id, "recipientSessionId": "me"});
        assert_eq!(say(said("1", from("a"))), Some(0));
        assert_eq!(say(said("2", from("b"))), Some(1));
        assert_eq!(say(piece("1".into(), "one")), Some(0));
        assert_eq!(say(piece("2".into(), "two")), Some(1));
        // What the agent says itself goes to neither, also with the same id, nor the other way.
        let own = |id: Value, text: &str| {
            json!({"sessionUpdate": "agent_message_chunk", "messageId": id,
                "content": {"type": "text", "text": text}})
        };
        assert_eq!(say(own("1".into(), "mine")), Some(2));
        assert_eq!(say(piece("1".into(), ", more")), Some(0));
        assert_eq!(say(piece("2".into(), ", more")), Some(1));
        assert_eq!(say(own(Value::Null, ", still")), Some(2));
        // One that nothing was said of yet, and then who sent it.
        assert_eq!(say(piece("3".into(), "three")), Some(3));
        assert_eq!(say(own(Value::Null, "another")), Some(4));
        assert_eq!(say(said("3", from("c"))), Some(3));
        // Of none, or nothing.
        assert_eq!(say(piece(Value::Null, "lost")), None);
        assert_eq!(say(piece("1".into(), "")), None);
        assert_eq!(say(piece("4".into(), "")), None);
        assert_eq!(say(said("4", json!({"senderMessageId": "x"}))), None);
        let expected = [
            ["a", "me", "one, more"],
            ["b", "me", "two, more"],
            ["c", "me", "three"],
        ];
        for (index, expected) in [0, 1, 3].into_iter().zip(expected) {
            assert_eq!(at(&conversation, index), expected);
        }
    }

    #[test]
    fn what_is_said_again_of_a_message_changes_what_it_names() {
        let mut conversation = Conversation::default();
        let whole = json!({"senderSessionId": "a", "recipientSessionId": "b",
            "content": text("do it")});
        assert_eq!(conversation.apply(said("1", whole.clone())), Some(0));
        let revision = conversation.entries[0].revision();
        // Told twice, and what is not kept.
        for same in [
            whole,
            json!({}),
            json!({"recipientMessageId": "x", "content": 3}),
        ] {
            assert_eq!(conversation.apply(said("1", same)), None);
        }
        assert_eq!(conversation.entries[0].revision(), revision);
        for (fields, expected) in [
            (json!({"content": text("no")}), ["a", "b", "no"]),
            (json!({"senderSessionId": null}), ["?", "b", "no"]),
            (json!({"recipientSessionId": "c"}), ["?", "c", "no"]),
            (json!({"content": null}), ["?", "c", ""]),
            (
                json!({"content": [{"type": "text", "text": "x"}, 3, {"type": "text", "text": "y"}]}),
                ["?", "c", "x|y"],
            ),
            (
                json!({"content": [], "senderSessionId": "a"}),
                ["a", "c", ""],
            ),
        ] {
            assert_eq!(conversation.apply(said("1", fields)), Some(0));
            assert_eq!(at(&conversation, 0), expected);
        }
        assert_eq!(conversation.entries.len(), 1);
        // Whoever draws it sees by the revision that it is another, also after a piece.
        let changed = conversation.entries[0].revision();
        assert!(changed > revision);
        assert_eq!(conversation.apply(piece("1".into(), "more")), Some(0));
        assert!(conversation.entries[0].revision() > changed);
        // It is there also if it is not known whose it is.
        let nameless = json!({"content": text("from nobody")});
        assert_eq!(conversation.apply(said("2", nameless)), Some(1));
        assert_eq!(at(&conversation, 1), ["?", "?", "from nobody"]);
    }

    #[test]
    fn a_message_with_the_words_of_the_user_is_not_that_of_the_user() {
        let mut conversation = Conversation::default();
        conversation.send(vec![Content::Text("do it".into())]);
        let task = json!({"senderSessionId": "a", "content": text("do it")});
        assert_eq!(conversation.apply(said("1", task)), Some(1));
        assert_eq!(at(&conversation, 1), ["a", "?", "do it"]);
        let EntryKind::Message(sent) = conversation.entries[0].kind() else {
            panic!("no prompt");
        };
        assert!(sent.sent && sent.content == [Content::Text("do it".into())]);
    }

    #[test]
    fn a_message_counts_and_one_that_has_no_room_is_as_it_was() {
        let mut conversation = Conversation::with_room_for(10_000);
        let long = |length| text(&"x".repeat(length));
        // What it was makes room for what it is.
        for length in [6000, 7000, 100] {
            let update = json!({"senderSessionId": "a", "content": long(length)});
            assert_eq!(conversation.apply(said("1", update)), Some(0));
            assert!((length..length + 500).contains(&conversation.size));
        }
        conversation.apply(piece("1".into(), &"y".repeat(5000)));
        assert!((5100..5600).contains(&conversation.size));
        // The names count too.
        let named = json!({"recipientSessionId": "b".repeat(3000)});
        assert_eq!(conversation.apply(said("1", named)), Some(0));
        let (size, before) = (conversation.size, at(&conversation, 0));
        assert!(size > 8100 && !conversation.is_full());
        let update = json!({"senderSessionId": "c", "content": long(9000)});
        assert_eq!(conversation.apply(said("1", update)), None);
        assert!(conversation.is_full());
        // Nor does anything else come after what was left out.
        assert_eq!(conversation.apply(piece("1".into(), "z")), None);
        assert_eq!(conversation.apply(piece("2".into(), "z")), None);
        assert_eq!((at(&conversation, 0), conversation.size), (before, size));
        assert_eq!(conversation.entries.len(), 1);
    }

    #[test]
    fn what_has_no_text_counts_too() {
        let mut conversation = Conversation::default();
        let id = "m".repeat(1000);
        conversation.apply(said(&id, json!({"senderSessionId": "a"})));
        // The id is held twice, and what holds it takes room.
        assert!(conversation.size > 2000 + HELD);
        let size = conversation.size;
        let call = json!({"sessionUpdate": "tool_call", "toolCallId": "1", "title": "wait"});
        conversation.apply(call);
        let call = conversation.size - size;
        let content = json!([{"type": "session", "sessionId": "s".repeat(1000)}]);
        conversation.apply(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
            "content": content}),
        );
        assert_eq!(conversation.size, size + call + HELD + 1000);
    }
}
