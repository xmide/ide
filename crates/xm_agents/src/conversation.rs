//! What was said and done in a session, in order, as a view draws it.
//!
//! A [`Conversation`] is a list of entries: messages of the user and of the agent, its thoughts,
//! the tools it uses, and its plan. What the agent reports ([`Conversation::apply`]) adds an entry
//! at the end or changes one where it is; none is ever removed or moved, so an entry is known by
//! its index for as long as the conversation lives.
//!
//! Each change gives the entry a new [`Entry::revision`], higher than any before. Who draws keeps
//! what it made of an entry (its Markdown laid out, say) with the revision it made it of, and
//! makes it again only when that is another.
//!
//! The shape is that of version 2 of the protocol (decision-121):
//! - A message has an id: the agent's, or one made here if it gives none. A piece goes to the
//!   message with its id, wherever it is; one without an id goes on with the last entry, if that
//!   is a message of the same kind, and starts another one if not.
//! - What is said of a tool call changes only the fields it names, and a list replaces the list
//!   that was there. It may be about one that was not announced.
//! - What sessions say to each other is apart from the messages of the user and of the agent
//!   ([`SessionMessage`]).
//! - A plan is said whole each time. It stays one entry through a turn; in the next turn it is a
//!   new one, so that it is seen where the work is.
//! - What the agent tells the user beside its answers is apart from them ([`Notice`],
//!   [`Compaction`]).
//! - Contents that are not known are kept by their name ([`Content::Unsupported`]), and updates
//!   that are not known change nothing.
//!
//! An agent cannot fill the memory: a conversation holds up to 256 MiB, more or less. After that
//! nothing is added, the states of its tool calls still change, and [`Conversation::is_full`]
//! says so.

use std::collections::HashMap;

use serde_json::Value;

use crate::content::{Content, HELD, take, take_list, take_text};
use crate::printed::PrintedUpdate;
use crate::tool_call::{ToolCall, ToolCallUpdate, ToolStatus};

mod cursors;
mod notices;
mod session_message;

pub(crate) use cursors::Said;
pub use cursors::Since;
pub use notices::{Compaction, CompactionStatus, Notice, Severity};
pub use session_message::SessionMessage;

/// How much a conversation may hold.
const MAX_SIZE: usize = 256 * 1024 * 1024;

/// Something in a conversation.
#[derive(Clone, Debug)]
pub struct Entry {
    revision: u64,
    kind: EntryKind,
}

impl Entry {
    /// Another one each time the entry changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn kind(&self) -> &EntryKind {
        &self.kind
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Message(Message),
    /// What a session said to this one, or this one to another.
    SessionMessage(SessionMessage),
    ToolCall(ToolCall),
    Plan(Vec<PlanItem>),
    Notice(Notice),
    Compaction(Compaction),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub id: MessageId,
    pub kind: MessageKind,
    /// Texts that arrived one after the other are one.
    pub content: Vec<Content>,
    /// Whether it was sent from here. What the agent says never changes it.
    pub sent: bool,
}

/// Unique in its conversation, among the messages of its kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageId {
    /// The agent's.
    Given(String),
    /// Made here, for a message that came without one.
    Made(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MessageKind {
    User,
    Agent,
    /// What the agent thinks before it answers.
    Thought,
}

/// A step of a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanItem {
    pub content: String,
    pub priority: PlanPriority,
    pub status: PlanStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanPriority {
    High,
    Medium,
    Low,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanStatus {
    Pending,
    InProgress,
    Completed,
}

/// How much of a message that was sent the agent has said back.
struct SaidBack {
    /// Where the message is.
    sent: usize,
    /// Up to where: the index of a content, and the bytes of it.
    block: usize,
    at: usize,
    /// The id the agent gives the message, once it has said something of it.
    id: Option<String>,
}

pub struct Conversation {
    entries: Vec<Entry>,
    /// The highest of the entries.
    revision: u64,
    /// Where the messages with an id of the agent's are.
    messages: HashMap<(MessageKind, String), usize>,
    /// Where those between sessions are, by their ids.
    session_messages: HashMap<String, usize>,
    tool_calls: HashMap<String, usize>,
    compactions: HashMap<String, usize>,
    cursors: cursors::Cursors,
    plan: Option<usize>,
    /// Where the last turn starts.
    turn: usize,
    /// Whether it is said again from before. Then each message of the user starts a turn.
    replays: bool,
    /// The last message sent, while the agent may be saying it back.
    said_back: Option<SaidBack>,
    made_ids: u64,
    /// How much is held, more or less.
    size: usize,
    max_size: usize,
    full: bool,
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            revision: 0,
            messages: HashMap::new(),
            session_messages: HashMap::new(),
            tool_calls: HashMap::new(),
            compactions: HashMap::new(),
            cursors: cursors::Cursors::default(),
            plan: None,
            turn: 0,
            replays: false,
            said_back: None,
            made_ids: 0,
            size: 0,
            max_size: MAX_SIZE,
            full: false,
        }
    }
}

