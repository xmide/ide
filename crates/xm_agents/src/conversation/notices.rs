//! What the agent tells the user beside its answers: a [`Notice`], and that it makes room in its
//! context by summing up what was said ([`Compaction`]). Both are of version 1 of the protocol, and
//! are only told to a client that says it shows them.
//!
//! - A notice has no id and no end. One that comes right after another that is the same is counted
//!   with it. One of which only a number is another is not: that can be all that matters in it.
//! - A compaction has an id, and stays where it began. What is said of it changes only what it
//!   names. One of which no end was told when the work ended, is left: nobody says how it went.

use serde_json::Value;

use super::{Conversation, EntryKind, append, has_room};
use crate::content::{Content, HELD, take, take_text};

/// How much is kept of a notice or an error, in bytes. It is for a line, not for a text.
const KEPT: usize = 4096;

/// Something the agent wants the user to know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub severity: Severity,
    /// Not empty.
    pub title: String,
    pub description: Option<String>,
    /// How often it came, one after the other.
    pub times: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// Also one that is not known.
    Info,
    Warning,
    Error,
}

/// The agent sums up its context, to go on with less.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compaction {
    pub status: CompactionStatus,
    /// What it goes on with, if it says so.
    pub summary: Vec<Content>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactionStatus {
    InProgress,
    Completed,
    Failed,
    Cancelled,
    /// The agent stopped working and did not say how it ended.
    Left,
}

/// The start of a text, and nothing of one that is blank.
fn start(text: Option<String>) -> Option<String> {
    let mut text = text.filter(|it| !it.trim().is_empty())?;
    if text.len() > KEPT {
        let ends = (0..=KEPT).rev();
        text.truncate(ends.into_iter().find(|it| text.is_char_boundary(*it))?);
        text.shrink_to_fit();
    }
    Some(text)
}

impl Notice {
    fn read(said: &mut Value) -> Option<Self> {
        let title = start(take_text(said, "title"));
        let mut description = start(take_text(said, "description"));
        Some(Self {
            severity: match said["severity"].as_str() {
                Some("warning") => Severity::Warning,
                Some("error") => Severity::Error,
                _ => Severity::Info,
            },
            title: title.or_else(|| description.take())?,
            description,
            times: 1,
        })
    }

    fn size(&self) -> usize {
        HELD + self.title.len() + self.description.as_ref().map_or(0, String::len)
    }
}

impl Compaction {
    fn size(&self) -> usize {
        let summary = self.summary.iter().map(Content::size).sum::<usize>();
        summary + self.error.as_ref().map_or(0, String::len)
    }
}

impl Conversation {
    pub(super) fn notice(&mut self, mut said: Value) -> Option<usize> {
        let mut notice = Notice::read(&mut said)?;
        if let Some(EntryKind::Notice(last)) = self.entries.last_mut().map(|it| &mut it.kind) {
            notice.times = last.times;
            if *last == notice {
                last.times += 1;
                return Some(self.changed(self.entries.len() - 1));
            }
            notice.times = 1;
        }
        if !has_room(self.size, notice.size(), self.max_size, &mut self.full) {
            return None;
        }
        self.size += notice.size();
        Some(self.add(EntryKind::Notice(notice)))
    }

    /// Where the compaction with this id is. One that is not known starts here.
    fn compaction_at(&mut self, id: String) -> Option<usize> {
        if let Some(index) = self.compactions.get(&id) {
            return Some(*index);
        }
        let size = 2 * (HELD + id.len());
        if !has_room(self.size, size, self.max_size, &mut self.full) {
            return None;
        }
        self.size += size;
        self.compactions.insert(id, self.entries.len());
        Some(self.add(EntryKind::Compaction(Compaction {
            status: CompactionStatus::InProgress,
            summary: Vec::new(),
            error: None,
        })))
    }

