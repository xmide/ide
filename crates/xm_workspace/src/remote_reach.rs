//! How the folder of a window on another machine is reached by what reads a whole project
//! without being the window: the plugins (decision-73). The window says it here, and
//! again as it connects and loses the connection, so that whoever was given a folder
//! always reads through what the window works through now, and never on this machine.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use gpui::{App, Global};
use xm_project::{Files, FolderElsewhere};

use crate::Workspace;
use crate::remote::Remote;
use crate::remote_index::list_files_there;

/// What a window works through now. Nothing while it has no connection.
type Through = Option<(Arc<dyn Files>, Remote)>;

/// How one folder is reached. Whoever asked keeps it after the window left the folder:
/// from then on it reaches nothing.
#[derive(Default)]
struct Reach(Mutex<Through>);

impl Reach {
    fn set(&self, through: Through) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = through;
    }

    fn through(&self) -> Through {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl FolderElsewhere for Reach {
    fn files(&self) -> Option<Arc<dyn Files>> {
        self.through().map(|(files, _)| files)
    }

    fn list(&self, root: &Path) -> Result<Vec<String>, String> {
        match self.through() {
            Some((_, connection)) => list_files_there(&connection, root, false),
            None => Err("the machine of the project is not connected".into()),
        }
    }

    fn programs(&self) -> Option<Arc<dyn xm_process::Programs>> {
        let (_, connection) = self.through()?;
        connection.programs().filter(|_| connection.is_open())
    }
}

/// The window's hold on the reach of its folder: gone with the folder, or the window.
pub(crate) struct KeptReach(Arc<Reach>);

impl KeptReach {
    /// For whoever keeps it for as long as the window has the folder.
    pub(crate) fn reach(&self) -> Arc<dyn FolderElsewhere> {
        self.0.clone()
    }
}

impl Drop for KeptReach {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

/// The folders of other machines that windows have open.
#[derive(Default)]
pub struct FoldersElsewhere(Vec<(PathBuf, Weak<KeptReach>)>);

impl Global for FoldersElsewhere {}

impl FoldersElsewhere {
    /// How `path` is reached, if it is in a folder of another machine that a window has
    /// open. A path has no machine in it (decision-54): the same one open on this
    /// machine too is taken for the other's.
    pub fn of(&self, path: &Path) -> Option<Arc<dyn FolderElsewhere>> {
        let inside = self.0.iter().filter(|(folder, _)| path.starts_with(folder));
        let kept = inside.filter_map(|(_, kept)| kept.upgrade()).next()?;
        Some(kept.0.clone())
    }
}

impl Workspace {
    /// Says how the folder is reached now, in a window that works on another machine:
    /// when it is opened, and from time to time after.
    pub(crate) fn tell_reach(&mut self, cx: &mut App) {
        let (Some(_), Some(project)) = (&self.machine, &self.project) else {
            return;
        };
        let kept = self.remote_reach.get_or_insert_with(|| {
            let kept = Arc::new(KeptReach(Arc::default()));
            let folder = project.entry(project.root()).path().to_path_buf();
            let all = &mut cx.default_global::<FoldersElsewhere>().0;
            all.retain(|(_, other)| other.strong_count() > 0);
            all.push((folder, Arc::downgrade(&kept)));
            kept
        });
        let connection = self.remote_connection.clone();
        kept.0
            .set(connection.map(|connection| (self.files.clone(), connection)));
    }
}
