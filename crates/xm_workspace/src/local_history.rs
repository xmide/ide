//! The local history: what each file had is kept when it is saved here and when another
//! program changes it, for the user to go back to (see `History` in `xm_project`).
//!
//! It is one for all the windows. What is to be kept waits in a line for one background
//! task, so that the versions of a file are in the order they happened.
//!
//! What the IDE writes passes by [`Keeper::write`] or says itself what it wrote over: what
//! a file had is looked at right before, so a change nobody had seen yet is kept too. What
//! others write is kept when it is seen: in an open file when its tab is looked at
//! (`disk_changes.rs`), and in one that is not when the index of the project tells of it,
//! so what that one had before the first change is not known. The index has no files that
//! git ignores, and on another machine it does not tell of files whose text changed: those
//! are only kept while they are open.
//!
//! Nothing is kept of the files of the IDE itself that can have a secret ([`OwnFiles`]). On another
//! machine it is not known which those are.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui::{App, AppContext, BorrowAppContext, Context, Global, Subscription, Task};
use xm_project::{
    FileChange, FileFormat, Files, History, HistoryFile, HistoryLimits, MAX_VERSION_SIZE, OwnFiles,
    TextFile, VersionKind,
};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};
use xm_text::Buffer;

use crate::{SessionStore, Workspace};

const DAYS_KEY: &str = "local_history.days";
const SIZE_KEY: &str = "local_history.size";

/// The defaults, in days and in megabytes.
const DAYS: i64 = 30;
const SIZE: i64 = 500;

/// When more files than this change at once it is a tool at work, as a checkout or a
/// generator, and not someone editing: they are not read.
const MAX_CHANGED: usize = 500;

/// How often what is too old is looked for.
const CLEANING: Duration = Duration::from_secs(24 * 60 * 60);

/// Registers the settings of the local history.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_local_history_settings(
    registry: &mut SettingsRegistry,
) -> Result<(), RegisterError> {
    let settings = [
        (
            DAYS_KEY,
            (0, 36_500),
            DAYS,
            "How many days the earlier versions of files are kept, those of each save and each \
             change by another program. With 0 none are, and those there are, are deleted \
             when the application starts. It is the same in every window: what a project \
             says of it does not count.",
        ),
        (
            SIZE_KEY,
            (50, 1_000_000),
            SIZE,
            "How many megabytes the earlier versions of all files can take together: over \
             that, the oldest are deleted. Those of one file take a tenth of it at most.",
        ),
    ];
    for (key, (min, max), default, description) in settings {
        registry.register(Setting {
            key: key.into(),
            kind: Kind::Integer { min, max },
            default: Value::Integer(default),
            description: description.into(),
            per_language: false,
        })?;
    }
    Ok(())
}

/// The text of a version that is to be kept, or where it is read.
pub(crate) enum Text {
    Here(String),
    InBuffer(Buffer),
    InFile(Arc<dyn Files>),
}

struct ToKeep {
    of: HistoryFile,
    text: Text,
    kind: VersionKind,
    at: SystemTime,
    limits: HistoryLimits,
    /// The folder of the sessions, none of whose files is kept.
    sessions: Option<PathBuf>,
}

enum Work {
    Keep(ToKeep),
    /// Files or folders went from the first name of each to the second.
    Rename(Vec<(HistoryFile, HistoryFile)>),
    /// Everything asked for before is done: who shows this file, or one in this folder, is told.
    Tell(HistoryFile),
    /// Everything asked for before is done: dropped then.
    Done(async_channel::Sender<()>),
}

/// The local history, a global. While it is not set, nothing is kept.
pub struct LocalHistory {
    folder: PathBuf,
    /// The last file something was kept of: see [`Self::kept`].
    kept: Option<HistoryFile>,
    work: async_channel::Sender<Work>,
    _working: Task<()>,
    /// Says to who observes the global that something was kept.
    _telling: Task<()>,
    _quit: Subscription,
}

impl Global for LocalHistory {}

impl LocalHistory {
    /// The user's own history: see [`xm_project::history_dir`].
    pub fn of_user(cx: &App) -> Option<Self> {
        Some(Self::new(xm_project::history_dir()?, cx))
    }

