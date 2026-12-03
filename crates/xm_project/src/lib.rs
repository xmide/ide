//! The project: the folder the user is working in.
//!
//! This crate is a pure model. It reads the file system and knows nothing about windows.
//!
//! - `file`: reading a file as text, with its size and encoding checked, and writing it.
//! - `worktree`: the folder as a tree of files and directories, read one directory at a time.

mod file;
mod worktree;

pub use file::{LineEnding, MAX_FILE_SIZE, OpenError, TextFile, read_text_file, write_text_file};
pub use worktree::{Entry, EntryId, EntryKind, Listing, Worktree};
