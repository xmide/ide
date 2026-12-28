//! What the user has several of on this machine, with a file for each in a folder beside the
//! sessions: the name of the file is the id of what is in it, which stays when that is called
//! something else.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io};

use crate::history::{remove_leftovers, write_whole};
use crate::platform::create_private_dir;

#[derive(Debug, Clone)]
pub(crate) struct KeptFiles(PathBuf);

impl KeptFiles {
    /// Those in the folder `name` of `sessions`.
    pub fn new(sessions: &Path, name: &str) -> Self {
        Self(sessions.join(name))
    }

    pub fn file(&self, id: &str) -> PathBuf {
        self.0.join(format!("{id}.toml"))
    }

    /// The ids of all there are, the oldest first, each with what `read` makes of it. A folder
    /// that cannot be read is told as one with no id.
    pub fn all<T>(
        &self,
        read: impl Fn(&str) -> Result<T, String>,
    ) -> Vec<(String, Result<T, String>)> {
        let files = match fs::read_dir(&self.0) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => {
                let why = format!("{} cannot be read: {error}", self.0.display());
                return vec![(String::new(), Err(why))];
            }
        };
        let names = files
            .flatten()
            .filter_map(|it| it.file_name().into_string().ok());
        let ids = names.filter_map(|it| it.strip_suffix(".toml").map(str::to_owned));
        let mut ids: Vec<_> = ids.collect();
        ids.sort();
        let read = |id: String| {
            let its = read(&id);
            (id, its)
        };
        ids.into_iter().map(read).collect()
    }

    /// Keeps one more, and gives its id, which no other has or had.
    pub fn add(&self, text: &str) -> io::Result<String> {
        static ADDED: AtomicU32 = AtomicU32::new(0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.unwrap_or_default().as_millis();
        let added = ADDED.fetch_add(1, Ordering::Relaxed);
        let id = format!("{now:012x}-{:x}-{added:04x}", std::process::id());
        self.write(&id, text)?;
        Ok(id)
    }

    /// Writes one whole, or leaves it as it was.
    pub fn write(&self, id: &str, text: &str) -> io::Result<()> {
        create_private_dir(&self.0)?;
        remove_leftovers(&self.0, SystemTime::now());
        write_whole(&self.0, &format!("{id}.toml"), text)
    }

    /// Takes one away, if it is there.
    pub fn remove(&self, id: &str) -> io::Result<()> {
        match fs::remove_file(self.file(id)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}