    /// The history in `folder`. What is over the limits is deleted from it.
    pub fn new(folder: PathBuf, cx: &App) -> Self {
        let (work, to_do) = async_channel::unbounded::<Work>();
        let (kept, to_tell) = async_channel::unbounded::<HistoryFile>();
        let telling = cx.spawn(async move |cx| {
            while let Ok(of) = to_tell.recv().await {
                let told = cx.update(|cx| {
                    if cx.has_global::<Self>() {
                        cx.update_global(|this: &mut Self, _| this.kept = Some(of));
                    }
                });
                if told.is_err() {
                    return;
                }
            }
        });
        let own = folder.clone();
        let limits = limits(cx);
        let working = cx.background_spawn(async move {
            let mut history = History::new(folder);
            let mut cleaned = SystemTime::now();
            history.clean(cleaned, limits);
            let mut told = false;
            while let Ok(work) = to_do.recv().await {
                let next = match work {
                    Work::Keep(next) => next,
                    Work::Rename(renames) => {
                        history.rename(&renames);
                        for (_, to) in &renames {
                            drop(kept.try_send(History::real(to)));
                        }
                        continue;
                    }
                    Work::Tell(of) => {
                        drop(kept.try_send(History::real(&of)));
                        continue;
                    }
                    Work::Done(done) => {
                        drop(done);
                        continue;
                    }
                };
                let own = || OwnFiles::new(next.sessions.as_deref());
                if next.of.machine.is_none() && own().has(&next.of.path) {
                    continue;
                }
                if next
                    .at
                    .duration_since(cleaned)
                    .is_ok_and(|it| it > CLEANING)
                {
                    cleaned = next.at;
                    history.clean(cleaned, next.limits);
                }
                let text = match next.text {
                    Text::Here(text) => text,
                    Text::InBuffer(buffer) => buffer.text(),
                    Text::InFile(files) => match read(&*files, &next.of.path).await {
                        Some(text) => text,
                        None => continue,
                    },
                };
                match history.keep(&next.of, &text, next.kind, next.at, next.limits) {
                    Ok(_) => drop(kept.try_send(History::real(&next.of))),
                    // Once: the next will most likely fail for the same.
                    Err(error) if !std::mem::replace(&mut told, true) => {
                        eprintln!("xmide: the local history cannot be written: {error}");
                    }
                    Err(_) => {}
                }
            }
        });
        // What was saved right before is kept too, if it takes no longer than quitting can.
        let last = work.clone();
        let quit = cx.on_app_quit(move |_| {
            let (done, is_done) = async_channel::bounded(1);
            let asked = last.try_send(Work::Done(done));
            async move {
                if asked.is_ok() {
                    let _ = is_done.recv().await;
                }
            }
        });
        Self {
            folder: own,
            kept: None,
            work,
            _working: working,
            _telling: telling,
            _quit: quit,
        }
    }
}

impl LocalHistory {
    /// Tells who observes the global of `of`, a file or a folder, once all that was asked for
    /// before is done: see [`Self::kept`].
    pub(crate) fn tell(&self, of: HistoryFile) {
        // Fails only when the application ends.
        let _ = self.work.try_send(Work::Tell(of));
    }

    /// The file that the global was changed for, when who observes it is told: something may
    /// have been kept of it, or of what is in it if it is a folder.
    pub(crate) fn kept(&self) -> Option<&HistoryFile> {
        self.kept.as_ref()
    }

    /// Where the history is, for who reads it.
    pub(crate) fn folder(&self) -> PathBuf {
        self.folder.clone()
    }
}

/// The text of a file, if it is one, and not too big to be kept.
async fn read(files: &dyn Files, path: &Path) -> Option<String> {
    let bytes = files.read(path, MAX_VERSION_SIZE).await.ok()?;
    Some(TextFile::from_bytes(bytes).ok()?.text)
}

/// How much is kept. While the user's file with the settings, or what it says of this,
/// cannot be read, nothing is deleted: what is known then could be less than what they
/// asked for. Nor is anything kept if it was not before.
fn limits(cx: &App) -> HistoryLimits {
    let settings = Settings::global(cx);
    let settings = settings.as_ref().map(|all| all.read(cx));
    let number = |key, default| {
        let set = settings.and_then(|all| all.get::<i64>(key, None));
        u64::try_from(set.unwrap_or(default)).unwrap_or_default()
    };
    let is_wrong = settings.is_some_and(|all| {
        let file = all.file(None);
        let mut problems = all.problems().filter(|it| Some(&*it.file) == file);
        problems.any(|it| match &it.key {
            Some(key) => key == DAYS_KEY || key == SIZE_KEY,
            None => true,
        })
    });
    let days = number(DAYS_KEY, DAYS);
    if is_wrong {
        return HistoryLimits {
            age: if days == 0 {
                Duration::ZERO
            } else {
                Duration::MAX
            },
            size: u64::MAX,
        };
    }
    HistoryLimits {
        age: Duration::from_secs(days * 24 * 60 * 60),
        size: number(SIZE_KEY, SIZE) * 1024 * 1024,
    }
}

