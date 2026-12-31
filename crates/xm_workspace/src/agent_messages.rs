//! The conversation with an agent, as the Agents panel lists it.
//!
//! It is a list of rows, of which only those in view are drawn. A message is one row or, if it
//! is long, several, one for each part of its text (`agent_text.rs`); a tool call is one. Each
//! time the panel is drawn [`Messages::follow`] looks for the entries of the conversation that
//! are others by their revision: only their rows are measured again, and of a text that grew
//! only the last part. A part is read as Markdown when it is first in view. What came out of a
//! tool is more rows under that of the tool (`agent_tool_parts.rs`).
//!
//! The list stays at its end while the user is there, and where it is when they are not. What
//! is selected goes from a place in one row to one in another, whatever comes meanwhile.
//!
//! What the agent says is drawn, and nothing in it is done: a link is opened by a click only,
//! if it is one for the system, and says where it leads; an image in Markdown is its text, and is
//! never fetched. Those that come with a message are drawn (`agent_pictures.rs`).

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, CursorStyle, FocusHandle, Hsla, ListAlignment,
    ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, SharedString,
    Window, div, prelude::*, px,
};
use xm_agents::{
    Content, Conversation, EntryKind, MessageKind, Picture, SessionKey, ToolCall, ToolStatus,
};
use xm_icons::{Icon, icon};
use xm_markdown::{Look, Markdown, Place, link_tooltip};

use crate::agent_chat::{Chat, Heading};
use crate::agent_notices::Told;
use crate::agent_plan::{PlanRow, rows_of};
use crate::agent_text::{Part, cut};
use crate::agent_things::{Things, address};
use crate::agent_tool_parts::{PartRows, Tool, tool_box};
use crate::agents_panel::AgentsPanel;
use crate::shown_folder::{seen, seen_in_words, shortened};

/// How far out of view rows are measured, so that scrolling finds them as high as they are.
const MEASURED_BEYOND: Pixels = px(1000.0);
/// The size of what is said, and of what is beside it.
const TEXT_SIZE: Pixels = px(13.0);
pub(crate) const SMALL_SIZE: Pixels = px(12.0);
/// How much of the title of a tool call is shown, in letters.
const TITLE_LENGTH: usize = 300;
/// A part with more blocks than this is shown as it was written. Each cell of a table is one,
/// and all are drawn: a table of a few letters in each has some 1500 in the longest part, and a
/// few bytes can make a great many more.
const MOST_BLOCKS: usize = 2000;

/// Who a text is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Voice {
    /// The user, who sent it from here.
    You,
    /// The agent, which says that the user wrote it: it can say so of anything. In a subagent
    /// nobody did.
    ToldOfYou,
    /// A session of the agent, to another.
    Session,
    Agent,
    Thought,
}

/// The texts of an entry that has some.
#[derive(Clone, Copy)]
struct Said<'a> {
    kind: MessageKind,
    content: &'a [Content],
    sent: bool,
    /// Whether the first row is a line over them, without a text.
    has_line: bool,
}

/// The conversation that some rows are of: that of this chat, or of a subagent of it.
pub(crate) type Of = (u64, Option<SessionKey>);

/// A row: an entry of the conversation, and which of its pieces.
pub(crate) type Row = (usize, usize);
/// A place in the text of a row.
type At = (Row, Place);

/// What an entry has a row for: a part of its text, or all it is.
#[derive(Default)]
struct Piece {
    /// Which content of the message it is in.
    content: usize,
    part: Part,
    /// The part, once it was in view.
    text: Option<Markdown>,
}

#[derive(Default)]
struct Known {
    /// The revision of the entry that the pieces are of. None is 0.
    revision: u64,
    pieces: Vec<Piece>,
    /// What came out of the tool, if it is a tool call: the pieces after the first.
    tool: Option<Tool>,
}

pub(crate) struct Messages {
    of: Of,
    entries: Vec<Known>,
    /// All of them, in order.
    rows: Vec<Row>,
    list: ListState,
    focus: FocusHandle,
    /// Where the selection started, and where it reaches.
    selection: Option<(At, At)>,
    /// Whether the button that started the selection is still down.
    selecting: bool,
    /// The link the button went down on, and the one under the pointer.
    pressed: Option<Arc<str>>,
    hovered: Option<(Row, Arc<str>)>,
    /// The thoughts, plans and compactions that the user opened.
    open: HashSet<usize>,
    /// What can be used in it, and what is chosen of that.
    pub(crate) things: Things,
    /// Whether the list was just put where it is, also if that is its end.
    is_placed: bool,
    /// Whether the first row has over it what the agent was given (`agent_chat/connectors.rs`).
    is_noted: bool,
    /// The entry that has a line over it, as what is from there on came from a terminal.
    from_terminal: Option<usize>,
    /// The row beside which it is said what was set back, and whether that is after it.
    set_back: Option<(usize, bool)>,
    /// How many parts were read so far.
    #[cfg(test)]
    pub(crate) read: usize,
    /// How many times something was made of what came out of a tool.
    #[cfg(test)]
    pub(crate) made: usize,
}

