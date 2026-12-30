//! The roles an agent has: those in the folder of the user, and in those of each root of the
//! project (decision-128).
//!
//! A look only reads: it runs nothing and writes nothing, so it can be done in a folder that is
//! not trusted. What is in a project may have been written by somebody else, so a link that leads
//! out of it is not followed, and there is a limit to how much is looked at. The user's own
//! folder may have links to anywhere: many keep these files with others of theirs.
//!
//! What cannot be read is in the list too, with the reason.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use std::{fs, io};

use crate::platform::{self, open_in};
use crate::skills::SkillBeside;

use super::{LONGEST, RoleError, RoleFile, RoleFormat, RoleKeys, RoleValue};

/// How much is looked at in each folder: one with more is not kept for roles, and is somebody's
/// mistake or a trap. The user's has its own, so that a project cannot use them up.
const MOST_FILES: usize = 500;
/// Of anything, also what is no role.
const MOST_ENTRIES: usize = 5000;
/// All files together, in bytes: they are kept in memory.
const MOST_BYTES: u64 = 16 * 1024 * 1024;
/// The file of a skill, and how many of the names beside it are kept.
const SKILL_FILE: &str = "SKILL.md";
const MOST_BESIDE: usize = 5;
/// How many folders in each other.
const DEEPEST_FOLDER: usize = 8;

/// Where the roles of an agent are and what they are known by, as its plugin says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleRules {
    pub format: RoleFormat,
    /// Their folder in the user's, with `/`, and the last name of a folder of its own.
    pub user: Option<String>,
    /// The variable that has what goes before that last name, if it is set.
    pub user_variable: Option<String>,
    /// Their folders in a project. Of two with the same role, the first one's is taken for the
    /// one that is used, which was not tried with the tools yet.
    pub project: Vec<String>,
    pub id: RoleId,
    /// The key of the name.
    pub name_key: Option<String>,
    /// That of the instructions, in a format that has them in one.
    pub instructions_key: Option<String>,
    /// Those of the other parts that a form has.
    pub keys: RoleKeys,
    /// What every new file is given beside what is asked for, each a key with a text.
    pub new: Vec<(String, String)>,
    /// What joins the folders and the file in a path that is an id.
    pub path_separator: String,
    /// How the names of the files end, new ones as the first.
    pub endings: Vec<String>,
    /// Whether the user's role is used, and not the project's, when both have it.
    pub is_user_first: bool,
    /// The id of the option of a session whose values are roles, by which a chat takes one
    /// ([`crate::OptionId::Config`]). `None` if the plugin names none: then nothing is said when one
    /// is chosen there.
    pub session_option: Option<String>,
}

/// What an agent knows a role by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleId {
    Name,
    /// Where its file is in the folder, without its ending.
    Path,
    /// The name, or without one the path.
    NameOrPath,
}

/// The roles found in a look.
#[derive(Clone, Debug, PartialEq)]
pub struct RoleList {
    /// All that were looked in, the user's first.
    pub folders: Vec<RoleFolder>,
    rules: RoleRules,
}

/// A folder where an agent looks for roles.
#[derive(Clone, Debug, PartialEq)]
pub struct RoleFolder {
    /// The root of the project it is in. `None` for that of the user.
    pub root: Option<PathBuf>,
    /// As it is named, before links are followed.
    pub path: PathBuf,
    pub state: FolderState,
    /// Where it really is, if it was looked in.
    pub real: Option<PathBuf>,
    /// In the order of their paths, those directly in the folder first.
    pub roles: Vec<Role>,
}

/// What came of looking in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderState {
    NotThere,
    Looked,
    /// There may be more in it: why, for the user.
    InPart(String),
    /// It was not looked in: why.
    Wrong(String),
}

/// A role, or a file that is there for one and is wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct Role {
    /// Its file, or a folder that is wrong.
    pub path: PathBuf,
    /// What the agent knows it by. `None` if that is not known, so it is not used.
    pub id: Option<String>,
    /// `None` if it cannot be read.
    pub file: Option<Arc<RoleFile>>,
    /// What is wrong with it.
    pub problem: Option<RoleError>,
    /// What the agent may know it by, when it is not known here.
    may_be: MayBe,
    /// What was read, to not read the same again.
    stamp: Option<Stamp>,
}

