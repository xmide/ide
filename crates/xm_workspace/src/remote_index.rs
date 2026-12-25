//! The files of a folder of another machine, for Go to File.
//!
//! Bringing every folder over SFTP to list it would take minutes (decision-54). The
//! other machine lists them itself: git, where the folder is in a repository, so that
//! what it ignores is left out; else find. One command through the connection, whose
//! answer is the whole list.
//!
//! A server reached by FTP runs nothing. Its folders are listed one by one through its
//! files ([`walk_files`]), which is slow: only when the folder is opened and when the
//! user asks (Refresh Explorer), up to a number of files and a time, and Go to File says
//! when the list is not whole. Nothing says what git ignores there: what the settings
//! exclude, and `.git`, are not gone into.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{AppContext, Context, SharedString};
use xm_project::{Excludes, FileIndex, Files};
use xm_ssh::quoted;

use crate::remote::Remote;
use crate::remote_open::tell;
use crate::{NotificationLevel, Workspace};

/// A list longer than this is cut: more bytes than any folder to work in has names.
pub(crate) const MOST_BYTES: usize = 64 * 1024 * 1024;

/// Where the folders are listed one by one: how many files are listed at most, for how
/// long, how deep (a link to a folder above itself has no end), and how many folders
/// are asked for at once.
pub(crate) const WALK_MOST_FILES: usize = 20_000;
const WALK_AT_MOST: Duration = Duration::from_secs(60);
const WALK_DEEPEST: usize = 32;
const WALK_AT_ONCE: usize = 8;

/// The files under `root`, listed folder by folder through `files`: paths from `root`
/// with `/`, sorted, and whether that is all of them. What `excludes` leaves out, and
/// `.git`, are not gone into; a folder that cannot be listed is passed over, but for
/// `root` itself, whose error is why there is no list. It stops at `most` files.
pub(crate) async fn walk_files(
    files: Arc<dyn Files>,
    root: PathBuf,
    excludes: Excludes,
    most: usize,
) -> Result<(Vec<String>, bool), String> {
    let started = Instant::now();
    let (mut found, mut whole) = (Vec::new(), true);
    let mut level = vec![root.clone()];
    let mut depth = 0;
    'walk: while !level.is_empty() {
        let mut inside = Vec::new();
        for folders in level.chunks(WALK_AT_ONCE) {
            let listed = folders.iter().map(|folder| files.list(folder));
            let listed = futures::future::join_all(listed).await;
            for (folder, listed) in folders.iter().zip(listed) {
                let entries = match listed {
                    Ok(entries) => entries,
                    Err(error) if *folder == root => return Err(error.to_string()),
                    Err(_) => continue,
                };
                for entry in entries {
                    let path = folder.join(&entry.name);
                    if excludes.excludes(&path, entry.is_directory) {
                        continue;
                    }
                    if entry.is_directory {
                        if entry.name != ".git" {
                            inside.push(path);
                        }
                        continue;
                    }
                    let Some(name) = path.strip_prefix(&root).ok().and_then(Path::to_str) else {
                        continue;
                    };
                    found.push(name.replace(std::path::MAIN_SEPARATOR, "/"));
                }
            }
            if found.len() >= most || started.elapsed() >= WALK_AT_MOST {
                whole = false;
                break 'walk;
            }
        }
        depth += 1;
        if depth >= WALK_DEEPEST && !inside.is_empty() {
            whole = false;
            break;
        }
        level = inside;
    }
    found.sort();
    found.dedup();
    found.truncate(most);
    Ok((found, whole))
}

/// The files of `root` on the machine of `connection`: paths from `root`, with `/`,
/// sorted. Those git ignores are left out where `root` is in a repository and git is
/// there, unless `ignored` asks for them too. Or what ssh, or the other machine, says of why not.
///
/// The script is what `sh` reads, not an argument of ssh: the shell the user has there
/// sees one word, and `root` is quoted in the script, so nothing in it is an option or a
/// command.
pub(crate) fn list_files_there(
    connection: &Remote,
    root: &Path,
    ignored: bool,
) -> Result<Vec<String>, String> {
    let Some(root) = root.to_str() else {
        return Err("the path of the folder is not text".into());
    };
    let git = match ignored {
        true => "",
        false => "git ls-files -z --cached --others --exclude-standard 2>/dev/null && exit 0\n",
    };
    let script = format!(
        "cd -- {} || exit 1\n{git}exec find . -name .git -prune -o -type f -print0\n",
        quoted(root)
    );
    let output = run_script_there(connection, &script)?;
    let listed = &output[..output.len().min(MOST_BYTES)];
    let names = listed
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty());
    let names = names.filter_map(|name| std::str::from_utf8(name).ok());
    let mut files: Vec<_> = names
        .map(|name| name.trim_start_matches("./").to_owned())
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

