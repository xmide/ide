//! Earlier versions of files, kept by the IDE itself: what a file had each time it was
//! saved or changed, whether or not it is in a repository.
//!
//! Each file has a folder of its own in the history's, named after a hash of its path, with
//! a file for each version, named after the moment it is of and what it came from, and one
//! that says whose they are:
//!
//! ```text
//! history/0f3a…/of                     the machine, if it is another, and the path
//! history/0f3a…/1766631600000-saved    a version: its text, with \n as line breaks
//! history/0f3a…/1766631712345-changed
//! ```
//!
//! The history has what the files have, secrets included, so only the user can look in it.
//! Everything here waits for the disk: it is to be called from a background thread, and
//! changed by one at a time.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs, io};

use crate::{platform, session::path_hash};

/// Environment variable that names the history folder, in place of the user's own.
pub const HISTORY_DIR_VARIABLE: &str = "XMIDE_HISTORY_DIR";

/// Texts with more bytes than this are not kept.
pub const MAX_VERSION_SIZE: u64 = 2 * 1024 * 1024;

/// The file that says whose the versions of a folder are.
const OF: &str = "of";

/// How much of the size that is allowed is left when it is passed, in hundredths: old
/// versions are not looked for again with the next one.
const LEFT: u64 = 90;

/// How many versions of a file are kept, and what part of the size that is allowed they can
/// take: one that is written all the time does not push out those of the others.
const MAX_VERSIONS: usize = 200;
const SHARE: u64 = 10;

/// A version that comes from the same as the one before it, and this soon after, takes its
/// place: in milliseconds.
const MERGED: u64 = 10_000;

/// What the name of a file that is being written starts with.
pub(crate) const PART: &str = "part-";

/// How old such a file is when whoever wrote it is surely gone.
const PART_AGE: Duration = Duration::from_secs(60 * 60);

/// The folder the history is kept in: the one [`HISTORY_DIR_VARIABLE`] names, or
/// `xmide/history` in the user's data folder. `None` if the system has no such folder.
pub fn history_dir() -> Option<PathBuf> {
    match env::var_os(HISTORY_DIR_VARIABLE) {
        Some(folder) if !folder.is_empty() => Some(PathBuf::from(folder)),
        _ => Some(platform::user_data_dir()?.join("xmide").join("history")),
    }
}

/// Whose a version is: a file of this machine, or of the one named.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HistoryFile {
    pub machine: Option<String>,
    pub path: PathBuf,
}

/// What a version came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionKind {
    /// What the file had before a change, where no version had it.
    Before,
    /// It was saved in the IDE.
    Saved,
    /// Another program wrote it.
    Changed,
}

impl VersionKind {
    const ALL: [Self; 3] = [Self::Before, Self::Saved, Self::Changed];

    fn name(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::Saved => "saved",
            Self::Changed => "changed",
        }
    }
}

/// One version of a file, without its text: see [`History::text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    /// When it was kept, in milliseconds since 1970: no other of the file has the same.
    pub at: u64,
    pub kind: VersionKind,
}

impl Version {
    fn named(name: &str) -> Option<Self> {
        let (at, kind) = name.split_once('-')?;
        let kind = VersionKind::ALL.into_iter().find(|it| it.name() == kind)?;
        let at = at.parse().ok()?;
        Some(Self { at, kind })
    }

    fn name(self) -> String {
        // With as many figures always, the names are in the order of time.
        format!("{:013}-{}", self.at, self.kind.name())
    }

    pub fn time(self) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(self.at)
    }
}

/// How much is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryLimits {
    /// Versions older than this go.
    pub age: Duration,
    /// When all the texts have more bytes than this, the oldest go.
    pub size: u64,
}

/// The versions kept in a folder.
pub struct History {
    folder: PathBuf,
    /// How many bytes all the texts have, once they were counted.
    size: Option<u64>,
}

impl History {
    /// The history in `folder`, which is made when there is something to keep.
    pub fn new(folder: PathBuf) -> Self {
        Self { folder, size: None }
    }

    /// The file with its path as the system spells it: two names of the same file have the
    /// same history.
    pub fn real(of: &HistoryFile) -> HistoryFile {
        spelled_once(of)
    }

