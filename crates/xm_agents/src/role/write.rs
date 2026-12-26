//! Roles on the disk: made, changed, renamed and removed, each in the file its agent reads.
//!
//! What is written goes in a file beside, is read again, and only then gets the name. So a crash or
//! a full disk leaves the file there was. That one is read just before too, and has to be as it was
//! shown to the user: what somebody else wrote meanwhile is not written over. In a project no link
//! is followed out of it, as when it is read. In the user's own folder one is written through.
//!
//! Everything here waits for the disk: never on the UI thread.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::{fmt, io};

use crate::platform::Folder;

use super::edit::{by_hand, is_unseen};
use super::list::LEADS_OUT;
use super::{
    FolderState, Role, RoleError, RoleFile, RoleFolder, RoleFormat, RoleId, RoleRules, RoleValue,
};

/// How long a name may be, in bytes: with its ending it has to fit in that of a file.
const LONGEST_NAME: usize = 200;

/// Why a role was not written. The file is then as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleWriteError {
    /// xmide cannot change it without harm to the rest: the file is to be opened. Why.
    ByHand(String),
    /// It cannot have this name. Why.
    Name(String),
    /// There is something with that name already.
    Taken(PathBuf),
    /// The file is not as it was shown: it has to be looked at again.
    Changed,
    /// It has its new name, with this path, and is otherwise as it was. Why.
    Renamed(PathBuf, String),
    /// The folder is on another machine, where nothing is written. Why.
    Elsewhere(String),
    Failed(String),
}

/// What removing a role does, to be said before it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleRemoval {
    /// The user can put it back.
    ToTrash,
    ForGood,
    /// It is a link: that goes, and the file it leads to stays.
    LinkOnly,
}

impl fmt::Display for RoleWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ByHand(why) => write!(f, "has to be changed in the file: {why}"),
            Self::Name(why) => write!(f, "cannot have this name: {why}"),
            Self::Taken(path) => write!(f, "there is something at {} already", path.display()),
            Self::Changed => f.write_str("changed meanwhile, and was left as it is"),
            Self::Renamed(_, why) => {
                write!(f, "has its new name, and is otherwise as it was: {why}")
            }
            Self::Elsewhere(why) | Self::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for RoleWriteError {}

impl From<io::Error> for RoleWriteError {
    fn from(error: io::Error) -> Self {
        Self::Failed(format!("cannot be written: {error}"))
    }
}

impl RoleRules {
    /// A new role with this name, as [`Self::create`] writes it: with `fields`, those of the tool
    /// with their values, and what the agent gives every new one. To be shown first.
    ///
    /// # Errors
    /// Its name or a value cannot be.
    pub fn new_role(
        &self,
        name: &str,
        fields: &[(String, RoleValue)],
        instructions: &str,
    ) -> Result<RoleFile, RoleWriteError> {
        check_file_name(name)?;
        let mut all: Vec<(String, Option<RoleValue>)> = Vec::new();
        let its = self.name_key.iter().filter(|_| self.id == RoleId::Name);
        let its = its.map(|key| (key.clone(), RoleValue::Text(name.into())));
        let new = self.new.iter();
        let new = new.map(|(key, text)| (key.clone(), RoleValue::Text(text.clone())));
        for (key, value) in its.chain(fields.iter().cloned()).chain(new) {
            if all.iter().all(|(its, _)| *its != key) {
                all.push((key, Some(value)));
            }
        }
        let start = match self.format {
            RoleFormat::Markdown => "---\n---\n",
            RoleFormat::Toml => "",
        };
        let empty = RoleFile::parse(start.into(), self.format);
        let empty = empty.map_err(|error| by_hand(&error.to_string()))?;
        self.changed(&empty, &all, Some(instructions))
    }

    /// `file` with other values, as [`Self::save`] writes it. `None` takes a key out.
    /// The instructions go where the format has them.
    ///
    /// # Errors
    /// [`RoleWriteError::ByHand`], if it has to be changed in the file.
    pub fn changed(
        &self,
        file: &RoleFile,
        fields: &[(String, Option<RoleValue>)],
        instructions: Option<&str>,
    ) -> Result<RoleFile, RoleWriteError> {
        let file = file.changed(fields)?;
        match (instructions, &self.instructions_key) {
            (None, _) => Ok(file),
            (Some(text), Some(key)) if self.format == RoleFormat::Toml => {
                file.changed(&[(key.clone(), Some(RoleValue::Text(text.into())))])
            }
            (Some(text), _) => file.with_body(text),
        }
    }