    pub(super) fn compaction(&mut self, mut said: Value) -> Option<usize> {
        let index = self.compaction_at(take_text(&mut said, "compactionId")?)?;
        let EntryKind::Compaction(it) = &mut self.entries[index].kind else {
            return None;
        };
        self.size -= it.size();
        match said["status"].as_str() {
            Some("in_progress") => it.status = CompactionStatus::InProgress,
            Some("completed") => it.status = CompactionStatus::Completed,
            Some("failed") => it.status = CompactionStatus::Failed,
            Some("cancelled") => it.status = CompactionStatus::Cancelled,
            _ => {}
        }
        match take(&mut said, "error") {
            Some(Value::String(error)) => it.error = start(Some(error)),
            Some(Value::Null) => it.error = None,
            _ => {}
        }
        match take(&mut said, "summary") {
            Some(Value::Array(blocks)) => {
                let blocks = blocks.into_iter();
                it.summary = blocks.filter_map(|mut it| Content::read(&mut it)).collect();
            }
            Some(Value::Null) => it.summary.clear(),
            _ => {}
        }
        // How it ends is still said if there is no room for the rest.
        if !has_room(self.size, it.size(), self.max_size, &mut self.full) {
            (it.summary, it.error) = (Vec::new(), None);
        }
        self.size += it.size();
        Some(self.changed(index))
    }

    /// A piece of the summary.
    pub(super) fn compaction_piece(&mut self, mut said: Value) -> Option<usize> {
        let piece = Content::read(&mut take(&mut said, "content")?)?;
        let index = self.compaction_at(take_text(&mut said, "compactionId")?)?;
        let EntryKind::Compaction(it) = &mut self.entries[index].kind else {
            return None;
        };
        let held = &mut it.summary;
        append(held, piece, &mut self.size, self.max_size, &mut self.full)
            .then(|| self.changed(index))
    }