/// How much is shown of where a link of the agent's leads, in letters.
pub(crate) const LINK_LENGTH: usize = 300;

/// A few words of the agent's in one line, as much of them as is `most` wide.
pub(crate) fn words(text: &str, most: usize) -> String {
    let start: String = text.trim().chars().take(2 * most).collect();
    shortened(&seen(&start), most)
}

/// The same of what is only words, as the title of a chat, and no command, path or address:
/// what is right in an emoji and in the words of a language is as it is.
pub(crate) fn said_words(text: &str, most: usize) -> String {
    let start: String = text.trim().chars().take(2 * most).collect();
    shortened(&seen_in_words(&start), most)
}

/// Who said the texts of an entry, if it has some.
pub(crate) fn voice_of(entry: &EntryKind) -> Option<Voice> {
    Some(match entry {
        EntryKind::Message(message) => match message.kind {
            MessageKind::User if message.sent => Voice::You,
            MessageKind::User => Voice::ToldOfYou,
            MessageKind::Agent => Voice::Agent,
            MessageKind::Thought => Voice::Thought,
        },
        EntryKind::SessionMessage(_) => Voice::Session,
        EntryKind::Compaction(_) => Voice::Thought,
        _ => return None,
    })
}

impl<'a> Said<'a> {
    fn of(entry: &'a EntryKind) -> Option<Self> {
        let (kind, content, sent) = match entry {
            EntryKind::Message(it) => (it.kind, &it.content, it.sent),
            // As the agent writes them.
            EntryKind::SessionMessage(it) => (MessageKind::Agent, &it.content, false),
            // It opens as a thought does.
            EntryKind::Compaction(it) => (MessageKind::Thought, &it.summary, false),
            _ => return None,
        };
        let is_between = matches!(entry, EntryKind::SessionMessage(_));
        Some(Self {
            kind,
            content,
            sent,
            has_line: is_between || kind == MessageKind::Thought,
        })
    }
}

/// What is over a message that the agent says is of the user and that was not sent from here.
pub(crate) fn who_wrote(of: Of) -> &'static str {
    match of.1 {
        None => "The agent says you wrote:",
        Some(_) => "The agent says it was told:",
    }
}

impl Piece {
    /// Its text, read.
    fn read(&self, message: Said, cx: &mut App) -> Option<Markdown> {
        if self.text.is_some() {
            return self.text.clone();
        }
        let text = match message.content.get(self.content)? {
            Content::Text(text) => self.part.source(text),
            Content::Link { name, .. } if message.sent => format!("Sent with it: {}", seen(name)),
            // What the agent names it is not where it leads.
            Content::Link { uri, .. } => format!("[Link to {}]", words(uri, LINK_LENGTH)),
            // What is copied of it. It is drawn by `agent_pictures.rs`.
            Content::Picture(_) => "[Picture]".into(),
            Content::Unsupported(kind) => format!("[{}: not shown yet]", words(kind, 40)),
        };
        let is_text = matches!(message.content.get(self.content), Some(Content::Text(_)));
        let read = match message.kind {
            MessageKind::Agent | MessageKind::Thought if is_text => {
                Markdown::up_to(MOST_BLOCKS, &text, cx)
            }
            _ => None,
        };
        Some(read.unwrap_or_else(|| Markdown::plain(&text)))
    }
}

impl Known {
    /// Has the pieces of a message as it is now, after the first `kept`, which are no text. It
    /// only grew: all but the last piece are as they were. Returns the first that is another.
    fn cut_again(&mut self, message: Said, kept: usize) -> usize {
        let last = match self.pieces.len() > kept {
            true => self.pieces.pop().unwrap_or_default(),
            false => Piece::default(),
        };
        let (first, from, mut last) = (self.pieces.len(), last.content, last.part);
        let is_markdown = message.kind != MessageKind::User;
        for (content, it) in message.content.iter().enumerate().skip(from) {
            let last = std::mem::take(&mut last);
            let parts = match it {
                Content::Text(text) => cut(text, last, is_markdown),
                Content::Link { .. } | Content::Picture(_) | Content::Unsupported(_) => {
                    vec![Part::default()]
                }
            };
            self.pieces.extend(parts.into_iter().map(|part| Piece {
                content,
                part,
                text: None,
            }));
        }
        first
    }
}

