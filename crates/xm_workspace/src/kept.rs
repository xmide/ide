//! What workspace edits deleted or wrote over, held while that can be undone.
//!
//! It is moved to a folder of the IDE, outside the project, each thing in a folder of its own
//! so that it keeps its name. Undo moves it back. When the operation is forgotten, or its
//! window closes, what is still held goes to the system's Trash, where the user would look.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

use crate::delete::trash;

fn folder() -> PathBuf {
    env::temp_dir().join(format!("xmide-kept-{}", process::id()))
}

/// Whether this is a place where something is held.
pub(crate) fn is_kept(path: &Path) -> bool {
    path.starts_with(folder())
}

/// A new place to hold what is at `path`.
pub(crate) fn place_for(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
    let name = path.file_name().unwrap_or("file".as_ref());
    folder().join(number).join(name)
}

/// Stops holding what is at `place`, if anything is: it goes to the Trash. Whether it did. If
/// it cannot, it stays where it is.
pub(crate) fn give_up(place: &Path) -> bool {
    let gone = place.symlink_metadata().is_ok() && trash(place).is_ok();
    // Only those that are empty.
    for folder in place.ancestors().skip(1).take(2) {
        let _ = fs::remove_dir(folder);
    }
    gone
}
