//! A tool an agent uses: what it is doing with it, how far it is, and what came out.

use std::path::PathBuf;

use serde_json::Value;

use crate::content::{Content, HELD, take, take_list, take_text};

/// Something an agent does with a tool, as it last said it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCall {
    /// What the agent knows it by, in its session.
    pub id: String,
    /// What it is doing, in the words of the agent. Empty if it did not say.
    pub title: String,
    pub kind: ToolKind,
    pub status: ToolStatus,
    pub content: Vec<ToolContent>,
    /// The files it reads or changes.
    pub locations: Vec<ToolLocation>,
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
}

/// A place in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolLocation {
    pub path: PathBuf,
    /// Counted from one.
    pub line: Option<u32>,
}

/// What an agent said of a tool call: only what it named changes.
pub(crate) struct ToolCallUpdate {
    pub id: String,
    pub title: Option<String>,
    pub kind: Option<ToolKind>,
    pub status: Option<ToolStatus>,
    pub content: Option<Vec<ToolContent>>,
    pub locations: Option<Vec<ToolLocation>>,
}

impl ToolCall {
    /// One of which nothing was said yet.
    pub(crate) fn new(id: String) -> Self {
        Self {
            id,
            title: String::new(),
            kind: ToolKind::default(),
            status: ToolStatus::default(),
            content: Vec::new(),
            locations: Vec::new(),
        }
    }

    pub(crate) fn update(&mut self, update: ToolCallUpdate) {
        fn set<T>(field: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *field = value;
            }
        }
        set(&mut self.title, update.title);
        set(&mut self.kind, update.kind);
        set(&mut self.status, update.status);
        set(&mut self.content, update.content);
        set(&mut self.locations, update.locations);
    }

    /// How much of what it takes goes when `update` is applied.
    pub(crate) fn size_replaced(&self, update: &ToolCallUpdate) -> usize {
        let title = update.title.as_ref().map_or("", |_| &self.title);
        let content = update.content.as_ref().map_or(&[][..], |_| &self.content);
        let locations = update
            .locations
            .as_ref()
            .map_or(&[][..], |_| &self.locations);
        size(title, content, locations)
    }

    /// What it takes, without its id and itself.
    pub(crate) fn size(&self) -> usize {
        size(&self.title, &self.content, &self.locations)
    }
}

impl ToolCallUpdate {
    /// Reads a `tool_call`, a `tool_call_update` or the tool call of a permission request, which
    /// have the same fields. `None` without an id: it is about nothing.
    pub fn read(mut said: Value) -> Option<Self> {
        let content = take_list(&mut said, "content");
        let locations = take_list(&mut said, "locations");
        Some(Self {
            id: take_text(&mut said, "toolCallId")?,
            title: take_text(&mut said, "title"),
            kind: said["kind"].as_str().map(ToolKind::read),
            status: said["status"].as_str().and_then(ToolStatus::read),
            content: content.map(|it| it.into_iter().filter_map(ToolContent::read).collect()),
            locations: locations.map(|it| it.into_iter().filter_map(ToolLocation::read).collect()),
        })
    }

    /// What it would add, at most.
    pub fn size(&self) -> usize {
        let title = self.title.as_deref().unwrap_or_default();
        let content = self.content.as_deref().unwrap_or_default();
        size(
            title,
            content,
            self.locations.as_deref().unwrap_or_default(),
        )
    }
}

fn size(title: &str, content: &[ToolContent], locations: &[ToolLocation]) -> usize {
    let content: usize = content.iter().map(ToolContent::size).sum();
    let paths = locations.iter().map(|it| HELD + it.path.as_os_str().len());
    title.len() + content + paths.sum::<usize>()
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
            _ => None,
        };
        Some(read.unwrap_or(Self::Content(Content::Unsupported(kind))))
    }

    fn size(&self) -> usize {
        match self {
            Self::Content(content) => content.size(),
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