impl Conversation {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The plan of the last turn, if the agent has said one in it, and the index of its entry.
    pub fn plan_of_turn(&self) -> Option<(usize, &[PlanItem])> {
        let index = self.plan.filter(|index| *index >= self.turn)?;
        match &self.entries[index].kind {
            EntryKind::Plan(items) => Some((index, items)),
            _ => None,
        }
    }

    /// Whether something was left out because there is too much.
    pub fn is_full(&self) -> bool {
        self.full
    }

    /// One that is full sooner.
    #[cfg(test)]
    pub(crate) fn with_room_for(max_size: usize) -> Self {
        Self {
            max_size,
            ..Self::default()
        }
    }

    /// Whether this entry is of the last turn.
    pub(crate) fn is_of_last_turn(&self, entry: usize) -> bool {
        entry >= self.turn
    }

    /// How much is held, more or less.
    pub(crate) fn size(&self) -> usize {
        self.size
    }

    /// It may hold so much from now on. One that is full stays so.
    pub(crate) fn set_room(&mut self, max_size: usize) {
        self.max_size = max_size;
    }

    /// What comes from here on is of a new turn.
    pub(crate) fn start_turn(&mut self) {
        self.turn = self.entries.len();
    }

    /// What comes from here on was said before.
    pub(crate) fn start_replay(&mut self) {
        self.replays = true;
    }

    /// All of that has come. No tool nor compaction of that time is still at work: gives back those
    /// that the agent did not say had finished, which are cancelled or left now.
    pub(crate) fn end_replay(&mut self) -> Vec<usize> {
        self.replays = false;
        let left = self.leave_compactions();
        [left, self.cancel_tool_calls(true)].concat()
    }

    /// The user says something to the agent. Returns the index of the entry.
    pub(crate) fn send(&mut self, content: Vec<Content>) -> usize {
        self.said_back = Some(SaidBack {
            sent: self.entries.len(),
            block: 0,
            at: 0,
            id: None,
        });
        self.size += content.iter().map(Content::size).sum::<usize>();
        let id = self.make_id();
        self.add(EntryKind::Message(Message {
            id,
            kind: MessageKind::User,
            content,
            sent: true,
        }))
    }

    /// Applies an update of the agent's, the `update` of a `session/update`. Returns the index of
    /// the entry that changed, if one did.
    pub(crate) fn apply(&mut self, mut update: Value) -> Option<usize> {
        match take_text(&mut update, "sessionUpdate")?.as_str() {
            "user_message_chunk" => self.piece(MessageKind::User, update),
            "agent_message_chunk" => self.piece(MessageKind::Agent, update),
            "agent_thought_chunk" => self.piece(MessageKind::Thought, update),
            "session_message" => self.session_message(update),
            "session_message_chunk" => self.session_message_piece(update),
            "tool_call" | "tool_call_update" => self.tool_call(ToolCallUpdate::read(update)?),
            "notice" => self.notice(update),
            "compaction_update" => self.compaction(update),
            "compaction_summary_chunk" => self.compaction_piece(update),
            "plan" => self.plan(take_list(&mut update, "entries")?),
            // It changes no entry.
            "cursor_update" => {
                self.cursor(update);
                None
            }
            _ => None,
        }
    }

    /// A piece of a message.
    fn piece(&mut self, kind: MessageKind, mut piece: Value) -> Option<usize> {
        let content = Content::read(&mut take(&mut piece, "content")?)?;
        let id = take_text(&mut piece, "messageId");
        if content == Content::Text(String::new()) {
            return None;
        }
        if kind != MessageKind::User {
            return self.add_piece(kind, id, content);
        }
        let pieces = self.not_said_back(id.as_ref(), content).into_iter();
        // They go to one entry, which changed also if there was no room for the last of them.
        pieces.fold(None, |changed, it| {
            self.add_piece(kind, id.clone(), it).or(changed)
        })
    }

