//! The files of a project, as a plugin sees them: the `files` interface (decision-49).

use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    time::{Instant, UNIX_EPOCH},
};

use futures::{
    executor::block_on,
    future::{join, join_all},
};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use xm_project::{FolderElsewhere, OpenError, walk_folder};

use crate::bindings::xmide::plugin::files::FileInfo;

/// The most files a list has.
const MAX_FILES: usize = 100_000;

/// The largest file that is read, in bytes.
pub(crate) const MAX_FILE_SIZE: u64 = 8 * 1024 * 1024;

/// The largest of those a profiler wrote.
pub(crate) const MAX_PROFILE_FILE_SIZE: u64 = 128 * 1024 * 1024;

/// What is said to a plugin that used up [`crate::Limits::files_timeout`].
pub(crate) const OUT_OF_TIME: &str = "reading files takes too long";

/// The files under `root` whose name matches one of `patterns`, or all without any, sorted.
/// Gives up at `deadline`.
pub(crate) fn list(
    root: &Path,
    patterns: &[String],
    deadline: Instant,
) -> Result<Vec<FileInfo>, String> {
    let names = names(patterns)?;

    // As the IDE lists the files of a folder (`xm_project`).
    let walk = walk_folder(root, true, |entry| entry.file_name() != ".git");
    let mut files = Vec::new();
    for entry in walk.build() {
        if Instant::now() >= deadline {
            return Err(OUT_OF_TIME.into());
        }
        // What cannot be read is left out, unless it is the root.
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.depth() == Some(0) => {
                return Err(format!("cannot list {}: {error}", root.display()));
            }
            Err(_) => continue,
        };
        let is_file = entry.file_type().is_some_and(|kind| kind.is_file());
        if !is_file || !(patterns.is_empty() || names.is_match(entry.file_name())) {
            continue;
        }
        let (Some(path), Ok(metadata)) = (relative(root, entry.path()), entry.metadata()) else {
            continue;
        };
        if files.len() == MAX_FILES {
            return Err(format!("there are more than {MAX_FILES} files"));
        }
        let modified = metadata.modified().ok();
        let modified = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
        files.push(FileInfo {
            path,
            size: metadata.len(),
            modified: modified.and_then(|time| time.as_millis().try_into().ok()),
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// What matches one of `patterns`, which are for the name of a file.
fn names(patterns: &[String]) -> Result<GlobSet, String> {
    let mut names = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = GlobBuilder::new(pattern).literal_separator(true).build();
        names.add(glob.map_err(|error| error.to_string())?);
    }
    names.build().map_err(|error| error.to_string())
}

/// What is said to a plugin of a project whose machine is not reached.
const NOT_REACHED: &str = "the machine of the project is not connected";

/// How many files of another machine are asked about at once.
const AT_ONCE: usize = 64;

/// [`list`] for a root on another machine (decision-73): that machine lists its files, and
/// each one that matches is asked about. One that is not where its path says is left out:
/// it is a link, or is behind one.
pub(crate) fn list_elsewhere(
    there: &dyn FolderElsewhere,
    root: &Path,
    patterns: &[String],
    deadline: Instant,
) -> Result<Vec<FileInfo>, String> {
    let names = names(patterns)?;
    let files = there.files().ok_or(NOT_REACHED)?;
    let real_root = block_on(files.real_path(root));
    let real_root =
        real_root.map_err(|error| format!("cannot list {}: {error}", root.display()))?;
    let mut listed = there.list(root)?;
    listed.retain(|path| {
        let name = path.rsplit('/').next().unwrap_or(path);
        patterns.is_empty() || names.is_match(name)
    });
    if listed.len() > MAX_FILES {
        return Err(format!("there are more than {MAX_FILES} files"));
    }
    let mut found = Vec::new();
    for paths in listed.chunks(AT_ONCE) {
        if Instant::now() >= deadline {
            return Err(OUT_OF_TIME.into());
        }
        // Together: each is a trip to the other machine and back.
        let asked = paths.iter().map(|path| {
            let file = real_root.join(path);
            join(files.real_path(&file), files.stamp(&file))
        });
        for (path, (real, stamp)) in paths.iter().zip(block_on(join_all(asked))) {
            let (Ok(real), Some(stamp)) = (real, stamp) else {
                continue;
            };
            if real != real_root.join(path) {
                continue;
            }
            let modified = stamp.modified().duration_since(UNIX_EPOCH).ok();
            found.push(FileInfo {
                path: path.clone(),
                size: stamp.size(),
                modified: modified.and_then(|time| time.as_millis().try_into().ok()),
            });
        }
    }
    Ok(found)
}

/// [`read`] for a root on another machine.
pub(crate) fn read_elsewhere(
    there: &dyn FolderElsewhere,
    root: &Path,
    path: &str,
) -> Result<Vec<u8>, String> {
    let outside = || format!("{path} is not inside the project");
    let mut parts = Path::new(path).components();
    if !parts.all(|part| matches!(part, Component::Normal(_))) {
        return Err(outside());
    }
    let files = there.files().ok_or(NOT_REACHED)?;
    let error = |error: std::io::Error| format!("cannot read {path}: {error}");
    let real_root = block_on(files.real_path(root)).map_err(error)?;
    let file = block_on(files.real_path(&root.join(path))).map_err(error)?;
    if !file.starts_with(real_root) {
        return Err(outside());
    }
    match block_on(files.read(&file, MAX_FILE_SIZE)) {
        Ok(bytes) => Ok(bytes),
        Err(OpenError::TooLarge { .. }) => {
            Err(format!("{path} is larger than {MAX_FILE_SIZE} bytes"))
        }
        Err(OpenError::Io(error)) => Err(format!("cannot read {path}: {error}")),
        Err(other) => Err(format!("cannot read {path}: {other}")),
    }
}

/// `path` from `root`, with `/` between folders. `None` if it is not all text.
fn relative(root: &Path, path: &Path) -> Option<String> {
    let parts = path.strip_prefix(root).ok()?.iter();
    let parts: Option<Vec<&str>> = parts.map(|part| part.to_str()).collect();
    Some(parts?.join("/"))
}

/// What is in the file at `path` of `root`, if it is no larger than `max`.
#[allow(
    clippy::disallowed_methods,
    reason = "a root of this machine; one of another is read with read_elsewhere"
)]
pub(crate) fn read(root: &Path, path: &str, max: u64) -> Result<Vec<u8>, String> {
    let error = |error: std::io::Error| format!("cannot read {path}: {error}");
    let file = inside(root, path).map_err(error)?;
    let file = file.ok_or_else(|| format!("{path} is not inside the project"))?;
    let mut bytes = Vec::new();
    // It may have grown since its size was asked.
    let mut start = xm_project::open_file(&file).map_err(error)?.take(max + 1);
    start.read_to_end(&mut bytes).map_err(error)?;
    match bytes.len() as u64 > max {
        true => Err(format!("{path} is larger than {max} bytes")),
        false => Ok(bytes),
    }
}

