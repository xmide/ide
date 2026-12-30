//! What the user has several of on this machine, with a file for each in a folder beside the
//! sessions: the name of the file is the id of what is in it, which stays when that is called
//! something else.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::file::open_file;
use crate::history::{remove_leftovers, write_whole};
use crate::platform::create_private_dir;

/// How large a file that is read with [`KeptFiles::read`] can be, in bytes.
pub(crate) const LARGEST: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct KeptFiles(PathBuf);

/// What no other is or was called on this machine. Those of later come after it.
pub(crate) fn one_more() -> String {
    static MADE: AtomicU32 = AtomicU32::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.unwrap_or_default().as_millis();
    let made = MADE.fetch_add(1, Ordering::Relaxed);
    format!("{now:012x}-{:x}-{made:04x}", std::process::id())
}

impl KeptFiles {
    /// Those in the folder `name` of `sessions`.
    pub fn new(sessions: &Path, name: &str) -> Self {
        Self(sessions.join(name))
    }

    pub fn file(&self, id: &str) -> PathBuf {
        self.0.join(format!("{id}.toml"))
    }

    /// When the file of one was written last.
    pub fn written(&self, id: &str) -> Option<SystemTime> {
        fs::symlink_metadata(self.file(id)).ok()?.modified().ok()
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

    /// What is in the file of one.
    ///
    /// # Errors
    /// Why it cannot be used, for the user, without anything that is in it.
    pub fn read<T: DeserializeOwned>(&self, id: &str) -> Result<T, String> {
        let file = self.file(id);
        let not_read = |error| format!("it cannot be read: {error}");
        // A link can lead to what somebody else writes, and a pipe never ends.
        if !fs::symlink_metadata(&file).map_err(not_read)?.is_file() {
            return Err("it is a link or a folder, and not a file".into());
        }
        let mut text = String::new();
        let mut file = open_file(&file).map_err(not_read)?.take(LARGEST as u64 + 1);
        file.read_to_string(&mut text).map_err(not_read)?;
        if text.len() > LARGEST {
            return Err("it is too large".into());
        }
        toml::from_str(&text).map_err(|error| why_not_read(&error, &text))
    }

    /// Keeps one more, and gives its id, which no other has or had.
    pub fn add(&self, text: &str) -> io::Result<String> {
        let id = one_more();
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

/// What is written of one, for [`KeptFiles::read`].
///
/// # Errors
/// Why it cannot be, for the user.
pub(crate) fn text_of(one: &impl Serialize) -> Result<String, String> {
    // A path that is not Unicode cannot be written as TOML.
    let text = toml::to_string(one).map_err(not_written)?;
    match text.len() > LARGEST {
        true => Err("it is too large".into()),
        false => Ok(text),
    }
}

/// One at a time in this xmide, so that what was looked at is still so when it is written. Another
/// xmide can come between, in the instant that it takes.
pub(crate) fn writing() -> MutexGuard<'static, ()> {
    static WRITING: Mutex<()> = Mutex::new(());
    WRITING.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn not_written(error: impl std::fmt::Display) -> String {
    format!("it cannot be written: {error}")
}

/// Where a file is wrong, and what is if that can be said without a value: somebody may have
/// written a secret there by hand.
fn why_not_read(error: &toml::de::Error, text: &str) -> String {
    let at = error.span().map_or(0, |it| it.start);
    let line = text.bytes().take(at).filter(|it| *it == b'\n').count() + 1;
    let why = error.message().trim();
    if why.starts_with("unknown field") {
        return format!("line {line}: {why}. It is misspelled, or a newer xmide wrote it");
    }
    match why.starts_with("missing field") {
        true => format!("line {line}: {why}"),
        false => format!("line {line} is not right"),
    }
}