/// Keeps versions of the files of a window, from any thread.
#[derive(Clone)]
pub(crate) struct Keeper {
    work: async_channel::Sender<Work>,
    machine: Option<String>,
    limits: HistoryLimits,
    sessions: Option<PathBuf>,
}

impl Keeper {
    pub(crate) fn keep(&self, path: &Path, text: Text, kind: VersionKind) {
        let size = match &text {
            Text::Here(text) => text.len(),
            Text::InBuffer(buffer) => buffer.len(),
            Text::InFile(_) => 0,
        };
        if size as u64 > MAX_VERSION_SIZE {
            return;
        }
        let of = HistoryFile {
            machine: self.machine.clone(),
            path: path.to_path_buf(),
        };
        // Fails only when the application ends.
        let _ = self.work.try_send(Work::Keep(ToKeep {
            of,
            text,
            kind,
            at: SystemTime::now(),
            limits: self.limits,
            sessions: self.sessions.clone(),
        }));
    }

    /// Files, or folders with all that is in them, went from the first name of each to the
    /// second, one after another: what was kept of them goes with them. To be said before
    /// anything is kept of what is written there afterwards.
    pub(crate) fn renamed<'a>(&self, renames: impl Iterator<Item = (&'a Path, &'a Path)>) {
        let of = |path: &Path| HistoryFile {
            machine: self.machine.clone(),
            path: path.to_path_buf(),
        };
        let renames: Vec<_> = renames.map(|(from, to)| (of(from), of(to))).collect();
        if !renames.is_empty() {
            let _ = self.work.try_send(Work::Rename(renames));
        }
    }

    /// The file at `path` had `before`, and the IDE wrote `after`.
    pub(crate) fn wrote(&self, path: &Path, before: &str, after: &str) {
        self.keep(path, Text::Here(before.into()), VersionKind::Before);
        self.keep(path, Text::Here(after.into()), VersionKind::Saved);
    }
}

/// Writes `text` to the file at `path`, and keeps it and what the file had: read now, as
/// another program can have written it since it was last looked at. If it is gone, it had
/// `last`.
pub(crate) async fn write_and_keep(
    keeper: Option<&Keeper>,
    files: &Arc<dyn Files>,
    (path, text, format): (&Path, Buffer, FileFormat),
    last: Option<Buffer>,
) -> io::Result<()> {
    if let Some(keeper) = keeper {
        let before = match read(&**files, path).await {
            Some(before) => Some(Text::Here(before)),
            None if files.stamp(path).await.is_none() => last.map(Text::InBuffer),
            // Not a text, or too big.
            None => None,
        };
        if let Some(before) = before {
            keeper.keep(path, before, VersionKind::Before);
        }
    }
    let written = files.write_text(path, &text.text(), format).await;
    if let (Some(keeper), Ok(())) = (keeper, &written) {
        keeper.keep(path, Text::InBuffer(text), VersionKind::Saved);
    }
    written
}

impl Workspace {
    /// What keeps the versions of the files of this window. `None` if none are kept.
    pub(crate) fn keeper(&self, cx: &App) -> Option<Keeper> {
        let work = cx.try_global::<LocalHistory>()?.work.clone();
        let limits = limits(cx);
        (limits.age > Duration::ZERO).then(|| Keeper {
            work,
            machine: self.machine_name(),
            limits,
            sessions: SessionStore::folder(cx),
        })
    }

    /// Whose the versions of the file at `path` are, in this window.
    pub(crate) fn history_file(&self, path: &Path) -> HistoryFile {
        HistoryFile {
            machine: self.machine_name(),
            path: path.to_path_buf(),
        }
    }

    /// The index of the project tells these changes: those of files that are not open as
    /// texts, which `disk_changes.rs` looks at, are kept.
    pub(crate) fn keep_changed_files(
        &self,
        changes: &[(PathBuf, FileChange)],
        cx: &mut Context<Self>,
    ) {
        let keeper = self.keeper(cx).filter(|_| self.files.is_local());
        let Some(keeper) = keeper.filter(|_| changes.len() <= MAX_CHANGED) else {
            return;
        };
        for (path, change) in changes {
            let mut open = self.open_files.iter();
            let is_open = open.any(|file| {
                let view = file.views.first();
                let is_text = view.is_some_and(|view| self.view_document(*view, cx).is_some());
                is_text && self.same_file(&file.path, path)
            });
            if *change == FileChange::Deleted || is_open || self.is_being_written(path) {
                continue;
            }
            let now = Text::InFile(self.files.clone());
            keeper.keep(path, now, VersionKind::Changed);
        }
    }
}
