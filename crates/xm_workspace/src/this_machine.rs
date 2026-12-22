//! Files and folders of this machine that are asked for in a window that works on another.
//!
//! A window has one machine (decision-54): its files are that machine's, and a path of
//! this one opened through them would be looked for there. So what is of this machine (a
//! drop from outside, what the system's dialogs choose, a recent folder, the user's own
//! settings and themes) opens in another window, which the application makes.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{App, Context, Global, Window};

use crate::{Notification, NotificationLevel, Workspace, notify};

/// What opens paths of this machine in a new window.
type Open = dyn Fn(Vec<PathBuf>, &mut App);

/// How the application opens files and folders of this machine in a new window.
#[derive(Clone)]
pub struct LocalWindows(Rc<Open>);

impl Global for LocalWindows {}

impl LocalWindows {
    /// Says how: `open` gets the paths, a folder among them to be the window's.
    pub fn set(open: impl Fn(Vec<PathBuf>, &mut App) + 'static, cx: &mut App) {
        cx.set_global(Self(Rc::new(open)));
    }
}

impl Workspace {
    /// Whether `paths`, which are of this machine, are not for this window because it
    /// works on another: then they open in a new window, once what is being done is done;
    /// or, with no way to make one, the user is told.
    pub(crate) fn opens_elsewhere(&self, paths: &[PathBuf], cx: &mut App) -> bool {
        let Some(machine) = self.machine() else {
            return false;
        };
        if paths.is_empty() {
            return true;
        }
        match cx.try_global::<LocalWindows>().cloned() {
            Some(windows) => {
                let paths = paths.to_vec();
                cx.defer(move |cx| (windows.0)(paths, cx));
            }
            None => {
                let name = paths[0].display();
                let text = format!(
                    "{name} is on this machine and this window works on {machine}: \
                     open it in another window."
                );
                let level = NotificationLevel::Info;
                notify(Notification::new(level, "Remote Folder", text), cx);
            }
        }
        true
    }

    /// Opens a file of this machine, whatever machine the window works on: in a tab here,
    /// or in another window.
    pub(crate) fn open_local_file(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.opens_elsewhere(&[path.to_path_buf()], cx) {
            self.open_file(path, window, cx);
        }
    }
}
