//! The project: the folder the user is working in.
//!
//! This crate is a pure model. It reads the file system and knows nothing about windows.
//!
//! - `worktree`: the folder as a tree of files and directories, read one directory at a time.

mod worktree;

pub use worktree::{Entry, EntryId, EntryKind, Listing, Worktree};
