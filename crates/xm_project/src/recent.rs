//! The folders opened last, kept between runs of the IDE: a file of their own beside the
//! sessions (`session.rs`), most recent first. One of another machine says which.
//!
//! ```toml
//! [[recent]]
//! folder = "/work/site"
//!
//! [[recent]]
//! folder = "/srv/blog"
//! ssh = "user@server"
//!
//! [[recent]]
//! folder = "/work"
//! container = "builder"
//! ```
//!
//! Before machines were kept it was `folders = ["/work/site", "/work/blog"]`, which is
//! still read.

use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};

/// How many are kept.
const MOST: usize = 10;

/// A folder that was opened, and the machine it is on if it is not this one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFolder {
    pub folder: PathBuf,
    /// The machine ssh connects to, as the user named it.
    #[serde(default)]
    pub ssh: Option<String>,
    /// The container of this machine, by its name.
    #[serde(default)]
    pub container: Option<String>,
    /// The server reached by FTP: `ftps://user@host:port`, or `ftp://` for one without
    /// encryption. Never its password.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ftp: Option<String>,
}

impl RecentFolder {
    /// Whether it is of this machine.
    pub fn is_local(&self) -> bool {
        self.ssh.is_none() && self.container.is_none() && self.ftp.is_none()
    }
}

impl From<PathBuf> for RecentFolder {
    /// A folder of this machine.
    fn from(folder: PathBuf) -> Self {
        Self {
            folder,
            ..Self::default()
        }
    }
}

impl From<&Path> for RecentFolder {
    fn from(folder: &Path) -> Self {
        folder.to_path_buf().into()
    }
}

impl PartialEq<PathBuf> for RecentFolder {
    /// Whether it is this folder of this machine.
    fn eq(&self, folder: &PathBuf) -> bool {
        self.is_local() && self.folder == *folder
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFolders {
    #[serde(default)]
    recent: Vec<RecentFolder>,
    /// As they were written before machines were kept: read, and not written again.
    #[serde(default, skip_serializing)]
    folders: Vec<PathBuf>,
}

impl RecentFolders {
    /// Those written in the folder `sessions`: none if nothing was, or it cannot be read.
    pub fn load(sessions: &Path) -> Self {
        let text = fs::read_to_string(file_in(sessions)).unwrap_or_default();
        let mut read: Self = toml::from_str(&text).unwrap_or_default();
        let before = std::mem::take(&mut read.folders).into_iter();
        let before: Vec<_> = before.map(RecentFolder::from).collect();
        read.recent.extend(before);
        read.recent.truncate(MOST);
        read
    }

    pub fn save(&self, sessions: &Path) -> io::Result<()> {
        // A path that is not Unicode cannot be written as TOML.
        let text = toml::to_string(self).map_err(io::Error::other)?;
        fs::create_dir_all(sessions)?;
        fs::write(file_in(sessions), text)
    }

    /// The folders, most recent first.
    pub fn folders(&self) -> &[RecentFolder] {
        &self.recent
    }

    /// `folder` was opened: it is the first, and is there once.
    pub fn opened(&mut self, folder: impl Into<RecentFolder>) {
        let folder = folder.into();
        self.remove(&folder);
        self.recent.insert(0, folder);
        self.recent.truncate(MOST);
    }

    pub fn remove(&mut self, folder: &RecentFolder) {
        self.recent.retain(|other| other != folder);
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
        recent.remove(&Path::new("/work/11").into());
        // The same path on another machine, and in a container, are other folders.
        let there = |ssh: Option<&str>, container: Option<&str>| RecentFolder {
            folder: "/work/5".into(),
            ssh: ssh.map(str::to_owned),
            container: container.map(str::to_owned),
            ftp: None,
        };
        recent.opened(there(Some("user@server"), None));
        recent.opened(there(None, Some("builder")));
        recent.opened(there(Some("user@server"), None));
        assert_eq!(
            recent.folders()[..2],
            [
                there(Some("user@server"), None),
                there(None, Some("builder"))
            ]
        );
        assert_eq!(recent.folders()[2], PathBuf::from("/work/5"));
        assert!(!recent.folders()[0].is_local() && recent.folders()[2].is_local());
        recent.save(&sessions).unwrap();
        assert_eq!(RecentFolders::load(&sessions), recent);

        // What was written before machines were kept is read as folders of this machine.
        fs::write(file_in(&sessions), "folders = ['/work/site', '/work/blog']").unwrap();
        let before = RecentFolders::load(&sessions);
        let paths = ["/work/site", "/work/blog"].map(PathBuf::from);
        assert_eq!(before.folders(), paths);
        before.save(&sessions).unwrap();
        assert_eq!(RecentFolders::load(&sessions), before);
        fs::write(file_in(&sessions), "folders = 3").unwrap();
        assert!(RecentFolders::load(&sessions).folders().is_empty());
        fs::remove_dir_all(&sessions).unwrap();
    }
}