    /// Makes a role in `folder`, which is made too if it is not there. The path of its file.
    ///
    /// # Errors
    /// Why not. [`RoleWriteError::Taken`] if there is anything with its name, also one with other
    /// capitals on a disk that takes them for the same.
    pub fn create(
        &self,
        folder: &RoleFolder,
        name: &str,
        file: &RoleFile,
    ) -> Result<PathBuf, RoleWriteError> {
        check_file_name(name)?;
        self.check(file)?;
        if let FolderState::Wrong(why) = &folder.state {
            return Err(RoleWriteError::Failed(why.clone()));
        }
        let ending = self.endings.first().map_or("", String::as_str);
        let path = folder.path.join(format!("{name}{ending}"));
        Place::new(folder.root.as_deref(), &path, true)?.put(file, None)?;
        Ok(path)
    }

    /// Whether [`Self::save`] could write `now`, as far as can be known before.
    ///
    /// # Errors
    /// Why not, as those of [`Self::save`].
    pub(super) fn check_save(
        &self,
        folder: &RoleFolder,
        role: &Role,
        now: &RoleFile,
    ) -> Result<(), RoleWriteError> {
        let place = Place::of(folder, role, shown(folder, role)?)?;
        self.check(now)?;
        Ok(place.folder.check_writable(place.name())?)
    }

    /// Writes `now` in the file of a role of `folder`. If it is a link, in what that leads to.
    ///
    /// # Errors
    /// Why not. [`RoleWriteError::Changed`] if it is not as it is in `role` any more.
    pub fn save(
        &self,
        folder: &RoleFolder,
        role: &Role,
        now: &RoleFile,
    ) -> Result<(), RoleWriteError> {
        let before = shown(folder, role)?;
        self.check(now)?;
        if let Some(problem) = &role.problem {
            return Err(by_hand(&format!("the file is wrong: {problem}")));
        }
        if now == before {
            return Ok(());
        }
        Place::of(folder, role, before)?.put(now, Some(before))
    }

    /// Gives a role another name: in its key if the agent knows it by that, and the file keeps its
    /// own. Or else to its file, in the folder it is in. The path of the file.
    ///
    /// # Errors
    /// As those of [`Self::create`] and [`Self::save`].
    pub fn rename(
        &self,
        folder: &RoleFolder,
        role: &Role,
        name: &str,
    ) -> Result<PathBuf, RoleWriteError> {
        let before = shown(folder, role)?;
        if let Some(key) = self.name_key_of(before) {
            check_name(name)?;
            let name = RoleValue::Text(name.into());
            let now = before.changed(&[(key.into(), Some(name))])?;
            self.save(folder, role, &now)?;
            return Ok(role.path.clone());
        }
        check_file_name(name)?;
        let from = role.path.file_name().unwrap_or_default();
        let shown = from.to_string_lossy();
        let ending = self.ending_of(&shown).unwrap_or_default();
        let ending = &shown[shown.len() - ending..];
        let path = role.path.with_file_name(format!("{name}{ending}"));
        if path != role.path {
            let to = Place::new(folder.root.as_deref(), &path, false)?;
            let _alone = alone();
            Place::of(folder, role, before)?;
            to.take(from)?;
        }
        Ok(path)
    }

    /// A role without its name, where the agent goes by that, would not be one.
    fn check(&self, file: &RoleFile) -> Result<(), RoleWriteError> {
        let key = self.name_key.as_deref().unwrap_or("name");
        match self.id == RoleId::Name && !is_name(file.value(key)) {
            true => Err(RoleWriteError::Name("it is empty".into())),
            false if file.format() != self.format => Err(by_hand("it is in another format")),
            false => Ok(()),
        }
    }
}

impl Role {
    /// What [`Self::remove`] would do, to ask the user with. `has_trash` is whether the system has
    /// one.
    ///
    /// # Errors
    /// Why it would not: as those of [`Self::remove`].
    pub fn removal(
        &self,
        folder: &RoleFolder,
        has_trash: bool,
    ) -> Result<RoleRemoval, RoleWriteError> {
        Place::of(folder, self, shown(folder, self)?)?;
        Ok(match has_trash {
            _ if self.path.symlink_metadata()?.is_symlink() => RoleRemoval::LinkOnly,
            true => RoleRemoval::ToTrash,
            false => RoleRemoval::ForGood,
        })
    }

