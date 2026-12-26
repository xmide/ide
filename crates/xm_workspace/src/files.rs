//! The files of the window's machine (decision-54), asked without waiting on the UI thread.
//!
//! A request runs in the background. Files that are quick, as those of this machine are,
//! get a moment to answer, and what follows is then done at once: a file of the local disk
//! opens with no "Opening…" in between. Otherwise what follows is done when the answer
//! comes, from the window that asked or, if it was closed meanwhile, from the one in use.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext, AsyncApp, AsyncWindowContext, Context, Task, WeakEntity, Window};
use xm_project::{FileFormat, FileStamp, FileTask, Files, TextFile};

use xm_text::Buffer;

use crate::Workspace;
use crate::local_history::write_and_keep;

/// How long the UI thread waits for quick files before it goes on without the answer.
const QUICK_WAIT: Duration = Duration::from_millis(4);

/// What came of a write: see [`Workspace::write_in_order`].
pub(crate) enum Written {
    /// With how the file looks afterwards.
    Done(Option<FileStamp>),
    /// Nothing was written: another program changed the file, which looks like this now, or
    /// deleted it.
    Changed(Option<FileStamp>),
    /// With how the file looks now, if that is known: a part of it may be written.
    Failed(io::Error, Option<FileStamp>),
}

/// The file that a write is meant to replace, and no other.
pub(crate) struct Known {
    /// How it looked when it was read or last written here.
    pub(crate) disk: Option<FileStamp>,
    /// Whether it is also written if it is gone, which puts it back.
    pub(crate) or_gone: bool,
}

/// Whether a file has `text`, written as `format` says: whatever wrote it, nothing in it is
/// another. Its line breaks are of the format, and may be others in the text.
pub(crate) fn has_text(file: &TextFile, text: &Buffer, format: FileFormat) -> bool {
    let plain = |text: &str| text.replace("\r\n", "\n");
    file.format == format && plain(&file.text) == plain(&text.text())
}

/// Does `then` in the window that `cx` is of or, if it was closed, in the one in use: its tabs
/// may have gone to another window before, and what the files did is done all the same.
pub(crate) fn in_open_window<R>(
    workspace: &WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
    then: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R,
) -> Option<R> {
    if cx.update(|_, _| ()).is_ok() {
        return workspace.update_in(cx, then).ok();
    }
    // What is asked through a closed window fails: without it, then.
    let cx: &mut AsyncApp = cx;
    let its = workspace.update(cx, |workspace, _| workspace.area.window);
    let done = its.ok()?.update(cx, |_, window, cx| {
        workspace.update(cx, |workspace, cx| then(workspace, window, cx))
    });
    done.ok()?.ok()
}

impl Workspace {
    /// The files of the machine this window works on.
    pub fn files(&self) -> Arc<dyn Files> {
        self.files.clone()
    }

    /// Makes the window work on the files of another machine.
    pub fn set_files(&mut self, files: Arc<dyn Files>) {
        self.files = files;
    }

    /// Runs a request to the files in the background. The answer, if it came in the moment
    /// quick files are given; or else the task that will have it.
    pub(crate) fn ask_files<T: Send + 'static>(
        &self,
        request: FileTask<T>,
        cx: &App,
    ) -> Result<T, Task<T>> {
        let task = cx.background_spawn(request);
        if !self.files.is_quick() {
            return Err(task);
        }
        let waited = cx
            .background_executor()
            .block_with_timeout(QUICK_WAIT, task);
        waited.map_err(|rest| cx.background_spawn(rest))
    }

    /// [`Self::ask_files`], and `then` with the answer: now if it came at once, later if
    /// not, and never if the workspace is gone before.
    pub(crate) fn after_files<T: Send + 'static, R: 'static>(
        &mut self,
        request: FileTask<T>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) -> R + 'static,
    ) -> Task<Option<R>> {
        match self.ask_files(request, cx) {
            Ok(answer) => Task::ready(Some(then(self, answer, window, cx))),
            Err(rest) => cx.spawn_in(window, async move |workspace, cx| {
                let answer = rest.await;
                in_open_window(&workspace, cx, |workspace, window, cx| {
                    then(workspace, answer, window, cx)
                })
            }),
        }
    }

    /// [`Self::ask_files`], and `then` with the answer, for what needs no window: now if it
    /// came at once, later if not, and never if the workspace is gone before.
    pub(crate) fn when_files<T: Send + 'static>(
        &mut self,
        request: FileTask<T>,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        match self.ask_files(request, cx) {
            Ok(answer) => then(self, answer, cx),
            Err(rest) => cx
                .spawn(async move |workspace, cx| {
                    let answer = rest.await;
                    let then =
                        |workspace: &mut Self, cx: &mut Context<Self>| then(workspace, answer, cx);
                    workspace.update(cx, then).ok();
                })
                .detach(),
        }
    }

    /// The request that writes `text` to the file at `path` once every write of it asked
    /// for before has ended, so that they reach the file in that order. With `known`, only if
    /// no other program changed the file: it is looked at right before, and read if it does
    /// not look the same, as it may still have the same text. `last` is what the file was last
    /// known to have.
    pub(crate) fn write_in_order(
        &mut self,
        path: &Path,
        text: Buffer,
        format: FileFormat,
        last: Option<Buffer>,
        known: Option<Known>,
        cx: &App,
    ) -> FileTask<Written> {
        // Closed when this write ends, or is given up. It has how the file looked
        // then: whoever writes next may not have been told yet.
        let (ended, end) = async_channel::bounded(1);
        let before = self.writes.insert(path.to_path_buf(), end);
        self.writes.retain(|_, end| !end.is_closed());
        let (files, path) = (self.files.clone(), path.to_path_buf());
        let keeper = self.keeper(cx);
        Box::pin(async move {
            let before = match before {
                Some(before) => before.recv().await.ok(),
                None => None,
            };
            if let Some(known) = known {
                let now = files.stamp(&path).await;
                let mut is_known = now == known.disk || Some(now) == before;
                if let Some(last) = last.as_ref().filter(|_| !is_known && now.is_some()) {
                    let read = files.read_text(&path).await;
                    is_known = read.is_ok_and(|read| has_text(&read, last, format));
                }
                if !is_known && !(now.is_none() && known.or_gone) {
                    return Written::Changed(now);
                }
            }
            let what = (&*path, text, format);
            let written = write_and_keep(keeper.as_ref(), &files, what, last).await;
            let stamp = files.stamp(&path).await;
            if written.is_ok() || stamp.is_some() {
                let _ = ended.try_send(stamp);
            }
            match written {
                Ok(()) => Written::Done(stamp),
                Err(error) => Written::Failed(error, stamp),
            }
        })
    }

    /// Whether a write of the file at `path` was asked for and has not ended.
    pub(crate) fn is_being_written(&self, path: &Path) -> bool {
        self.writes.get(path).is_some_and(|end| !end.is_closed())
    }
}
