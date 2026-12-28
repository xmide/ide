//! Open Recent: the folders opened last, in the menu of the project's name and, set by the
//! application, in the File menu.

use std::path::Path;

use gpui::{Action, App, Context, Global, Window};
pub use xm_project::RecentFolder;

use crate::remote::Remote;
use crate::{
    ClearRecent, ContextMenuItem, Notification, NotificationLevel, OpenFolder, SessionStore,
    Workspace, notify,
};

/// Opens this folder, one of those opened before.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = workspace, no_json)]
pub struct OpenRecent(pub RecentFolder);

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
    pub fn folders(cx: &App) -> &[RecentFolder] {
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

/// What a menu calls a folder that was opened: [`recent_folder_label`], and its machine
/// if it is not this one, as the status bar names it.
pub fn recent_label(recent: &RecentFolder) -> String {
    let folder = recent.folder.display();
    let ftp = recent.ftp.as_deref().map(crate::remote_ftp::server);
    match (&recent.ssh, &recent.container, ftp) {
        (Some(machine), ..) => format!("{folder} (SSH: {machine})"),
        (_, Some(container), _) => format!("{folder} (Container: {container})"),
        (.., Some(Ok(server))) => {
            let kind = crate::remote_ftp::kind(server.security);
            format!("{folder} ({kind}: {}@{})", server.user, server.host)
        }
        _ => recent_folder_label(&recent.folder),
    }
}

/// The folder of another machine that `argument` names, to start with: a folder reached
/// with ssh is `ssh://user@host:port/path`, user and port only if needed, and one of a
/// container that is running is `container://name/path`; one of a server reached by FTP
/// is `ftps://user@host:port/path`, or `ftp://` without encryption. `None` for anything
/// else, which is a path of this machine.
pub fn remote_folder_argument(argument: &str) -> Option<RecentFolder> {
    let (kind, rest) = argument.split_once("://")?;
    let (machine, path) = rest.split_once('/')?;
    let mut recent = RecentFolder::from(Path::new("/").join(path));
    match kind {
        "ssh" if xm_ssh::Destination::parse(machine).is_ok() => {
            recent.ssh = Some(machine.to_owned());
        }
        "container" if !machine.is_empty() => recent.container = Some(machine.to_owned()),
        "ftp" | "ftps" => {
            let server = crate::remote_ftp::server(&format!("{kind}://{machine}")).ok()?;
            recent.ftp = Some(crate::remote_ftp::address(&server));
        }
        _ => return None,
    }
    Some(recent)
}

impl Workspace {
    /// The open folder is now the one opened last.
    #[allow(
        clippy::disallowed_methods,
        reason = "only for a folder of this machine, which is spelled as the system does"
    )]
    pub(crate) fn remember_recent_folder(&self, cx: &mut App) {
        let Some(project) = &self.project else {
            return;
        };
        let folder = project.entry(project.root()).path();
        if self.machine().is_some() {
            // As that machine spells it. Without a connection there is no going back to it.
            if let Some(recent) = self.as_recent(folder) {
                RecentFolders::change(|all| all.opened(recent), cx);
            }
            return;
        }
        // As the system spells it: a folder is there once, however it was reached.
        let folder = folder.canonicalize().unwrap_or_else(|_| folder.into());
        RecentFolders::change(|recent| recent.opened(folder), cx);
    }

    /// The folder at `path` of the machine this window works on, to be opened in any window.
    /// `None` without a connection to that machine.
    pub(crate) fn as_recent(&self, path: &Path) -> Option<RecentFolder> {
        let mut recent = RecentFolder::from(path);
        let Some(machine) = self.machine() else {
            return Some(recent);
        };
        match self.remote_connection.as_ref()? {
            Remote::Ssh(_) => recent.ssh = Some(machine.to_owned()),
            Remote::Container { .. } => recent.container = Some(machine.to_owned()),
            // The server, and not its password: that is asked for again.
            Remote::Ftp(access) => {
                recent.ftp = Some(crate::remote_ftp::address(&access.server));
            }
        }
        Some(recent)
    }

    /// Opens a folder of the list, as Open Folder does. One that is not there any more is
    /// taken off the list, and the user told. One of another machine is connected to
    /// first, in a window with no folder and no file open.
    pub fn open_recent(
        &mut self,
        recent: &RecentFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = recent.folder.as_path();
        if !recent.is_local() {
            let again = recent.clone();
            let open = move |it: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                it.open_recent(&again, window, cx);
            };
            if self.asks_in_new_window(open, cx) {
                return;
            }
            let there = Some(recent.clone());
            let ftp = recent.ftp.as_deref().map(crate::remote_ftp::server);
            return match (&recent.ssh, &recent.container, ftp) {
                (Some(machine), ..) => self.connect_remote(machine, there, window, cx),
                (_, Some(name), _) => self.connect_container(name, name, there, window, cx),
                (.., Some(Ok(server))) => self.connect_ftp_server(server, there, window, cx),
                _ => {}
            };
        }
        if self.opens_elsewhere(&[folder.to_path_buf()], cx) {
            return;
        }
        let recent = recent.clone();
        self.open_in_place(folder, window, cx, move |it, window, cx| {
            it.open_recent_here(&recent, window, cx);
        });
    }

    #[allow(clippy::disallowed_methods, reason = "a recent folder of this machine")]
    fn open_recent_here(
        &mut self,
        recent: &RecentFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = recent.folder.as_path();
        let Err(error) = self.open_folder(folder, window, cx) else {
            return;
        };
        let label = recent_folder_label(folder);
        let text = match folder.try_exists() {
            Ok(false) => {
                RecentFolders::change(|all| all.remove(recent), cx);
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
        items.extend(
            folders.iter().map(|folder| {
                ContextMenuItem::new(recent_label(folder), OpenRecent(folder.clone()))
            }),
        );
        if !folders.is_empty() {
            items.push(ContextMenuItem::new("Clear Recent", ClearRecent));
        }
        items
    }
}
