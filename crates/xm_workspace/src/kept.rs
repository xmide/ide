//! What workspace edits deleted or wrote over, held while that can be undone.
//!
//! It is moved to a folder of the machine of the files, outside the project
//! ([`Files::holding_folder`]), each thing in a folder of its own so that it keeps its
//! name. Only the user can look in that folder, as what is held may come from one that is
//! closed to others and keeps the permissions it had. Undo moves it back. When the operation
//! is forgotten, or its window closes, what is still held is given up: to the Trash where the
//! files have one, where the user would look, and for good where they have none.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use xm_project::{Delete, Files, holding_name, is_holding_name};

use crate::delete::trash;

/// Whether this is a place where something is held, on whichever machine: a folder on
/// the way to it has the name of a holding folder.
pub(crate) fn is_kept(path: &Path) -> bool {
    let mut names = path.iter().filter_map(|name| name.to_str());
    names.any(is_holding_name)
}

/// The folder that is only for what is held at `place`. `None` if nothing is held there.
pub(crate) fn folder_of(place: &Path) -> Option<&Path> {
    let folder = place.parent()?;
    let name = folder.file_name()?.to_str()?;
    is_holding_name(name).then_some(folder)
}

/// A new place to hold what is at `path`, on the machine of `files`.
pub(crate) fn place_for(files: &dyn Files, path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or("file".as_ref());
    files.holding_folder().join(holding_name()).join(name)
}

/// What is being given up on other machines, each on a thread of its own.
static GIVING_UP: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());

/// Stops holding what is at `place`, if anything is. Whether it did, as far as is known
/// at once: on this machine it goes to the Trash now, and stays where it is if it cannot;
/// on another it is asked for away from this thread, and [`finish_giving_up`] waits.
#[allow(
    clippy::disallowed_methods,
    reason = "only for files of this machine, whose Trash it is; those of another are deleted through its files"
)]
pub(crate) fn give_up(files: &Arc<dyn Files>, place: &Path) -> bool {
    let Some(folder) = folder_of(place) else {
        return false;
    };
    if files.is_local() {
        let gone = place.symlink_metadata().is_ok() && trash(place).is_ok();
        // Only if it is empty.
        let _ = std::fs::remove_dir(folder);
        return gone;
    }
    // With it inside.
    let folder = folder.to_path_buf();
    let how = match files.has_trash() {
        true => Delete::ToTrash,
        false => Delete::ForGood,
    };
    let files = files.clone();
    let asked = std::thread::spawn(move || {
        let _ = futures::executor::block_on(files.delete(&folder, how));
    });
    let mut giving_up = GIVING_UP.lock().unwrap_or_else(PoisonError::into_inner);
    giving_up.retain(|asked| !asked.is_finished());
    giving_up.push(asked);
    true
}

/// Waits until what was given up on other machines is gone, or for `time`: before the IDE quits
/// and ends its connections, for nothing to be left held there.
pub fn finish_giving_up(time: Duration) {
    let until = Instant::now() + time;
    let asked = std::mem::take(&mut *GIVING_UP.lock().unwrap_or_else(PoisonError::into_inner));
    while Instant::now() < until && !asked.iter().all(JoinHandle::is_finished) {
        std::thread::sleep(Duration::from_millis(5));
    }
}
