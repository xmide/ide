//! How the folder of a window on another machine is reached by what reads a whole project
//! without being the window: the plugins (decision-73). The window says it here, and
//! again as it connects and loses the connection, so that whoever was given a folder
//! always reads through what the window works through now, and never on this machine.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use gpui::{App, Context, Global};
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
pub(crate) struct KeptReach {
    reach: Arc<Reach>,
    folder: PathBuf,
    /// The roots of the projects in it that providers are asked about: those with tests,
    /// and those where something can be run.
    roots: Mutex<[HashSet<PathBuf>; 2]>,
}

impl KeptReach {
    /// For whoever keeps it for as long as the window has the folder.
    pub(crate) fn reach(&self) -> Arc<dyn FolderElsewhere> {
        self.reach.clone()
    }
}

impl Drop for KeptReach {
    fn drop(&mut self) {
        self.reach.set(None);
    }
}

/// The folders of other machines that windows have open.
#[derive(Default)]
pub struct FoldersElsewhere {
    windows: Vec<Weak<KeptReach>>,
    /// That of the window which is making the view of an editor, while it is made.
    of_editor: Option<Arc<dyn FolderElsewhere>>,
}

impl Global for FoldersElsewhere {}

impl FoldersElsewhere {
    /// How the project at `root` is reached, if a window that works on another machine has
    /// one there. A path has no machine in it (decision-54): one that is open on this
    /// machine too is taken for the other's (decision-73). One of this machine that is
    /// only inside the path of a folder of another is of this one.
    pub fn of_root(&self, root: &Path) -> Option<Arc<dyn FolderElsewhere>> {
        let mut open = self.windows.iter().filter_map(Weak::upgrade);
        let kept = open.find(|kept| {
            let roots = kept.roots.lock().unwrap_or_else(PoisonError::into_inner);
            roots.iter().any(|roots| roots.contains(root))
        })?;
        Some(kept.reach())
    }

    /// How the file is reached whose editor is being made, if the window that makes it has
    /// it on another machine.
    pub fn of_editor(&self) -> Option<Arc<dyn FolderElsewhere>> {
        self.of_editor.clone()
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
            let kept = Arc::new(KeptReach {
                reach: Arc::default(),
                folder: project.entry(project.root()).path().to_path_buf(),
                roots: Mutex::default(),
            });
            let all = &mut cx.default_global::<FoldersElsewhere>().windows;
            all.retain(|other| other.strong_count() > 0);
            all.push(Arc::downgrade(&kept));
            kept
        });
        let connection = self.remote_connection.clone();
        kept.reach
            .set(connection.map(|connection| (self.files.clone(), connection)));
    }

    /// How what is at `path` is reached, if it is in the folder of this window and that is
    /// on another machine.
    pub(crate) fn reach_of(&self, path: &Path) -> Option<Arc<dyn FolderElsewhere>> {
        let kept = self.remote_reach.as_ref()?;
        path.starts_with(&kept.folder).then(|| kept.reach())
    }

    /// The projects of this window that are asked about their tests, or else about what can
    /// be run in them, are at `roots` now. To be said before they are.
    pub(crate) fn tell_roots(&self, are_of_tests: bool, roots: &[(Arc<str>, PathBuf)]) {
        if let Some(kept) = &self.remote_reach {
            let mut all = kept.roots.lock().unwrap_or_else(PoisonError::into_inner);
            all[usize::from(are_of_tests)] = roots.iter().map(|(_, root)| root.clone()).collect();
        }
    }

    /// Does `make`, which makes the view of an editor for the file at `path`, with what it
    /// takes to reach that file.
    pub(crate) fn making_editor<T>(
        &self,
        path: &Path,
        cx: &mut Context<Self>,
        make: impl FnOnce(&mut Context<Self>) -> T,
    ) -> T {
        cx.default_global::<FoldersElsewhere>().of_editor = self.reach_of(path);
        let made = make(cx);
        cx.default_global::<FoldersElsewhere>().of_editor = None;
        made
    }
}
