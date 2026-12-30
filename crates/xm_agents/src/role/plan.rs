//! What the user asks of a role in a form, as it will be written: made first, to be shown, and then
//! done as it was shown.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::edit::by_hand;
use super::write::{check_file_name, check_name, is_name};
use super::{Role, RoleFile, RoleFolder, RoleFormat, RoleId, RoleRules, RoleValue, RoleWriteError};

/// What an agent calls the parts of a role, but for its name and instructions. `None` if it has no
/// such part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoleKeys {
    pub description: Option<String>,
    /// Only if it is a list of names.
    pub tools: Option<String>,
    /// What it makes of that list with nothing in it. `None` if that is not known.
    pub empty_tools: Option<EmptyTools>,
    pub model: Option<String>,
    pub colour: Option<String>,
    /// The colours there are, if they have names. Without any a colour is written by hand.
    pub colours: Vec<String>,
}

/// What an agent gives a role whose list of tools is there and has nothing in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyTools {
    /// As without a list.
    AllTools,
    /// None of the agent's own by the list. The role can still get some, as from other keys that it
    /// has, MCP servers or extensions.
    NoTools,
}

/// What a role is made from.
#[derive(Clone, Debug, PartialEq)]
pub enum RoleStart {
    /// Nothing: it will be in this folder.
    New(RoleFolder),
    /// Another role, of which it has all that is not changed. It will be in this folder.
    Copy(RoleFolder, Arc<RoleFile>),
    /// It is there, in this folder, and is changed.
    Kept(RoleFolder, Role),
}

/// What will be written, to be shown to the user before.
#[derive(Clone, Debug, PartialEq)]
pub struct RolePlan {
    start: RoleStart,
    /// The one it gets, if it is to have another.
    name: Option<String>,
    now: RoleFile,
    path: PathBuf,
    /// Whether the file has another name than the role gets.
    is_left: bool,
}

impl RoleStart {
    pub fn folder(&self) -> &RoleFolder {
        let (Self::New(folder) | Self::Copy(folder, _) | Self::Kept(folder, _)) = self;
        folder
    }

    /// The text it starts with.
    pub fn file(&self) -> Option<&Arc<RoleFile>> {
        match self {
            Self::New(_) => None,
            Self::Copy(_, file) => Some(file),
            Self::Kept(_, role) => role.file.as_ref(),
        }
    }

    /// The role that is there, if it is one.
    pub fn role(&self) -> Option<&Role> {
        match self {
            Self::Kept(_, role) => Some(role),
            _ => None,
        }
    }
}

impl RolePlan {
    /// The whole file, as it will be.
    pub fn file(&self) -> &RoleFile {
        &self.now
    }

    /// Where it will be.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The text of the file that is changed, and its path if it gets another. `None` for a new
    /// one.
    pub fn before(&self) -> Option<(&str, Option<&Path>)> {
        let role = self.start.role()?;
        let moved = (role.path != self.path).then_some(&*role.path);
        Some((role.file.as_ref()?.text(), moved))
    }

    /// The file that is changed, if the role is a link to it. It waits for the disk.
    pub fn leads_to(&self) -> Option<PathBuf> {
        let path = &self.start.role()?.path;
        let about = path.symlink_metadata().ok()?;
        about.is_symlink().then(|| path.canonicalize().ok())?
    }

    /// The name of the file, if it does not go along with the new one of the role: an agent that goes by
    /// the file does not find the role by that.
    pub fn left_name(&self) -> Option<&str> {
        self.is_left.then(|| file_name(&self.path))
    }

    /// Whether the file would be where there is something else already. It waits for the disk.
    pub fn is_taken(&self) -> bool {
        let is_other = |its: &Role| {
            // It can be the same by both names, as with other capitals.
            its.path != self.path && its.path.canonicalize().ok() != self.path.canonicalize().ok()
        };
        self.start.role().is_none_or(is_other) && self.path.symlink_metadata().is_ok()
    }

    /// Whether there is nothing to write.
    pub fn is_same(&self) -> bool {
        self.before() == Some((self.now.text(), None))
    }
}

impl RoleRules {
    /// The key that has the name `file` is known by. `None` if it is known by where it is.
    pub fn name_key_of(&self, file: &RoleFile) -> Option<&str> {
        let key = self.name_key.as_deref()?;
        let is_its = match self.id {
            RoleId::Name => true,
            RoleId::Path => false,
            RoleId::NameOrPath => is_name(file.value(key)),
        };
        is_its.then_some(key)
    }

