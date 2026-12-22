//! Open Recent: the folders opened last, in the menu of the project's name and, set by the
//! application, in the File menu.

use std::path::{Path, PathBuf};

use gpui::{Action, App, Context, Global, Window};

use crate::{
    ClearRecent, ContextMenuItem, Notification, NotificationLevel, OpenFolder, SessionStore,
    Workspace, notify,
};

/// Opens this folder, one of those opened before.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenRecent(pub PathBuf);

/// The folders opened last, in any window. A global: what shows them observes it.
#[derive(Default)]
pub struct RecentFolders(xm_project::RecentFolders);

impl Global for RecentFolders {}

impl RecentFolders {
    /// Reads those of the last time from the [`SessionStore`], if there is one.
    pub fn init(cx: &mut App) {
        let sessions = cx.try_global::<SessionStore>();
        let recent = sessions.map(|sessions| xm_project::RecentFolders::load(&sessions.0));
        cx.set_global(Self(recent.unwrap_or_default()));
    }

    /// The folders, most recent first.
    pub fn folders(cx: &App) -> &[PathBuf] {
        let recent = cx.try_global::<Self>();
        recent.map_or(&[], |recent| recent.0.folders())
    }

    fn change(change: impl FnOnce(&mut xm_project::RecentFolders), cx: &mut App) {
        let sessions = cx.try_global::<SessionStore>().map(|it| it.0.clone());
        // As they are written: another xmide that is running may have opened others.
        let mut recent = match &sessions {
            Some(sessions) => xm_project::RecentFolders::load(sessions),
            None => cx.default_global::<Self>().0.clone(),
        };
        let written = recent.clone();
        change(&mut recent);
        if let Some(sessions) = sessions.filter(|_| recent != written)
            && let Err(error) = recent.save(&sessions)
        {
            eprintln!("xmide: cannot remember the folders opened: {error}");
        }
        cx.set_global(Self(recent));
    }
}

/// What a menu calls `folder`: its path, from `~` if it is in the user's folder.
pub fn recent_folder_label(folder: &Path) -> String {
    let home = std::env::home_dir().filter(|home| !home.as_os_str().is_empty());
    match home.and_then(|home| folder.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(inside) => Path::new("~").join(inside).display().to_string(),
        None => folder.display().to_string(),
    }
}

impl Workspace {
    /// The open folder is now the one opened last.
    pub(crate) fn remember_recent_folder(&self, cx: &mut App) {
        let Some(project) = &self.project else {
            return;
        };
        // As the system spells it: a folder is there once, however it was reached.
        let folder = project.entry(project.root()).path();
        let folder = folder.canonicalize().unwrap_or_else(|_| folder.into());
        RecentFolders::change(|recent| recent.opened(&folder), cx);
    }

    /// Opens a folder of the list, as Open Folder does. One that is not there any more is
    /// taken off the list, and the user told.
    pub fn open_recent(&mut self, folder: &Path, window: &mut Window, cx: &mut Context<Self>) {
        // The folders of the list are of this machine.
        if self.opens_elsewhere(&[folder.to_path_buf()], cx) {
            return;
        }
        let open = self.project.as_ref();
        let open = open.and_then(|it| it.entry(it.root()).path().canonicalize().ok());
        if open.as_deref() == Some(folder) && folder.is_dir() {
            return;
        }
        let Err(error) = self.open_folder(folder, window, cx) else {
            return;
        };
        let label = recent_folder_label(folder);
        let text = match folder.try_exists() {
            Ok(false) => {
                RecentFolders::change(|recent| recent.remove(folder), cx);
                format!("{label} is not there any more.")
            }
            _ => format!("{label} cannot be opened: {error}"),
        };
        let level = NotificationLevel::Error;
        notify(Notification::new(level, "Open Recent", text), cx);
    }

    /// Clear Recent: none is listed until a folder is opened again.
    pub(crate) fn clear_recent(&mut self, cx: &mut Context<Self>) {
        RecentFolders::change(|recent| *recent = Default::default(), cx);
    }

    /// The menu of the project's name.
    pub(crate) fn project_menu(&self, cx: &App) -> Vec<ContextMenuItem> {
        let mut items = vec![ContextMenuItem::new("Open Folder...", OpenFolder)];
        let folders = RecentFolders::folders(cx);
        items.extend(folders.iter().map(|folder| {
            ContextMenuItem::new(recent_folder_label(folder), OpenRecent(folder.clone()))
        }));
        if !folders.is_empty() {
            items.push(ContextMenuItem::new("Clear Recent", ClearRecent));
        }
        items
    }
}