    /// Removes the file of this role of `folder`, in the way that was said to the user. `to_trash`
    /// moves what is at a path to that of the system.
    ///
    /// # Errors
    /// Why not. [`RoleWriteError::Changed`] if it is not as it was read, or has become a link or
    /// is none any more.
    pub fn remove(
        &self,
        folder: &RoleFolder,
        how: RoleRemoval,
        to_trash: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), RoleWriteError> {
        let place = Place::new(folder.root.as_deref(), &self.path, false)?;
        let _alone = alone();
        let is_link = self.removal(folder, true)? == RoleRemoval::LinkOnly;
        if is_link != (how == RoleRemoval::LinkOnly) {
            return Err(RoleWriteError::Changed);
        }
        match how {
            RoleRemoval::ToTrash => to_trash(&place.path)?,
            RoleRemoval::ForGood | RoleRemoval::LinkOnly => place.folder.remove(place.name())?,
        }
        Ok(())
    }
}

/// Held from a last look at a file to what is done with it: two windows can have the same one. What
/// another program writes in that moment, some millionths of a second, is not seen.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The file of a role as the user saw it.
fn shown<'a>(folder: &RoleFolder, role: &'a Role) -> Result<&'a RoleFile, RoleWriteError> {
    match &role.file {
        Some(file) if role.path.starts_with(&folder.path) => Ok(file),
        _ => Err(by_hand("it could not be read")),
    }
}

/// A file that is written: the folder it is in, held open, and where it really is.
struct Place {
    folder: Folder,
    path: PathBuf,
    /// As the user knows it.
    named: PathBuf,
}

impl Place {
    /// The place `path`, whose last name can be that of a link. In a project, `root`, only if the
    /// folder is in that. It is made if `make`.
    fn new(root: Option<&Path>, path: &Path, make: bool) -> Result<Self, RoleWriteError> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(by_hand("it is not a file"));
        };
        let root = root.map(Path::canonicalize).transpose()?;
        // Up to one that is there. Those that are not are made without following a link.
        let (mut at, mut names) = (folder, Vec::new());
        let real = loop {
            match (at.canonicalize(), at.parent(), at.file_name()) {
                (Ok(real), ..) => break real,
                (Err(error), Some(parent), Some(name))
                    if make && error.kind() == io::ErrorKind::NotFound =>
                {
                    names.push(name);
                    at = parent;
                }
                (Err(error), ..) => return Err(error.into()),
            }
        };
        let from = root.as_ref().unwrap_or(&real);
        let Ok(inside) = real.strip_prefix(from) else {
            return Err(RoleWriteError::Failed(LEADS_OUT.into()));
        };
        let names: PathBuf = names.into_iter().rev().collect();
        Ok(Self {
            folder: Folder::open(from, &inside.join(&names), make)?,
            path: real.join(names).join(name),
            named: path.to_path_buf(),
        })
    }

    /// That of the file a role is, after every link, if it is as it was.
    fn of(folder: &RoleFolder, role: &Role, before: &RoleFile) -> Result<Self, RoleWriteError> {
        let real = role
            .path
            .canonicalize()
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => RoleWriteError::Changed,
                _ => error.into(),
            })?;
        let place = Self::new(folder.root.as_deref(), &real, false)?;
        place.check(before)?;
        Ok(place)
    }

    fn name(&self) -> &OsStr {
        self.path.file_name().unwrap_or_default()
    }

    /// Whether the file is as it was.
    fn check(&self, before: &RoleFile) -> Result<(), RoleWriteError> {
        match self.read(self.name(), before.format()) {
            Ok(now) if now.text() == before.text() => Ok(()),
            _ => Err(RoleWriteError::Changed),
        }
    }

    fn read(&self, name: &OsStr, format: RoleFormat) -> Result<RoleFile, RoleError> {
        let file = self.folder.file(name).map_err(super::cannot)?;
        RoleFile::read_from(file, format)
    }

    /// Writes `file` beside, and gives it the name: in the place of `before`, or of nothing.
    fn put(&self, file: &RoleFile, before: Option<&RoleFile>) -> Result<(), RoleWriteError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        // It has no ending of a role: no agent takes it for one.
        let part = OsString::from(format!(".xmide-role-{}-{next}.part", std::process::id()));
        let its = match before {
            Some(_) => {
                self.folder.check_writable(self.name())?;
                Some(self.folder.file(self.name())?.metadata()?.permissions())
            }
            None => None,
        };
        let mut out = self.folder.make(&part)?;
        let done = (|| {
            its.map_or(Ok(()), |its| out.set_permissions(its))?;
            out.write_all(file.text().as_bytes())?;
            out.sync_all()?;
            self.finish(&part, file, before)
        })();
        if done.is_err() {
            let _ = self.folder.remove(&part);
        }
        done
    }

    /// Gives `part` the name, if the disk has `file` in it.
    fn finish(
        &self,
        part: &OsStr,
        file: &RoleFile,
        before: Option<&RoleFile>,
    ) -> Result<(), RoleWriteError> {
        if self.read(part, file.format()).as_ref() != Ok(file) {
            let message = "cannot be written: the disk has something else than what was written";
            return Err(RoleWriteError::Failed(message.into()));
        }
        match before {
            Some(before) => {
                let _alone = alone();
                self.check(before)?;
                Ok(self.folder.replace(part, self.name())?)
            }
            None => self.take(part),
        }
    }

    /// Gives the file `from` of the folder this name, if nothing has it.
    fn take(&self, from: &OsStr) -> Result<(), RoleWriteError> {
        let done = self.folder.rename(from, self.name());
        done.map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => RoleWriteError::Taken(self.named.clone()),
            _ => error.into(),
        })
    }
}

