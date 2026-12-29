//! The connection of a window that works on another machine: whether it is there, shown
//! in the status bar, with Reconnect and Disconnect.
//!
//! When the connection goes, nothing of the window does: its tabs stay, with what was
//! not saved, and what needs the other machine says that it is not connected. Reconnect
//! makes a new connection, asking what ssh asks, and the files of the window are its.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{Context, SharedString, Stateful, Window, div, prelude::*};
use xm_ssh::{Cancel, Question};

use crate::remote::Remote;
use crate::remote_ftp::connect_ftp;
use crate::remote_open::{connect, connect_container, ssh, tell};
use crate::{CommandPalette, NotificationLevel, PaletteEvent, Workspace};

/// How often the connection is asked whether it is there.
const CHECK_EVERY: Duration = Duration::from_secs(5);
/// Of those checks, the ones that ask the other machine itself: every 20 s, and an
/// answer is waited for 15 s, so one that is not there is noticed within a minute.
const ASK_MACHINE_EVERY: u32 = 4;
/// How long after a connection that could not be made again the next one is tried: this
/// the first time, then twice as long each time, a minute at most.
const RETRY_AFTER: Duration = Duration::from_secs(5);
const RETRY_AT_MOST: Duration = Duration::from_secs(60);

/// The connection to the machine of the window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum RemoteState {
    #[default]
    Connected,
    /// Being made again.
    Connecting,
    /// Lost, or ended by the user.
    NotConnected,
}

impl Workspace {
    /// The window works through `connection` from now on, and watches it.
    pub(crate) fn keep_remote(
        &mut self,
        connection: impl Into<Remote>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remote_connection = Some(connection.into());
        self.remote_state = RemoteState::Connected;
        (self.remote_retry, self.remote_tries) = (None, 0);
        self.remote_watch = Some(cx.spawn_in(window, async move |this, cx| {
            let mut checks = 0;
            loop {
                cx.background_executor().timer(CHECK_EVERY).await;
                checks += 1;
                let watched = this.read_with(cx, |this, _| {
                    let connected = this.remote_state == RemoteState::Connected;
                    this.remote_connection.clone().filter(|_| connected)
                });
                let Ok(watched) = watched else {
                    return;
                };
                let Some(connection) = watched else {
                    continue;
                };
                // ssh is asked, which takes a moment: not on this thread.
                let asked = connection.clone();
                let mut open = cx.background_spawn(async move { asked.is_open() }).await;
                // ssh may be there with nobody at the other end, as after a sleep: now
                // and then the other machine itself is asked, and SFTP waits only so
                // long for its answer. A container is asked the same way.
                if open && checks % ASK_MACHINE_EVERY == 0 {
                    let Ok(files) = this.read_with(cx, |this, _| this.files()) else {
                        return;
                    };
                    open = files.real_path(Path::new(".")).await.is_ok();
                }
                let _ = this.update_in(cx, |this, window, cx| {
                    let same = this.remote_connection.as_ref() == Some(&connection);
                    if !open && same && this.remote_state == RemoteState::Connected {
                        this.remote_lost(window, cx);
                    }
                });
            }
        }));
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn remote_state(&self) -> RemoteState {
        self.remote_state
    }

    /// Why what needs the other machine cannot be done, if it is not connected.
    pub(crate) fn not_connected(&self) -> Option<String> {
        let machine = self.machine()?;
        let lost = self.remote_state != RemoteState::Connected;
        lost.then(|| {
            format!("{machine} is not connected. Reconnect, in the status bar, and try again.")
        })
    }

    /// The connection is gone without the user ending it: they are told, once.
    /// And it is connected to again, without being asked.
    fn remote_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_state = RemoteState::NotConnected;
        let machine = self.machine().unwrap_or_default();
        let text = format!(
            "The connection to {machine} was lost. The open files stay, with their changes, \
             while it is connected to again."
        );
        tell(NotificationLevel::Error, text, cx);
        self.connect_again(true, window, cx);
    }

    /// Disconnect: ends the connection, and what would make it again. The folder and the
    /// tabs stay.
    pub fn disconnect_remote(&mut self, cx: &mut Context<Self>) {
        if let Some(connection) = &self.remote_connection {
            connection.close();
            self.remote_state = RemoteState::NotConnected;
            self.remote_retry = None;
            cx.notify();
        }
    }