    /// The versions of a file, the newest first.
    pub fn versions(&self, of: &HistoryFile) -> Vec<Version> {
        let of = spelled_once(of);
        let folder = self.folder_of(&of);
        match whose_is(&folder) == Some(whose(&of)) {
            true => versions_in(&folder),
            false => Vec::new(),
        }
    }

    /// The text of a version of a file.
    ///
    /// # Errors
    /// If it cannot be read: it can have been deleted for its age.
    pub fn text(&self, of: &HistoryFile, version: Version) -> io::Result<String> {
        fs::read_to_string(self.folder_of(&spelled_once(of)).join(version.name()))
    }

    /// Keeps `text` as what the file has at `now`, and deletes what is over `limits`. Not if
    /// its newest version has the same text; one from before a change, not if any has. A
    /// text that is too big is not kept, nor is a file of the history itself. Says whether
    /// it was kept.
    ///
    /// # Errors
    /// If it could not be written.
    pub fn keep(
        &mut self,
        of: &HistoryFile,
        text: &str,
        kind: VersionKind,
        now: SystemTime,
        limits: HistoryLimits,
    ) -> io::Result<bool> {
        let of = spelled_once(of);
        if text.len() as u64 > MAX_VERSION_SIZE {
            return Ok(false);
        }
        platform::create_private_dir(&self.folder)?;
        let own = fs::canonicalize(&self.folder)?;
        if of.machine.is_none() && of.path.starts_with(own) {
            return Ok(false);
        }
        let folder = self.folder_of(&of);
        fs::create_dir_all(&folder)?;
        match whose_is(&folder) {
            // Of another file with the same hash, which was there first.
            Some(other) if other != whose(&of) => return Ok(false),
            Some(_) => {}
            None => write_whole(&folder, OF, &whose(&of))?,
        }

        let text = text.replace("\r\n", "\n");
        let has_it = |version: &Version| {
            let file = folder.join(version.name());
            size_of(&file) == text.len() as u64
                && fs::read_to_string(file).is_ok_and(|its| its == text)
        };
        let versions = versions_in(&folder);
        let newest = versions.first().copied();
        if kind == VersionKind::Before {
            if versions.iter().any(has_it) {
                return Ok(false);
            }
        } else if let Some(newest) = newest.filter(has_it) {
            // Seen changed on disk before the save that did it was told.
            if (newest.kind, kind) == (VersionKind::Changed, VersionKind::Saved) {
                let saved = Version { kind, ..newest };
                fs::rename(folder.join(newest.name()), folder.join(saved.name()))?;
            }
            return Ok(false);
        }

        let at = millis(now);
        let is_close = |newest: &Version| {
            newest.kind == kind
                && kind != VersionKind::Before
                && at.checked_sub(newest.at).is_some_and(|gap| gap < MERGED)
        };
        // After the newest, also when the clock was set back.
        let after = newest.map_or(at, |newest| at.max(newest.at + 1));
        let version = newest.filter(is_close);
        let version = version.unwrap_or(Version { at: after, kind });
        let replaced = size_of(&folder.join(version.name()));
        let size = self.size().saturating_sub(replaced) + text.len() as u64;
        write_whole(&folder, &version.name(), &text)?;
        // Another IDE can have written some of those, which were not counted here.
        let size = size.saturating_sub(thin(&folder, limits.size / SHARE));
        self.size = Some(size);
        if size > limits.size {
            self.clean(now, limits);
        }
        Ok(true)
    }

    /// Files, or folders with all that is in them, went from the first name of each of `renames`
    /// to the second, one after another: the versions go on with the new names, with those
    /// that these had. What cannot be moved stays with its old name.
    pub fn rename(&mut self, renames: &[(HistoryFile, HistoryFile)]) {
        // Every file that has versions is asked for its name, and only once.
        let mut files = Vec::new();
        for folder in folders_in(&self.folder) {
            let its = whose_is(&folder).unwrap_or_default();
            let Some((machine, path)) = its.split_once('\n') else {
                continue;
            };
            let of = HistoryFile {
                machine: (!machine.is_empty()).then(|| machine.to_owned()),
                path: path.into(),
            };
            // Not one with a name that cannot be written as it is.
            if self.folder_of(&of) == folder {
                files.push(of);
            }
        }
        for (from, to) in renames {
            let (from, to) = (named_in_folder(from), named_in_folder(to));
            if from == to {
                continue;
            }
            let mut came = HashSet::new();
            files.retain(|file| {
                let inside = file.path.strip_prefix(&from.path).ok();
                let Some(inside) = inside.filter(|_| file.machine == from.machine) else {
                    return true;
                };
                let path = match inside.as_os_str().is_empty() {
                    true => to.path.clone(),
                    false => to.path.join(inside),
                };
                let machine = to.machine.clone();
                let of = HistoryFile { machine, path };
                let moved = move_versions(&self.folder_of(file), &self.folder_of(&of), &whose(&of));
                if moved.is_err() {
                    return true;
                }
                came.insert(of);
                false
            });
            files.retain(|file| !came.contains(file));
            files.extend(came);
        }
    }