/// What `script`, for `sh`, prints on the machine of `connection`. Or what ssh, or the other
/// machine, says if it failed.
pub(crate) fn run_script_there(connection: &Remote, script: &str) -> Result<Vec<u8>, String> {
    let output = match connection {
        Remote::Ssh(connection) => {
            let mut ssh = connection.ssh(&[]);
            ssh.arg("sh")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut ssh = ssh.spawn().map_err(|error| error.to_string())?;
            if let Some(mut input) = ssh.stdin.take() {
                let _ = input.write_all(script.as_bytes());
            }
            ssh.wait_with_output()
        }
        // No shell of the user's in between: the script is a word of its own.
        Remote::Container { docker, id } => docker.exec(id, script, &[], None),
        Remote::Ftp(_) => return Err("nothing can be run on a server reached by FTP".into()),
    };
    let output = output.map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(output.stdout)
}

impl Workspace {
    /// Whether there is a list of all the files of the folder: always for a folder of
    /// this machine, and for another's when the window has a connection to list with.
    pub(crate) fn has_file_list(&self) -> bool {
        self.machine().is_none() || self.file_index.is_some()
    }

    /// Lists the files of the folder on the other machine, and gives them to the index
    /// when the answer comes. Nothing in a window of this machine, with no connection,
    /// or while a list is being made.
    pub(crate) fn list_remote_files(&mut self, cx: &mut Context<Self>) {
        let (Some(connection), Some(project)) = (&self.remote_connection, &self.project) else {
            return;
        };
        if self.machine().is_none() {
            return;
        }
        // A server that only has files lists nothing by itself.
        if connection.programs().is_none() {
            return self.walk_remote_files(false, cx);
        }
        if std::mem::replace(&mut self.remote_listing, true) {
            return;
        }
        let root = project.entry(project.root()).path().to_path_buf();
        if self
            .file_index
            .as_ref()
            .is_none_or(|index| index.root() != root)
        {
            self.file_index = Some(FileIndex::given(&root));
        }
        let (connection, of) = (connection.clone(), root.clone());
        let ignored = self
            .file_index
            .as_ref()
            .is_some_and(FileIndex::includes_ignored);
        let listing =
            cx.background_spawn(async move { list_files_there(&connection, &of, ignored) });
        cx.spawn(async move |this, cx| {
            let listed = listing.await;
            let _ = this.update(cx, |this, cx| {
                this.remote_listing = false;
                // Asked for the other way meanwhile: that is the list to have.
                if this
                    .file_index
                    .as_ref()
                    .is_some_and(|it| it.includes_ignored() != ignored)
                {
                    return this.list_remote_files(cx);
                }
                let index = this
                    .file_index
                    .as_ref()
                    .filter(|index| index.root() == root);
                match (listed, index) {
                    (Ok(files), Some(index)) => {
                        index.give(files);
                        this.refresh_file_finder(cx);
                    }
                    // Not said while it is not connected: that was said.
                    (Err(why), Some(_)) if this.not_connected().is_none() => {
                        let text = format!("The files of the folder were not listed: {why}");
                        tell(NotificationLevel::Error, text, cx);
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// Lists the files of a folder on a server that runs nothing, folder by folder, and
    /// gives them to the index. Once: again only if `again`, which is what Refresh
    /// Explorer asks, or if the last time there was no list.
    pub(crate) fn walk_remote_files(&mut self, again: bool, cx: &mut Context<Self>) {
        let (Some(connection), Some(project)) = (&self.remote_connection, &self.project) else {
            return;
        };
        if self.machine().is_none() || connection.programs().is_some() {
            return;
        }
        let root = project.entry(project.root()).path().to_path_buf();
        let listed = self.file_index.as_ref();
        let listed = listed.is_some_and(|index| index.root() == root);
        if self.remote_listing || (listed && !again) {
            return;
        }
        self.remote_listing = true;
        if !listed {
            self.file_index = Some(FileIndex::given(&root));
        }
        let patterns = self.file_excludes(cx);
        let excludes = Excludes::new(&root, &patterns);
        let walk = walk_files(self.files(), root.clone(), excludes, self.most_walked_files);
        let walk = cx.background_spawn(walk);
        self.tell_file_list(cx);
        cx.spawn(async move |this, cx| {
            let walked = walk.await;
            let _ = this.update(cx, |this, cx| {
                this.remote_listing = false;
                let index = this.file_index.as_ref();
                let Some(index) = index.filter(|index| index.root() == root) else {
                    return;
                };
                match walked {
                    Ok((files, whole)) => {
                        this.file_list_cut = !whole;
                        index.give(files);
                        this.refresh_file_finder(cx);
                    }
                    Err(why) => {
                        // No list: the next time Go to File is asked for, it is tried again.
                        this.file_index = None;
                        if this.not_connected().is_none() {
                            let text = format!("The files of the folder were not listed: {why}");
                            tell(NotificationLevel::Error, text, cx);
                        }
                    }
                }
                this.tell_file_list(cx);
            });
        })
        .detach();
    }

    /// What Go to File says of its list, where the folders are listed one by one: that
    /// it is being made, or that it is not whole.
    pub(crate) fn file_list_note(&self) -> Option<SharedString> {
        let walked = self.remote_connection.as_ref()?.programs().is_none();
        if !walked || self.machine().is_none() {
            return None;
        }
        if self.remote_listing {
            return Some("Listing the files of the server, folder by folder...".into());
        }
        self.file_list_cut.then(|| {
            "Not every file is listed: the folder has too many, or took too long. Refresh \
             Explorer lists it again."
                .into()
        })
    }

    /// Gives Go to File, if it is open, what is said of its list now.
    fn tell_file_list(&mut self, cx: &mut Context<Self>) {
        let note = self.file_list_note();
        if let Some((finder, _)) = &self.file_finder {
            finder.update(cx, |finder, cx| finder.set_note(note, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use xm_project::LocalFiles;

    use super::*;

    #[test]
    fn a_folder_is_walked_without_what_is_excluded_and_up_to_its_limits() {
        let root = std::env::temp_dir().join(format!("xmide-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let names = [
            "b.txt",
            "src/a.rs",
            "src/deep/c.rs",
            ".git/HEAD",
            "out/big.bin",
        ];
        for name in names {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let walk = |patterns: &[&str], most| {
            let patterns: Vec<String> = patterns.iter().map(ToString::to_string).collect();
            let excludes = Excludes::new(&root, &patterns);
            let walk = walk_files(Arc::new(LocalFiles), root.clone(), excludes, most);
            futures::executor::block_on(walk)
        };
        // All of it, sorted, without `.git` and what is excluded.
        let all = ["b.txt", "out/big.bin", "src/a.rs", "src/deep/c.rs"].map(str::to_owned);
        assert_eq!(walk(&[], 100), Ok((all.to_vec(), true)));
        let kept = ["b.txt", "src/a.rs"].map(str::to_owned);
        assert_eq!(walk(&["out/", "deep"], 100), Ok((kept.to_vec(), true)));
        // No more than so many: said not to be whole.
        let (some, whole) = walk(&[], 2).unwrap();
        assert_eq!((some.len(), whole), (2, false));
        // A link to the folder itself has no end: the walk has one.
        std::os::unix::fs::symlink(&root, root.join("src/again")).unwrap();
        let (looped, whole) = walk(&[], 100).unwrap();
        assert!(!whole && looped.len() > all.len(), "{}", looped.len());
        // A folder that is not there is why there is no list.
        let none = Excludes::new(&root, &[]);
        let walk = walk_files(Arc::new(LocalFiles), root.join("none"), none, 100);
        assert!(futures::executor::block_on(walk).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
