//! Open Remote Folder: the way in to a folder of another machine (decision-54).
//!
//! The user chooses a machine, one of the hosts of their ssh configuration or one they
//! type; the system's ssh connects to it, asking in the window what it needs to
//! (`ssh_question.rs`); then the folders of that machine are shown to browse, starting at
//! the user's own there, and the one chosen becomes the window's
//! ([`Workspace::open_remote_folder`]). The window keeps the connection for as long as it
//! has the folder.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext, Context, EntityId, Global, SharedString, Window, WindowHandle};
use xm_container::Docker;
use xm_project::{Files, Folder, RecentFolder};
use xm_ssh::{Asker, Cancel, Connection, Destination, Question, SftpFiles, Ssh};

use crate::remote::Remote;
use crate::{CommandPalette, Notification, NotificationLevel, PaletteEvent, Workspace, notify};

/// The ssh that connections are made with, if not the system's with the user's
/// configuration.
pub struct RemoteSsh(pub Ssh);

impl Global for RemoteSsh {}

/// What makes a window with no folder, if it can.
type Make = dyn Fn(&mut App) -> Option<WindowHandle<Workspace>>;

/// How the application makes a window with no folder: a remote folder asked for in a
/// window that has one opens there.
pub struct NewWindows(pub(crate) Rc<Make>);

impl Global for NewWindows {}

impl NewWindows {
    pub fn set(make: impl Fn(&mut App) -> Option<WindowHandle<Workspace>> + 'static, cx: &mut App) {
        cx.set_global(Self(Rc::new(make)));
    }
}

pub(crate) fn ssh(cx: &App) -> Ssh {
    let set = cx.try_global::<RemoteSsh>().map(|ssh| ssh.0.clone());
    set.unwrap_or_else(|| Ssh::new(std::env::temp_dir().join("xmide-ssh")))
}

/// Closes the connections that an xmide left because it crashed or was ended by force. On a
/// thread of its own: ssh is asked for each.
pub fn close_left_connections(cx: &App) {
    let ssh = ssh(cx);
    std::thread::spawn(move || xm_ssh::close_left(&ssh));
}

pub(crate) fn tell(level: NotificationLevel, text: String, cx: &mut App) {
    notify(Notification::new(level, "Remote Folder", text), cx);
}

/// What a connection that was asked for came to: it, the files of the machine, and the
/// user's folder there.
pub(crate) type Connected = Result<(Remote, Arc<dyn Files>, PathBuf), String>;

/// Connects to `to` on a thread of its own, `answers` answering what ssh asks, until
/// `stop` is used. What it came to is sent when it is known.
pub(crate) fn connect(
    ssh: Ssh,
    to: Destination,
    stop: Cancel,
    mut answers: impl FnMut(&Question) -> Option<String> + Send + 'static,
) -> async_channel::Receiver<Connected> {
    let (tell_connected, connected) = async_channel::bounded::<Connected>(1);
    std::thread::spawn(move || {
        // ssh asks through this very program (`xm_process::ask::answer`).
        let asker = Asker {
            program: std::env::current_exe().unwrap_or_default(),
            answer: &mut answers,
        };
        let text = |error: &dyn std::fmt::Display| error.to_string();
        let connection = Connection::open(&ssh, &to, &stop, Some(asker));
        let connected = connection.map_err(|it| text(&it)).and_then(|connection| {
            let files = SftpFiles::open(&connection).map_err(|it| text(&it))?;
            let home = futures::executor::block_on(files.real_path(Path::new(".")));
            let files: Arc<dyn Files> = Arc::new(files);
            Ok((connection.into(), files, home.map_err(|it| text(&it))?))
        });
        // With nobody to hear it, the connection ends here.
        let _ = tell_connected.send_blocking(connected);
    });
    connected
}

/// [`connect`] for a container that is running: its files, if it has the commands they
/// take, and the folder its programs start in.
pub(crate) fn connect_container(docker: Docker, id: String) -> async_channel::Receiver<Connected> {
    let (tell_connected, connected) = async_channel::bounded::<Connected>(1);
    std::thread::spawn(move || {
        let connected = docker.files(&id).and_then(|files| {
            let home = futures::executor::block_on(files.real_path(Path::new(".")));
            let files: Arc<dyn Files> = Arc::new(files);
            let home = home.map_err(|error| error.to_string())?;
            Ok((Remote::Container { docker, id }, files, home))
        });
        let _ = tell_connected.send_blocking(connected);
    });
    connected
}

