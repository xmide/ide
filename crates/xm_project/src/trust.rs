//! The folders agents may work in, on this machine: kept between runs of the IDE, beside the
//! sessions (`session.rs`) and never in the folder itself, whose files somebody else may have
//! written.
//!
//! Each has a file of its own, named after a hash of its path, so that two copies of the IDE
//! that write at once do not undo what the other did: one that is trusted is a file more, one
//! that is not any more is a file less.
//!
//! ```toml
//! folder = "/work/site"
//! created = 1735208999123456789
//! ```
//!
//! A folder in a trusted one that the user said no to has a file too, with `refused = true`.
//!
//! The nearest file decides. One that cannot be read, or says anything else, trusts nothing:
//! neither its folder nor, whatever is said of those around it, the folders in it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use std::{env, fs, io};

use serde::{Deserialize, Serialize};

use crate::platform::{DISKS, create_private_dir};
use crate::session::path_hash;

/// A folder of this machine as it is now: where it really is, whatever links, `..` or letters
/// in another case it was reached by, and when it was created, as another may take its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealFolder {
    folder: PathBuf,
    /// In nanoseconds since 1970. `None` where the system does not say.
    created: Option<i64>,
}

impl RealFolder {
    /// # Errors
    /// If it is not there, or is not a folder.
    pub fn of(path: &Path) -> io::Result<Self> {
        let folder = fs::canonicalize(path)?;
        if !fs::metadata(&folder)?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        let created = created(&folder);
        Ok(Self { folder, created })
    }

    pub fn path(&self) -> &Path {
        &self.folder
    }

    /// When it was created, if the system says it.
    pub(crate) fn created(&self) -> Option<i64> {
        self.created
    }

    /// Whether it is still there, and the same.
    pub fn is_there(&self) -> bool {
        Self::of(&self.folder).is_ok_and(|now| now == *self)
    }
}

fn created(folder: &Path) -> Option<i64> {
    let created = fs::metadata(folder).ok()?.created().ok()?;
    let since = created.duration_since(UNIX_EPOCH).ok()?;
    said(since.as_nanos())
}

/// The root of a FAT32 or exFAT disk was created in 1970, on every one of them: that says
/// nothing.
fn said(nanoseconds: u128) -> Option<i64> {
    nanoseconds.try_into().ok().filter(|it| *it != 0)
}

/// The file of a folder.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    folder: PathBuf,
    /// As in [`RealFolder`]. A yes always has it.
    created: Option<i64>,
    /// A no. It counts whatever is at the path now, as it takes nothing to be wrong about.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    refused: bool,
}

/// What the file of a folder says.
enum Said {
    /// There is none.
    Nothing,
    Unclear,
    No,
    /// Of the folder that was created then.
    Yes(i64),
}

/// What the user answered and is not written: it is known while the IDE runs.
#[derive(Debug, Clone, Default)]
pub struct TrustOfRun {
    refused: HashSet<PathBuf>,
    /// Those whose trust could not be written.
    trusted: Vec<RealFolder>,
}

impl TrustOfRun {
    pub fn refuse(&mut self, folder: &RealFolder) {
        self.forget(folder.path());
        self.refused.insert(folder.path().into());
    }

    /// `folder` is trusted: by what is written, or else (not `is_kept`) by this.
    pub fn trust(&mut self, folder: RealFolder, is_kept: bool) {
        self.forget(folder.path());
        if !is_kept {
            self.trusted.push(folder);
        }
    }

    /// There is no answer for the folder at `path`.
    pub fn forget(&mut self, path: &Path) {
        self.refused.remove(path);
        self.trusted.retain(|it| it.folder != path);
    }
}

#[derive(Debug, Clone)]
pub struct TrustedFolders {
    /// Where they are written. `None` where nothing is.
    kept_in: Option<PathBuf>,
    /// The user's folder, the one things are downloaded to and those the disks are in: see
    /// [`Self::is_for_itself`].
    wide: Vec<PathBuf>,
}

