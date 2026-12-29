//! Which files are xmide's own and can have a secret: all that is kept beside the sessions.
//!
//! A connector has its secrets in the keychain (`connectors.rs`), but one can be written in its file
//! by hand, and not every secret looks like one. The same is so for what is added to the environment
//! of an agent. A session has what a plugin said of its tab. So who keeps what files have, or gives
//! it away, asks here first.

use std::fs;
use std::path::{Path, PathBuf};

/// How many links that lead nowhere are followed: they can lead to each other.
const MOST_LINKS: usize = 20;

/// The folder of the sessions as it is now, with where the links in it lead.
pub struct OwnFiles(Vec<PathBuf>);

impl OwnFiles {
    /// Those in the folder `sessions`, if there is one. Waits for the disk.
    pub fn new(sessions: Option<&Path>) -> Self {
        let sessions = sessions.and_then(|it| real(it, MOST_LINKS));
        let mut places: Vec<_> = sessions.into_iter().collect();
        if let Some(sessions) = places.first().cloned() {
            add_links_in(&sessions, true, &mut places);
        }
        Self(places)
    }

    /// Whether the file at `path` of this machine is one, whichever way it is reached, also if it
    /// is gone. Waits for the disk.
    pub fn has(&self, path: &Path) -> bool {
        let is_in = |it: PathBuf| self.0.iter().any(|place| it.starts_with(place));
        real(path, MOST_LINKS).is_some_and(is_in)
    }
}

/// Where `path` really is, or would be if some of it is gone: the editor can still have its text.
fn real(path: &Path, links: usize) -> Option<PathBuf> {
    path.canonicalize().ok().or_else(|| {
        let folder = real(path.parent()?, links)?;
        let named = folder.join(path.file_name()?);
        match fs::read_link(&named) {
            Ok(to) if links > 0 => real(&folder.join(to), links - 1),
            _ => Some(named),
        }
    })
}

/// Adds where the links in `folder` lead, and those in the folders in it if `is_first`: what xmide
/// keeps is no deeper.
fn add_links_in(folder: &Path, is_first: bool, places: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        // Without a look at each file: there is one for each folder that was ever opened.
        let kind = entry.file_type().ok();
        let mut path = entry.path();
        if kind.is_some_and(|it| it.is_symlink()) {
            let Some(to) = real(&path, MOST_LINKS) else {
                continue;
            };
            places.push(to.clone());
            path = to;
        } else if !kind.is_some_and(|it| it.is_dir()) {
            continue;
        }
        if is_first {
            add_links_in(&path, false, places);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_file_beside_the_sessions_is_known_however_it_is_reached() {
        let name = format!("xmide-own-files-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let at = |path: &str| root.join(path);
        for folder in ["real/agents", "work", "dots/connectors"] {
            fs::create_dir_all(at(folder)).unwrap();
        }
        for file in [
            "real/a.toml",
            "real/agents/a.toml",
            "work/a.toml",
            "dots/connectors/a.toml",
            "dots/one.toml",
            "dots/other.toml",
        ] {
            fs::write(at(file), "").unwrap();
        }
        let link = |to: &str, from: &str| symlink(at(to), at(from)).unwrap();
        // The folder, a folder in it and a file in that can each be a link.
        link("real", "sessions");
        link("dots/connectors", "real/connectors");
        link("dots/one.toml", "real/agents/one.toml");
        link("real/agents/a.toml", "work/link.toml");
        link("real", "work/folder");
        // One of a file that is gone, and two that lead to each other.
        link("real/agents/gone.toml", "work/dangling.toml");
        link("work/one", "work/other");
        link("work/other", "work/one");

        let own = OwnFiles::new(Some(&at("sessions")));
        for path in [
            "sessions/a.toml",
            "real/agents/a.toml",
            "real/agents/gone.toml",
            "sessions/gone/a.toml",
            "work/dangling.toml",
            "sessions/connectors/a.toml",
            "dots/connectors/a.toml",
            "sessions/agents/one.toml",
            "dots/one.toml",
            "work/link.toml",
            "work/folder/agents/a.toml",
            "work/../real/a.toml",
        ] {
            assert!(own.has(&at(path)), "{path}");
        }
        for path in [
            "work/a.toml",
            "work/gone.toml",
            "work/gone/a.toml",
            "work/one",
            "dots/other.toml",
            "real.toml",
        ] {
            assert!(!own.has(&at(path)), "{path}");
        }
        assert!(!OwnFiles::new(None).has(&at("real/a.toml")));
        assert!(!OwnFiles::new(Some(&at("none"))).has(&at("real/a.toml")));
        fs::remove_dir_all(root).unwrap();
    }
}
