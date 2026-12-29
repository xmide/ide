//! The files of a container: [`Files`] over `docker exec`.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{Duration, UNIX_EPOCH};

use xm_process::token;
use xm_project::{Delete, FileStamp, FileTask, Files, Listed, OpenError};

use crate::{Docker, said};

/// How a script ends when what it was asked about is not there.
const MISSING: i32 = 3;
/// When something is already where it was to put something.
const TAKEN: i32 = 4;
/// When a file has more bytes than were asked for: it prints how many.
const TOO_LARGE: i32 = 5;
/// When what is there cannot be read by this user, or is no file.
const REFUSED: i32 = 6;

/// What is in a directory, each name after `d` or `f` and before a zero byte: a name
/// can have anything else in it. A link to a directory is a directory.
const LIST: &str = r#"[ -e "$1" ] || exit 3
cd -- "$1" || exit 1
for it in .* *; do
  case $it in .|..) continue;; esac
  [ -e "$it" ] || [ -L "$it" ] || continue
  if [ -d "$it" ]; then printf 'd%s\0' "$it"; else printf 'f%s\0' "$it"; fi
done"#;

const REAL_PATH: &str = r#"[ -e "$1" ] || exit 3
readlink -f -- "$1""#;

/// The size is asked first, so that a huge file is never brought.
const READ: &str = r#"[ -e "$1" ] || exit 3
[ -f "$1" ] || { echo "it is not a file" >&2; exit 6; }
[ -r "$1" ] || { echo "you have no permission to read it" >&2; exit 6; }
size=$(wc -c < "$1") || exit 1
[ "$size" -le "$2" ] || { echo "$size"; exit 5; }
exec cat -- "$1""#;

/// Into the file that is there, which keeps its owner and permissions, and through a
/// link to what it leads to. But first all of the `$3` bytes to one of its own, `$2`: if the
/// command is ended here, what it read ends there too, and the file is left as it was. Where
/// none can be made for that, as with a disk that is only read, it is written at once.
const WRITE: &str = r#"new=${TMPDIR:-/tmp}/$2
(umask 077; set -C; : > "$new") 2>/dev/null || exec cat > "$1"
cat > "$new" && [ "$(wc -c < "$new")" -eq "$3" ] && cat < "$new" > "$1"
code=$?
rm -f -- "$new"
exit $code"#;

/// When it was written, in seconds since 1970, and its bytes; of what a link leads to.
const STAMP: &str = r#"stat -L -c '%Y %s' -- "$1""#;

const CREATE: &str = r#"[ -e "$1" ] || [ -L "$1" ] && exit 4
if [ "$2" = directory ]; then mkdir -- "$1"; else set -C; : > "$1"; fi"#;

/// Closed to others from the start: some `mkdir` (busybox) only change the mode of `-m` once
/// the directory is there, and a list of access rights of the folder it is in goes over the
/// mask where there is no `-m`.
pub(crate) const CREATE_PRIVATE: &str = r#"[ -e "$1" ] || [ -L "$1" ] && exit 4
umask 077
mkdir -m 700 -- "$1""#;

const RENAME: &str = r#"[ -e "$1" ] || [ -L "$1" ] || exit 3
[ -e "$2" ] || [ -L "$2" ] && exit 4
mv -- "$1" "$2""#;

const DELETE: &str = r#"[ -e "$1" ] || [ -L "$1" ] || exit 3
rm -rf -- "$1""#;

const DELETE_EMPTY: &str = r#"rmdir -- "$1""#;

/// The files of one container. Each request runs a command and waits for it, on
/// whatever thread polls the answer.
#[derive(Clone, Debug)]
pub struct ContainerFiles {
    docker: Docker,
    container: String,
}

impl ContainerFiles {
    pub(crate) fn new(docker: Docker, container: &str) -> Self {
        Self {
            docker,
            container: container.into(),
        }
    }

    /// Runs a script with paths, and more, as its arguments. What it printed, if it
    /// ended well; else the error its ending stands for.
    fn ask<T: Send + 'static>(
        &self,
        script: &'static str,
        paths: &[&Path],
        more: &[&str],
        input: Option<Vec<u8>>,
        then: impl FnOnce(io::Result<Output>) -> T + Send + 'static,
    ) -> FileTask<T> {
        let this = self.clone();
        let paths: Vec<_> = paths
            .iter()
            .map(|path| path.to_str().map(str::to_owned))
            .collect();
        let more: Vec<_> = more.iter().map(|it| (*it).to_owned()).collect();
        Box::pin(async move {
            let Some(mut arguments) = paths.into_iter().collect::<Option<Vec<String>>>() else {
                let not_text = io::Error::new(io::ErrorKind::InvalidInput, "the path is not text");
                return then(Err(not_text));
            };
            arguments.extend(more);
            let arguments: Vec<_> = arguments.iter().map(String::as_str).collect();
            then(this.docker.exec(&this.container, script, &arguments, input))
        })
    }
}