impl TrustedFolders {
    /// Those written in the folder `sessions`, if there is one.
    pub fn new(sessions: Option<&Path>) -> Self {
        Self::with_home(sessions, env::home_dir())
    }

    fn with_home(sessions: Option<&Path>, home: Option<PathBuf>) -> Self {
        let downloads = home.as_ref().map(|home| home.join("Downloads"));
        let wide = home.into_iter().chain(downloads);
        let wide = wide.chain(DISKS.iter().map(PathBuf::from));
        Self {
            kept_in: sessions.map(|sessions| sessions.join("trusted")),
            wide: wide.filter_map(|it| fs::canonicalize(it).ok()).collect(),
        }
    }

    /// Whether agents may work in `folder`, and the folder that this was said of: itself, or
    /// one it is in. The nearest counts. `None` if nothing was said.
    pub fn answer<'a>(&self, folder: &'a RealFolder, run: &TrustOfRun) -> Option<(bool, &'a Path)> {
        for it in folder.path().ancestors() {
            if it != folder.path() && self.is_for_itself(it) {
                continue;
            }
            if run.refused.contains(it) {
                return Some((false, it));
            }
            let now = created(it);
            let mut of_run = run.trusted.iter();
            if of_run.any(|its| its.folder == it && its.created == now) {
                return Some((true, it));
            }
            match self.read(it) {
                Said::No => return Some((false, it)),
                Said::Unclear => return None,
                Said::Yes(created) if Some(created) == now => return Some((true, it)),
                Said::Yes(_) | Said::Nothing => {}
            }
        }
        None
    }

    /// Whether the answer for `folder` says nothing of the folders in it: the user's own
    /// folder, the one things are downloaded to, those the disks are in, and whatever these
    /// are in, as the root. What is downloaded or connected tomorrow would be trusted.
    pub fn is_for_itself(&self, folder: &Path) -> bool {
        folder.parent().is_none() || self.wide.iter().any(|it| it.starts_with(folder))
    }

    /// Writes that `folder` is trusted. Whether it did: not where nothing is written, nor for a
    /// folder that could not be told from another in its place. The folders in it that were
    /// refused in this `run` are written first: the next one has to know.
    pub fn trust(&self, folder: &RealFolder, run: &TrustOfRun) -> io::Result<bool> {
        let (Some(_), Some(_)) = (&self.kept_in, folder.created) else {
            return Ok(false);
        };
        if !self.is_for_itself(folder.path()) {
            let is_inside = |it: &&PathBuf| **it != folder.folder && it.starts_with(folder.path());
            for path in run.refused.iter().filter(is_inside) {
                self.write(path, None, true)?;
            }
        }
        self.write(folder.path(), folder.created, false)?;
        Ok(true)
    }

    /// `folder` is not trusted. It is written only if one around it is, as the folder would be
    /// trusted by that one: else a no is of this `run` alone.
    pub fn refuse(&self, folder: &RealFolder, run: &TrustOfRun) -> io::Result<()> {
        let around = folder.path().parent().map(RealFolder::of);
        let around = around.and_then(Result::ok);
        let answer = around.as_ref().and_then(|it| self.answer(it, run));
        match answer {
            Some((true, by)) if !self.is_for_itself(by) => {
                self.write(folder.path(), folder.created, true)
            }
            _ => self.forget(folder.path()),
        }
    }

    fn write(&self, folder: &Path, created: Option<i64>, refused: bool) -> io::Result<()> {
        let Some(kept_in) = &self.kept_in else {
            return Ok(());
        };
        let folder = folder.to_path_buf();
        let file = file_in(kept_in, &folder);
        let its = Written {
            folder,
            created,
            refused,
        };
        // A path that is not Unicode cannot be written as TOML.
        let text = toml::to_string(&its).map_err(io::Error::other)?;
        create_private_dir(kept_in)?;
        fs::write(file, text)
    }

    /// Nothing is written any more of the folder at `path`, as [`RealFolder`] and
    /// [`Self::all`] spell it.
    pub fn forget(&self, path: &Path) -> io::Result<()> {
        let Some(kept_in) = &self.kept_in else {
            return Ok(());
        };
        match fs::remove_file(file_in(kept_in, path)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// The folders that were trusted, by their paths. Some may not be there now.
    pub fn all(&self, run: &TrustOfRun) -> Vec<PathBuf> {
        let mut folders: Vec<_> = run.trusted.iter().map(|it| it.folder.clone()).collect();
        let written = self.written().into_iter();
        folders.extend(written.filter(|it| !it.refused).map(|it| it.folder));
        folders.sort();
        folders.dedup();
        folders
    }

    /// The folders in the one at `path` whose no is written.
    pub fn refused_in(&self, path: &Path) -> Vec<PathBuf> {
        let mut written = self.written();
        written.retain(|it| it.refused && it.folder != path && it.folder.starts_with(path));
        written.into_iter().map(|it| it.folder).collect()
    }

    fn written(&self) -> Vec<Written> {
        let Some(kept_in) = &self.kept_in else {
            return Vec::new();
        };
        let files = fs::read_dir(kept_in).into_iter().flatten().flatten();
        let written = files.filter_map(|file| {
            let its: Written = toml::from_str(&fs::read_to_string(file.path()).ok()?).ok()?;
            let is_whole = its.refused || its.created.is_some_and(|it| it != 0);
            // Not one that nothing would look for there.
            (is_whole && file_in(kept_in, &its.folder) == file.path()).then_some(its)
        });
        written.collect()
    }

    fn read(&self, path: &Path) -> Said {
        let Some(kept_in) = &self.kept_in else {
            return Said::Nothing;
        };
        let text = match fs::read_to_string(file_in(kept_in, path)) {
            Ok(text) => text,
            Err(error) => {
                let is_none = [io::ErrorKind::NotFound, io::ErrorKind::NotADirectory];
                return match is_none.contains(&error.kind()) {
                    true => Said::Nothing,
                    false => Said::Unclear,
                };
            }
        };
        match toml::from_str::<Written>(&text) {
            // Of another path with the same hash.
            Ok(its) if its.folder != path => Said::Nothing,
            Ok(Written { refused: true, .. }) => Said::No,
            Ok(Written {
                created: Some(created),
                ..
            }) if created != 0 => Said::Yes(created),
            _ => Said::Unclear,
        }
    }
}

fn file_in(kept_in: &Path, path: &Path) -> PathBuf {
    kept_in.join(format!("{:016x}.toml", path_hash(None, path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `folder` is trusted by, with nothing said in this run.
    fn by<'a>(trusted: &TrustedFolders, folder: &'a RealFolder) -> Option<&'a Path> {
        let answer = trusted.answer(folder, &TrustOfRun::default());
        answer.map(|(is_yes, by)| {
            assert!(is_yes);
            by
        })
    }

    fn all(trusted: &TrustedFolders) -> Vec<PathBuf> {
        trusted.all(&TrustOfRun::default())
    }

    /// A folder of the test's own, as the system spells it, that goes with it.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let folder = env::temp_dir().join(format!("xmide-trust-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(fs::canonicalize(folder).unwrap())
        }

        fn folder(&self, path: &str) -> RealFolder {
            fs::create_dir_all(self.0.join(path)).unwrap();
            RealFolder::of(&self.0.join(path)).unwrap()
        }

        fn trusted(&self) -> TrustedFolders {
            let sessions = self.0.join("sessions");
            TrustedFolders::with_home(Some(&sessions), Some(self.0.join("home")))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_in_a_trusted_one_is_trusted_and_the_others_are_not() {
        let scratch = Scratch::new("inside");
        let site = scratch.folder("work/site");
        let inside = scratch.folder("work/site/src/pages");
        let others = ["work", "work/site2", "work/sit", "work/other/site"];
        let others = others.map(|it| scratch.folder(it));
        let trusted = scratch.trusted();
        assert_eq!(by(&trusted, &site), None);
        assert!(all(&trusted).is_empty());

        trusted.trust(&site, &TrustOfRun::default()).unwrap();
        for folder in [&site, &inside] {
            assert_eq!(by(&trusted, folder), Some(site.path()));
        }
        for folder in &others {
            assert_eq!(by(&trusted, folder), None, "{folder:?}");
        }
        // Another copy of the IDE reads the same, and its own does not undo this one's.
        let other = scratch.trusted();
        other.trust(&others[1], &TrustOfRun::default()).unwrap();
        assert_eq!(all(&trusted), [site.path(), others[1].path()]);
        // Taken back, by either and twice.
        other.forget(site.path()).unwrap();
        trusted.forget(site.path()).unwrap();
        assert_eq!(by(&trusted, &inside), None);
        assert_eq!(all(&trusted), [others[1].path()]);
    }

    #[test]
    fn a_folder_is_one_however_it_is_spelled() {
        let scratch = Scratch::new("spelled");
        let site = scratch.folder("work/Site");
        scratch.folder("elsewhere/repo");
        let trusted = scratch.trusted();
        trusted.trust(&site, &TrustOfRun::default()).unwrap();
        let by = |path: &str| {
            let folder = RealFolder::of(&scratch.0.join(path)).unwrap();
            by(&trusted, &folder).map(Path::to_path_buf)
        };
        assert_eq!(by("work/../work/Site/."), Some(site.path().into()));
        assert_eq!(by("work/Site/../../elsewhere"), None);
        #[cfg(unix)]
        {
            let link = |to: &str, at: &str| {
                std::os::unix::fs::symlink(scratch.0.join(to), scratch.0.join(at)).unwrap();
            };
            link("work/Site", "link");
            link("elsewhere/repo", "work/Site/out");
            assert_eq!(by("link"), Some(site.path().into()));
            // In the trusted folder is only the link.
            assert_eq!(by("work/Site/out"), None);
        }
        // Where the letters' case makes no difference, it makes none here.
        if scratch.0.join("work/sITE").is_dir() {
            assert_eq!(by("work/sITE"), Some(site.path().into()));
        }
        let file = site.path().join("a.txt");
        fs::write(&file, "").unwrap();
        assert!(RealFolder::of(&file).is_err(), "it is not a folder");
        assert!(RealFolder::of(&site.path().join("missing")).is_err());
    }

    #[test]
    fn another_folder_in_the_place_of_a_trusted_one_is_not_trusted() {
        let scratch = Scratch::new("replaced");
        let site = scratch.folder("site");
        if site.created.is_none() {
            return;
        }
        let trusted = scratch.trusted();
        trusted.trust(&site, &TrustOfRun::default()).unwrap();
        // What is put in it changes nothing.
        let inside = scratch.folder("site/src");
        assert!(site.is_there() && by(&trusted, &inside).is_some());
        fs::remove_dir_all(site.path()).unwrap();
        assert!(!site.is_there());
        let other = scratch.folder("site");
        let inside = scratch.folder("site/src");
        assert!(!site.is_there());
        assert_eq!(by(&trusted, &other), None);
        assert_eq!(by(&trusted, &inside), None);
    }

    #[test]
    fn the_users_folder_and_those_around_it_are_trusted_without_what_is_in_them() {
        let scratch = Scratch::new("home");
        let home = scratch.folder("home");
        let project = scratch.folder("home/work/site");
        let downloads = scratch.folder("home/Downloads");
        let downloaded = scratch.folder("home/Downloads/repo");
        let trusted = scratch.trusted();
        let around = RealFolder::of(&scratch.0).unwrap();
        let root = RealFolder::of(Path::new("/")).unwrap();
        for wide in [&home, &around, &root] {
            assert!(trusted.is_for_itself(wide.path()));
            trusted.trust(wide, &TrustOfRun::default()).unwrap();
            assert_eq!(by(&trusted, wide), Some(wide.path()));
            assert_eq!(by(&trusted, &project), None, "{wide:?}");
        }
        // The same of what is downloaded, but not of one folder of it.
        assert!(trusted.is_for_itself(downloads.path()));
        trusted.trust(&downloads, &TrustOfRun::default()).unwrap();
        assert_eq!(by(&trusted, &downloads), Some(downloads.path()));
        assert_eq!(by(&trusted, &downloaded), None);
        assert!(!trusted.is_for_itself(downloaded.path()));
        // And of where the disks are, but not of a disk.
        for disks in DISKS.iter().filter(|it| Path::new(it).is_dir()) {
            let disks = fs::canonicalize(disks).unwrap();
            assert!(trusted.is_for_itself(&disks));
            assert!(!trusted.is_for_itself(&disks.join("Disk")));
        }
        let work = scratch.folder("home/work");
        assert!(!trusted.is_for_itself(work.path()));
        trusted.trust(&work, &TrustOfRun::default()).unwrap();
        assert_eq!(by(&trusted, &project), Some(work.path()));
        // Not knowing which is the user's folder, the root is still for itself.
        let homeless = TrustedFolders::with_home(Some(&scratch.0), None);
        assert!(homeless.is_for_itself(root.path()));
    }

    #[test]
    fn what_cannot_be_read_trusts_nothing() {
        let scratch = Scratch::new("broken");
        let site = scratch.folder("site");
        let other = scratch.folder("other");
        let trusted = scratch.trusted();
        trusted.trust(&site, &TrustOfRun::default()).unwrap();
        let file = file_in(trusted.kept_in.as_ref().unwrap(), site.path());
        let right = fs::read_to_string(&file).unwrap();
        trusted.trust(&other, &TrustOfRun::default()).unwrap();
        let of_other =
            fs::read_to_string(file_in(trusted.kept_in.as_ref().unwrap(), other.path())).unwrap();
        // Nothing, half of it, not text, that of another folder, one with more than is known
        // here (it may say that it is not trusted after all), and without a time or with none.
        let half = &right.as_bytes()[..right.len() / 2];
        let more = format!("{right}only_for = 'claude'\n");
        let name = right.lines().next().unwrap();
        let none = format!("{name}\ncreated = 0\n");
        let broken = [b"".as_slice(), half, b"\xff\xfe", of_other.as_bytes()];
        for broken in broken
            .into_iter()
            .chain([&more, name, &none].map(str::as_bytes))
        {
            fs::write(&file, broken).unwrap();
            assert_eq!(by(&trusted, &site), None);
            assert_eq!(all(&trusted), [other.path()]);
        }
        // Said again, it is right again.
        trusted.trust(&site, &TrustOfRun::default()).unwrap();
        assert_eq!(by(&trusted, &site), Some(site.path()));
        // Nor does a file where the folder of them should be.
        let kept_in = trusted.kept_in.as_ref().unwrap();
        fs::remove_dir_all(kept_in).unwrap();
        fs::write(kept_in, "").unwrap();
        assert_eq!(by(&trusted, &site), None);
        assert!(all(&trusted).is_empty() && trusted.trust(&site, &TrustOfRun::default()).is_err());
    }

    #[test]
    fn the_nearest_answer_counts() {
        let scratch = Scratch::new("nearest");
        let [work, site, pages] =
            ["work", "work/site", "work/site/pages"].map(|it| scratch.folder(it));
        let trusted = scratch.trusted();
        let mut run = TrustOfRun::default();
        run.refuse(&site);
        trusted.trust(&work, &TrustOfRun::default()).unwrap();
        assert_eq!(trusted.answer(&work, &run), Some((true, work.path())));
        for folder in [&site, &pages] {
            assert_eq!(trusted.answer(folder, &run), Some((false, site.path())));
        }
        trusted.trust(&pages, &TrustOfRun::default()).unwrap();
        assert_eq!(trusted.answer(&pages, &run), Some((true, pages.path())));
        run.trust(
            site.clone(),
            trusted.trust(&site, &TrustOfRun::default()).unwrap(),
        );
        assert_eq!(trusted.answer(&site, &run), Some((true, site.path())));
        assert!(run.trusted.is_empty(), "it is written");
        // A no for the user's folder is for itself too.
        let home = scratch.folder("home");
        run.refuse(&home);
        assert_eq!(
            scratch.trusted().answer(&scratch.folder("home/a"), &run),
            None
        );
    }

    #[test]
    fn a_folder_that_does_not_say_when_it_was_created_is_trusted_only_in_this_run() {
        assert_eq!((said(0), said(7)), (None, Some(7)));
        let scratch = Scratch::new("disk");
        let mut disk = scratch.folder("disk");
        disk.created = None;
        let trusted = scratch.trusted();
        let is_kept = trusted.trust(&disk, &TrustOfRun::default()).unwrap();
        assert!(!is_kept && all(&trusted).is_empty());
        let mut run = TrustOfRun::default();
        run.trust(disk.clone(), is_kept);
        assert_eq!(trusted.all(&run), [disk.path()]);
        // Another in its place that does say is another.
        let other = RealFolder::of(disk.path()).unwrap();
        assert_eq!(trusted.answer(&other, &run), None);
        run.trust(other.clone(), false);
        assert_eq!(trusted.answer(&other, &run), Some((true, other.path())));
        run.forget(other.path());
        assert_eq!(trusted.answer(&other, &run), None);
    }

    /// A no in a trusted folder is one in the next run too, whichever was said first.
    #[test]
    fn a_no_in_a_trusted_folder_is_written() {
        let scratch = Scratch::new("refused");
        let folders = ["work", "work/site", "work/site/src"].map(|it| scratch.folder(it));
        let [work, site, src] = &folders;
        let trusted = scratch.trusted();
        let next = TrustOfRun::default();
        let no = Some((false, site.path()));
        for is_no_first in [true, false] {
            let mut run = TrustOfRun::default();
            if is_no_first {
                trusted.refuse(site, &run).unwrap();
                assert!(trusted.written().is_empty(), "nothing around it is trusted");
                run.refuse(site);
            }
            trusted.trust(work, &run).unwrap();
            if !is_no_first {
                trusted.refuse(site, &run).unwrap();
            }
            for folder in [site, src] {
                assert_eq!(trusted.answer(folder, &next), no, "{is_no_first}");
            }
            assert_eq!(all(&trusted), [work.path()]);
            assert_eq!(trusted.refused_in(work.path()), [site.path()]);
            // It is of the place, whatever is there now.
            fs::remove_dir_all(site.path()).unwrap();
            let other = scratch.folder("work/site");
            assert_eq!(trusted.answer(&other, &next), no);
            // A yes takes its place.
            trusted.trust(&other, &next).unwrap();
            assert_eq!(trusted.answer(&other, &next), Some((true, site.path())));
            assert!(trusted.refused_in(work.path()).is_empty());
            fs::remove_dir_all(trusted.kept_in.as_ref().unwrap()).unwrap();
        }
        // The user's folder is trusted for itself: a no in it needs no file.
        let home = scratch.folder("home");
        let inside = scratch.folder("home/work");
        let trusted = scratch.trusted();
        trusted.trust(&home, &next).unwrap();
        trusted.refuse(&inside, &next).unwrap();
        assert!(trusted.refused_in(home.path()).is_empty());
    }

    /// A copy of xmide that does not know what a file says does not go by the folder around.
    #[test]
    fn a_file_that_is_not_understood_decides_before_the_folder_around() {
        let scratch = Scratch::new("unclear");
        let [work, site, src] = ["work", "work/site", "work/site/src"].map(|it| scratch.folder(it));
        let trusted = scratch.trusted();
        trusted.trust(&work, &TrustOfRun::default()).unwrap();
        assert_eq!(by(&trusted, &src), Some(work.path()));
        let file = file_in(trusted.kept_in.as_ref().unwrap(), site.path());
        let name = format!("folder = {:?}\n", site.path());
        let newer = format!("{name}created = 7\nonly_for = 'claude'\n");
        for text in [&newer, "", "refused = tr", &name] {
            fs::write(&file, text).unwrap();
            assert_eq!(by(&trusted, &site), None, "{text}");
            assert_eq!(by(&trusted, &src), None, "{text}");
            assert_eq!(all(&trusted), [work.path()]);
        }
    }
}
