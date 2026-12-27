//! A tool an agent uses: what it is doing with it, how far it is, and what came out.

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use crate::content::{Content, HELD, take, take_list, take_text};
use crate::printed::{Printed, PrintedUpdate};

/// How many things a tool may be given to be told apart; with more, they are one text of JSON.
const MAX_INPUTS: usize = 100;
/// How much JSON is written of one of them, in bytes: with its spaces it can take a hundred times
/// what the agent sent.
const MAX_JSON: usize = 256 * 1024;

/// Something an agent does with a tool, as it last said it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCall {
    /// What the agent knows it by, in its session.
    pub id: String,
    /// What it is doing, in the words of the agent. Empty if it did not say.
    pub title: String,
    /// The name of the tool, if the agent gave it.
    pub name: Option<String>,
    pub kind: ToolKind,
    pub status: ToolStatus,
    /// What the tool is given (`rawInput`): the command to run, say.
    pub input: Vec<ToolInput>,
    /// Shared: a view keeps what it made something of, and sees at once whether it is the same.
    pub content: Arc<[ToolContent]>,
    /// The files it reads or changes.
    pub locations: Vec<ToolLocation>,
    /// What its commands print, each in its terminal.
    pub printed: Vec<Printed>,
}

/// One of the things a tool is given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolInput {
    /// What the tool calls it. Empty if it is all that the tool is given.
    pub name: String,
    /// A text as it is, or the JSON of anything else.
    pub text: String,
    /// Whether that is all of it: JSON is cut when it is very long.
    pub is_whole: bool,
}

/// What a tool does, to choose an icon by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Edit,
    Delete,
    Move,
    Search,
    Execute,
    Think,
    Fetch,
    SwitchMode,
    /// Anything else, those that this client does not know too.
    #[default]
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToolStatus {
    /// Its input is still being written, or it waits for the user.
    #[default]
    Pending,
    InProgress,
    Completed,
    Failed,
    /// It was not finished when the user cancelled the work, or when the session ended. The
    /// protocol has no such status: it is set here, and what the agent says later goes over it.
    Cancelled,
}

impl ToolStatus {
    pub fn is_finished(self) -> bool {
        !matches!(self, Self::Pending | Self::InProgress)
    }
}

/// Something that came out of a tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolContent {
    /// What a message can have too, or something that is not known.
    Content(Content),
    /// A file it changes, or wants to.
    Diff {
        path: PathBuf,
        /// `None` for a new file.
        old: Option<String>,
        new: String,
    },
    /// The agent's name for a session that it does something with, as waiting for a child. It is
    /// only to be shown: `Sessions::linked` says which one it is, if it is there.
    Session(String),
    /// Where what a command prints is shown: the agent's name for a terminal, one of
    /// [`ToolCall::printed`] if something was said of it.
    Terminal(String),
}

/// A place in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolLocation {
    pub path: PathBuf,
    /// Counted from one.
    pub line: Option<u32>,
}

/// What an agent said of a tool call: only what it named changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolCallUpdate {
    pub id: String,
    pub title: Option<String>,
    pub name: Option<String>,
    pub kind: Option<ToolKind>,
    pub status: Option<ToolStatus>,
    pub input: Option<Vec<ToolInput>>,
    pub content: Option<Arc<[ToolContent]>>,
    pub locations: Option<Vec<ToolLocation>>,
    /// What its commands printed since.
    pub printed: Vec<PrintedUpdate>,
}

impl ToolCall {
    /// One of which nothing was said yet.
    pub(crate) fn new(id: String) -> Self {
        Self {
            id,
            title: String::new(),
            name: None,
            kind: ToolKind::default(),
            status: ToolStatus::default(),
            input: Vec::new(),
            content: Arc::default(),
            locations: Vec::new(),
            printed: Vec::new(),
        }
    }