    /// The agent does not work any more: no end of those that go on will be told. Returns their
    /// indexes.
    pub(crate) fn leave_compactions(&mut self) -> Vec<usize> {
        let all: Vec<_> = self.compactions.values().copied().collect();
        let left = all.into_iter().filter(|index| {
            let EntryKind::Compaction(it) = &mut self.entries[*index].kind else {
                return false;
            };
            let is_left = it.status == CompactionStatus::InProgress;
            if is_left {
                it.status = CompactionStatus::Left;
            }
            is_left
        });
        let left: Vec<_> = left.collect();
        left.into_iter().map(|index| self.changed(index)).collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn notice(severity: &str, title: &str) -> Value {
        json!({"sessionUpdate": "notice", "severity": severity, "title": title})
    }

    fn compaction(id: &str, more: Value) -> Value {
        let mut said = json!({"sessionUpdate": "compaction_update", "compactionId": id});
        said.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        said
    }

    fn notice_at(conversation: &Conversation, index: usize) -> &Notice {
        let EntryKind::Notice(it) = conversation.entries[index].kind() else {
            panic!("not a notice");
        };
        it
    }

    fn compaction_of(conversation: &Conversation, index: usize) -> &Compaction {
        let EntryKind::Compaction(it) = conversation.entries[index].kind() else {
            panic!("not a compaction");
        };
        it
    }

    #[test]
    fn a_notice_that_comes_again_is_one_entry_and_another_is_not() {
        let mut conversation = Conversation::default();
        for _ in 0..10 {
            assert_eq!(conversation.apply(notice("warning", "80% used")), Some(0));
        }
        assert_eq!(notice_at(&conversation, 0).times, 10);
        assert!(conversation.size() < 2 * HELD);
        let mut others = [
            notice("warning", "100% used"),
            notice("error", "100% used"),
            notice("error", "100% used"),
        ];
        others[2]["description"] = "Today".into();
        for (index, other) in others.iter().enumerate() {
            for times in 1..3 {
                assert_eq!(conversation.apply(other.clone()), Some(index + 1));
                assert_eq!(notice_at(&conversation, index + 1).times, times);
            }
        }
        // Once something else was said it is another.
        let text = json!({"type": "text", "text": "hi"});
        conversation.apply(json!({"sessionUpdate": "agent_message_chunk", "content": text}));
        assert_eq!(conversation.apply(others[2].clone()), Some(5));
    }

    #[test]
    fn a_notice_needs_words_and_only_their_start_is_kept() {
        let mut conversation = Conversation::default();
        for wrong in [
            json!({}),
            json!({"title": 1}),
            json!({"title": " ", "description": ""}),
        ] {
            let mut said = notice("info", "");
            said.as_object_mut()
                .unwrap()
                .extend(wrong.as_object().unwrap().clone());
            assert_eq!(conversation.apply(said), None);
        }
        let mut said = notice("loud", "");
        said["description"] = "\u{e9}".repeat(500_000).into();
        conversation.apply(said);
        let it = notice_at(&conversation, 0);
        assert_eq!((it.severity, it.title.len()), (Severity::Info, KEPT));
        assert_eq!(it.description, None);
        // One letter is of two bytes: none is cut in half.
        conversation.apply(notice("error", &format!("a{}", "\u{e9}".repeat(5000))));
        assert_eq!(notice_at(&conversation, 1).title.len(), KEPT - 1);

        let mut small = Conversation::with_room_for(1000);
        for _ in 0..100 {
            assert_eq!(small.apply(notice("info", &"x".repeat(500))), Some(0));
        }
        assert_eq!(small.apply(notice("info", &"y".repeat(500))), None);
        assert!(small.is_full());
    }

    #[test]
    fn a_compaction_is_one_entry_and_what_is_not_said_stays() {
        let mut conversation = Conversation::default();
        let mut said = |id: &str, more: Value| conversation.apply(compaction(id, more));
        assert_eq!(said("a", json!({"status": "in_progress"})), Some(0));
        assert_eq!(
            said("b", json!({"status": "failed", "error": "No room"})),
            Some(1)
        );
        let piece = |text: &str| {
            json!({"sessionUpdate": "compaction_summary_chunk", "compactionId": "a",
                "content": {"type": "text", "text": text}})
        };
        conversation.apply(piece("One "));
        assert_eq!(conversation.apply(piece("two")), Some(0));
        let text = |text: &str| vec![Content::Text(text.into())];
        let it = |status, summary, error: Option<&str>| Compaction {
            status,
            summary,
            error: error.map(Into::into),
        };
        let now = compaction_of(&conversation, 0);
        assert_eq!(
            *now,
            it(CompactionStatus::InProgress, text("One two"), None)
        );
        let failed = it(CompactionStatus::Failed, Vec::new(), Some("No room"));
        assert_eq!(*compaction_of(&conversation, 1), failed);

        // A status that is not known says nothing.
        for status in ["completed", "_theirs"] {
            conversation.apply(compaction("a", json!({"status": status})));
            let now = compaction_of(&conversation, 0);
            assert_eq!(*now, it(CompactionStatus::Completed, text("One two"), None));
        }
        let other = json!({"summary": [{"type": "text", "text": "Three"}]});
        conversation.apply(compaction("a", other));
        assert_eq!(compaction_of(&conversation, 0).summary, text("Three"));
        for none in [
            json!({"summary": []}),
            json!({"summary": null, "error": null}),
        ] {
            conversation.apply(piece("x"));
            conversation.apply(compaction("a", none));
            assert!(compaction_of(&conversation, 0).summary.is_empty());
        }
        conversation.apply(compaction("b", json!({"error": null})));
        assert_eq!(compaction_of(&conversation, 1).error, None);
        assert_eq!(
            conversation.apply(json!({"sessionUpdate": "compaction_update"})),
            None
        );
    }

    #[test]
    fn a_compaction_with_no_end_is_left_when_the_agent_stops() {
        let mut conversation = Conversation::default();
        conversation.start_replay();
        for (id, status) in [
            ("a", "in_progress"),
            ("b", "completed"),
            ("c", "in_progress"),
        ] {
            conversation.apply(compaction(id, json!({"status": status})));
        }
        let mut left = conversation.end_replay();
        left.sort_unstable();
        assert_eq!(left, [0, 2]);
        let status = |it: &Conversation, index| compaction_of(it, index).status;
        assert_eq!(status(&conversation, 0), CompactionStatus::Left);
        assert_eq!(status(&conversation, 1), CompactionStatus::Completed);
        assert!(conversation.leave_compactions().is_empty());
        // It did say it, later.
        conversation.apply(compaction("a", json!({"status": "completed"})));
        assert_eq!(status(&conversation, 0), CompactionStatus::Completed);
    }

    #[test]
    fn how_a_compaction_ends_is_said_also_without_room() {
        let mut conversation = Conversation::with_room_for(1000);
        conversation.apply(compaction("a", json!({"status": "in_progress"})));
        let long = json!([{"type": "text", "text": "x".repeat(1000)}]);
        conversation.apply(compaction(
            "a",
            json!({"status": "completed", "summary": long}),
        ));
        let it = compaction_of(&conversation, 0);
        assert_eq!(
            (it.status, it.summary.len()),
            (CompactionStatus::Completed, 0)
        );
        assert!(conversation.is_full());
        assert_eq!(
            conversation.apply(compaction("b", json!({"status": "completed"}))),
            None
        );
    }
}