/// Where the `path` of a plugin leads, with no links left in it. `None` if that is not under
/// `root`.
#[allow(
    clippy::disallowed_methods,
    reason = "a root of this machine; on another its files say where a path leads"
)]
fn inside(root: &Path, path: &str) -> std::io::Result<Option<PathBuf>> {
    let mut parts = Path::new(path).components();
    if !parts.all(|part| matches!(part, Component::Normal(_))) {
        return Ok(None);
    }
    let file = fs::canonicalize(root.join(path))?;
    Ok(file.starts_with(fs::canonicalize(root)?).then_some(file))
}

/// Moves what is at `paths` of `root` to the bin of the system with `to_bin`, one after
/// another, until one cannot be moved or `deadline`. Nothing that is one of `markers`, or in
/// it: that is what the tool keeps.
#[allow(
    clippy::disallowed_methods,
    reason = "a root of this machine: there is no bin on another"
)]
pub(crate) fn move_to_bin(
    root: &Path,
    paths: &[String],
    markers: &[String],
    deadline: Instant,
    to_bin: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<(), String> {
    for path in paths {
        if Instant::now() >= deadline {
            return Err(format!("cannot move {path} to the bin: it takes too long"));
        }
        let parts: Vec<&str> = path.split('/').collect();
        let is_name = |part: &&str| {
            let mut parts = Path::new(part).components();
            let first = parts.next();
            let is_one = matches!(first, Some(Component::Normal(it)) if it == *part);
            is_one && parts.next().is_none() && !part.contains('\0')
        };
        let is_kept = markers.iter().any(|it| it.eq_ignore_ascii_case(parts[0]));
        // Itself may be a link, and what it leads to is let alone. No folder above it is: what is
        // there may be somewhere else, or known by another path.
        let above = parts[..parts.len() - 1].iter();
        let is_link = above
            .scan(root.to_path_buf(), |folder, part| {
                folder.push(part);
                Some(folder.is_symlink())
            })
            .any(|is_link| is_link);
        if !parts.iter().all(is_name) || is_kept || is_link {
            let path = path.replace('\0', "\u{fffd}");
            return Err(format!("{path} is not a file inside the repository"));
        }
        let moved = to_bin(&root.join(path));
        moved.map_err(|error| format!("cannot move {path} to the bin: {error}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::Duration;

    /// An empty folder for the test `name`.
    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("xmide-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn write(folder: &Path, path: &str, text: &str) {
        let path = folder.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    fn paths(root: &Path, patterns: &[&str]) -> Vec<String> {
        let patterns: Vec<_> = patterns.iter().map(|it| (*it).to_owned()).collect();
        let files = list(root, &patterns, soon()).unwrap();
        files.into_iter().map(|file| file.path).collect()
    }

    #[cfg(unix)]
    #[test]
    fn what_goes_to_the_bin_is_inside_the_folder() {
        use std::io::Error;
        use std::os::unix::fs::symlink;
        let (root, other) = (folder("bin"), folder("bin-other"));
        let bin = folder("bin-bin");
        write(&root, "sub/a b", "one");
        write(&root, "gone/deep/file", "");
        write(&other, "kept", "");
        write(&root, ".deck/cards", "");
        symlink(&other, root.join("link")).unwrap();
        symlink(root.join("sub"), root.join("own")).unwrap();
        symlink(other.join("nothing"), root.join("sub/broken")).unwrap();
        let to_bin = |path: &Path| fs::rename(path, bin.join(path.file_name().unwrap()));
        let moved = |paths: &[&str]| {
            let paths: Vec<_> = paths.iter().map(|it| (*it).to_owned()).collect();
            move_to_bin(&root, &paths, &[".deck".into()], soon(), to_bin)
        };
        for path in [
            "",
            "/",
            ".",
            "sub/",
            "sub/.",
            "sub/..",
            "../bin-other/kept",
            "link/kept",
            "/etc/hosts",
            "/one",
            "own/a b",
            "sub/a b\0c",
            ".deck",
            ".Deck/cards",
        ] {
            let error = moved(&[path]).unwrap_err();
            let path = path.replace('\0', "\u{fffd}");
            assert_eq!(error, format!("{path} is not a file inside the repository"));
        }
        assert_eq!(moved(&["sub/a b", "gone", "sub/broken", "link"]), Ok(()));
        assert!(other.join("kept").exists() && !root.join("link").exists());
        assert!(bin.join("a b").exists() && bin.join("gone/deep/file").exists());
        assert_eq!(fs::read_dir(root.join("sub")).unwrap().count(), 0);

        // The first that cannot be moved ends it, and is named.
        write(&root, "one", "");
        write(&root, "two", "");
        let error = moved(&["one", "never", "two"]).unwrap_err();
        assert!(
            error.starts_with("cannot move never to the bin: "),
            "{error}"
        );
        assert!(!root.join("one").exists() && root.join("two").exists());
        let late = move_to_bin(&root, &["two".into()], &[], Instant::now(), |_| {
            Err(Error::other("not reached"))
        });
        assert_eq!(
            late.unwrap_err(),
            "cannot move two to the bin: it takes too long"
        );
        for folder in [root, other, bin] {
            fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn the_list_has_the_files_git_does_not_ignore() {
        let root = folder("list");
        write(&root, ".gitignore", "target\n");
        write(&root, ".git/config", "");
        write(&root, "target/built.rs", "");
        write(&root, "src/main.rs", "fn main() {}");
        write(&root, "src/data/cards.toml", "");
        write(&root, "Cargo.toml", "");

        let all = [
            ".gitignore",
            "Cargo.toml",
            "src/data/cards.toml",
            "src/main.rs",
        ];
        assert_eq!(paths(&root, &[]), all);
        assert_eq!(paths(&root, &["*.rs"]), ["src/main.rs"]);
        assert_eq!(
            paths(&root, &["*.rs", "Cargo.toml"]),
            ["Cargo.toml", "src/main.rs"]
        );

        let files = list(&root, &["*.rs".into()], soon()).unwrap();
        assert_eq!(files[0].size, 12);
        assert!(files[0].modified.is_some());

        assert!(list(&root, &["[".into()], soon()).is_err());
        assert!(list(&root.join("gone"), &[], soon()).is_err());
        let late = list(&root, &[], Instant::now()).unwrap_err();
        assert_eq!(late, OUT_OF_TIME);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_gitignore_that_is_a_pipe_is_not_waited_for() {
        let folder = folder("ignore-pipe");
        write(&folder, "a", "");
        let made = std::process::Command::new("mkfifo")
            .arg(folder.join("pipe"))
            .status();
        assert!(made.unwrap().success());
        std::os::unix::fs::symlink("pipe", folder.join(".gitignore")).unwrap();
        let (send, listed) = std::sync::mpsc::channel();
        let root = folder.clone();
        std::thread::spawn(move || send.send(list(&root, &[], soon())));
        let listed = listed.recv_timeout(Duration::from_secs(10));
        let listed = listed.expect("it waits").unwrap();
        assert_eq!(listed.len(), 1);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_files_inside_the_root_are_read() {
        let folder = folder("read");
        write(&folder, "secret", "secret");
        write(&folder, "root/src/main.rs", "fn main() {}");
        let root = folder.join("root");

        assert_eq!(
            read(&root, "src/main.rs", MAX_FILE_SIZE).unwrap(),
            b"fn main() {}"
        );
        let absolute = folder.join("secret");
        for path in ["../secret", "src/../../secret", absolute.to_str().unwrap()] {
            let error = read(&root, path, MAX_FILE_SIZE).unwrap_err();
            assert_eq!(error, format!("{path} is not inside the project"));
        }
        assert_eq!(
            read(&root, "src", MAX_FILE_SIZE).unwrap_err(),
            "cannot read src: it is a folder, not a file"
        );
        assert!(
            read(&root, "gone.rs", MAX_FILE_SIZE)
                .unwrap_err()
                .starts_with("cannot read gone.rs")
        );

        let large = File::create(root.join("large")).unwrap();
        large.set_len(MAX_FILE_SIZE).unwrap();
        assert!(read(&root, "large", MAX_FILE_SIZE).is_ok());
        large.set_len(MAX_FILE_SIZE + 1).unwrap();
        assert!(
            read(&root, "large", MAX_FILE_SIZE)
                .unwrap_err()
                .contains("larger")
        );
        fs::remove_dir_all(folder).unwrap();
    }

    /// This machine standing in for another, which lists what `list` does.
    struct There;

    impl FolderElsewhere for There {
        fn files(&self) -> Option<std::sync::Arc<dyn xm_project::Files>> {
            Some(std::sync::Arc::new(xm_project::LocalFiles))
        }

        fn list(&self, root: &Path) -> Result<Vec<String>, String> {
            // With the links, as git lists them.
            let mut all = vec!["key".to_owned(), "out/key".into(), "same.rs".into()];
            all.extend(list(root, &[], soon())?.into_iter().map(|file| file.path));
            all.sort();
            Ok(all)
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_limits_hold_for_a_root_on_another_machine() {
        use std::os::unix::fs::symlink;

        let folder = folder("elsewhere");
        write(&folder, "secrets/key", "secret");
        write(&folder, "root/main.rs", "fn main() {}");
        write(&folder, "root/src/cards.toml", "ace");
        let root = folder.join("root");
        symlink(folder.join("secrets"), root.join("out")).unwrap();
        symlink(folder.join("secrets/key"), root.join("key")).unwrap();
        symlink("main.rs", root.join("same.rs")).unwrap();

        let listed = |patterns: &[&str], until| {
            let patterns: Vec<_> = patterns.iter().map(|it| (*it).to_owned()).collect();
            list_elsewhere(&There, &root, &patterns, until)
        };
        let files = listed(&[], soon()).unwrap();
        let paths: Vec<_> = files.iter().map(|file| &*file.path).collect();
        assert_eq!(paths, ["main.rs", "src/cards.toml"]);
        assert_eq!((files[0].size, files[0].modified.is_some()), (12, true));
        assert_eq!(listed(&["*.toml"], soon()).unwrap().len(), 1);
        assert_eq!(listed(&[], Instant::now()).unwrap_err(), OUT_OF_TIME);

        let read = |path: &str| read_elsewhere(&There, &root, path);
        assert_eq!(read("src/cards.toml").unwrap(), b"ace");
        assert!(read("same.rs").is_ok());
        for path in ["key", "out/key", "../secrets/key", "src/../../secrets/key"] {
            assert_eq!(
                read(path).unwrap_err(),
                format!("{path} is not inside the project")
            );
        }
        assert!(
            read("gone.rs")
                .unwrap_err()
                .starts_with("cannot read gone.rs")
        );
        let large = File::create(root.join("large")).unwrap();
        large.set_len(MAX_FILE_SIZE).unwrap();
        assert!(read("large").is_ok());
        large.set_len(MAX_FILE_SIZE + 1).unwrap();
        assert!(read("large").unwrap_err().contains("larger"));
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_does_not_lead_out_of_the_root() {
        use std::os::unix::fs::symlink;

        let folder = folder("links");
        write(&folder, "secrets/key", "secret");
        write(&folder, "root/main.rs", "fn main() {}");
        let root = folder.join("root");
        symlink(folder.join("secrets"), root.join("out")).unwrap();
        symlink(folder.join("secrets/key"), root.join("key")).unwrap();
        symlink("main.rs", root.join("same.rs")).unwrap();

        assert_eq!(paths(&root, &[]), ["main.rs"]);
        for path in ["key", "out/key"] {
            let error = read(&root, path, MAX_FILE_SIZE).unwrap_err();
            assert_eq!(error, format!("{path} is not inside the project"));
        }
        assert!(read(&root, "same.rs", MAX_FILE_SIZE).is_ok());
        // The root itself may be reached through one.
        symlink(&root, folder.join("project")).unwrap();
        assert!(read(&folder.join("project"), "main.rs", MAX_FILE_SIZE).is_ok());
        fs::remove_dir_all(folder).unwrap();
    }
}