    fn add_piece(
        &mut self,
        kind: MessageKind,
        id: Option<String>,
        content: Content,
    ) -> Option<usize> {
        let key = id.map(|id| (kind, id));
        let index = match &key {
            Some(key) => self.messages.get(key).copied(),
            None => self.entries.len().checked_sub(1),
        };
        let message = index.and_then(|index| match &mut self.entries[index].kind {
            // What was sent from here is whole.
            EntryKind::Message(message) if message.kind == kind && !message.sent => {
                Some((index, message))
            }
            _ => None,
        });
        if let Some((index, message)) = message {
            let held = &mut message.content;
            return append(held, content, &mut self.size, self.max_size, &mut self.full)
                .then(|| self.changed(index));
        }
        let size = 2 * HELD + content.size() + key.as_ref().map_or(0, |(_, id)| 2 * id.len());
        if !has_room(self.size, size, self.max_size, &mut self.full) {
            return None;
        }
        self.size += size;
        if self.replays && kind == MessageKind::User {
            self.start_turn();
        }
        let id = match key {
            Some(key) => {
                let id = MessageId::Given(key.1.clone());
                self.messages.insert(key, self.entries.len());
                id
            }
            None => self.make_id(),
        };
        Some(self.add(EntryKind::Message(Message {
            id,
            kind,
            content: vec![content],
            sent: false,
        })))
    }

    /// Takes a piece of a message of the user for the next of the one that was just sent: some
    /// agents say it back, and it is there already. If it is not, gives back what to add: the
    /// piece, after what was taken before it if that was the start of this message.
    fn not_said_back(&mut self, id: Option<&String>, piece: Content) -> Vec<Content> {
        // A link is whole, and says by itself which it is.
        if let (Content::Link { .. }, Some(last)) = (&piece, self.entries.last())
            && let EntryKind::Message(sent) = &last.kind
            && sent.sent
            && sent.content.contains(&piece)
        {
            return Vec::new();
        }
        let Some(mut said) = self.said_back.take() else {
            return vec![piece];
        };
        let EntryKind::Message(sent) = &self.entries[said.sent].kind else {
            return vec![piece];
        };
        // Once something else was said, it is not repeated any more: the same words are new.
        let is_last = said.sent + 1 == self.entries.len();
        let is_start = (said.block, said.at) == (0, 0);
        let is_same = said.id.as_ref() == id && (is_last || id.is_some());
        if is_last
            && (is_start || is_same)
            && let Content::Text(text) = &piece
            && let Some((block, at)) = after(&sent.content, said.block, said.at, text)
        {
            // Without an id, nothing tells what follows the whole of it from another message.
            let is_whole = sent.content[block..].iter().all(|it| it.text().is_empty());
            if id.is_some() || !is_whole {
                (said.block, said.at, said.id) = (block, at, id.cloned());
                self.said_back = Some(said);
            }
            return Vec::new();
        }
        if is_start || !is_same {
            return vec![piece];
        }
        let mut taken: String = sent.content[..said.block]
            .iter()
            .map(Content::text)
            .collect();
        if let Some(block) = sent.content.get(said.block) {
            taken.push_str(&block.text()[..said.at]);
        }
        vec![Content::Text(taken), piece]
    }

    /// Something said of a tool call. Returns its index, unless it is new and there is no room.
    pub(crate) fn tool_call(&mut self, mut update: ToolCallUpdate) -> Option<usize> {
        let known = self.tool_calls.get(&update.id).copied();
        let new = if known.is_none() {
            2 * (HELD + update.id.len())
        } else {
            0
        };
        // What it replaces makes room for it.
        let replaced = known.map_or(0, |index| match &self.entries[index].kind {
            EntryKind::ToolCall(call) => call.size_replaced(&update),
            _ => 0,
        });
        let has_room = has_room(
            self.size - replaced,
            new + update.size(),
            self.max_size,
            &mut self.full,
        );
        if !has_room {
            // How it ends is still said.
            (update.title, update.name, update.input) = (None, None, None);
            (update.content, update.locations) = (None, None);
            update.printed.retain(PrintedUpdate::is_end);
        }
        let index = match known {
            Some(index) => index,
            None if !has_room => return None,
            None => {
                self.size += new;
                self.tool_calls
                    .insert(update.id.clone(), self.entries.len());
                self.add(EntryKind::ToolCall(ToolCall::new(update.id.clone())))
            }
        };
        if let EntryKind::ToolCall(call) = &mut self.entries[index].kind {
            self.size -= call.size();
            call.update(update);
            self.size += call.size();
        }
        Some(self.changed(index))
    }