/// What a script printed, or the error that the way it ended stands for.
fn printed(output: io::Result<Output>) -> io::Result<Vec<u8>> {
    let output = output?;
    let kind = match output.status.code() {
        Some(0) => return Ok(output.stdout),
        Some(MISSING) => io::ErrorKind::NotFound,
        Some(TAKEN) => io::ErrorKind::AlreadyExists,
        Some(REFUSED) => return Err(io::Error::new(io::ErrorKind::InvalidInput, said(&output))),
        _ => return Err(io::Error::other(said(&output))),
    };
    Err(kind.into())
}

impl Files for ContainerFiles {
    fn list(&self, path: &Path) -> FileTask<io::Result<Vec<Listed>>> {
        self.ask(LIST, &[path], &[], None, |output| {
            let printed = printed(output)?;
            let entries = printed.split(|byte| *byte == 0);
            let listed = entries.filter_map(|entry| {
                let (kind, name) = entry.split_first()?;
                Some(Listed {
                    name: String::from_utf8_lossy(name).into_owned(),
                    is_directory: *kind == b'd',
                })
            });
            Ok(listed.collect())
        })
    }

    fn real_path(&self, path: &Path) -> FileTask<io::Result<PathBuf>> {
        self.ask(REAL_PATH, &[path], &[], None, |output| {
            let printed = String::from_utf8(printed(output)?);
            let printed = printed.map_err(|_| io::Error::other("the path is not text"))?;
            // The line ends after it; a name may end in a line break of its own.
            Ok(printed.strip_suffix('\n').unwrap_or(&printed).into())
        })
    }

    fn read(&self, path: &Path, limit: u64) -> FileTask<Result<Vec<u8>, OpenError>> {
        self.ask(READ, &[path], &[&limit.to_string()], None, move |output| {
            let too_large = |output: &Output| {
                let size = String::from_utf8_lossy(&output.stdout);
                (output.status.code() == Some(TOO_LARGE)).then(|| size.trim().parse().ok())
            };
            match output.as_ref().ok().and_then(too_large) {
                Some(size) => Err(OpenError::TooLarge {
                    size: size.unwrap_or(limit + 1),
                    limit,
                }),
                None => printed(output).map_err(OpenError::Io),
            }
        })
    }

    fn write(&self, path: &Path, bytes: Vec<u8>) -> FileTask<io::Result<()>> {
        let (new, size) = (format!("xmide-file-{}", token()), bytes.len().to_string());
        self.ask(WRITE, &[path], &[&new, &size], Some(bytes), |output| {
            printed(output).map(drop)
        })
    }

    fn stamp(&self, path: &Path) -> FileTask<Option<FileStamp>> {
        self.ask(STAMP, &[path], &[], None, |output| {
            let printed = String::from_utf8(printed(output).ok()?).ok()?;
            let (modified, size) = printed.trim().split_once(' ')?;
            let modified = UNIX_EPOCH + Duration::from_secs(modified.parse().ok()?);
            Some(FileStamp::new(modified, size.parse().ok()?))
        })
    }

    fn create(&self, path: &Path, directory: bool) -> FileTask<io::Result<()>> {
        let kind = if directory { "directory" } else { "file" };
        self.ask(CREATE, &[path], &[kind], None, |output| {
            printed(output).map(drop)
        })
    }

    fn create_private(&self, path: &Path) -> FileTask<io::Result<()>> {
        self.ask(CREATE_PRIVATE, &[path], &[], None, |output| {
            printed(output).map(drop)
        })
    }

    fn rename(&self, from: &Path, to: &Path) -> FileTask<io::Result<()>> {
        self.ask(RENAME, &[from, to], &[], None, |output| {
            printed(output).map(drop)
        })
    }

    fn delete_empty(&self, path: &Path) -> FileTask<io::Result<()>> {
        self.ask(DELETE_EMPTY, &[path], &[], None, |output| {
            printed(output).map(drop)
        })
    }

    /// A container has one disk as a rule, so what is held under `/tmp` is moved there
    /// by name alone.
    fn holding_folder(&self) -> PathBuf {
        PathBuf::from("/tmp")
    }

    fn delete(&self, path: &Path, how: Delete) -> FileTask<io::Result<()>> {
        if how == Delete::ToTrash {
            let none = io::Error::new(io::ErrorKind::Unsupported, "a container has no Trash");
            return Box::pin(async move { Err(none) });
        }
        self.ask(DELETE, &[path], &[], None, |output| {
            printed(output).map(drop)
        })
    }
}
