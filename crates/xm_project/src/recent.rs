//! The folders opened last, kept between runs of the IDE: a file of their own beside the
//! sessions (`session.rs`), most recent first.
//!
//! ```toml
//! folders = ["/work/site", "/work/blog"]
//! ```

use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};

/// How many are kept.
const MOST: usize = 10;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFolders {
    #[serde(default)]
    folders: Vec<PathBuf>,
}

impl RecentFolders {
    /// Those written in the folder `sessions`: none if nothing was, or it cannot be read.
    pub fn load(sessions: &Path) -> Self {
        let text = fs::read_to_string(file_in(sessions)).unwrap_or_default();
        toml::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self, sessions: &Path) -> io::Result<()> {
        // A path that is not Unicode cannot be written as TOML.
        let text = toml::to_string(self).map_err(io::Error::other)?;
        fs::create_dir_all(sessions)?;
        fs::write(file_in(sessions), text)
    }

    /// The folders, most recent first.
    pub fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    /// `folder` was opened: it is the first, and is there once.
    pub fn opened(&mut self, folder: &Path) {
        self.remove(folder);
        self.folders.insert(0, folder.to_path_buf());
        self.folders.truncate(MOST);
    }

    pub fn remove(&mut self, folder: &Path) {
        self.folders.retain(|other| other != folder);
    }
}

fn file_in(sessions: &Path) -> PathBuf {
    sessions.join("recent.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_folders_are_kept_once_each_most_recent_first() {
        let sessions = std::env::temp_dir().join(format!("xmide-recent-{}", std::process::id()));
        let _ = fs::remove_dir_all(&sessions);
        let mut recent = RecentFolders::load(&sessions);
        assert!(recent.folders().is_empty(), "nothing was written");
        for number in 0..12 {
            recent.opened(Path::new(&format!("/work/{number}")));
        }
        recent.opened(Path::new("/work/5"));
        let names = ["5", "11", "10", "9", "8", "7", "6", "4", "3", "2"];
        assert_eq!(
            recent.folders(),
            names.map(|name| Path::new("/work").join(name))
        );
        recent.remove(Path::new("/work/11"));
        recent.save(&sessions).unwrap();
        assert_eq!(RecentFolders::load(&sessions), recent);
        fs::write(file_in(&sessions), "folders = 3").unwrap();
        assert!(RecentFolders::load(&sessions).folders().is_empty());
        fs::remove_dir_all(&sessions).unwrap();
    }
}
