//! More than one folder in a project (decision-89).
//!
//! The folder that was opened stays the first: the settings of the project, its session, its
//! terminal and its name go by it. The others are added next to it with Add Folder to
//! Project, and taken away with Remove Folder from Project, which leaves the disk and the
//! tabs as they are. They are remembered in the session of the first.

use std::io;
use std::path::{Path, PathBuf};

use gpui::{App, Context, Window};
use xm_project::FileNames;

use crate::explorer::Explorer;
use crate::{Notification, NotificationLevel, Workspace, notify};

const ADD: &str = "Add Folder to Project";
const REMOVE: &str = "Remove Folder from Project";

impl Workspace {
    /// How the files of the project are named in its lists. Of no folder, if none is open.
    pub(crate) fn file_names(&self) -> FileNames {
        let project = self.project.as_ref();
        project.map(|it| it.names().clone()).unwrap_or_default()
    }

    /// `path` as the project spells it, if it is in one of its folders: as it is, or where
    /// the files say it really is.
    pub(crate) fn path_in_project<'a>(&'a self, path: &'a Path) -> Option<&'a Path> {
        let project = self.project.as_ref()?;
        let is_in = |path: &&Path| project.folder_of(path).is_some();
        let real = || self.real_path(path).filter(is_in);
        Some(path).filter(is_in).or_else(real)
    }

    /// The index of the files has those of every folder.
    pub(crate) fn index_folders(&self) {
        if let Some(index) = &self.file_index {
            index.set_folders(self.added_folders());
        }
    }

    /// The folders added next to the first.
    pub(crate) fn added_folders(&self) -> Vec<PathBuf> {
        let project = self.project.as_ref();
        let added = project.map(|project| {
            let added = project.folders().iter().skip(1);
            added.map(|id| project.entry(*id).path().to_path_buf())
        });
        added.into_iter().flatten().collect()
    }

    /// Add Folder to Project: lets the user choose one with the system's dialog.
    pub(crate) fn prompt_to_add_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tell_not_here(ADD, cx) {
            return;
        }
        self.choose_folder(window, cx, |workspace, path, window, cx| {
            if let Err(error) = workspace.add_folder(path, window, cx) {
                tell(ADD, format!("Cannot add the folder: {error}."), cx);
            }
        });
    }

    /// Adds a folder of this machine to the project, or opens it if there is none.
    ///
    /// Fails, and changes nothing, if the path is not a directory that can be opened, or if
    /// it is in a folder of the project or has one in it.
    #[allow(
        clippy::disallowed_methods,
        reason = "a folder of this machine, as in open_folder"
    )]
    pub fn add_folder(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        if self.project.is_none() {
            return self.open_folder(path, window, cx);
        }
        if let Some(machine) = &self.machine {
            let message = format!("this window works on {machine}");
            return Err(io::Error::other(message));
        }
        let path = std::fs::canonicalize(path)?;
        if !path.is_dir() {
            let message = format!("{} is not a directory", path.display());
            return Err(io::Error::new(io::ErrorKind::NotADirectory, message));
        }
        self.add_real_folder(path, cx)?;
        self.save_session(cx);
        Ok(())
    }

    /// The same with its real path, whether or not it can be read now.
    pub(crate) fn add_real_folder(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        if let Some(project) = &mut self.project {
            let folder = project.add_folder(path)?;
            self.load_project_directory(folder, cx);
            self.index_folders();
            cx.notify();
        }
        Ok(())
    }

    /// Remove Folder from Project: the one that the Explorer's selection is, or is in.
    pub(crate) fn remove_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let explorer = self.panel_view(Explorer::ID).cloned();
        let explorer = explorer.and_then(|view| view.downcast::<Explorer>().ok());
        let Some(project) = &mut self.project else {
            return;
        };
        let selected = explorer.as_ref().and_then(|explorer| {
            explorer.update(cx, |explorer, _| {
                explorer.read_rows(project);
                explorer.selected_entry()
            })
        });
        let folder = selected.map(|id| project.folder_with(id));
        match folder {
            Some(folder) if project.remove_folder(folder) => {
                if let Some(explorer) = explorer {
                    explorer.update(cx, |explorer, _| {
                        let was_naming = explorer.is_naming();
                        explorer.read_rows(project);
                        // Its field had the keyboard.
                        if was_naming && !explorer.is_naming() {
                            explorer.focus_tree(window);
                        }
                    });
                }
                self.watch_loaded_directories();
                self.index_folders();
                self.save_session(cx);
                cx.notify();
            }
            Some(_) => {
                let text = "This is the folder the project was opened with. To leave it, open \
                            another or close it.";
                tell(REMOVE, text.into(), cx);
            }
            None => tell(
                REMOVE,
                "Select the folder in the Explorer first.".into(),
                cx,
            ),
        }
    }
}

fn tell(title: &'static str, text: String, cx: &mut App) {
    notify(Notification::new(NotificationLevel::Info, title, text), cx);
}
