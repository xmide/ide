//! The parts of the project crate that depend on the operating system.

use std::io;
use std::path::Path;

/// Moves the file or directory at `path` to the system's Trash, from where the user can put
/// it back.
#[cfg(target_os = "macos")]
pub fn move_to_trash(path: &Path) -> io::Result<()> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let Some(path) = path.to_str() else {
        let message = "The path is not valid UTF-8.";
        return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|error| io::Error::other(error.localizedDescription().to_string()))
}

/// Moves the file or directory at `path` to the system's Trash. Not done yet on this system.
#[cfg(not(target_os = "macos"))]
pub fn move_to_trash(_path: &Path) -> io::Result<()> {
    let message = "Moving to the Trash is not supported on this system yet.";
    Err(io::Error::new(io::ErrorKind::Unsupported, message))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Puts a file in the user's real Trash, so it is not run with the others:
    /// `cargo test -p xm_project -- --ignored`.
    #[test]
    #[ignore]
    fn a_file_moved_to_the_trash_is_gone_from_its_folder() {
        let folder = std::env::temp_dir().join(format!("xmide-trash-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("xmide-trash-test.txt");
        std::fs::write(&file, "bye").unwrap();
        move_to_trash(&file).unwrap();
        assert!(!file.exists());
        assert!(move_to_trash(&file).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