impl Messages {
    pub fn new(cx: &App) -> Self {
        Self {
            of: (0, None),
            entries: Vec::new(),
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Bottom, MEASURED_BEYOND),
            focus: cx.focus_handle(),
            selection: None,
            selecting: false,
            pressed: None,
            hovered: None,
            open: HashSet::new(),
            things: Things::default(),
            is_placed: false,
            is_noted: false,
            from_terminal: None,
            set_back: None,
            #[cfg(test)]
            read: 0,
            #[cfg(test)]
            made: 0,
        }
    }

    /// Those of this conversation, before any is followed.
    pub fn new_of(of: Of, cx: &App) -> Self {
        Self {
            of,
            ..Self::new(cx)
        }
    }

    pub fn of(&self) -> Of {
        self.of
    }

    /// Has the rows of `conversation` as it is now, which is that of `of`.
    pub fn follow(&mut self, of: Of, conversation: &Conversation, cx: &mut App) {
        if self.of != of {
            *self = Self {
                focus: self.focus.clone(),
                ..Self::new_of(of, cx)
            };
        }
        // The end came in view, as when a thought was closed: it stays so.
        let end = self.rows.len().checked_sub(1);
        let end = end.and_then(|last| self.list.bounds_for_item(last));
        let bottom = self.list.viewport_bounds().bottom() + px(1.0);
        let is_seen = end.is_some_and(|it| it.bottom() <= bottom);
        if self.things.is_by_key() {
            // What comes at the end moves nothing that is seen.
            self.stay();
        } else if !std::mem::take(&mut self.is_placed) && is_seen {
            self.go_to_end();
        }
        for (index, entry) in conversation.entries().iter().enumerate() {
            if index == self.entries.len() {
                self.entries.push(Known::default());
            }
            let known = &mut self.entries[index];
            if known.revision == entry.revision() {
                continue;
            }
            known.revision = entry.revision();
            let before = known.pieces.len();
            let said = Said::of(entry.kind());
            // A summary can be replaced by another: nothing is kept of what was made of it.
            if matches!(entry.kind(), EntryKind::Compaction(_)) {
                known.pieces.truncate(1);
            }
            let reached = said.map(|it| self.selected_at_the_end(index, it, cx));
            let reached = reached.unwrap_or_default();
            let known = &mut self.entries[index];
            let mut were = None;
            let first = match (entry.kind(), said) {
                (_, Some(message)) if message.has_line => {
                    // The first says what it is.
                    if known.pieces.is_empty() {
                        known.pieces.push(Piece::default());
                    }
                    match message.kind != MessageKind::Thought || self.open.contains(&index) {
                        true => known.cut_again(message, 1),
                        false => {
                            known.pieces.truncate(1);
                            1
                        }
                    }
                }
                (_, Some(message)) => known.cut_again(message, 0),
                (EntryKind::ToolCall(call), _) => {
                    let tool = known.tool.get_or_insert_default();
                    tool.follow(call);
                    were = Some(tool.tell_rows());
                    let count = 1 + tool.row_count();
                    known.pieces = std::iter::repeat_with(Piece::default).take(count).collect();
                    0
                }
                (EntryKind::Notice(_), _) => {
                    known.pieces = vec![Piece::default()];
                    0
                }
                (EntryKind::Plan(items), _) => {
                    let count = rows_of(items.len(), self.open.contains(&index));
                    known.pieces = std::iter::repeat_with(Piece::default).take(count).collect();
                    0
                }
                _ => 0,
            };
            // A thought has two pieces at once, if it is open.
            let (first, now) = (first.min(before), known.pieces.len());
            let start = self.rows.partition_point(|row| row.0 < index);
            let changed = start + first..start + before;
            let rows = (first..now).map(|piece| (index, piece));
            self.rows.splice(changed.clone(), rows);
            let top = were.and_then(|were| self.top_of_tool(index, &changed, &were));
            self.measure_again(changed, now - first);
            if let Some(top) = top {
                self.list.scroll_to(top);
            }
            if now > before {
                self.move_selection(index, before, reached, conversation, cx);
            }
        }
    }

    /// Whether the first row has that over it from now on.
    pub(crate) fn set_noted(&mut self, is_noted: bool) {
        if std::mem::replace(&mut self.is_noted, is_noted) != is_noted && !self.rows.is_empty() {
            self.measure_again(0..1, 1);
        }
    }

    /// The entry that has the other line over it from now on.
    pub(crate) fn set_from_terminal(&mut self, entry: Option<usize>) {
        let before = std::mem::replace(&mut self.from_terminal, entry);
        if before != entry {
            for at in [before, entry].into_iter().flatten() {
                if let Some(row) = self.rows.iter().position(|it| *it == (at, 0)) {
                    self.measure_again(row..row + 1, 1);
                }
            }
        }
    }

    /// Where it is said from now on what was set back in this chat, if something was: over this entry,
    /// or after all.
    pub(crate) fn set_set_back(&mut self, over: Option<Option<usize>>) {
        let row = over.and_then(|over| match over {
            Some(entry) => {
                let row = self.rows.partition_point(|it| it.0 < entry);
                (row < self.rows.len()).then_some((row, false))
            }
            None => Some((self.rows.len().checked_sub(1)?, true)),
        });
        let before = std::mem::replace(&mut self.set_back, row);
        if before != row {
            let both = [before, row].into_iter().flatten().map(|it| it.0);
            for row in both.filter(|it| *it < self.rows.len()) {
                self.measure_again(row..row + 1, 1);
            }
        }
    }

    /// How many letters of the last piece of an entry are before each end of the selection, if
    /// that is in it: where it is in the text, however that is cut then.
    fn selected_at_the_end(&self, entry: usize, message: Said, cx: &mut App) -> [Option<usize>; 2] {
        let pieces = &self.entries[entry].pieces;
        let (Some((one, other)), Some(piece)) = (self.selection, pieces.last()) else {
            return [None; 2];
        };
        let row = (entry, pieces.len() - 1);
        if ![one.0, other.0].contains(&row) || (message.has_line && row.1 == 0) {
            return [None; 2];
        }
        let Some(text) = piece.read(message, cx) else {
            return [None; 2];
        };
        let letters = |at: At| text.letters_before(text.nearest(at.1)?);
        [one, other].map(|at| (at.0 == row).then(|| letters(at)).flatten())
    }

    /// Puts the ends of the selection that were so many letters from the start of the last piece
    /// of an entry, of which there were `before`, where those letters are now.
    fn move_selection(
        &mut self,
        entry: usize,
        before: usize,
        reached: [Option<usize>; 2],
        conversation: &Conversation,
        cx: &mut App,
    ) {
        let Some((one, other)) = self.selection.filter(|_| reached != [None; 2]) else {
            return;
        };
        // After a click both are one place, and stay one: nothing is selected.
        let is_first = [one <= other, other <= one];
        let mut ends = [one, other];
        for ((end, letters), is_first) in ends.iter_mut().zip(reached).zip(is_first) {
            let Some(mut letters) = letters else {
                continue;
            };
            for piece in before - 1..self.entries[entry].pieces.len() {
                let row = (entry, piece);
                let Some(text) = self.text(row, conversation, cx) else {
                    continue;
                };
                // Not the header that is there again.
                let again = match piece >= before {
                    true => self.entries[entry].pieces[piece].part.columns,
                    false => 0,
                };
                let again = text.letters_before((again, 0)).unwrap_or(0);
                match text.place_after(again + letters, is_first) {
                    Ok(place) => {
                        *end = (row, place);
                        break;
                    }
                    Err(all) => letters = (again + letters).saturating_sub(all),
                }
            }
        }
        self.selection = Some((ends[0], ends[1]));
    }

    /// Where the list is to be when what came out of a tool, which has the `rows` of it still, is in
    /// others: `were` is how it was in those. `None` if it is not at the top.
    fn top_of_tool(
        &self,
        entry: usize,
        rows: &Range<usize>,
        were: &[PartRows],
    ) -> Option<ListOffset> {
        let mut top = self.list.logical_scroll_top();
        if !rows.contains(&top.item_ix) {
            return None;
        }
        let height = |row| Some(self.list.bounds_for_item(row)?.size.height);
        // The list can say that all of a row is out of view.
        while let Some(all) = height(top.item_ix).filter(|it| *it <= top.offset_in_item)
            && top.item_ix + 1 < rows.end
        {
            top.item_ix += 1;
            top.offset_in_item -= all;
        }
        // The first is the line of the tool.
        let row = (top.item_ix - rows.start).checked_sub(1)?;
        let tool = self.entries[entry].tool.as_ref()?;
        let (row, over) = tool.moved(were, row, top.offset_in_item)?;
        Some(ListOffset {
            item_ix: rows.start + 1 + row,
            offset_in_item: over,
        })
    }

    /// Tells the list that some rows are others, `count` of them. What is in view stays where
    /// it is.
    fn measure_again(&self, rows: Range<usize>, count: usize) {
        let top = self.list.logical_scroll_top();
        self.list.splice(rows.clone(), count);
        // It would go to the start of the row that is at the top.
        if rows.contains(&top.item_ix) && top.item_ix < rows.start + count {
            self.list.scroll_to(top);
        }
    }

    /// The end is in view, and stays so.
    pub fn go_to_end(&self) {
        self.list.scroll_to(ListOffset {
            item_ix: self.rows.len(),
            offset_in_item: px(0.0),
        });
    }

    /// Whether it stays at the end when more comes.
    pub fn is_at_end(&self) -> bool {
        self.list.logical_scroll_top().item_ix >= self.rows.len()
    }

    /// This entry is at the top, as far as there is enough under it.
    pub fn go_to_entry(&self, entry: usize) {
        self.list.scroll_to(ListOffset {
            item_ix: self.rows.partition_point(|row| row.0 < entry),
            offset_in_item: px(0.0),
        });
    }

    /// The button is not down any more, wherever it went up.
    pub fn stop_selecting(&mut self) {
        self.selecting = false;
        self.pressed = None;
    }

    #[cfg(test)]
    pub fn is_selecting(&self) -> bool {
        self.selecting
    }

    #[cfg(test)]
    pub fn select_end(&mut self, letters: [usize; 2], conversation: &Conversation, cx: &mut App) {
        let row = *self.rows.last().unwrap();
        let text = self.text(row, conversation, cx).unwrap();
        let all = text.letters_before(text.end().unwrap()).unwrap();
        let from = text.place_after(all - letters[0], true).unwrap();
        let to = text.place_after(all - letters[1], false).unwrap();
        self.selection = Some(((row, from), (row, to)));
    }

    /// As a click does, right after the letter that is so many before the end.
    #[cfg(test)]
    pub fn click_near_end(&mut self, letters: usize, conversation: &Conversation, cx: &mut App) {
        self.select_end([letters; 2], conversation, cx);
        self.selection = self.selection.map(|(_, place)| (place, place));
    }

    /// As when the text that was selected is not there any more.
    #[cfg(test)]
    pub fn select_past_the_end(&mut self) {
        let row = *self.rows.last().unwrap();
        self.selection = Some(((row, (90, 0)), (row, (91, 0))));
    }

    #[cfg(test)]
    pub fn hovered_link(&self) -> Option<Arc<str>> {
        self.hovered.as_ref().map(|it| it.1.clone())
    }

    /// Whether the row at this place is a text without a link that can be opened. It is not read for
    /// that: such a link says how it is opened, if not with letters that are written as numbers.
    pub fn is_only_text(&self, index: usize, conversation: &Conversation) -> bool {
        let Some(row) = self.rows.get(index) else {
            return true;
        };
        let entry = conversation.entries().get(row.0);
        let said = entry.and_then(|it| Said::of(it.kind()));
        let Some(said) = said.filter(|it| !it.has_line || row.1 > 0) else {
            return false;
        };
        let piece = &self.entries[row.0].pieces[row.1];
        match said.content.get(piece.content) {
            Some(Content::Text(text)) => {
                let text = piece.part.source(text).to_ascii_lowercase();
                !["http", "mailto", "&#"].iter().any(|it| text.contains(it))
            }
            Some(Content::Picture(_)) => false,
            _ => true,
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn list(&self) -> ListState {
        self.list.clone()
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// The code in the texts may have other colours now.
    pub fn read_again(&mut self) {
        let pieces = self.entries.iter_mut().flat_map(|it| &mut it.pieces);
        pieces.for_each(|it| it.text = None);
    }

    /// Opens a thought or a plan, or closes it. Its line stays where it is.
    pub fn toggle(&mut self, entry: usize) {
        self.stay();
        if !self.open.remove(&entry) {
            self.open.insert(entry);
        }
        self.entries[entry].revision = 0;
    }

    /// What is in view stays there when the rows after it are others, also at the end.
    pub fn stay(&mut self) {
        // A list that is at its end stays there: it is told where that is instead.
        if self.is_at_end() {
            let height = self.list.viewport_bounds().size.height;
            self.list.scroll_by(-height);
        }
        self.is_placed = true;
    }

    /// What came out of the tools there are, by the entries of these.
    pub fn tools(&mut self) -> impl Iterator<Item = (usize, &mut Tool)> {
        let entries = self.entries.iter_mut().enumerate();
        entries.filter_map(|(entry, it)| Some((entry, it.tool.as_mut()?)))
    }

    pub fn tool(&self, entry: usize) -> Option<&Tool> {
        self.entries.get(entry)?.tool.as_ref()
    }

    pub fn tool_mut(&mut self, entry: usize) -> Option<&mut Tool> {
        self.entries.get_mut(entry)?.tool.as_mut()
    }

    /// This row has another height.
    pub fn measure_row(&self, row: Row) {
        if let Ok(at) = self.rows.binary_search(&row) {
            self.measure_again(at..at + 1, 1);
        }
    }

    /// The picture that a row of a message is.
    fn picture(&self, row: Row, message: Said) -> Option<Picture> {
        let piece = self.entries.get(row.0)?.pieces.get(row.1)?;
        let is_line = message.has_line && row.1 == 0;
        match message.content.get(piece.content).filter(|_| !is_line)? {
            Content::Picture(it) => Some(it.clone()),
            _ => None,
        }
    }

    /// The row of an entry says something else that the entry does not know.
    pub fn measure_entry(&mut self, entry: usize) {
        if let Some(known) = self.entries.get_mut(entry) {
            known.revision = 0;
        }
    }

    /// The text of a row, read if it was not. `None` for one that has none.
    fn text(&mut self, row: Row, conversation: &Conversation, cx: &mut App) -> Option<Markdown> {
        let message = Said::of(conversation.entries().get(row.0)?.kind())?;
        if message.has_line && row.1 == 0 {
            return None;
        }
        let piece = self.entries.get_mut(row.0)?.pieces.get_mut(row.1)?;
        if piece.text.is_none() {
            piece.text = Some(piece.read(message, cx)?);
            #[cfg(test)]
            {
                self.read += 1;
            }
        }
        piece.text.clone()
    }

    /// The selection with its first place first, if there is something in it.
    fn selected(&self) -> Option<(At, At)> {
        let (one, other) = self.selection?;
        (one != other).then(|| (one.min(other), one.max(other)))
    }

    /// What is selected of the text of a row.
    fn selected_in(&self, row: Row, text: &Markdown) -> Option<(Place, Place)> {
        let (from, to) = self.selected()?;
        if row < from.0 || to.0 < row {
            return None;
        }
        // The text may be another than when they were there, as the last one that grows.
        let start = if row == from.0 {
            text.nearest(from.1)?
        } else {
            (0, 0)
        };
        let end = if row == to.0 {
            text.nearest(to.1)?
        } else {
            text.end()?
        };
        Some((start, end))
    }

    /// The text that is selected, as it is copied.
    fn copied(&mut self, conversation: &Conversation, cx: &mut App) -> Option<String> {
        let (from, to) = self.selected()?;
        let first = self.rows.partition_point(|row| *row < from.0);
        let last = self.rows.partition_point(|row| *row <= to.0);
        let mut copied = String::new();
        let mut before = None;
        let rows = self.rows[first..last].to_vec();
        for row in rows {
            let Some(text) = self.text(row, conversation, cx) else {
                continue;
            };
            let Some((start, end)) = self.selected_in(row, &text) else {
                continue;
            };
            let piece = &self.entries[row.0].pieces[row.1];
            let is_same_text = before == Some((row.0, piece.content));
            // The header of a table that goes on is there already.
            let start = match (is_same_text && start == (0, 0)).then_some(piece.part.columns) {
                Some(columns) if columns <= end.0 => (columns, 0),
                _ => start,
            };
            copied.push_str(match before {
                None => "",
                Some(_) if is_same_text => piece.part.joint,
                Some(_) => "\n\n",
            });
            before = Some((row.0, piece.content));
            copied.push_str(&text.text_between(start, end));
        }
        // What is on the clipboard is not given for nothing.
        (!copied.is_empty()).then_some(copied)
    }
}

/// What is said of how a tool call goes, and what is drawn beside it.
pub(crate) fn state_of(call: &ToolCall, is_given_up: bool) -> (&'static str, Icon) {
    match call.status {
        // Its prompt failed, and the agent did not say how it ended.
        status if is_given_up && !status.is_finished() => ("Not finished", Icon::Square),
        ToolStatus::Pending => ("Waiting", Icon::Ellipsis),
        ToolStatus::InProgress => ("Running", Icon::Play),
        ToolStatus::Completed => ("Done", Icon::Check),
        ToolStatus::Failed => ("Failed", Icon::CircleX),
        ToolStatus::Cancelled => ("Cancelled", Icon::Square),
    }
}

impl AgentsPanel {
    pub(crate) fn copy_messages(&mut self, cx: &mut Context<Self>) {
        let chat = self.chat.clone();
        chat.update(cx, |chat, cx| {
            let session = chat.chat().and_then(Chat::seen);
            let conversation = session.map(|it| it.conversation());
            if let Some(text) = conversation.and_then(|it| self.messages.copied(it, cx)) {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        });
    }

    pub(crate) fn select_all_messages(&mut self, cx: &mut Context<Self>) {
        let ends = (self.messages.rows.first(), self.messages.rows.last());
        if let (Some(first), Some(last)) = ends {
            // After all that is in a row.
            let end = (usize::MAX, usize::MAX);
            self.messages.selection = Some(((*first, (0, 0)), (*last, end)));
            cx.notify();
        }
    }

    /// The button went up, over a link or not: that is opened if it went down on it when it said
    /// where it leads, and nothing was selected.
    fn release_message(&mut self, link: Option<&Arc<str>>, cx: &mut Context<Self>) {
        let pressed = self.messages.pressed.take();
        self.messages.stop_selecting();
        if let Some(target) = pressed.filter(|it| Some(it) == link)
            && self.messages.selected().is_none()
            && let Some(address) = address(&target)
        {
            cx.open_url(&address);
        }
    }

    /// The row at this place of the list, with what is said over it or after it.
    pub(crate) fn render_message(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = self.render_message_row(index, window, cx);
        let its = self.messages.rows.get(index).copied();
        let is_first = its.is_some_and(|it| it.1 == 0 && Some(it.0) == self.messages.from_terminal);
        let is_noted = index == 0 && self.messages.is_noted;
        let set_back = self.messages.set_back.filter(|it| it.0 == index);
        if !is_noted && !is_first && set_back.is_none() {
            return row;
        }
        let colors = xm_theme::colors(cx);
        let note = is_noted.then(|| self.render_connectors(&colors, cx));
        let over = is_first.then(|| self.render_from_terminal(&colors));
        let [before, after] = [false, true].map(|is_after| {
            let its = set_back.filter(|it| it.1 == is_after);
            its.and_then(|_| self.render_set_back(&colors, cx))
        });
        let row = div().w_full().children(over).children(before).child(row);
        let row = row.children(after);
        div()
            .w_full()
            .children(note.flatten())
            .child(row)
            .into_any_element()
    }

    /// As wide as the list.
    fn render_message_row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = self.messages.rows.get(index).copied();
        let chat = self.chat.clone();
        // It is lent for as long as the row is made: nothing of it is copied.
        let drawn = row.and_then(|row| {
            chat.update(cx, |chat, cx| {
                let chat = chat.chat()?;
                let conversation = chat.seen()?.conversation();
                let is_last = row.0 + 1 == conversation.entries().len();
                Some(match conversation.entries().get(row.0)?.kind() {
                    EntryKind::SessionMessage(message) if row.1 == 0 => {
                        Drawn::Heading(chat.heading(message)?)
                    }
                    EntryKind::Notice(it) => Drawn::Told(Told::of_notice(it)),
                    EntryKind::Compaction(it) if row.1 == 0 => {
                        Drawn::Told(Told::of_compaction(it, chat.is_compaction_left()))
                    }
                    entry @ (EntryKind::Message(_)
                    | EntryKind::SessionMessage(_)
                    | EntryKind::Compaction(_)) => {
                        let voice = voice_of(entry)?;
                        let text = self.messages.text(row, conversation, cx);
                        let is_going = is_last && chat.is_seen_going();
                        match self.messages.picture(row, Said::of(entry)?) {
                            Some(picture) => Drawn::Picture(voice, picture),
                            None => Drawn::Message(voice, text, is_going),
                        }
                    }
                    EntryKind::ToolCall(_) if row.1 > 0 => Drawn::ToolPart,
                    EntryKind::ToolCall(call) => {
                        let title = match call.title.trim() {
                            "" => "A tool",
                            title => title,
                        };
                        let now = chat.seen_tool(row.0);
                        Drawn::Tool {
                            title: words(title, TITLE_LENGTH),
                            state: match now.is_asked {
                                true => ("Waiting for you", Icon::TriangleAlert),
                                false => state_of(call, now.is_given_up),
                            },
                            is_failed: call.status == ToolStatus::Failed,
                            is_asked: now.is_asked,
                            answer: now.answer,
                        }
                    }
                    EntryKind::Plan(items) => {
                        let is_left = chat.is_plan_left(row.0);
                        let is_open = self.messages.open.contains(&row.0);
                        Drawn::Plan(PlanRow::new(items, row.1, is_open, is_left))
                    }
                })
            })
        });
        let (Some(row), Some(drawn)) = (row, drawn) else {
            return div().into_any_element();
        };
        let name = format!("agent-message-{}-{}", row.0, row.1);
        let outer = div().w_full().px_3().text_size(TEXT_SIZE);
        // The first row of an entry is a little apart from the entry before.
        let outer = outer.when(row.1 == 0, |it| it.pt_2());
        match drawn {
            Drawn::Message(_, None, is_going) => {
                outer.child(self.render_thought(row.0, is_going, cx))
            }
            Drawn::Heading(it) => outer.child(self.render_heading(row.0, it, cx)),
            drawn @ (Drawn::Message(voice, Some(_), _) | Drawn::Picture(voice, _)) => {
                let text = match drawn {
                    Drawn::Message(_, Some(text), _) => {
                        self.render_text(row, voice, &text, window, cx)
                    }
                    // Of the user it is where what they wrote is.
                    Drawn::Picture(_, picture) => div()
                        .when(voice == Voice::You, |it| it.pl_6())
                        .child(self.render_picture(row, &picture, cx))
                        .into_any_element(),
                    _ => return outer.into_any_element(),
                };
                let said = (voice == Voice::ToldOfYou && row.1 == 0).then(|| {
                    div()
                        .debug_selector(|| format!("agent-told-{}", row.0))
                        .text_size(SMALL_SIZE)
                        .text_color(xm_theme::colors(cx).text_muted)
                        .child(who_wrote(self.messages.of))
                });
                let text = div().debug_selector(|| name).child(text);
                let can_edit = row.1 == 0 && self.can_edit(row.0, cx);
                let group = format!("agent-message-{}", row.0);
                let edit = can_edit.then(|| self.render_edit(row.0, voice, group.clone(), cx));
                let outer = outer.relative().group(group);
                outer.children(said).child(text).children(edit)
            }
            Drawn::Told(told) => {
                let is_open = self.messages.open.contains(&row.0);
                outer.child(self.render_told(row.0, told, is_open, cx))
            }
            Drawn::Plan(plan) => outer.child(self.render_plan(row, plan, cx)),
            Drawn::ToolPart => outer.children(self.render_tool_part(row, cx)),
            Drawn::Tool {
                title,
                state,
                is_failed,
                is_asked,
                answer,
            } => {
                let colors = xm_theme::colors(cx);
                let color = match (is_failed, state.0) {
                    (true, _) => colors.notification_error,
                    (false, "Done") => colors.test_passed,
                    _ if is_asked => colors.notification_warning,
                    _ => colors.text_muted,
                };
                // The answer has the words of the agent.
                let answer = answer.map(|answer| {
                    let line = div().debug_selector(|| format!("agent-answered-{}", row.0));
                    let line = line.pl(px(21.0)).text_color(colors.text_muted);
                    let answer = div().font_family(self.code_font.clone()).child(answer);
                    line.child("You answered:").child(answer)
                });
                let has_parts = self.messages.entries[row.0].pieces.len() > 1;
                outer.child(
                    tool_box(true, !has_parts, &colors)
                        .debug_selector(|| name)
                        .py_1()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(div().pt(px(3.0)).child(icon(state.1, px(13.0), color)))
                                .child(div().flex_1().min_w_0().child(title))
                                .child(div().flex_none().text_color(color).child(state.0)),
                        )
                        .children(answer),
                )
            }
        }
        .into_any_element()
    }

    /// The line over a thought, which opens and closes it.
    fn render_thought(&self, entry: usize, is_going: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let mark = match self.messages.open.contains(&entry) {
            true => Icon::ChevronDown,
            false => Icon::ChevronRight,
        };
        let line = div()
            .flex()
            .items_center()
            .gap_1()
            .text_size(SMALL_SIZE)
            .text_color(colors.text_muted)
            .hover(|it| it.text_color(colors.text))
            .child(icon(mark, px(12.0), colors.text_muted))
            .child(if is_going {
                "Thinking\u{2026}"
            } else {
                "Thought"
            });
        self.fold(format!("agent-thought-{entry}"), line, entry, cx)
            .into_any_element()
    }

    /// A text that can be selected, and whose links can be followed.
    fn render_text(
        &mut self,
        row: Row,
        voice: Voice,
        text: &Markdown,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut colors = xm_theme::colors(cx);
        let border: Hsla = colors.border;
        let mut size = TEXT_SIZE;
        if voice == Voice::Thought {
            (colors.text, size) = (colors.text_muted, SMALL_SIZE);
        }
        let look = Look {
            font: &window.text_style().font(),
            code_font: self.code_font.clone(),
            size,
            colors: &colors,
        };
        let (drawn, shown) = text.draw(self.messages.selected_in(row, text), &look);
        let pressed = Rc::new(shown);
        let mark = self.links(row, text, &pressed, cx);
        let (moved, released) = (pressed.clone(), pressed.clone());
        let hovered = self.messages.hovered.as_ref();
        let hovered = hovered.filter(|it| it.0 == row).map(|it| it.1.clone());
        let its = div()
            .id(("agent-text", row.0 << 24 | row.1))
            .flex()
            .flex_col()
            .relative()
            .min_w_0()
            .cursor(match hovered {
                Some(_) => CursorStyle::PointingHand,
                None => CursorStyle::IBeam,
            })
            .when_some(hovered, |it, target| {
                // What a click opens.
                let address = address(&target).map(Arc::from);
                it.tooltip(link_tooltip(address.unwrap_or(target)))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let Some(place) = pressed.place_at(event.position) else {
                        return;
                    };
                    let messages = &mut this.messages;
                    let start = match messages.selection.filter(|_| event.modifiers.shift) {
                        Some((start, _)) => start,
                        None => (row, place),
                    };
                    messages.selection = Some((start, (row, place)));
                    messages.selecting = true;
                    messages.things.leave();
                    // The list may have moved under a pointer that did not: one that did not
                    // say where it leads does so now, and is not opened.
                    let link = pressed.link_at(event.position).map(|link| (row, link));
                    let is_told = messages.hovered == link;
                    messages.hovered.clone_from(&link);
                    messages.pressed = link.filter(|_| is_told).map(|(_, link)| link);
                    messages.focus.focus(window);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let messages = &mut this.messages;
                let link = moved.link_at(event.position).map(|link| (row, link));
                if messages.hovered != link {
                    messages.hovered = link;
                    cx.notify();
                }
                if event.pressed_button != Some(MouseButton::Left) {
                    messages.stop_selecting();
                }
                if messages.selecting
                    && let Some(place) = moved.place_at(event.position)
                    && let Some((_, reached)) = &mut messages.selection
                    && *reached != (row, place)
                {
                    *reached = (row, place);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseUpEvent, _, cx| {
                    let link = released.link_at(event.position);
                    this.release_message(link.as_ref(), cx);
                }),
            )
            .children(drawn)
            .children(mark);
        match voice {
            Voice::Agent => its,
            Voice::You => {
                let background = xm_theme::colors(cx).list_selection_background;
                its.ml_6()
                    .px_2()
                    .pt(px(6.0))
                    .bg(background)
                    .rounded(xm_theme::CONTROL_RADIUS)
            }
            Voice::Thought | Voice::ToldOfYou | Voice::Session => its
                .ml(px(5.0))
                .pl_3()
                .pt_1()
                .border_l_1()
                .border_color(border),
        }
        .into_any_element()
    }
}

/// What a row is, taken out of the conversation.
enum Drawn {
    /// Without a text it is the line over a thought. With whether the agent is at it now.
    Message(Voice, Option<Markdown>, bool),
    Picture(Voice, Picture),
    /// The line over what a session said to another.
    Heading(Heading),
    /// Some of what came out of a tool.
    ToolPart,
    Plan(PlanRow),
    /// A notice, or the line over a compaction.
    Told(Told),
    Tool {
        title: String,
        state: (&'static str, Icon),
        is_failed: bool,
        is_asked: bool,
        /// What the user answered when the agent asked.
        answer: Option<SharedString>,
    },
}