/// Which id a role without one may have for its agent, which may read what is wrong here.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MayBe {
    /// None: it was read, and has no name.
    None,
    This(String),
    Any,
}

/// Whether the agent uses a role, of those that are listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleUse {
    /// It does, as far as could be read, and no folder that goes before leaves a doubt. Not said:
    /// a wrong file in the same folder may have the same id, or one beyond the limit there. Nor
    /// are the folders above the project looked in.
    Used,
    /// The one in this file has the same id and goes before. Most agents use only that one. Some
    /// join both, with its values over those of this one.
    Hidden(PathBuf),
    /// It is not known.
    Unclear(RoleDoubt),
}

/// Why it is not known whether a role is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleDoubt {
    /// The one in this file has the same id, and is in the same folder.
    Same(PathBuf),
    /// This goes before, and may be a role with the same id: it is wrong, as is said with it.
    Wrong(PathBuf),
    /// This folder goes before, and may have one with the same id: not all of it was looked at.
    NotWhole(PathBuf),
}

/// A file as it was when it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    /// Without links.
    real: PathBuf,
    /// Another program can set it to what it was.
    written: Option<SystemTime>,
    /// Which no program can, where the system has it.
    changed: Option<(i64, i64)>,
    made: Option<SystemTime>,
    length: u64,
}

impl Stamp {
    fn new(real: &Path, about: &fs::Metadata) -> Self {
        Self {
            real: real.to_path_buf(),
            written: about.modified().ok(),
            changed: platform::changed(about),
            made: about.created().ok(),
            length: about.len(),
        }
    }

    /// Whether the file is the one that was read when it was as `before`, as far as can be told.
    fn is_as(&self, before: &Self) -> bool {
        self.written.is_some() && self == before
    }
}

/// Where `path`, in the folder of the user, is: in `home`, or where a variable moves it, given with
/// its name and its value. That has what is before the last name of `path`.
///
/// # Errors
/// Why it is not known, for the user, with what is known of it.
fn place_of_user(
    path: &str,
    home: Option<&Path>,
    variable: Option<(&str, OsString)>,
) -> Result<PathBuf, (PathBuf, String)> {
    let path = Path::new(path);
    let moved = variable.filter(|(_, it)| !it.is_empty());
    match (moved, home.filter(|it| it.is_absolute())) {
        (Some((name, moved)), _) => {
            let place = Path::new(&moved).join(path.file_name().unwrap_or_default());
            match place.is_absolute() {
                true => Ok(place),
                // The agent would start from where it runs, or fail: there is no one place.
                false => Err((place, format!("{name} does not have a whole path"))),
            }
        }
        (None, Some(home)) => Ok(home.join(path)),
        (None, None) => Err((path.into(), "the folder of the user is not known".into())),
    }
}

/// The same of one of several, where a variable of this `name` has the folder of the first of `all`:
/// it moves those in that folder. One in another, as that of another agent, stays where it is.
/// `variable` is its value, or why that is not known.
///
/// # Errors
/// As [`place_of_user`].
pub(crate) fn place_among(
    path: &str,
    all: &[String],
    home: Option<&Path>,
    name: Option<&str>,
    variable: &Result<Option<OsString>, String>,
) -> Result<PathBuf, (PathBuf, String)> {
    let is_moved = all
        .first()
        .is_some_and(|it| Path::new(it).parent() == Path::new(path).parent());
    let Some(name) = name.filter(|_| is_moved) else {
        return place_of_user(path, home, None);
    };
    let variable = variable.clone().map_err(|why| (path.into(), why))?;
    place_of_user(path, home, variable.map(|it| (name, it)))
}