    pub(crate) fn update(&mut self, mut update: ToolCallUpdate) {
        fn set<T>(field: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *field = value;
            }
        }
        if let Some(content) = &mut update.content {
            keep_pictures(content, &self.content);
        }
        set(&mut self.title, update.title);
        set(&mut self.name, update.name.map(Some));
        set(&mut self.input, update.input);
        set(&mut self.kind, update.kind);
        set(&mut self.status, update.status);
        set(&mut self.content, update.content);
        set(&mut self.locations, update.locations);
        let printed = update.printed.into_iter();
        printed.for_each(|it| it.apply(&mut self.printed));
    }

    /// How much of what it takes goes when `update` is applied.
    pub(crate) fn size_replaced(&self, update: &ToolCallUpdate) -> usize {
        let title = update.title.as_ref().map_or("", |_| &self.title);
        let name = update.name.as_ref().and(self.name.as_deref());
        let input = update.input.as_ref().map_or(&[][..], |_| &self.input);
        let content = update.content.as_ref().map_or(&[][..], |_| &self.content);
        let locations = update
            .locations
            .as_ref()
            .map_or(&[][..], |_| &self.locations);
        let printed = update.printed.iter().map(|it| it.replaces(&self.printed));
        size([title, name.unwrap_or("")], input, content, locations) + printed.sum::<usize>()
    }

    /// What a copy of it takes.
    pub(crate) fn whole_size(&self) -> usize {
        HELD + self.id.len() + self.size()
    }

    /// What it takes, without its id and itself.
    pub(crate) fn size(&self) -> usize {
        let words = [&*self.title, self.name.as_deref().unwrap_or_default()];
        let printed = self.printed.iter().map(Printed::size);
        size(words, &self.input, &self.content, &self.locations) + printed.sum::<usize>()
    }
}

impl ToolCallUpdate {
    /// Has what was said `later` too, but for what `call` says already, how far it is and what its
    /// commands print.
    /// Returns whether that makes it another.
    pub(crate) fn add(&mut self, later: Self, call: &ToolCall) -> bool {
        fn set<T: PartialEq>(field: &mut Option<T>, later: Option<T>, call: Option<&T>) -> bool {
            let before = field.take();
            let is_said = later.is_some();
            let later = later.filter(|it| Some(it) != call);
            let is_other = is_said && later != before;
            *field = if is_said { later } else { before };
            is_other
        }
        // All of them, whatever the first says.
        [
            set(&mut self.title, later.title, Some(&call.title)),
            set(&mut self.name, later.name, call.name.as_ref()),
            set(&mut self.kind, later.kind, Some(&call.kind)),
            set(&mut self.input, later.input, Some(&call.input)),
            set(&mut self.content, later.content, Some(&call.content)),
            set(&mut self.locations, later.locations, Some(&call.locations)),
        ]
        .contains(&true)
    }

    /// Reads a `tool_call`, a `tool_call_update` or the tool call of a permission request, which
    /// have the same fields. `None` without an id: it is about nothing.
    pub(crate) fn read(mut said: Value) -> Option<Self> {
        let content = take_list(&mut said, "content");
        let locations = take_list(&mut said, "locations");
        let meta = said.get_mut("_meta");
        let printed = meta.map(PrintedUpdate::read_all).unwrap_or_default();
        Some(Self {
            id: take_text(&mut said, "toolCallId")?,
            title: take_text(&mut said, "title"),
            name: take_text(&mut said, "name"),
            // None and null are the same: it is what it was.
            input: take(&mut said, "rawInput")
                .filter(|it| !it.is_null())
                .map(ToolInput::read_all),
            kind: said["kind"].as_str().map(ToolKind::read),
            status: said["status"].as_str().and_then(ToolStatus::read),
            content: content.map(|it| it.into_iter().filter_map(ToolContent::read).collect()),
            locations: locations.map(|it| it.into_iter().filter_map(ToolLocation::read).collect()),
            printed,
        })
    }