    /// Counts something that is held beside the conversation, until it is let go. Whether there is
    /// room for it.
    pub(crate) fn hold(&mut self, size: usize) -> bool {
        let has_room = has_room(self.size, size, self.max_size, &mut self.full);
        self.size += if has_room { size } else { 0 };
        has_room
    }

    pub(crate) fn release(&mut self, size: usize) {
        self.size -= size;
    }

    fn plan(&mut self, items: Vec<Value>) -> Option<usize> {
        let items: Vec<_> = items.into_iter().filter_map(PlanItem::read).collect();
        let size =
            |items: &[PlanItem]| -> usize { items.iter().map(|it| HELD + it.content.len()).sum() };
        let known = self.plan.filter(|index| *index >= self.turn);
        if known.is_none() && items.is_empty() {
            return None;
        }
        let replaced = known.map_or(0, |index| match &self.entries[index].kind {
            EntryKind::Plan(old) => HELD + size(old),
            _ => 0,
        });
        let (rest, more) = (self.size - replaced, HELD + size(&items));
        if !has_room(rest, more, self.max_size, &mut self.full) {
            return None;
        }
        self.size = rest + more;
        if let Some(index) = known {
            self.entries[index].kind = EntryKind::Plan(items);
            return Some(self.changed(index));
        }
        self.plan = Some(self.entries.len());
        Some(self.add(EntryKind::Plan(items)))
    }

    /// The tool calls that were not finished will not be: those of this turn, or `all`. Returns
    /// their indexes.
    pub(crate) fn cancel_tool_calls(&mut self, all: bool) -> Vec<usize> {
        let mut cancelled = Vec::new();
        let first = if all { 0 } else { self.turn };
        for index in first..self.entries.len() {
            if let EntryKind::ToolCall(call) = &mut self.entries[index].kind
                && !call.status.is_finished()
            {
                call.status = ToolStatus::Cancelled;
                cancelled.push(self.changed(index));
            }
        }
        cancelled
    }

    fn make_id(&mut self) -> MessageId {
        self.made_ids += 1;
        MessageId::Made(self.made_ids)
    }

    fn add(&mut self, kind: EntryKind) -> usize {
        self.entries.push(Entry { revision: 0, kind });
        self.changed(self.entries.len() - 1)
    }

    fn changed(&mut self, index: usize) -> usize {
        self.revision += 1;
        self.entries[index].revision = self.revision;
        index
    }
}

/// Whether so much more can be held. Once it cannot, nothing is: a text would go on after a hole.
fn has_room(size: usize, more: usize, max_size: usize, full: &mut bool) -> bool {
    *full |= size + more > max_size;
    !*full
}

/// Adds a piece to what a message holds, if there is room. Whether there was.
fn append(
    held: &mut Vec<Content>,
    piece: Content,
    size: &mut usize,
    max_size: usize,
    full: &mut bool,
) -> bool {
    // A text goes on with the one before it: nothing is copied but the piece.
    let text = match (held.last_mut(), &piece) {
        (Some(Content::Text(text)), Content::Text(more)) => Some((text, more)),
        _ => None,
    };
    let more = text.as_ref().map_or(piece.size(), |(_, more)| more.len());
    if !has_room(*size, more, max_size, full) {
        return false;
    }
    *size += more;
    match text {
        Some((text, more)) => text.push_str(more),
        None => held.push(piece),
    }
    true
}

/// Where a message is after `piece`, from the byte `at` of the content `block`. `None` if the
/// piece is not what comes there. It may start in one text and end in another.
fn after(
    content: &[Content],
    mut block: usize,
    mut at: usize,
    mut piece: &str,
) -> Option<(usize, usize)> {
    while !piece.is_empty() {
        let left = &content.get(block)?.text()[at..];
        if left.len() > piece.len() {
            return left.starts_with(piece).then_some((block, at + piece.len()));
        }
        piece = piece.strip_prefix(left)?;
        (block, at) = (block + 1, 0);
    }
    Some((block, at))
}