pub(super) fn is_name(value: Option<&RoleValue>) -> bool {
    match value {
        Some(RoleValue::Text(name)) => !name.trim().is_empty(),
        Some(RoleValue::Other(_)) => true,
        _ => false,
    }
}

pub(super) fn check_name(name: &str) -> Result<(), RoleWriteError> {
    let why = if name.trim().is_empty() {
        "it is empty"
    } else if name.trim() != name {
        "it starts or ends with a space"
    } else if name.contains(is_unseen) {
        "it has a character that is not seen"
    } else if name.len() > LONGEST_NAME {
        "it is too long"
    } else {
        return Ok(());
    };
    Err(RoleWriteError::Name(why.into()))
}

/// Whether `name` can be that of a file, on every system: a project goes from one to another.
pub(super) fn check_file_name(name: &str) -> Result<(), RoleWriteError> {
    check_name(name)?;
    let odd = name.chars().find(|it| r#"/\:*?"<>|"#.contains(*it));
    let first = name.split('.').next().unwrap_or_default().trim_end();
    let first = first.to_ascii_uppercase();
    let port = ["COM", "LPT"].iter().find_map(|it| first.strip_prefix(it));
    let is_port = port.is_some_and(|it| it.chars().count() == 1 && it.contains(is_digit));
    let why = if let Some(odd) = odd {
        format!("it has {odd}")
    } else if name.starts_with('.') || name.ends_with('.') {
        "it starts or ends with a dot".into()
    } else if is_port || ["CON", "PRN", "AUX", "NUL"].contains(&&*first) {
        "a system keeps it for itself".into()
    } else {
        return Ok(());
    };
    Err(RoleWriteError::Name(why))
}

/// As Windows has it for its ports.
fn is_digit(it: char) -> bool {
    it.is_ascii_digit() || matches!(it, '¹' | '²' | '³')
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn what_the_disk_did_not_keep_does_not_get_the_name() {
        let folder = std::env::temp_dir().join(format!("xm-role-part-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let role = |text: &str| RoleFile::parse(text.into(), RoleFormat::Markdown).unwrap();
        let place = Place::new(None, &folder.join("a.md"), false).unwrap();
        fs::write(folder.join("a.md"), "old").unwrap();
        for kept in ["", "ne", "old"] {
            fs::write(folder.join("part"), kept).unwrap();
            let done = place.finish("part".as_ref(), &role("new"), Some(&role("old")));
            assert!(matches!(done, Err(RoleWriteError::Failed(_))), "{done:?}");
            assert_eq!(fs::read_to_string(folder.join("a.md")).unwrap(), "old");
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
