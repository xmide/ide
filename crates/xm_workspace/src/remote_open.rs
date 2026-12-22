//! Open Remote Folder: the way in to a folder of another machine (decision-54).
//!
//! The user chooses a machine, one of the hosts of their ssh configuration or one they
//! type; the system's ssh connects to it, asking in the window what it needs to
//! (`ssh_question.rs`); then the folders of that machine are shown to browse, starting at
//! the user's own there, and the one chosen becomes the window's
//! ([`Workspace::open_remote_folder`]). The window keeps the connection for as long as it
//! has the folder.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, AppContext, Context, Global, SharedString, Window};
use xm_project::{Files, Folder};
use xm_ssh::{Asker, Cancel, Connection, Destination, SftpFiles, Ssh};

use crate::{CommandPalette, Notification, NotificationLevel, PaletteEvent, Workspace, notify};

/// The ssh that connections are made with, if not the system's with the user's
/// configuration.
pub struct RemoteSsh(pub Ssh);

impl Global for RemoteSsh {}

fn ssh(cx: &App) -> Ssh {
    let set = cx.try_global::<RemoteSsh>().map(|ssh| ssh.0.clone());
    set.unwrap_or_else(|| Ssh::new(std::env::temp_dir().join("xmide-ssh")))
}

fn tell(level: NotificationLevel, text: String, cx: &mut App) {
    notify(Notification::new(level, "Remote Folder", text), cx);
}

/// What a connection that was asked for came to: it, the files of the machine, and the
/// user's folder there.
type Connected = Result<(Connection, SftpFiles, PathBuf), String>;