    /// Deletes what is over `limits` at `now`: the versions that are too old and, if the
    /// rest is still too much, the oldest.
    pub fn clean(&mut self, now: SystemTime, limits: HistoryLimits) {
        let age = u64::try_from(limits.age.as_millis()).unwrap_or(u64::MAX);
        let oldest = millis(now).saturating_sub(age);
        let mut all = Vec::new();
        for folder in folders_in(&self.folder) {
            all.extend(versions_in(&folder).into_iter().map(|version| {
                let file = folder.join(version.name());
                (version.at, size_of(&file), file)
            }));
        }
        all.sort_unstable();
        let mut size: u64 = all.iter().map(|(_, size, _)| size).sum();
        let is_too_much = size > limits.size;
        for (at, its_size, file) in all {
            let is_over = is_too_much && size > limits.size.saturating_mul(LEFT) / 100;
            if at >= oldest && !is_over {
                break;
            }
            if is_gone(&file) {
                size -= its_size;
            }
        }
        self.size = Some(size);
        for folder in folders_in(&self.folder) {
            remove_leftovers(&folder, now);
            if versions_in(&folder).is_empty() {
                // Only what is known to be in it: anything else keeps the folder.
                let _ = fs::remove_file(folder.join(OF));
                let _ = fs::remove_dir(folder);
            }
        }
    }

    fn size(&mut self) -> u64 {
        let folder = &self.folder;
        *self.size.get_or_insert_with(|| {
            let sizes = folders_in(folder).into_iter().map(|folder| -> u64 {
                let versions = versions_in(&folder).into_iter();
                versions.map(|it| size_of(&folder.join(it.name()))).sum()
            });
            sizes.sum()
        })
    }

    fn folder_of(&self, of: &HistoryFile) -> PathBuf {
        let hash = path_hash(of.machine.as_deref(), &of.path);
        self.folder.join(format!("{hash:016x}"))
    }
}

/// Milliseconds since 1970.
fn millis(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

/// The file as the system spells its path, so that it has one history however it was
/// reached. One that is gone, by the folder it was in. Of another machine, as it is given.
fn spelled_once(of: &HistoryFile) -> HistoryFile {
    let mut of = of.clone();
    if of.machine.is_none() {
        let in_folder =
            |path: &Path| Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?));
        let real = fs::canonicalize(&of.path)
            .ok()
            .or_else(|| in_folder(&of.path));
        of.path = real.unwrap_or(of.path);
    }
    of
}

/// The file with the folder it is in as the system spells it, and its own name as it is given:
/// for a name that a file had, or has now.
fn named_in_folder(of: &HistoryFile) -> HistoryFile {
    let mut of = of.clone();
    let folder = of.path.parent().filter(|_| of.machine.is_none());
    let folder = folder.and_then(|folder| folder.canonicalize().ok());
    if let Some((folder, name)) = folder.zip(of.path.file_name()) {
        of.path = folder.join(name);
    }
    of
}

/// The versions in the folder `from` go to the folder `to`, and are of `whose` from now on. At
/// every moment what is in each is of who it says.
fn move_versions(from: &Path, to: &Path, whose: &str) -> io::Result<()> {
    fs::create_dir_all(to)?;
    match whose_is(to) {
        Some(other) if other != whose => {
            return Err(io::Error::other("another file has the same hash"));
        }
        Some(_) => {}
        None => write_whole(to, OF, whose)?,
    }
    // The oldest first, for those of the same moment to stay in order.
    for version in versions_in(from).into_iter().rev() {
        let mut free = version;
        while versions_in(to).iter().any(|it| it.at == free.at) {
            free.at += 1;
        }
        fs::rename(from.join(version.name()), to.join(free.name()))?;
    }
    fs::remove_file(from.join(OF))?;
    // Not with something else in it.
    let _ = fs::remove_dir(from);
    Ok(())
}