    /// Reconnect: a new connection to the machine of the window, and its files through
    /// it. ssh asks in the window what it must. Nothing while one is being made.
    pub fn reconnect_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remote_tries = 0;
        self.connect_again(false, window, cx);
    }

    /// Connects again. `by_itself`: not asked for by the user, so a failure is not told
    /// but tried again later, each time after a longer wait, unless ssh had something to
    /// ask: then it is the user who reconnects.
    fn connect_again(&mut self, by_itself: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.remote_connection.clone() else {
            return;
        };
        if self.remote_state == RemoteState::Connecting {
            return;
        }
        self.remote_state = RemoteState::Connecting;
        self.remote_retry = None;
        cx.notify();
        let asked = Arc::new(AtomicBool::new(false));
        let (was_asked, mut answer) = (asked.clone(), self.ssh_answers(window, cx));
        let answers = move |question: &Question| {
            was_asked.store(true, Ordering::Relaxed);
            answer(question)
        };
        let connected = match &old {
            Remote::Ssh(old) => {
                let to = old.destination().clone();
                connect(ssh(cx), to, Cancel::default(), answers)
            }
            Remote::Container { docker, id } => connect_container(docker.clone(), id.clone()),
            // With the password it has: nothing is asked.
            Remote::Ftp(access) => connect_ftp(access.clone(), crate::remote_ftp::roots(cx)),
        };
        cx.spawn_in(window, async move |this, cx| {
            let connected = connected.recv().await;
            let _ = this.update_in(cx, |this, window, cx| {
                // The folder was closed meanwhile: what was made ends here.
                if this.remote_connection.as_ref() != Some(&old) {
                    return;
                }
                match connected {
                    Ok(Ok((connection, files, _))) => {
                        old.close();
                        this.set_files(files);
                        this.keep_remote(connection, window, cx);
                        this.restart_language_servers(cx);
                        this.refresh_project(cx);
                        this.read_unread_files(window, cx);
                        this.list_remote_files(cx);
                        // What was read of it while it was gone did not come.
                        this.run_configurations_may_have_changed();
                        this.forget_snippets();
                    }
                    Ok(Err(_)) if by_itself && !asked.load(Ordering::Relaxed) => {
                        this.remote_state = RemoteState::NotConnected;
                        this.connect_again_later(window, cx);
                    }
                    Ok(Err(why)) => {
                        this.remote_state = RemoteState::NotConnected;
                        let machine = this.machine().unwrap_or_default();
                        let text = format!("{machine} was not connected to: {why}");
                        tell(NotificationLevel::Error, text, cx);
                    }
                    Err(_) => this.remote_state = RemoteState::NotConnected,
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Tries once more after a wait that doubles with each try, up to a minute.
    fn connect_again_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wait = RETRY_AFTER * 2u32.pow(self.remote_tries.min(4));
        self.remote_tries += 1;
        self.remote_retry = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(wait.min(RETRY_AT_MOST))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.remote_state == RemoteState::NotConnected {
                    this.connect_again(true, window, cx);
                }
            });
        }));
    }

    /// Where the programs of the folder are started: this machine, or the one the window
    /// is connected to.
    pub(crate) fn programs(&self) -> Arc<dyn xm_process::Programs> {
        let remote = self.remote_connection.as_ref();
        match remote.filter(|_| self.machine().is_some()) {
            Some(remote) => remote
                .programs()
                .unwrap_or_else(|| Arc::new(crate::remote::NoPrograms)),
            None => Arc::new(xm_process::LocalPrograms),
        }
    }

    /// Whether programs can be started on the machine of the window's folder: not
    /// without a connection to it, and not on a server that only has files.
    pub(crate) fn runs_there(&self) -> bool {
        let remote = self.remote_connection.as_ref();
        remote.is_some_and(|remote| remote.programs().is_some())
    }

    /// The command that is a terminal on the machine of the window, in `folder` there:
    /// see [`Remote::terminal_command`]. `None` with no connection.
    pub(crate) fn remote_terminal(&self, folder: Option<&Path>) -> Option<(String, Vec<String>)> {
        self.remote_connection.as_ref()?.terminal_command(folder?)
    }

    /// Why `what` is not done in this window, if its folder is on a server that only has
    /// files.
    pub(crate) fn only_files(&self, what: &str) -> Option<String> {
        let machine = self.machine()?;
        matches!(self.remote_connection, Some(Remote::Ftp(_))).then(|| {
            format!(
                "{what} is not available for a folder on {machine}: nothing can be run on \
                 a server reached by FTP."
            )
        })
    }

    /// What the status bar says of the connection; nothing in a window of this machine.
    pub(crate) fn remote_status(&self) -> Option<SharedString> {
        let machine = self.machine()?;
        let kind = self.remote_connection.as_ref()?.kind();
        Some(match self.remote_state {
            RemoteState::Connected => format!("{kind}: {machine}").into(),
            RemoteState::Connecting => format!("{kind}: {machine} (connecting...)").into(),
            RemoteState::NotConnected => format!("{kind}: {machine} (not connected)").into(),
        })
    }

    /// The item of the status bar: a click offers Reconnect and Disconnect.
    pub(crate) fn render_remote_status(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<gpui::Div>> {
        let status = self.remote_status()?;
        let open = cx.listener(|this, _, window, cx| this.choose_remote_action(window, cx));
        let item = div()
            .id("remote-status")
            .debug_selector(|| "remote-status".into());
        Some(item.cursor_pointer().on_click(open).child(status))
    }

    /// Reconnect or Disconnect, to choose from.
    pub(crate) fn choose_remote_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machine) = self.machine().map(str::to_owned) else {
            return;
        };
        let row = |id: &str, title: String| (SharedString::from(id.to_owned()), title.into());
        let mut rows = vec![row("reconnect", format!("Reconnect to {machine}"))];
        if self.remote_state == RemoteState::Connected {
            rows.push(row("disconnect", format!("Disconnect from {machine}")));
        }
        let placeholder = self.remote_status().unwrap_or_default();
        let picker = cx.new(|cx| CommandPalette::pick(rows, placeholder, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                match event {
                    PaletteEvent::Confirmed(id) if id.as_ref() == "reconnect" => {
                        this.reconnect_remote(window, cx);
                    }
                    PaletteEvent::Confirmed(_) => this.disconnect_remote(cx),
                    PaletteEvent::Dismissed => {}
                }
            },
        );
        self.file_finder = None;
        self.search_everywhere = None;
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }
}