    /// What it would add, at most.
    pub(crate) fn size(&self) -> usize {
        let words = [&self.title, &self.name].map(|it| it.as_deref().unwrap_or_default());
        size(
            words,
            self.input.as_deref().unwrap_or_default(),
            self.content.as_deref().unwrap_or_default(),
            self.locations.as_deref().unwrap_or_default(),
        ) + self.printed.iter().map(PrintedUpdate::size).sum::<usize>()
    }
}

/// Has a picture that is said again in the place it had `before` be the one there was: an agent
/// says all that came out of a tool again when there is more, and one that was decoded is not to be
/// decoded again for that. Only there: to look for each in all of them takes minutes if a hostile
/// agent sends tens of thousands.
fn keep_pictures(content: &mut Arc<[ToolContent]>, before: &[ToolContent]) {
    for (it, before) in Arc::make_mut(content).iter_mut().zip(before) {
        if matches!(it, ToolContent::Content(Content::Picture(_))) && it == before {
            *it = before.clone();
        }
    }
}

fn size(
    words: [&str; 2],
    input: &[ToolInput],
    content: &[ToolContent],
    locations: &[ToolLocation],
) -> usize {
    let words = words.map(str::len).iter().sum::<usize>();
    let input = input.iter().map(|it| HELD + it.name.len() + it.text.len());
    let content: usize = content.iter().map(ToolContent::size).sum();
    let paths = locations.iter().map(|it| HELD + it.path.as_os_str().len());
    words + input.sum::<usize>() + content + paths.sum::<usize>()
}

impl ToolInput {
    fn read_all(said: Value) -> Vec<Self> {
        match said {
            Value::Object(fields) if fields.len() <= MAX_INPUTS => {
                let all = fields.into_iter();
                all.map(|(name, it)| Self::read(name, it)).collect()
            }
            it => vec![Self::read(String::new(), it)],
        }
    }

    fn read(name: String, said: Value) -> Self {
        if let Value::String(text) = said {
            return Self {
                name,
                text,
                is_whole: true,
            };
        }
        let mut written = Written(Vec::new());
        let is_whole = serde_json::to_writer_pretty(&mut written, &said).is_ok();
        Self {
            name,
            text: String::from_utf8_lossy(&written.0).into_owned(),
            is_whole,
        }
    }
}

/// The start of some JSON: writing more than there is room for is an error, which ends it.
struct Written(Vec<u8>);