impl Workspace {
    /// Open Remote Folder...: asks for the machine. Only in a window with no folder and
    /// no file: a window has one machine.
    pub fn choose_remote_machine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asks_in_new_window(|it, window, cx| it.choose_remote_machine(window, cx), cx) {
            return;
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
                    this.connect_remote(machine, None, window, cx);
                }
            },
        );
        self.command_palette = Some((asking, subscription));
        cx.notify();
    }

    /// In a window with a folder or a file open, has `ask` done in a window of its own,
    /// which the application makes, or says that one is needed. Whether it did: `false`
    /// in a window where a remote folder can be asked for.
    pub(crate) fn asks_in_new_window(
        &mut self,
        ask: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.project.is_none() && self.open_files.is_empty() {
            return false;
        }
        let Some(windows) = cx.try_global::<NewWindows>().map(|it| it.0.clone()) else {
            let text = "A remote folder opens in a window with no folder and no file \
                        open: make a new window for it.";
            tell(NotificationLevel::Info, text.into(), cx);
            return true;
        };
        cx.defer(move |cx| {
            if let Some(new) = windows(cx) {
                let _ = new.update(cx, ask);
            }
        });
        true
    }

    /// Connects to `machine` away from this thread, with what ssh asks shown in the
    /// window, and then shows the user's folder there, or opens the folder of `recent`.
    /// Until then the window says that it is connecting, and Enter or Escape gives up.
    pub(crate) fn connect_remote(
        &mut self,
        machine: &str,
        recent: Option<RecentFolder>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(destination) = Destination::parse(machine) else {
            return;
        };
        let cancel = Cancel::default();
        let answers = self.ssh_answers(window, cx);
        let connected = connect(ssh(cx), destination.clone(), cancel.clone(), answers);
        let name = destination.to_string();
        let waited = format!("Connecting to {name}");
        let shown = self.wait_remote(&waited, move |_| cancel.cancel(), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let connected = connected.recv().await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Given up meanwhile: a connection that was made after all ends here.
                if !this.end_remote_wait(shown, window, cx) {
                    return;
                }
                match connected {
                    Ok(Ok((connection, files, home))) => {
                        this.keep_remote(connection, window, cx);
                        match recent {
                            Some(recent) => this.open_remote_at(files, name, recent, window, cx),
                            None => this.browse_remote(files, name, home, window, cx),
                        }
                    }
                    Ok(Err(why)) => {
                        let text = format!("{name} was not connected to: {why}");
                        this.tell_not_opened(text, recent, window, cx);
                    }
                    Err(_) => {}
                }
            });
        })
        .detach();
    }

    /// Opens the folder of `recent` on the machine that was just connected to. If it
    /// cannot be, the connection ends and the user is told; one that was asked for with
    /// its machine (`recent` names it) can be tried again from there.
    pub(crate) fn open_remote_at(
        &mut self,
        files: Arc<dyn Files>,
        machine: String,
        recent: RecentFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opening = self.open_remote_folder(files, machine.clone(), &recent.folder, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(Err(error)) = opening.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.remote_connection = None;
                let text = format!("{} on {machine}: {error}", recent.folder.display());
                let again = Some(recent).filter(|recent| !recent.is_local());
                this.tell_not_opened(text, again, window, cx);
            });
        })
        .detach();
    }

    /// Tells the user that a remote folder was not opened. With `recent`, the folder that
    /// was asked for with its machine, Try Again asks for it once more in this window.
    pub(crate) fn tell_not_opened(
        &mut self,
        text: String,
        recent: Option<RecentFolder>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(recent) = recent else {
            return tell(NotificationLevel::Error, text, cx);
        };
        let told = Notification::new(NotificationLevel::Error, "Remote Folder", text);
        let told = told.with_actions(["Try Again".into()]);
        let (this, window) = (cx.weak_entity(), window.window_handle());
        let answered = move |answer: Option<usize>, cx: &mut App| {
            if answer != Some(0) {
                return;
            }
            // Fails only for a window that was closed meanwhile.
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.open_recent(&recent, window, cx));
            });
        };
        crate::notify_with_actions(told, answered, cx);
    }

    /// Says in the palette's place that `what` is waited for. Enter or Escape gives up:
    /// `stop` runs. What is shown, to know later whether it still is.
    pub(crate) fn wait_remote(
        &mut self,
        what: &str,
        stop: impl Fn(&mut Self) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let row = format!("{what}... Enter or Escape gives up");
        let waiting = cx.new(|cx| {
            let rows = [("cancel".into(), row.into())];
            CommandPalette::pick(rows, "Waiting for the other machine...", window, cx)
        });
        let subscription = cx.subscribe_in(
            &waiting,
            window,
            move |this, _, _: &PaletteEvent, window, cx| {
                stop(this);
                this.close_command_palette(window, cx);
            },
        );
        let shown = waiting.entity_id();
        self.command_palette = Some((waiting, subscription));
        cx.notify();
        shown
    }

    /// What was waited for is there: the row that said so goes. `false` if the user gave
    /// up meanwhile, and nothing is to be done with it.
    pub(crate) fn end_remote_wait(
        &mut self,
        shown: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let waiting = self.command_palette.as_ref();
        let still = waiting.is_some_and(|(palette, _)| palette.entity_id() == shown);
        if still {
            self.close_command_palette(window, cx);
        }
        still
    }

    /// Lists the folder at `path` of `machine`, and shows it to choose from.
    pub(crate) fn browse_remote(
        &mut self,
        files: Arc<dyn Files>,
        machine: String,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let listing = cx.background_spawn(files.folder(&path));
        let waited = format!("Listing {} on {machine}", path.display());
        // Giving up ends the connection, as in the list of folders.
        let stop = |this: &mut Self| this.remote_connection = None;
        let shown = self.wait_remote(&waited, stop, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let folder = listing.await;
            let _ = this.update_in(cx, |this, window, cx| match folder {
                _ if !this.end_remote_wait(shown, window, cx) => {}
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
                        let chosen = RecentFolder::from(here.clone());
                        return this.open_remote_at(files, machine, chosen, window, cx);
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