impl RoleRules {
    /// The folder of the user, if the agent has one: in `home`, or where `variable`, the value
    /// of [`Self::user_variable`] in the environment of the agent, moves it. One that is empty is
    /// as one that is not set.
    ///
    /// # Errors
    /// Why it is not known, for the user, with what is known of it.
    pub fn user_folder(
        &self,
        home: Option<&Path>,
        variable: Option<OsString>,
    ) -> Option<Result<PathBuf, (PathBuf, String)>> {
        let name = self.user_variable.as_deref().unwrap_or_default();
        let user = self.user.as_ref()?;
        Some(place_of_user(user, home, variable.map(|it| (name, it))))
    }

    /// How long the ending is that `name` has, the longest of those of a role. `None` if it has
    /// none, or nothing before it.
    pub(super) fn ending_of(&self, name: &str) -> Option<usize> {
        let endings = self.endings.iter().map(String::as_str);
        let its = endings.filter(|it| name.len() > it.len() && name.ends_with(it));
        its.map(str::len).max()
    }
}

impl RoleList {
    /// Looks in the folder of the `user` ([`RoleRules::user_folder`]) and in those of the `roots`
    /// of the project. What did not change since the look `before` is not read again. It waits for
    /// the disk: never on the UI thread.
    pub fn look(
        rules: &RoleRules,
        user: Option<Result<PathBuf, (PathBuf, String)>>,
        roots: &[PathBuf],
        before: Option<&Self>,
    ) -> Self {
        Self::look_in(rules, user, roots, before, None)
    }

    /// The same, or if `beside` is given a look for skills ([`crate::SkillList`]), which gets there
    /// what is beside the file of each. The user can have several folders.
    pub(crate) fn look_in(
        rules: &RoleRules,
        user: impl IntoIterator<Item = Result<PathBuf, (PathBuf, String)>>,
        roots: &[PathBuf],
        before: Option<&Self>,
        mut beside: Option<&mut HashMap<PathBuf, SkillBeside>>,
    ) -> Self {
        let before = before.filter(|it| it.rules == *rules);
        let mut look = |root: Option<&Path>, path: PathBuf| {
            let same = |it: &&RoleFolder| it.root.as_deref() == root && it.path == path;
            let before = before.and_then(|it| it.folders.iter().find(same));
            let known = before.iter().flat_map(|it| &it.roles);
            let mut walk = Walk {
                rules,
                root: None,
                known: known.map(|it| (&*it.path, it)).collect(),
                real: None,
                entries: MOST_ENTRIES,
                bytes: MOST_BYTES,
                roles: Vec::new(),
                more: None,
                beside: beside.as_deref_mut(),
            };
            let state = walk.start(root, &path);
            RoleFolder {
                root: root.map(Path::to_path_buf),
                path,
                state,
                real: walk.real,
                roles: walk.roles,
            }
        };
        let mut folders = Vec::new();
        folders.extend(user.into_iter().map(|user| match user {
            Ok(path) => look(None, path),
            Err((path, why)) => RoleFolder {
                root: None,
                path,
                state: FolderState::Wrong(why),
                real: None,
                roles: Vec::new(),
            },
        }));
        for root in roots {
            let its = rules.project.iter();
            folders.extend(its.map(|it| look(Some(root), root.join(it))));
        }
        Self {
            folders,
            rules: rules.clone(),
        }
    }