impl Write for Written {
    fn write(&mut self, more: &[u8]) -> io::Result<usize> {
        if self.0.len() + more.len() > MAX_JSON {
            return Err(io::ErrorKind::StorageFull.into());
        }
        self.0.extend_from_slice(more);
        Ok(more.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ToolKind {
    fn read(name: &str) -> Self {
        match name {
            "read" => Self::Read,
            "edit" => Self::Edit,
            "delete" => Self::Delete,
            "move" => Self::Move,
            "search" => Self::Search,
            "execute" => Self::Execute,
            "think" => Self::Think,
            "fetch" => Self::Fetch,
            "switch_mode" => Self::SwitchMode,
            _ => Self::Other,
        }
    }
}

impl ToolStatus {
    /// `None` for one that is not known: what was there stays.
    fn read(name: &str) -> Option<Self> {
        Some(match name {
            "pending" => Self::Pending,
            "in_progress" => Self::InProgress,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            _ => return None,
        })
    }
}

impl ToolContent {
    fn read(mut said: Value) -> Option<Self> {
        let kind = take_text(&mut said, "type")?;
        let read = match kind.as_str() {
            "content" => {
                let block = take(&mut said, "content");
                block.and_then(|mut it| Content::read(&mut it).map(Self::Content))
            }
            "diff" => {
                let (path, new) = (
                    take_text(&mut said, "path"),
                    take_text(&mut said, "newText"),
                );
                path.zip(new).map(|(path, new)| Self::Diff {
                    path: path.into(),
                    old: take_text(&mut said, "oldText"),
                    new,
                })
            }
            "session" => take_text(&mut said, "sessionId").map(Self::Session),
            "terminal" => take_text(&mut said, "terminalId").map(Self::Terminal),
            _ => None,
        };
        Some(read.unwrap_or(Self::Content(Content::Unsupported(kind))))
    }

    fn size(&self) -> usize {
        match self {
            Self::Content(content) => content.size(),
            Self::Session(id) | Self::Terminal(id) => HELD + id.len(),
            Self::Diff { path, old, new } => {
                let old = old.as_ref().map_or(0, String::len);
                HELD + path.as_os_str().len() + old + new.len()
            }
        }
    }
}

impl ToolLocation {
    fn read(mut said: Value) -> Option<Self> {
        let line = said["line"].as_u64().and_then(|it| it.try_into().ok());
        let path = take_text(&mut said, "path")?.into();
        Some(Self { path, line })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn input(said: Value) -> Vec<(String, String, bool)> {
        let call = json!({"toolCallId": "1", "rawInput": said});
        let read = ToolCallUpdate::read(call).unwrap().input.unwrap();
        read.into_iter()
            .map(|it| (it.name, it.text, it.is_whole))
            .collect()
    }

    #[test]
    fn what_a_tool_is_given_is_read_whatever_it_is() {
        let is = |name: &str, text: &str| (name.to_owned(), text.to_owned(), true);
        // In the order of the agent or by name, as serde_json was built: here they are the same.
        let given = json!({"command": "a\n\u{202e}b", "env": {"A": ["1"]}, "timeout": 5});
        let expected = [
            is("command", "a\n\u{202e}b"),
            is("env", "{\n  \"A\": [\n    \"1\"\n  ]\n}"),
            is("timeout", "5"),
        ];
        assert_eq!(input(given), expected);
        assert_eq!(input(json!("ls")), [is("", "ls")]);
        assert_eq!(input(json!(false)), [is("", "false")]);
        assert_eq!(input(json!({})), []);
        // Nothing was said of it.
        let said = json!({"toolCallId": "1", "rawInput": null, "name": null});
        let read = ToolCallUpdate::read(said).unwrap();
        assert!(read.input.is_none() && read.name.is_none());

        // A great many things are one, and what would take much more than was sent is cut.
        let many = (0..200).map(|it| (it.to_string(), it.into()));
        let many = input(Value::Object(many.collect()));
        assert_eq!((many.len(), &*many[0].0, many[0].2), (1, "", true));
        let deep = (0..100).fold(json!(vec![1; 10_000]), |it, _| json!([it]));
        let deep = &input(json!({"deep": deep}))[0];
        assert!(!deep.2 && deep.1.len() <= MAX_JSON);
    }

    #[test]
    fn a_picture_that_is_said_again_is_the_one_there_was() {
        let update = |data: &[&str]| {
            let one =
                |it: &&str| json!({"type": "content", "content": {"type": "image", "data": it}});
            let content: Vec<_> = data.iter().map(one).collect();
            ToolCallUpdate::read(json!({"toolCallId": "1", "content": content})).unwrap()
        };
        let mut call = ToolCall::new("1".into());
        let places = |call: &ToolCall| -> Vec<_> {
            let all = call.content.iter().map(|it| match it {
                ToolContent::Content(Content::Picture(it)) => Arc::as_ptr(&it.data),
                _ => panic!("no picture"),
            });
            all.collect()
        };
        call.update(update(&["a", "a", "b"]));
        let before = places(&call);
        // Two that are the same have a place each in what is drawn.
        assert_ne!(before[0], before[1]);
        call.update(update(&["a", "a", "c", "b"]));
        let after = places(&call);
        assert_eq!(after[..2], before[..2]);
        assert!(!before.contains(&after[2]));
    }
}