impl PlanItem {
    /// `None` for one that says nothing. What it says of itself that is not known is taken for
    /// the least that it can be.
    fn read(mut said: Value) -> Option<Self> {
        Some(Self {
            content: take_text(&mut said, "content")?,
            priority: match said["priority"].as_str() {
                Some("high") => PlanPriority::High,
                Some("low") => PlanPriority::Low,
                _ => PlanPriority::Medium,
            },
            status: match said["status"].as_str() {
                Some("in_progress") => PlanStatus::InProgress,
                Some("completed") => PlanStatus::Completed,
                _ => PlanStatus::Pending,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use serde_json::json;

    use super::*;
    use crate::tool_call::{ToolContent, ToolInput, ToolKind, ToolLocation};

    fn piece(kind: &str, id: Option<&str>, text: &str) -> Value {
        json!({"sessionUpdate": format!("{kind}_chunk"), "messageId": id,
            "content": {"type": "text", "text": text}})
    }

    /// The text of a message, and whether it has an id of the agent's.
    fn message(conversation: &Conversation, index: usize) -> (String, bool) {
        let EntryKind::Message(message) = conversation.entries[index].kind() else {
            panic!("not a message");
        };
        let texts = message.content.iter().map(|it| match it {
            Content::Text(text) => text.clone(),
            Content::Link { name, uri } => format!("<{name} {uri}>"),
            Content::Picture(it) => format!("<{} letters of a picture>", it.data.len()),
            Content::Unsupported(kind) => format!("<{kind}>"),
        });
        let given = matches!(message.id, MessageId::Given(_));
        (texts.collect(), given)
    }

    fn tool_call(conversation: &Conversation, index: usize) -> &ToolCall {
        let EntryKind::ToolCall(call) = conversation.entries[index].kind() else {
            panic!("not a tool call");
        };
        call
    }

    #[test]
    fn a_piece_goes_to_the_message_with_its_id_and_else_to_the_last_one() {
        let mut conversation = Conversation::default();
        let mut say = |kind, id, text| conversation.apply(piece(kind, id, text));
        assert_eq!(say("agent_message", Some("m1"), "one"), Some(0));
        // A thought of the same message is another entry.
        assert_eq!(say("agent_thought", Some("m1"), "hm"), Some(1));
        assert_eq!(say("agent_message", Some("m2"), "two"), Some(2));
        assert_eq!(say("agent_message", Some("m1"), " more"), Some(0));
        assert_eq!(say("agent_message", None, " more"), Some(2));
        assert_eq!(say("agent_thought", None, "so"), Some(3));
        assert_eq!(say("agent_message", None, ""), None);
        assert_eq!(say("agent_message", None, "three"), Some(4));
        let expected = [("one more", true), ("hm", true), ("two more", true)];
        let expected = expected
            .into_iter()
            .chain([("so", false), ("three", false)]);
        for (index, (text, given)) in expected.enumerate() {
            assert_eq!(message(&conversation, index), (text.to_string(), given));
        }
        // The last to change has the highest revision, and each its own.
        let revisions: Vec<_> = conversation.entries.iter().map(Entry::revision).collect();
        assert_eq!(revisions, [4, 2, 5, 6, 7]);
    }

    #[test]
    fn what_the_user_sent_is_not_there_twice_when_the_agent_says_it_back() {
        let mut conversation = Conversation::default();
        conversation.send(vec![Content::Text("two\nlines".into())]);
        for text in ["two", "\nlines"] {
            let said = piece("user_message", Some("u1"), text);
            assert_eq!(conversation.apply(said), None);
        }
        let other = piece("user_message", Some("u2"), "from another client");
        assert_eq!(conversation.apply(other), Some(1));
        assert_eq!(message(&conversation, 0).0, "two\nlines");

        // In pieces that are not those it was sent in.
        let text = |text: &str| Content::Text(text.into());
        conversation.send(vec![text("one"), text(""), text("two"), text("three")]);
        for said in ["", "on", "etw", "othree"] {
            let said = piece("user_message", Some("u3"), said);
            assert_eq!(conversation.apply(said), None);
        }
        assert_eq!(conversation.entries.len(), 3);
    }

    #[test]
    fn what_the_user_sent_never_changes() {
        let send = |text: &str| {
            let mut conversation = Conversation::default();
            conversation.send(vec![Content::Text(text.into())]);
            conversation
        };
        let user = |id, text| piece("user_message", id, text);

        // Something later that starts with the same words.
        for id in [None, Some("u2")] {
            let mut conversation = send("yes, do it");
            conversation.apply(piece("agent_message", None, "done"));
            assert_eq!(conversation.apply(user(id, "yes, ")), Some(2));
            assert_eq!(conversation.apply(user(id, "but only the tests")), Some(2));
            assert_eq!(message(&conversation, 0).0, "yes, do it");
            assert_eq!(message(&conversation, 2).0, "yes, but only the tests");
        }

        // Before the answer, what was taken for the start of it is not lost.
        for id in [None, Some("u2")] {
            let mut conversation = send("yes, do it");
            assert_eq!(conversation.apply(user(id, "yes, ")), None);
            assert_eq!(conversation.apply(user(id, "but")), Some(1));
            assert_eq!(conversation.apply(user(id, " later")), Some(1));
            assert_eq!(message(&conversation, 0).0, "yes, do it");
            assert_eq!(
                message(&conversation, 1),
                ("yes, but later".into(), id.is_some())
            );
        }

        // After the whole of it, without an id: what follows is another one, and not a part.
        let mut conversation = Conversation::default();
        conversation.send(["yes", ""].map(|it| Content::Text(it.into())).into());
        assert_eq!(conversation.apply(user(None, "yes")), None);
        assert_eq!(conversation.apply(user(None, "from another")), Some(1));
        assert_eq!(conversation.apply(user(None, " client")), Some(1));
        assert_eq!(message(&conversation, 1).0, "from another client");

        // The start of another one is told also if there is no room for the rest.
        let mut conversation = Conversation::with_room_for(1000);
        conversation.send(vec![Content::Text("yes, do it".into())]);
        assert_eq!(conversation.apply(user(None, "yes, ")), None);
        assert_eq!(
            conversation.apply(piece("user_message", None, &"x".repeat(1000))),
            Some(1)
        );
        assert_eq!(message(&conversation, 1).0, "yes, ");
        assert!(conversation.is_full());

        // A piece with nothing in it says nothing, not even whose id it has.
        let mut conversation = send("yes");
        let size = conversation.size;
        for id in ["7", "8", "9"] {
            assert_eq!(conversation.apply(user(Some(id), "")), None);
        }
        assert_eq!((conversation.size, conversation.messages.len()), (size, 0));
        assert_eq!(conversation.apply(user(Some("7"), "no")), Some(1));
        assert_eq!(message(&conversation, 0).0, "yes");
    }

    #[test]
    fn what_is_said_of_a_tool_call_changes_only_what_it_names() {
        let mut conversation = Conversation::default();
        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
        "title": "Edit", "kind": "edit", "status": "in_progress",
        "locations": [{"path": "/a.rs", "line": 3}, {"path": "/b.rs"}, {"line": 1}],
        "content": [
            {"type": "diff", "path": "/a.rs", "oldText": "a", "newText": "b"},
            {"type": "diff", "path": "/b.rs", "newText": "new"},
            {"type": "diff", "path": "/no-text.rs"},
            {"type": "terminal", "terminalId": "t"},
            {"type": "content", "content": {"type": "image", "data": "x"}},
            "nothing",
        ]});
        // Not announced before.
        assert_eq!(conversation.apply(update), Some(0));
        let diff = |path: &str, old: Option<&str>, new: &str| ToolContent::Diff {
            path: path.into(),
            old: old.map(str::to_string),
            new: new.into(),
        };
        let unsupported = |kind: &str| ToolContent::Content(Content::Unsupported(kind.into()));
        let location = |path: &str, line| ToolLocation {
            path: path.into(),
            line,
        };
        let mut expected = ToolCall {
            id: "1".into(),
            title: "Edit".into(),
            name: None,
            kind: ToolKind::Edit,
            status: ToolStatus::InProgress,
            input: Vec::new(),
            content: [
                diff("/a.rs", Some("a"), "b"),
                diff("/b.rs", None, "new"),
                unsupported("diff"),
                ToolContent::Terminal("t".into()),
                ToolContent::Content(Content::Picture(crate::Picture {
                    data: std::sync::Arc::new("x".into()),
                    is_too_large: false,
                    uri: None,
                })),
            ]
            .into(),
            locations: vec![location("/a.rs", Some(3)), location("/b.rs", None)],
            printed: Vec::new(),
        };
        assert_eq!(tool_call(&conversation, 0), &expected);

        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
            "title": null, "kind": null, "status": "on_hold", "content": "?"});
        assert_eq!(conversation.apply(update), Some(0));
        assert_eq!(tool_call(&conversation, 0), &expected);

        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
            "status": "failed", "content": []});
        conversation.apply(update);
        expected.status = ToolStatus::Failed;
        expected.content = [].into();
        assert_eq!(tool_call(&conversation, 0), &expected);

        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
            "name": "edit_file", "rawInput": {"path": "/a.rs"}});
        conversation.apply(update);
        let nothing = json!({"sessionUpdate": "tool_call_update", "toolCallId": "1",
            "name": null, "rawInput": null});
        conversation.apply(nothing);
        expected.name = Some("edit_file".into());
        expected.input = vec![ToolInput {
            name: "path".into(),
            text: "/a.rs".into(),
            is_whole: true,
        }];
        assert_eq!(tool_call(&conversation, 0), &expected);
    }

    #[test]
    fn a_plan_is_one_entry_in_each_turn() {
        let mut conversation = Conversation::default();
        let plan = |status| {
            let step = json!({"content": "look", "priority": "high", "status": status});
            json!({"sessionUpdate": "plan", "entries": [step]})
        };
        let empty = json!({"sessionUpdate": "plan", "entries": []});
        assert_eq!(conversation.apply(empty), None);
        conversation.start_turn();
        conversation.send(vec![Content::Text("go".into())]);
        assert_eq!(conversation.apply(plan("pending")), Some(1));
        assert_eq!(
            conversation.apply(piece("agent_message", None, "a")),
            Some(2)
        );
        // Something sent in the middle of a turn starts no other.
        conversation.send(vec![Content::Text("faster".into())]);
        assert_eq!(conversation.apply(plan("completed")), Some(1));
        conversation.start_turn();
        conversation.send(vec![Content::Text("go on".into())]);
        assert_eq!(conversation.apply(plan("in_progress")), Some(5));
        let item = |status| PlanItem {
            content: "look".into(),
            priority: PlanPriority::High,
            status,
        };
        for (index, status) in [(1, PlanStatus::Completed), (5, PlanStatus::InProgress)] {
            let expected = EntryKind::Plan(vec![item(status)]);
            assert_eq!(conversation.entries[index].kind(), &expected);
        }
    }

    #[test]
    fn what_makes_no_sense_changes_nothing() {
        let mut conversation = Conversation::default();
        for update in [
            json!(null),
            json!([1]),
            json!({"sessionUpdate": 7}),
            json!({"sessionUpdate": "usage_update", "used": 1}),
            json!({"sessionUpdate": "agent_message_chunk"}),
            json!({"sessionUpdate": "agent_message_chunk", "content": "text"}),
            json!({"sessionUpdate": "agent_message_chunk", "content": {"text": "x"}}),
            json!({"sessionUpdate": "tool_call", "title": "no id"}),
            json!({"sessionUpdate": "plan", "entries": {"content": "x"}}),
        ] {
            assert_eq!(conversation.apply(update.clone()), None, "{update}");
        }
        assert!(conversation.entries.is_empty() && !conversation.is_full());
    }

    #[test]
    fn a_conversation_that_is_full_takes_no_more_text_and_its_tools_still_end() {
        let mut conversation = Conversation::with_room_for(10_000);
        let tool = |status, text: &str| {
            let text = json!({"type": "content", "content": {"type": "text", "text": text}});
            json!({"sessionUpdate": "tool_call", "toolCallId": "1", "status": status,
                "content": [text]})
        };
        conversation.apply(tool("pending", "old"));
        // What replaces something takes its place, also if there is none for both.
        let plan = json!({"sessionUpdate": "plan", "entries": [{"content": "p".repeat(3000)}]});
        for _ in 0..100 {
            conversation.apply(tool("in_progress", &"x".repeat(4000)));
            conversation.apply(plan.clone());
        }
        assert!(!conversation.is_full());
        for _ in 0..1000 {
            conversation.apply(piece("agent_message", None, &"y".repeat(100)));
        }
        assert!(conversation.is_full());
        let (text, _) = message(&conversation, 2);
        assert!((1000..3000).contains(&text.len()), "{}", text.len());
        // Also a short one: it would come after a hole.
        assert_eq!(conversation.apply(piece("agent_message", None, "y")), None);
        assert_eq!(conversation.apply(tool("completed", "new")), Some(0));
        let call = tool_call(&conversation, 0);
        assert_eq!(call.status, ToolStatus::Completed);
        assert_eq!(
            call.content[0],
            ToolContent::Content(Content::Text("x".repeat(4000)))
        );

        // What a tool is given counts, and makes room when it is given something else.
        let mut conversation = Conversation::with_room_for(10_000);
        let given = |id: &str, length| {
            let input = json!({"command": "x".repeat(length)});
            json!({"sessionUpdate": "tool_call", "toolCallId": id, "rawInput": input})
        };
        for _ in 0..100 {
            conversation.apply(given("1", 6000));
        }
        assert!(!conversation.is_full());
        assert_eq!(conversation.apply(given("2", 6000)), None);
        assert!(conversation.is_full());

        // Many that hold nothing are something too.
        let mut conversation = Conversation::with_room_for(10_000);
        for id in 0..1000 {
            let id = id.to_string();
            conversation.apply(json!({"sessionUpdate": "tool_call", "toolCallId": id}));
        }
        assert!(conversation.is_full() && conversation.entries.len() < 100);
    }

    fn printed(kind: &str, terminal: &str, data: &str) -> Value {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": terminal,
            "_meta": {kind: {"terminal_id": terminal, "data": data, "exit_code": 1}}})
    }

    #[test]
    fn what_a_command_prints_takes_room_and_how_it_ended_is_said_without() {
        let mut conversation = Conversation::with_room_for(10_000);
        // Of a tool that was not announced.
        for _ in 0..100 {
            let whole = printed("terminal_output", "1", &"x".repeat(6000));
            assert_eq!(conversation.apply(whole), Some(0));
        }
        assert!(!conversation.is_full());
        assert_eq!(conversation.size, 3 * HELD + 3 + 6000);
        conversation.apply(printed("terminal_output_delta", "1", &"y".repeat(6000)));
        assert!(conversation.is_full());
        conversation.apply(printed("terminal_exit", "1", ""));
        let its = &tool_call(&conversation, 0).printed[0];
        let code = its.ended.as_ref().and_then(|it| it.code);
        assert_eq!((its.text.len(), code), (6000, Some(1)));
        // One that is longer than there is room for takes what is kept of it.
        let mut conversation = Conversation::with_room_for(1024 * 1024);
        let long = "x\n".repeat(1024 * 1024);
        conversation.apply(printed("terminal_output_delta", "1", &long));
        assert!(!conversation.is_full() && conversation.size > 500 * 1024);
    }

    #[test]
    fn many_commands_that_print_many_lines_take_time_in_proportion() {
        let ids: Vec<_> = (0..10).map(|it| it.to_string()).collect();
        let line = format!("{}\n", "a line that is long ".repeat(5));
        let print = |conversation: &mut Conversation, lines: usize| {
            let started = Instant::now();
            for index in 0..lines {
                conversation.apply(printed("terminal_output_delta", &ids[index % 10], &line));
            }
            started.elapsed()
        };
        // So many that the start of each is not kept any more.
        let mut long = Conversation::default();
        print(&mut long, 60_000);
        // More lines take there what they take at the start. Of both the least of many short times,
        // in turn, as the computer may be busy with other work. How often what is kept is moved is
        // counted in `printed.rs`.
        let times = (0..20).map(|_| {
            let first = print(&mut Conversation::default(), 2000);
            [first, print(&mut long, 2000)]
        });
        let least = times.reduce(|all, it| [all[0].min(it[0]), all[1].min(it[1])]);
        let [first, later] = least.unwrap();
        assert!(later < first * 3 / 2, "{first:?} {later:?}");
        assert!(long.size < 10 * 600 * 1024 && !long.is_full());
    }

    #[test]
    fn a_text_in_very_many_pieces_takes_time_in_proportion() {
        let mut conversation = Conversation::default();
        let started = Instant::now();
        // Copied anew for each piece, it would be 500 GB.
        for _ in 0..300_000 {
            conversation.apply(piece("agent_message", Some("m"), "eleven more"));
        }
        assert_eq!(message(&conversation, 0).0.len(), 3_300_000);
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}
