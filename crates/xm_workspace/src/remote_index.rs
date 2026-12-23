//! The files of a folder of another machine, for Go to File.
//!
//! Bringing every folder over SFTP to list it would take minutes (decision-54). The
//! other machine lists them itself: git, where the folder is in a repository, so that
//! what it ignores is left out; else find. One command through the connection, whose
//! answer is the whole list.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use gpui::{AppContext, Context};
use xm_project::FileIndex;
use xm_ssh::quoted;

use crate::remote::Remote;
use crate::remote_open::tell;
use crate::{NotificationLevel, Workspace};

/// A list longer than this is cut: more bytes than any folder to work in has names.
pub(crate) const MOST_BYTES: usize = 64 * 1024 * 1024;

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
        Remote::Container { docker, id } => docker.exec(id, &script, &[], None),
        Remote::Ftp(_) => return Err("nothing can be run on a server reached by FTP".into()),
    };
    let output = output.map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let listed = &output.stdout[..output.stdout.len().min(MOST_BYTES)];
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
        // A server that only has files lists nothing by itself.
        if self.machine().is_none() || connection.programs().is_none() {
            return;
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
}
