//! The roles of coding agents: files that describe a subagent, each agent with its own keys
//! (decision-128).
//!
//! A role is the file its agent reads, and xmide keeps nothing beside it. So [`RoleFile`] is
//! the text as it was written, with what was understood of it beside: a key xmide does not
//! know is a field as the others are, and what is no field, as a comment, is in the text. Who
//! changes a value puts another in its place in the text, and all the rest stays.
//!
//! Only the two formats are known here. Which agent has which, where its files are and what
//! its keys mean is said by the plugin of the agent.

mod copy;
mod edit;
mod header;
mod list;
mod plan;
mod template;
mod toml;
mod write;

pub use copy::{LostList, RoleCopy};
pub(crate) use list::place_of_user;
pub use list::{FolderState, Role, RoleDoubt, RoleFolder, RoleId, RoleList, RoleRules, RoleUse};
pub use plan::{EmptyTools, RoleKeys, RolePlan, RoleStart};
pub use template::RoleTemplate;
pub use write::{RoleRemoval, RoleWriteError};

use std::fs::File;
use std::io::Read;
use std::ops::Range;
use std::path::Path;
use std::{fmt, io};

use crate::platform::open_in;

/// How long the file of a role may be, in bytes. The longest instructions an agent takes are
/// far below.
const LONGEST: u64 = 1024 * 1024;

/// How long a header may be, in bytes. It has some lines, and all of it is held as values.
const LONGEST_HEADER: usize = 64 * 1024;

/// How deep the lists and tables of a file may be in each other.
const DEEPEST: usize = 32;

/// How the file of a role is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleFormat {
    /// Markdown with the fields in a header of YAML, between two lines `---`. What is after
    /// it are the instructions.
    Markdown,
    /// TOML. The instructions are one of its fields.
    Toml,
}

/// The file of a role.
#[derive(Clone, Debug, PartialEq)]
pub struct RoleFile {
    text: String,
    fields: Vec<RoleField>,
    /// Where the instructions are in the text, for Markdown.
    body: Option<Range<usize>>,
}

/// A key of a role and what it has.
#[derive(Clone, Debug, PartialEq)]
pub struct RoleField {
    pub key: String,
    pub value: RoleValue,
    /// Where the value is in the text, in bytes: empty, after the key, if nothing is written.
    /// `None` for a table, which can be in several places, and for the few others that have no
    /// place of which one can be sure.
    pub at: Option<Range<usize>>,
    /// Where the key starts.
    start: usize,
    /// Where each thing is that a list has.
    items: Vec<Range<usize>>,
}

/// What a key has.
#[derive(Clone, Debug, PartialEq)]
pub enum RoleValue {
    /// Nothing, or `null`: only YAML has it.
    Empty,
    Text(String),
    Flag(bool),
    /// A number or a date, as it is written.
    Other(String),
    List(Vec<RoleValue>),
    /// In the order of the file.
    Table(Vec<(String, RoleValue)>),
}

/// Why the file of a role cannot be read, for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleError {
    pub message: String,
    /// The line of the file, from 1, if it is about one.
    pub line: Option<usize>,
}

impl RoleFile {
    /// Reads the file of a role. It waits for the disk: never on the UI thread.
    ///
    /// # Errors
    /// Why it is not read, for the user.
    pub fn read(path: &Path, format: RoleFormat) -> Result<Self, RoleError> {
        let real = path.canonicalize().map_err(cannot)?;
        match (real.parent(), real.file_name()) {
            (Some(folder), Some(name)) => Self::read_in(folder, name.as_ref(), format),
            _ => Err(RoleError::new("is not a file")),
        }
    }

    /// The same of the file that is at `inside` in `folder`, if no link is on the way from one to
    /// the other.
    fn read_in(folder: &Path, inside: &Path, format: RoleFormat) -> Result<Self, RoleError> {
        // Before it is opened, which is not nothing for a device, and again what was opened.
        let about = folder.join(inside).symlink_metadata().map_err(cannot)?;
        if !about.is_file() {
            return Err(RoleError::new("is not a file"));
        }
        Self::read_from(open_in(folder, inside).map_err(cannot)?, format)
    }

    fn read_from(file: File, format: RoleFormat) -> Result<Self, RoleError> {
        if !file.metadata().map_err(cannot)?.is_file() {
            return Err(RoleError::new("is not a file"));
        }
        let mut bytes = Vec::new();
        // One more than it may have, to know that there is more.
        file.take(LONGEST + 1)
            .read_to_end(&mut bytes)
            .map_err(cannot)?;
        // Before it is looked at as text: it may have been cut in a character.
        check_length(bytes.len())?;
        let text = String::from_utf8(bytes).map_err(|error| {
            let good = error.utf8_error().valid_up_to();
            let line = line_of(error.as_bytes(), good);
            RoleError::at("is not text in UTF-8", line)
        })?;
        Self::parse(text, format)
    }

    /// Reads a role from its text.
    ///
    /// # Errors
    /// Why it is not one, for the user.
    pub fn parse(text: String, format: RoleFormat) -> Result<Self, RoleError> {
        check_length(text.len())?;
        let (fields, body) = match format {
            RoleFormat::Toml => (toml::fields(&text)?, None),
            RoleFormat::Markdown => match header::find(&text)? {
                Some(found) => (
                    header::fields(&text, found.clone())?,
                    Some(header::after(&text, found.end)..text.len()),
                ),
                None => (Vec::new(), Some(0..text.len())),
            },
        };
        Ok(Self { text, fields, body })
    }

    /// The whole file, as it is.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What it has, in the order of the file. None if a file of Markdown has no header: some
    /// agents take it for a role, and others for a page kept beside them.
    pub fn fields(&self) -> &[RoleField] {
        &self.fields
    }

    /// What it has for `key`.
    pub fn value(&self, key: &str) -> Option<&RoleValue> {
        let field = self.fields.iter().find(|field| field.key == key)?;
        Some(&field.value)
    }

    /// What is after the header, as it is written. `None` for a format without one, which has
    /// the instructions in a field.
    pub fn body(&self) -> Option<&str> {
        self.body.clone().map(|at| &self.text[at])
    }
}

impl RoleError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            line: None,
        }
    }

    fn at(message: impl Into<String>, line: usize) -> Self {
        Self {
            message: message.into(),
            line: Some(line),
        }
    }
}

impl fmt::Display for RoleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for RoleError {}

/// A key as it is said in an error: anybody can have written it, of any length.
fn short(text: &str) -> String {
    match text.char_indices().nth(40) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn cannot(error: io::Error) -> RoleError {
    RoleError::new(format!("cannot be read: {error}"))
}

fn too_long() -> RoleError {
    RoleError::new("is longer than 1 MB")
}

fn check_length(bytes: usize) -> Result<(), RoleError> {
    match bytes as u64 > LONGEST {
        true => Err(too_long()),
        false => Ok(()),
    }
}

/// The line, from 1, that the byte `at` is in.
fn line_of(text: &[u8], at: usize) -> usize {
    1 + text[..at.min(text.len())]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
}

fn too_deep(line: Option<usize>) -> RoleError {
    let message = format!("has lists or tables more than {DEEPEST} deep");
    RoleError { message, line }
}