/// The bytes of a file, 0 if it is not there.
fn size_of(file: &Path) -> u64 {
    fs::metadata(file).map_or(0, |it| it.len())
}

/// Deletes a file. Whether it is gone: another IDE can have deleted it first.
fn is_gone(file: &Path) -> bool {
    match fs::remove_file(file) {
        Ok(()) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

/// Writes a file of `folder` for the user only, which has its name when it is whole. Several of
/// the IDE can be at it, each with a part of its own.
pub(crate) fn write_whole(folder: &Path, name: &str, text: &str) -> io::Result<()> {
    let part = folder.join(format!("{PART}{}", std::process::id()));
    let written = platform::write_private(&part, text);
    let written = written.and_then(|()| fs::rename(&part, folder.join(name)));
    if written.is_err() {
        let _ = fs::remove_file(part);
    }
    written
}

/// Deletes what was being written in `folder` when an IDE ended.
pub(crate) fn remove_leftovers(folder: &Path, now: SystemTime) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let is_part = entry.file_name().to_string_lossy().starts_with(PART);
        let written = entry.metadata().and_then(|it| it.modified()).ok();
        let age = written.and_then(|at| now.duration_since(at).ok());
        if is_part && age.is_some_and(|age| age > PART_AGE) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Deletes versions in the folder of a file while they are too many or take more than
/// `share`. Not the oldest, but those whose neighbours are close for how long ago they are:
/// what is left is dense in the last minutes and sparse in the last weeks. The newest always
/// stays. Says how many bytes went.
fn thin(folder: &Path, share: u64) -> u64 {
    let versions = versions_in(folder).into_iter();
    let mut versions: Vec<_> = versions
        .map(|it| (it, size_of(&folder.join(it.name()))))
        .collect();
    let mut size: u64 = versions.iter().map(|(_, size)| size).sum();
    let mut gone = 0;
    while versions.len() > 1 && (versions.len() > MAX_VERSIONS || size > share) {
        let at = |index: usize| versions[index].0.at;
        // How far apart its neighbours are, for its age, as a fraction.
        let sparseness = |index: &usize| {
            let (gap, age) = (at(index - 1) - at(index + 1), at(0) - at(*index));
            (u128::from(gap) << 32) / u128::from(age.max(1))
        };
        let least = (1..versions.len() - 1).min_by_key(sparseness).unwrap_or(1);
        let (version, its_size) = versions.remove(least);
        if is_gone(&folder.join(version.name())) {
            gone += its_size;
        }
        size -= its_size;
    }
    gone
}

/// What says whose the versions of a folder are.
fn whose(of: &HistoryFile) -> String {
    let machine = of.machine.as_deref().unwrap_or_default();
    format!("{machine}\n{}", of.path.display())
}

/// Whose the versions in `folder` are, as [`whose`] says it. `None` if nothing does: it is
/// new, or the IDE that made it ended before it was written.
fn whose_is(folder: &Path) -> Option<String> {
    let its = fs::read_to_string(folder.join(OF)).ok()?;
    (!its.is_empty()).then_some(its)
}

/// The folders with the versions of a file each, which are known by their names.
fn folders_in(history: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(history).into_iter().flatten().flatten();
    let is_hash = |name: &str| name.len() == 16 && name.bytes().all(|it| it.is_ascii_hexdigit());
    let folders = entries.filter(|entry| {
        let is_folder = entry.file_type().is_ok_and(|it| it.is_dir());
        is_folder && entry.file_name().to_str().is_some_and(is_hash)
    });
    folders.map(|entry| entry.path()).collect()
}

/// The versions in the folder of a file, the newest first.
fn versions_in(folder: &Path) -> Vec<Version> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let names = entries.map(|entry| entry.file_name());
    let versions = names.filter_map(|name| Version::named(name.to_str()?));
    let mut versions: Vec<_> = versions.collect();
    versions.sort_unstable_by_key(|version| std::cmp::Reverse(version.at));
    versions
}

#[cfg(test)]
mod tests {
    use super::*;
    use VersionKind::{Before, Changed, Saved};

    const LIMITS: HistoryLimits = HistoryLimits {
        age: Duration::from_secs(1000),
        size: 1_000_000,
    };

    /// A history in a folder of its own, deleted with it.
    struct Kept(History);

    impl Kept {
        fn new(name: &str) -> Self {
            let folder =
                env::temp_dir().join(format!("xmide-history-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            Self(History::new(folder))
        }

        /// Keeps a text at a second.
        fn keep(&mut self, path: &str, text: &str, kind: VersionKind, second: u64) -> bool {
            self.keep_within(path, text, kind, second, LIMITS)
        }

        fn keep_within(
            &mut self,
            path: &str,
            text: &str,
            kind: VersionKind,
            second: u64,
            limits: HistoryLimits,
        ) -> bool {
            let at = UNIX_EPOCH + Duration::from_secs(second);
            self.0.keep(&file(path), text, kind, at, limits).unwrap()
        }

        /// The versions of a file, with their texts and moments.
        fn all(&self, path: &str) -> Vec<(u64, VersionKind, String)> {
            let of = file(path);
            let versions = self.0.versions(&of).into_iter();
            let text = |it: Version| (it.at, it.kind, self.0.text(&of, it).unwrap());
            versions.map(text).collect()
        }
    }

    impl Drop for Kept {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0.folder);
        }
    }

    fn file(path: &str) -> HistoryFile {
        HistoryFile {
            machine: None,
            path: path.into(),
        }
    }

    #[test]
    fn versions_are_kept_in_order_and_equal_ones_once() {
        let mut kept = Kept::new("order");
        assert_eq!(kept.all("/a"), []);
        assert!(kept.keep("/a", "one\r\ntwo", Before, 5));
        assert!(!kept.keep("/a", "one\ntwo", Saved, 6));
        assert!(kept.keep("/a", "three", Changed, 7));
        // It was a save, told after it was seen.
        assert!(!kept.keep("/a", "three", Saved, 8));
        // The clock went back.
        assert!(kept.keep("/a", "one\ntwo", Changed, 3));
        // What it had is there, though not as the newest.
        assert!(!kept.keep("/a", "three", Before, 9));
        let expected = [
            (7001, Changed, "one\ntwo".to_owned()),
            (7000, Saved, "three".to_owned()),
            (5000, Before, "one\ntwo".to_owned()),
        ];
        assert_eq!(kept.all("/a"), expected);

        // Of each file its own, also of another machine.
        assert!(kept.keep("/b", "three", Saved, 9));
        let mut there = file("/a");
        there.machine = Some("ssh:home".into());
        assert_eq!(kept.0.versions(&there), []);
        assert_eq!(kept.all("/b").len(), 1);
        let too_big = "x".repeat(usize::try_from(MAX_VERSION_SIZE).unwrap() + 1);
        assert!(!kept.keep("/b", &too_big, Saved, 10));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&kept.0.folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn a_version_soon_after_one_of_the_same_kind_takes_its_place() {
        let mut kept = Kept::new("merged");
        assert!(kept.keep("/a", "1", Saved, 1));
        assert!(kept.keep("/a", "22", Saved, 10));
        assert!(kept.keep("/a", "333", Changed, 10));
        assert!(kept.keep("/a", "4444", Changed, 30));
        let texts: Vec<_> = kept.all("/a").into_iter().map(|it| (it.0, it.2)).collect();
        let expected = [(30_000, "4444"), (10_000, "333"), (1000, "22")];
        assert_eq!(texts, expected.map(|(at, text)| (at, text.to_owned())));
        assert_eq!(kept.0.size, Some(9));
    }

    #[test]
    fn a_file_has_one_history_however_it_is_reached_and_the_history_none() {
        let mut kept = Kept::new("spelled");
        let place = kept.0.folder.with_extension("place");
        fs::create_dir_all(&place).unwrap();
        fs::write(place.join("a"), "").unwrap();
        let path = |name: &str| place.join(name).to_str().unwrap().to_owned();
        let other = path("../").to_string() + place.file_name().unwrap().to_str().unwrap() + "/a";
        assert!(kept.keep(&path("a"), "one", Saved, 1));
        assert_eq!(kept.all(&other).len(), 1);
        fs::remove_dir_all(&place).unwrap();
        // One of its own files, as when the folder it is in is open as a project.
        let own = folders_in(&kept.0.folder)[0].join(OF);
        assert!(!kept.keep(own.to_str().unwrap(), "x", Changed, 2));
    }

    #[test]
    fn a_renamed_file_keeps_its_versions() {
        let mut kept = Kept::new("renamed");
        kept.keep("/p/a/one.rs", "1", Saved, 10);
        kept.keep("/p/a/one.rs", "2", Saved, 50);
        kept.keep("/p/a/in/two.rs", "3", Saved, 20);
        kept.keep("/p/ab.rs", "4", Saved, 30);
        let mut there = file("/p/a/one.rs");
        there.machine = Some("ssh:build".into());
        let at = UNIX_EPOCH + Duration::from_secs(40);
        kept.0.keep(&there, "5", Saved, at, LIMITS).unwrap();

        // A folder, with what is in it and nothing else.
        let rename = |kept: &mut Kept, renames: &[(&str, &str)]| {
            let renames = renames.iter().map(|(from, to)| (file(from), file(to)));
            kept.0.rename(&renames.collect::<Vec<_>>());
        };
        rename(&mut kept, &[("/p/a", "/p/b")]);
        let versions = |kept: &Kept, path: &str| -> Vec<(u64, String)> {
            let all = kept.all(path).into_iter();
            all.map(|(at, _, text)| (at / 1000, text)).collect()
        };
        assert_eq!(
            versions(&kept, "/p/b/one.rs"),
            [(50, "2".into()), (10, "1".into())]
        );
        assert_eq!(versions(&kept, "/p/b/in/two.rs"), [(20, "3".into())]);
        assert_eq!(versions(&kept, "/p/ab.rs"), [(30, "4".into())]);
        assert_eq!(versions(&kept, "/p/a/one.rs"), []);
        assert_eq!(kept.0.versions(&there).len(), 1);

        // A name that had versions has both, those of the same moment too.
        kept.keep("/p/ab.rs", "6", Saved, 50);
        rename(&mut kept, &[("/p/b/one.rs", "/p/ab.rs")]);
        let texts = versions(&kept, "/p/ab.rs")
            .into_iter()
            .map(|(_, text)| text);
        assert_eq!(texts.collect::<Vec<_>>(), ["2", "6", "4", "1"]);
        // And back, and to where it is.
        rename(&mut kept, &[("/p/ab.rs", "/p/b/one.rs")]);
        rename(&mut kept, &[("/p/b/one.rs", "/p/b/one.rs")]);
        assert_eq!(versions(&kept, "/p/b/one.rs").len(), 4);
        // The old name starts again, with nothing in the way.
        assert!(kept.keep("/p/ab.rs", "7", Saved, 60));
        assert_eq!(versions(&kept, "/p/ab.rs"), [(60, "7".into())]);

        // Two that change places, one after another.
        let swap = [("/p/ab.rs", "/p/t"), ("/p/b", "/p/ab.rs"), ("/p/t", "/p/b")];
        rename(&mut kept, &swap);
        assert_eq!(versions(&kept, "/p/b"), [(60, "7".into())]);
        assert_eq!(versions(&kept, "/p/ab.rs/one.rs").len(), 4);
        assert_eq!(versions(&kept, "/p/t"), []);
    }

    /// Only the case of the name, where the system finds the file by both.
    #[test]
    fn a_file_whose_name_is_spelled_another_way_keeps_its_versions() {
        let mut kept = Kept::new("case");
        let folder = kept.0.folder.with_extension("files");
        fs::create_dir_all(&folder).unwrap();
        let (old, new) = (folder.join("readme.md"), folder.join("README.md"));
        fs::write(&old, "1").unwrap();
        kept.keep(old.to_str().unwrap(), "1", Saved, 10);
        fs::rename(&old, &new).unwrap();
        let of = |path: &Path| file(path.to_str().unwrap());
        kept.0.rename(&[(of(&old), of(&new))]);
        assert_eq!(kept.all(new.to_str().unwrap()).len(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_was_left_half_written_does_not_stop_the_history_of_a_file() {
        let mut kept = Kept::new("half");
        assert!(kept.keep("/a", "one", Saved, 1));
        let folder = folders_in(&kept.0.folder)[0].clone();
        for broken in [None, Some("")] {
            match broken {
                None => fs::remove_file(folder.join(OF)).unwrap(),
                Some(text) => fs::write(folder.join(OF), text).unwrap(),
            }
            fs::write(folder.join("part-0"), "on").unwrap();
            assert_eq!(kept.all("/a"), []);
            // The versions are still counted, and are found again with the next.
            kept.0.size = None;
            assert!(kept.0.size() > 0);
            assert!(kept.keep("/a", broken.unwrap_or("two"), Saved, 100));
            assert!(kept.all("/a").len() > 1);
        }
        kept.0.clean(SystemTime::now() + PART_AGE * 2, LIMITS);
        assert_eq!(folders_in(&kept.0.folder), Vec::<PathBuf>::new());
    }

    #[test]
    fn what_is_too_old_or_too_much_is_deleted_the_oldest_first() {
        let mut kept = Kept::new("limits");
        let limits = HistoryLimits {
            size: 300,
            ..LIMITS
        };
        let next = |kept: &mut Kept, second: u64| {
            let name = format!("/{}", second / 100);
            let text = format!("{second:030}");
            assert!(kept.keep_within(&name, &text, Saved, second, limits));
        };
        for file in 1..=10 {
            next(&mut kept, file * 100);
        }
        assert_eq!((kept.all("/1").len(), kept.0.size), (1, Some(300)));
        // One more is over the limit: the oldest go until there is some room.
        next(&mut kept, 1100);
        assert_eq!((kept.all("/1").len(), kept.all("/2").len()), (0, 0));
        assert_eq!((kept.all("/3").len(), kept.0.size), (1, Some(270)));
        // Counted again from the disk, it is the same.
        kept.0.size = None;
        assert_eq!(kept.0.size(), 270);

        // By age, and the folder of a file with none left goes too.
        let now = UNIX_EPOCH + Duration::from_secs(2050);
        kept.0.clean(now, LIMITS);
        assert_eq!(folders_in(&kept.0.folder).len(), 1);
        assert_eq!((kept.all("/11").len(), kept.0.size), (1, Some(30)));
    }

    /// A version from when the clock was ahead does not make the others old.
    #[test]
    fn a_version_of_the_future_deletes_no_others() {
        let mut kept = Kept::new("future");
        let limits = HistoryLimits { size: 45, ..LIMITS };
        for (name, size, second) in [("/b", 10, 99), ("/c", 10, 100), ("/a", 20, 1_000_000)] {
            assert!(kept.keep_within(name, &"x".repeat(size), Saved, second, limits));
        }
        assert!(kept.keep_within("/a", &"y".repeat(30), Saved, 101, limits));
        // Over the size the oldest goes, and only that one.
        let left = ["/a", "/b", "/c"].map(|name| kept.all(name).len());
        assert_eq!(left, [1, 0, 1]);
    }

    /// A file that is written all the time keeps some versions of every age, and does not
    /// take the place of the others.
    #[test]
    fn a_busy_file_has_its_share() {
        let mut kept = Kept::new("busy");
        assert!(kept.keep("/quiet", "quiet", Saved, 1));
        for second in (20..20 + 20 * 400).step_by(20) {
            let limits = HistoryLimits {
                age: Duration::MAX,
                ..LIMITS
            };
            let text = format!("{second:01000}");
            assert!(kept.keep_within("/busy", &text, Changed, second, limits));
        }
        let seconds: Vec<_> = kept.all("/busy").iter().map(|it| it.0 / 1000).collect();
        // 1000 bytes each, and a tenth of the size that is allowed.
        assert_eq!(seconds.len(), 100);
        assert_eq!((seconds[0], seconds[99]), (8000, 20));
        assert_eq!(seconds[1], 7980, "the last ones are all there");
        let old = seconds.iter().filter(|second| **second < 4000).count();
        assert!((10..50).contains(&old), "{old} of the first half");
        assert_eq!(kept.all("/quiet").len(), 1);
        let size = kept.0.size.take();
        assert_eq!(size, Some(kept.0.size()));
    }
}