impl Workspace {
    /// Open Remote Folder...: asks for the machine. Only in a window with no folder and
    /// no file: a window has one machine.
    pub fn choose_remote_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_some() || !self.open_files.is_empty() {
            let text = "A remote folder opens in a window with no folder and no file open: \
                        make a new window for it.";
            return tell(NotificationLevel::Info, text.into(), cx);
        }
        self.file_finder = None;
        self.search_everywhere = None;
        let hosts = ssh(cx).hosts();
        let items = hosts.iter().map(|host| {
            let name = SharedString::from(host.to_string());
            (name.clone(), name)
        });
        let check = |text: &str, _: &App| match Destination::parse(text) {
            Ok(machine) => Ok(format!("Connect to {machine}").into()),
            Err(why) => Err(why.to_string().into()),
        };
        let placeholder = "A host of your ssh configuration, or user@host";
        let items: Vec<_> = items.collect();
        let asking =
            cx.new(|cx| CommandPalette::pick_or_ask(items, placeholder, check, window, cx));
        let subscription = cx.subscribe_in(
            &asking,
            window,
            |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                if let PaletteEvent::Confirmed(machine) = event {
                    this.connect_remote(machine, window, cx);
                }
            },
        );
        self.command_palette = Some((asking, subscription));
        cx.notify();
    }

    /// Connects to `machine` away from this thread, with what ssh asks shown in the
    /// window, and then shows the user's folder there. Until then the window says that it
    /// is connecting, and Enter or Escape gives up.
    fn connect_remote(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(destination) = Destination::parse(machine) else {
            return;
        };
        let (ssh, cancel) = (ssh(cx), Cancel::default());
        let mut answers = self.ssh_answers(window, cx);
        let (tell_connected, connected) = async_channel::bounded::<Connected>(1);
        let (to, stop) = (destination.clone(), cancel.clone());
        std::thread::spawn(move || {
            // ssh asks through this very program (`xm_ssh::answer_ssh`).
            let asker = Asker {
                program: std::env::current_exe().unwrap_or_default(),
                answer: &mut answers,
            };
            let text = |error: &dyn std::fmt::Display| error.to_string();
            let connection = Connection::open(&ssh, &to, &stop, Some(asker));
            let connected = connection.map_err(|it| text(&it)).and_then(|connection| {
                let files = SftpFiles::open(&connection).map_err(|it| text(&it))?;
                let home = futures::executor::block_on(files.real_path(Path::new(".")));
                Ok((connection, files, home.map_err(|it| text(&it))?))
            });
            // With nobody to hear it, the connection ends here.
            let _ = tell_connected.send_blocking(connected);
        });
        let name = destination.to_string();
        let row = format!("Connecting to {name}... Enter or Escape gives up");
        let waiting = cx.new(|cx| {
            let rows = [("cancel".into(), row.into())];
            CommandPalette::pick(rows, "Connecting...", window, cx)
        });
        let subscription = cx.subscribe_in(
            &waiting,
            window,
            move |this, _, _: &PaletteEvent, window, cx| {
                cancel.cancel();
                this.close_command_palette(window, cx);
            },
        );
        let shown = waiting.entity_id();
        self.command_palette = Some((waiting, subscription));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let connected = connected.recv().await;
            let _ = this.update_in(cx, |this, window, cx| {
                let waiting = this.command_palette.as_ref();
                if waiting.is_some_and(|(palette, _)| palette.entity_id() == shown) {
                    this.close_command_palette(window, cx);
                }
                match connected {
                    Ok(Ok((connection, files, home))) => {
                        this.remote_connection = Some(connection);
                        this.browse_remote(Arc::new(files), name, home, window, cx);
                    }
                    Ok(Err(why)) => {
                        let text = format!("{name} was not connected to: {why}");
                        tell(NotificationLevel::Error, text, cx);
                    }
                    Err(_) => {}
                }
            });
        })
        .detach();
    }

    /// Lists the folder at `path` of `machine`, and shows it to choose from.
    fn browse_remote(
        &mut self,
        files: Arc<dyn Files>,
        machine: String,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listing = cx.background_spawn(files.folder(&path));
        cx.spawn_in(window, async move |this, cx| {
            let folder = listing.await;
            let _ = this.update_in(cx, |this, window, cx| match folder {
                Ok(folder) => this.show_remote_folder(files, machine, folder, window, cx),
                Err(error) => {
                    this.remote_connection = None;
                    let text = format!("{} on {machine}: {error}", path.display());
                    tell(NotificationLevel::Error, text, cx);
                }
            });
        })
        .detach();
    }

    /// A folder of `machine` to choose from: the folder itself, to open it; the one it is
    /// in; the ones inside it; or a path typed from the root, to go there. Giving up ends
    /// the connection.
    fn show_remote_folder(
        &mut self,
        files: Arc<dyn Files>,
        machine: String,
        folder: Folder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = folder.real_path;
        let row = |id: &str, title: String| (SharedString::from(id.to_owned()), title.into());
        let mut rows = vec![row(".", format!("Open {}", here.display()))];
        rows.extend(here.parent().map(|_| row("..", "..".into())));
        let inside = folder.entries.iter().filter(|entry| entry.is_directory);
        rows.extend(inside.map(|entry| row(&entry.name, format!("{}/", entry.name))));
        let check = |text: &str, _: &App| match text.starts_with('/') {
            true => Ok(format!("Go to {text}").into()),
            false => Err("No folder with that name here".into()),
        };
        let placeholder = format!("A folder on {machine}, or a path from /");
        let browser =
            cx.new(|cx| CommandPalette::pick_or_ask(rows, placeholder, check, window, cx));
        let subscription = cx.subscribe_in(
            &browser,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let PaletteEvent::Confirmed(chosen) = event else {
                    this.remote_connection = None;
                    return;
                };
                let (files, machine) = (files.clone(), machine.clone());
                let next = match chosen.as_ref() {
                    "." => {
                        let opening =
                            this.open_remote_folder(files, machine.clone(), &here, window, cx);
                        let folder = here.clone();
                        cx.spawn_in(window, async move |this, cx| {
                            let Some(Err(error)) = opening.await else {
                                return;
                            };
                            let _ = this.update(cx, |this, cx| {
                                this.remote_connection = None;
                                let text = format!("{} on {machine}: {error}", folder.display());
                                tell(NotificationLevel::Error, text, cx);
                            });
                        })
                        .detach();
                        return;
                    }
                    ".." => here.parent().unwrap_or(&here).to_path_buf(),
                    path if path.starts_with('/') => PathBuf::from(path),
                    name => here.join(name),
                };
                this.browse_remote(files, machine, next, window, cx);
            },
        );
        self.command_palette = Some((browser, subscription));
        cx.notify();
    }
}