    /// The roles an agent has that works in `root`, one of those the look was given, or in none of
    /// them: the user's and those of that root, each with its folder and whether it is used. That
    /// is `None` for what is wrong.
    ///
    /// More is asked about a role of the project than about one of the user, so one is only said to
    /// be used if nothing that goes before it can be the one.
    pub fn of_root<'a>(
        &'a self,
        root: Option<&Path>,
    ) -> Vec<(&'a RoleFolder, &'a Role, Option<RoleUse>)> {
        let is_its = |it: &&RoleFolder| it.root.is_none() || it.root.as_deref() == root;
        let mut folders: Vec<_> = self.folders.iter().filter(is_its).collect();
        // One may be two of them, as when the project is the user's own folder. It counts as the
        // project's then: more is asked about those.
        folders.sort_by_key(|it| it.root.is_none());
        let mut seen = HashSet::new();
        folders.retain(|it| it.real.as_ref().is_none_or(|real| seen.insert(real)));
        // The first is the one whose roles are used. The others stay as they are.
        folders.sort_by_key(|it| it.root.is_none() != self.rules.is_user_first);
        let all = folders.iter().enumerate();
        let all = all.flat_map(|(rank, folder)| folder.roles.iter().map(move |it| (rank, it)));
        // The first two of each id.
        let mut best: HashMap<&str, (usize, &Role, Option<&Role>)> = HashMap::new();
        for (rank, role) in all {
            let Some(id) = &role.id else { continue };
            match best.get_mut(&**id) {
                None => drop(best.insert(id, (rank, role, None))),
                Some((first, _, second)) if *first == rank => drop(second.get_or_insert(role)),
                Some(_) => {}
            }
        }
        // Nothing is known of a project that was not looked at.
        let is_unknown = |root: &&Path| {
            let has_some = !self.rules.project.is_empty();
            has_some
                && self
                    .folders
                    .iter()
                    .all(|it| it.root.as_deref() != Some(root))
        };
        let unknown = root.filter(is_unknown);
        let unknown = unknown.map(|root| RoleDoubt::NotWhole(root.to_path_buf()));
        let mut all = Vec::new();
        for (rank, folder) in folders.iter().enumerate() {
            for role in &folder.roles {
                let its = role.id.as_deref().map(|id| {
                    let (first, one, other) = best[id];
                    if first != rank {
                        return RoleUse::Hidden(one.path.clone());
                    }
                    let before = &folders[..rank];
                    let doubt = before.iter().find_map(|it| it.doubt(id));
                    let doubt = doubt.or_else(|| {
                        let other = if std::ptr::eq(one, role) { other? } else { one };
                        Some(RoleDoubt::Same(other.path.clone()))
                    });
                    let doubt = doubt.or_else(|| unknown.clone());
                    doubt.map_or(RoleUse::Used, RoleUse::Unclear)
                });
                all.push((*folder, role, its));
            }
        }
        all
    }
}

impl Role {
    /// When its file changed last, if it was read and as the system says it: also one that was put
    /// in its place with the time it had before.
    pub fn changed(&self) -> Option<SystemTime> {
        let stamp = self.stamp.as_ref()?;
        let changed = stamp.changed.and_then(|(seconds, more)| {
            let since = Duration::new(seconds.try_into().ok()?, more.try_into().ok()?);
            SystemTime::UNIX_EPOCH.checked_add(since)
        });
        stamp.written.max(changed)
    }
}

impl RoleList {
    /// Why an agent that works in `root` may have a role with this `id` though none is listed, and
    /// whether that is in the project, which is looked at first.
    pub fn unlisted(&self, root: &Path, id: &str) -> Option<(RoleDoubt, bool)> {
        let (own, all): (Vec<_>, Vec<_>) = self.folders.iter().partition(|it| it.root.is_none());
        let its = all.iter().filter(|it| it.root.as_deref() == Some(root));
        let mut both = its.chain(&own);
        both.find_map(|it| Some((it.doubt(id)?, it.root.is_some())))
    }
}

impl RoleList {
    /// Whether what is at `path`, or will be, is in a folder where the agent looks, with a name of a
    /// role. Two folders can be one, by a link. It waits for the disk.
    pub fn has_place_for(&self, path: &Path) -> bool {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        let real = folder.canonicalize().ok();
        let is_in = |it: &RoleFolder| {
            let its = it.real.as_ref().zip(real.as_ref());
            folder.starts_with(&it.path) || its.is_some_and(|(its, real)| real.starts_with(its))
        };
        let is_named = self.rules.ending_of(&name.to_string_lossy()).is_some();
        is_named && self.folders.iter().any(is_in)
    }

    /// Whether the agent reads the file at `path`: there, or by a link in one of its folders. It waits
    /// for the disk.
    pub fn reads(&self, path: &Path) -> bool {
        let Ok(real) = path.canonicalize() else {
            return false;
        };
        let mut roles = self.folders.iter().flat_map(|it| &it.roles);
        self.has_place_for(path)
            || roles.any(|it| it.path.canonicalize().is_ok_and(|its| its == real))
    }
}

