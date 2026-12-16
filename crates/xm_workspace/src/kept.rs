//! What workspace edits deleted or wrote over, held while that can be undone.
//!
//! It is moved to a folder of the IDE, outside the project, each thing in a folder of its own
//! so that it keeps its name. Undo moves it back. When the operation is forgotten, or its
//! window closes, what is still held goes to the system's Trash, where the user would look.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, io, process};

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

/// Takes what is at `from` to `to`, where there is nothing: also to another disk, which a
/// rename cannot do.
pub(crate) fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            if let Err(error) = copy(from, to) {
                let _ = remove(to);
                return Err(error);
            }
            remove(from)
        }
        done => done,
    }
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let kind = from.symlink_metadata()?.file_type();
    if kind.is_symlink() {
        return Err(io::Error::other("a link cannot be taken to another disk"));
    }
    if !kind.is_dir() {
        return fs::copy(from, to).map(drop);
    }
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    fs::set_permissions(to, from.metadata()?.permissions())
}

fn remove(path: &Path) -> io::Result<()> {
    match path.symlink_metadata()?.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_copied_whole_as_for_another_disk() {
        let root = env::temp_dir().join(format!("xmide-kept-copy-{}", process::id()));
        let (from, to) = (root.join("from"), root.join("to"));
        fs::create_dir_all(from.join("inside")).unwrap();
        fs::write(from.join("inside/file"), [0, 159, 146]).unwrap();
        copy(&from, &to).unwrap();
        assert_eq!(fs::read(to.join("inside/file")).unwrap(), [0, 159, 146]);
        remove(&root).unwrap();
        assert!(!root.exists());
    }
}