    /// The name of the file at `path`, without its ending.
    pub fn stem<'a>(&self, path: &'a Path) -> &'a str {
        let name = file_name(path);
        &name[..name.len() - self.ending_of(name).unwrap_or_default()]
    }

    /// What will be written for a role with this `name`, if it is to be another, with these
    /// `fields` and instructions, if they are. `None` takes a key out.
    ///
    /// # Errors
    /// Its name cannot be, or something has to be changed in the file: which key.
    pub fn plan(
        &self,
        start: RoleStart,
        name: Option<&str>,
        fields: &[(String, Option<RoleValue>)],
        instructions: Option<&str>,
    ) -> Result<RolePlan, RoleWriteError> {
        let path = self.place(&start, name);
        if start.role().is_none_or(|it| it.path != path) {
            check_file_name(name.unwrap_or_default())?;
        }
        let now = match start.file() {
            None if start.role().is_some() => return Err(by_hand("it could not be read")),
            None => {
                let all = fields.iter();
                let all = all.filter_map(|(key, value)| Some((key.clone(), value.clone()?)));
                let (name, all) = (name.unwrap_or_default(), all.collect::<Vec<_>>());
                self.new_role(name, &all, instructions.unwrap_or_default())?
            }
            Some(before) => {
                let mut now = RoleFile::clone(before);
                if let Some(name) = name {
                    check_name(name)?;
                    if let Some(key) = self.name_key_of(before) {
                        let value = Some(RoleValue::Text(name.into()));
                        now = change(&now, key, value)?;
                    }
                }
                for (key, value) in fields {
                    now = change(&now, key, value.clone())?;
                }
                match (instructions, &self.instructions_key) {
                    (None, _) => now,
                    (Some(text), Some(key)) if self.format == RoleFormat::Toml => {
                        change(&now, key, Some(RoleValue::Text(text.into())))?
                    }
                    (Some(text), _) => now.with_body(text)?,
                }
            }
        };
        Ok(RolePlan {
            is_left: name.is_some_and(|it| it != self.stem(&path)),
            name: name.map(Into::into),
            start,
            now,
            path,
        })
    }

    /// Where the file of a role is once it has this `name`, if it gets one. If the name is in a key
    /// the file goes along if it was called the same and can be: some agents show a role by its key
    /// and start it by its file (decision-155).
    fn place(&self, start: &RoleStart, name: Option<&str>) -> PathBuf {
        let name = name.unwrap_or_default();
        let Some(role) = start.role() else {
            let ending = self.endings.first().map_or("", String::as_str);
            return start.folder().path.join(format!("{name}{ending}"));
        };
        let stays = |file: &Arc<RoleFile>| {
            self.name_key_of(file).is_some_and(|key| {
                let its = match file.value(key) {
                    Some(RoleValue::Text(its) | RoleValue::Other(its)) => its,
                    _ => return true,
                };
                its != self.stem(&role.path) || check_file_name(name).is_err()
            })
        };
        if name.is_empty() || role.file.as_ref().is_none_or(stays) {
            return role.path.clone();
        }
        let ending = &file_name(&role.path)[self.stem(&role.path).len()..];
        role.path.with_file_name(format!("{name}{ending}"))
    }

    /// Writes what was shown, where it was shown. Its path.
    ///
    /// # Errors
    /// As those of [`Self::create`], [`Self::rename`] and [`Self::save`]. [`RoleWriteError::Changed`]
    /// too if these rules are others than those it was made with, and it would be somewhere else.
    /// Only after [`RoleWriteError::Renamed`] something was done.
    pub fn carry_out(&self, plan: &RolePlan) -> Result<PathBuf, RoleWriteError> {
        let name = plan.name.as_deref();
        if self.place(&plan.start, name) != plan.path {
            return Err(RoleWriteError::Changed);
        }
        let (name, path) = (name.unwrap_or_default(), plan.path.clone());
        let RoleStart::Kept(folder, role) = &plan.start else {
            return self.create(plan.start.folder(), name, &plan.now);
        };
        if path == role.path {
            self.save(folder, role, &plan.now)?;
            return Ok(path);
        }
        let is_changed = role.file.as_deref() != Some(&plan.now);
        if is_changed {
            self.check_save(folder, role, &plan.now)?;
        }
        // The name first: it is what can be taken, and then nothing was done.
        self.rename_file(folder, role, &path)?;
        if is_changed {
            let mut role = role.clone();
            role.path = path.clone();
            let saved = self.save(folder, &role, &plan.now);
            saved.map_err(|error| RoleWriteError::Renamed(path.clone(), error.to_string()))?;
        }
        Ok(path)
    }
}

/// Nothing if it is no text.
fn file_name(path: &Path) -> &str {
    let name = path.file_name().and_then(|it| it.to_str());
    name.unwrap_or_default()
}

/// `file` with another value for `key`, which is said if it cannot be changed here.
fn change(
    file: &RoleFile,
    key: &str,
    value: Option<RoleValue>,
) -> Result<RoleFile, RoleWriteError> {
    let changed = file.changed(&[(key.into(), value)]);
    changed.map_err(|error| match error {
        RoleWriteError::ByHand(why) => by_hand(&format!("{key}: {why}")),
        error => error,
    })
}