impl RoleFolder {
    /// Why it may have a role with this `id`, though none is listed.
    pub fn doubt(&self, id: &str) -> Option<RoleDoubt> {
        let may_be = |it: &&Role| match &it.may_be {
            MayBe::None => false,
            MayBe::This(its) => its == id,
            MayBe::Any => true,
        };
        match (&self.state, self.roles.iter().find(may_be)) {
            (_, Some(role)) => Some(RoleDoubt::Wrong(role.path.clone())),
            (FolderState::InPart(_) | FolderState::Wrong(_), None) => {
                Some(RoleDoubt::NotWhole(self.path.clone()))
            }
            (FolderState::NotThere | FolderState::Looked, None) => None,
        }
    }
}

/// A look in one folder.
struct Walk<'a> {
    rules: &'a RoleRules,
    /// Where it has to stay in, without links. `None` for the user's folder.
    root: Option<PathBuf>,
    /// The folder, in the same way.
    real: Option<PathBuf>,
    /// What was there the last time.
    known: HashMap<&'a Path, &'a Role>,
    /// How many entries and bytes may still be looked at.
    entries: usize,
    bytes: u64,
    roles: Vec<Role>,
    /// Why there may be more than was found.
    more: Option<String>,
    /// In a look for skills, what is beside the file of each.
    beside: Option<&'a mut HashMap<PathBuf, SkillBeside>>,
}

/// How a file in AppleDouble begins: what macOS knows of `name.md` is in one, `._name.md`, on a disk
/// that has no other place for it, as exFAT.
const APPLE_DOUBLE: [u8; 4] = [0x00, 0x05, 0x16, 0x07];

pub(super) const LEADS_OUT: &str = "is not read: a link leads out of the project";

impl Walk<'_> {
    fn start(&mut self, root: Option<&Path>, path: &Path) -> FolderState {
        let real = |path: &Path| match path.canonicalize() {
            Ok(real) => Ok(real),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(FolderState::NotThere),
            Err(error) => Err(FolderState::Wrong(cannot(&error))),
        };
        let found = root.map(real).transpose().and_then(|root| {
            self.root = root;
            real(path)
        });
        let folder = match found {
            Ok(folder) => folder,
            Err(state) => return state,
        };
        if self.leads_out(&folder) {
            return FolderState::Wrong(LEADS_OUT.into());
        }
        match folder.symlink_metadata() {
            Ok(about) if about.is_dir() => {}
            Ok(_) => return FolderState::Wrong("is not a folder".into()),
            Err(error) => return FolderState::Wrong(cannot(&error)),
        }
        self.real = Some(folder.clone());
        let looked = match self.beside.is_some() {
            true => self.skills(path, &folder),
            false => self.folder(path, &[], &mut vec![folder]),
        };
        if let Err(error) = looked {
            return FolderState::Wrong(cannot(&error));
        }
        match self.more.take() {
            Some(why) => FolderState::InPart(why),
            None => FolderState::Looked,
        }
    }

    fn leads_out(&self, real: &Path) -> bool {
        let root = self.root.as_ref();
        root.is_some_and(|root| !real.starts_with(root))
    }

    fn is_full(&self) -> bool {
        self.entries == 0 || self.roles.len() >= MOST_FILES
    }

    fn note_more(&mut self, why: String) {
        self.more.get_or_insert(why);
    }

    /// What is in the folder `here`, in order. Each counts for how much may be looked at.
    fn names_in(&mut self, here: &Path) -> io::Result<Vec<OsString>> {
        let mut all = Vec::new();
        for entry in fs::read_dir(here)? {
            if self.entries == 0 {
                self.note_more(format!(
                    "it has more than {MOST_ENTRIES} files and folders: some were not looked at"
                ));
                break;
            }
            self.entries -= 1;
            all.push(entry?.file_name());
        }
        all.sort();
        Ok(all)
    }

    /// Where `path` leads, if it is a link, and what is there. The folder it is in has none before
    /// it. `None` if it leads out of the project: what it leads to is not even looked at.
    fn reach(&self, path: PathBuf) -> Option<(PathBuf, io::Result<fs::Metadata>)> {
        let about = path.symlink_metadata();
        if !about.as_ref().is_ok_and(fs::Metadata::is_symlink) {
            return Some((path, about));
        }
        match path.canonicalize() {
            Ok(target) if self.leads_out(&target) => None,
            Ok(target) => Some((target.clone(), target.symlink_metadata())),
            Err(error) => Some((path, Err(error))),
        }
    }

    /// Looks for the file of a skill in each folder that is in the one at `path`, which is `here`, and
    /// no further.
    fn skills(&mut self, path: &Path, here: &Path) -> io::Result<()> {
        for name in self.names_in(here)? {
            let (at, stem) = (path.join(&name), name.to_str());
            match self.reach(here.join(&name)) {
                Some((real, Ok(about))) if about.is_dir() => {
                    self.skill(at.join(SKILL_FILE), &real, stem);
                }
                Some((_, Ok(_))) => {}
                Some((_, Err(error))) => self.not_reached(at, &error, &[], stem),
                None => self.not_taken(at, LEADS_OUT, stem),
            }
        }
        Ok(())
    }

    /// Reads the file of a skill at `path`, in the folder `here`, which is called `stem`.
    fn skill(&mut self, path: PathBuf, here: &Path, stem: Option<&str>) {
        let file = here.join(SKILL_FILE);
        // Not a skill: others are kept in it, or it was left there.
        let is_none = file.symlink_metadata();
        if is_none.is_err_and(|it| it.kind() == io::ErrorKind::NotFound) {
            return;
        }
        let (real, about) = match self.reach(file) {
            Some((real, Ok(about))) if about.is_file() => (real, about),
            Some((_, Ok(_))) => return self.not_taken(path, "is not a file", stem),
            Some((_, Err(error))) => return self.not_reached(path, &error, &[], stem),
            None => return self.not_taken(path, LEADS_OUT, stem),
        };
        let mut others = match self.names_in(here) {
            Ok(others) => others,
            Err(error) => return self.not_reached(path, &error, &[], stem),
        };
        others.retain(|it| it != SKILL_FILE);
        let names = others.iter().take(MOST_BESIDE);
        let beside = SkillBeside {
            names: names.map(|it| it.to_string_lossy().into_owned()).collect(),
            count: others.len(),
        };
        if let Some(all) = &mut self.beside {
            all.insert(path.clone(), beside);
        }
        self.file(path, &real, &about, &[], stem);
    }

    fn not_taken(&mut self, path: PathBuf, why: &str, stem: Option<&str>) {
        let may_be = self.may_be(&[], stem);
        self.wrong(path, RoleError::new(why), may_be);
    }

    /// Looks in the folder at `path`, the last one of `way`, which has the real path of each that
    /// was gone through. `names` are those from the first to it.
    fn folder(&mut self, path: &Path, names: &[String], way: &mut Vec<PathBuf>) -> io::Result<()> {
        let here = way.last().expect("it is in it").clone();
        let mut folders = Vec::new();
        for name in self.names_in(&here)? {
            let at = path.join(&name);
            let shown = name.to_string_lossy();
            let ending = self.rules.ending_of(&shown);
            let Some((real, about)) = self.reach(here.join(&name)) else {
                self.wrong(at, RoleError::new(LEADS_OUT), MayBe::Any);
                continue;
            };
            // An id has no signs in the place of what is not Unicode.
            let stem = ending.and_then(|it| name.to_str()?.get(..name.len() - it));
            match about {
                // What a repository keeps for itself: thousands of files, and no role.
                Ok(about) if about.is_dir() && name != ".git" => {
                    folders.push((at, shown.into_owned(), real));
                }
                Ok(about) if about.is_file() => {
                    if ending.is_some() && !(shown.starts_with("._") && self.is_apples(&real)) {
                        self.file(at, &real, &about, names, stem);
                    }
                }
                Ok(about) if about.is_dir() => {}
                Ok(_) if ending.is_some() => {
                    let may_be = self.may_be(names, stem);
                    self.wrong(at, RoleError::new("is not a file"), may_be);
                }
                Err(error) if ending.is_some() => self.not_reached(at, &error, names, stem),
                Ok(_) | Err(_) => {}
            }
        }
        for (at, name, real) in folders {
            if self.is_full() {
                self.note_more("it has too many files: some folders were not looked in".into());
                break;
            }
            if way.iter().any(|it| it.starts_with(&real)) {
                let message = "is not looked in: it is a link to a folder that it is in";
                self.wrong(at, RoleError::new(message), MayBe::Any);
                continue;
            }
            if way.len() > DEEPEST_FOLDER {
                self.note_more(format!(
                    "folders more than {DEEPEST_FOLDER} deep are not looked in"
                ));
                continue;
            }
            way.push(real);
            let names = [names, &[name]].concat();
            if let Err(error) = self.folder(&at, &names, way) {
                self.wrong(at, RoleError::new(cannot(&error)), MayBe::Any);
            }
            way.pop();
        }
        Ok(())
    }

    /// The folder that the file `real` is opened from, and where it is in that: no link is to be
    /// followed on the way any more, as none was left.
    fn place<'a>(&'a self, real: &'a Path) -> Option<(&'a Path, &'a Path)> {
        let from = self.root.as_deref().or(real.parent())?;
        Some((from, real.strip_prefix(from).ok()?))
    }

    /// Whether macOS made the file `real`, on whatever system it is seen now. By what is in it: a
    /// project could give a role a name that is passed over, and its agent would read it. These
    /// bytes can be written by hand too, but before them there is no header, and they are no TOML:
    /// only an agent that takes any text for a role would have one.
    fn is_apples(&self, real: &Path) -> bool {
        let file = self.place(real).map(|(from, inside)| open_in(from, inside));
        let mut start = [0; APPLE_DOUBLE.len()];
        // One that cannot be read is listed, with why.
        file.is_some_and(|it| it.and_then(|mut it| it.read_exact(&mut start)).is_ok())
            && start == APPLE_DOUBLE
    }

    /// Whether one more can be listed. If not, it is noted.
    fn has_room(&mut self) -> bool {
        let has_room = self.roles.len() < MOST_FILES;
        if !has_room {
            self.note_more(format!(
                "it has more than {MOST_FILES} files: the others are not listed"
            ));
        }
        has_room
    }

    /// The id of the file `stem` in the folders `names`, for an agent that goes by its path.
    fn path_id(&self, names: &[String], stem: &str) -> String {
        let names: Vec<&str> = names.iter().map(String::as_str).chain([stem]).collect();
        names.join(&self.rules.path_separator)
    }

    /// What the agent may know a file by that cannot be read here.
    fn may_be(&self, names: &[String], stem: Option<&str>) -> MayBe {
        match (self.rules.id, stem) {
            (RoleId::Path, Some(stem)) => MayBe::This(self.path_id(names, stem)),
            _ => MayBe::Any,
        }
    }

    fn not_reached(
        &mut self,
        path: PathBuf,
        error: &io::Error,
        names: &[String],
        stem: Option<&str>,
    ) {
        let may_be = match error.kind() {
            // There is nothing for the agent either.
            io::ErrorKind::NotFound => MayBe::None,
            _ => self.may_be(names, stem),
        };
        self.wrong(path, RoleError::new(cannot(error)), may_be);
    }

    fn wrong(&mut self, path: PathBuf, problem: RoleError, may_be: MayBe) {
        if self.has_room() {
            self.roles.push(Role {
                path,
                id: None,
                file: None,
                problem: Some(problem),
                may_be,
                stamp: None,
            });
        }
    }

    /// Reads the file at `path`, which is `real`. `stem` is its name without the ending, and
    /// `names` those of the folders it is in.
    fn file(
        &mut self,
        path: PathBuf,
        real: &Path,
        about: &fs::Metadata,
        names: &[String],
        stem: Option<&str>,
    ) {
        if !self.has_room() {
            return;
        }
        if about.len() > LONGEST {
            return self.wrong(path, super::too_long(), self.may_be(names, stem));
        }
        let Some(left) = self.bytes.checked_sub(about.len()) else {
            let most = MOST_BYTES / 1024 / 1024;
            let message = format!("is not read: the files here have more than {most} MB together");
            return self.wrong(path, RoleError::new(message), self.may_be(names, stem));
        };
        self.bytes = left;
        let stamp = Stamp::new(real, about);
        let known = self.known.get(&*path);
        let known = known.filter(|it| it.stamp.as_ref().is_some_and(|it| stamp.is_as(it)));
        if let Some(known) = known {
            self.roles.push((*known).clone());
            return;
        }
        let Some((from, inside)) = self.place(real) else {
            return self.wrong(path, RoleError::new("is not a file"), MayBe::Any);
        };
        let file = RoleFile::read_in(from, inside, self.rules.format);
        let (id, file, problem, may_be) = match file {
            Err(problem) => (None, None, Some(problem), self.may_be(names, stem)),
            Ok(file) => match self.id(&file, names, stem) {
                Ok(id) => (Some(id), Some(Arc::new(file)), None, MayBe::None),
                Err((why, may_be)) => (None, Some(Arc::new(file)), Some(why), may_be),
            },
        };
        // One that could not be read is tried again: that can change with nothing in the file.
        let is_read = file.is_some() || problem.as_ref().is_some_and(|it| it.line.is_some());
        self.roles.push(Role {
            path,
            id,
            file,
            problem,
            may_be,
            stamp: is_read.then_some(stamp),
        });
    }

    fn id(
        &self,
        file: &RoleFile,
        names: &[String],
        stem: Option<&str>,
    ) -> Result<String, (RoleError, MayBe)> {
        let key = self.rules.name_key.as_deref().unwrap_or("name");
        let line = |file: &RoleFile| {
            let field = file.fields().iter().find(|it| it.key == key)?;
            let at = field.at.as_ref()?;
            Some(super::line_of(file.text().as_bytes(), at.start))
        };
        let name = match file.value(key) {
            Some(RoleValue::Text(name)) => Some(name).filter(|it| !it.trim().is_empty()),
            // A number is one as it is written.
            Some(RoleValue::Other(name)) => Some(name),
            None | Some(RoleValue::Empty) => None,
            Some(_) if self.rules.id == RoleId::Path => None,
            Some(_) => {
                let message = format!("has a {key} that is not a text");
                let line = line(file);
                return Err((RoleError { message, line }, MayBe::Any));
            }
        };
        match (self.rules.id, name) {
            (RoleId::Name | RoleId::NameOrPath, Some(name)) => return Ok(name.clone()),
            (RoleId::Name, None) => {
                let message = format!("has no {key}, which the agent knows it by");
                let line = line(file);
                return Err((RoleError { message, line }, MayBe::None));
            }
            (RoleId::Path | RoleId::NameOrPath, _) => {}
        }
        let odd = || (RoleError::new("has a name that is not Unicode"), MayBe::Any);
        Ok(self.path_id(names, stem.ok_or_else(odd)?))
    }
}

fn cannot(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "is not there: a link leads nowhere, or it went".into(),
        _ => format!("cannot be read: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_only_the_same_if_nothing_says_otherwise() {
        let time = |seconds| Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds));
        let before = Stamp {
            real: "/a".into(),
            written: time(1),
            changed: Some((1, 0)),
            made: time(1),
            length: 1,
        };
        assert!(before.clone().is_as(&before));
        let others = [
            Stamp {
                real: "/b".into(),
                ..before.clone()
            },
            Stamp {
                written: time(2),
                ..before.clone()
            },
            Stamp {
                changed: Some((1, 1)),
                ..before.clone()
            },
            Stamp {
                made: time(2),
                ..before.clone()
            },
            Stamp {
                length: 2,
                ..before.clone()
            },
        ];
        for other in others {
            assert!(!other.is_as(&before), "{other:?}");
        }
        // Where the system does not say when it was written, it is always read.
        let unknown = Stamp {
            written: None,
            ..before
        };
        assert!(!unknown.clone().is_as(&unknown));
    }
}
