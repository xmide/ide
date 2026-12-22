//! The connection of a window that works on another machine: whether it is there, shown
//! in the status bar, with Reconnect and Disconnect.
//!
//! When the connection goes, nothing of the window does: its tabs stay, with what was
//! not saved, and what needs the other machine says that it is not connected. Reconnect
//! makes a new connection, asking what ssh asks, and the files of the window are its.

use std::sync::Arc;
use std::time::Duration;

use gpui::{Context, SharedString, Stateful, Window, div, prelude::*};
use xm_ssh::{Cancel, Connection};

use crate::remote_open::{connect, ssh, tell};
use crate::{CommandPalette, NotificationLevel, PaletteEvent, Workspace};

/// How often the connection is asked whether it is there.
const CHECK_EVERY: Duration = Duration::from_secs(5);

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
    pub(crate) fn keep_remote(&mut self, connection: Connection, cx: &mut Context<Self>) {
        self.remote_connection = Some(connection);
        self.remote_state = RemoteState::Connected;
        self.remote_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CHECK_EVERY).await;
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
                let open = cx.background_spawn(async move { asked.is_open() }).await;
                let _ = this.update(cx, |this, cx| {
                    let same = this.remote_connection.as_ref() == Some(&connection);
                    if !open && same && this.remote_state == RemoteState::Connected {
                        this.remote_lost(cx);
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
    fn remote_lost(&mut self, cx: &mut Context<Self>) {
        self.remote_state = RemoteState::NotConnected;
        let machine = self.machine().unwrap_or_default();
        let text = format!(
            "The connection to {machine} was lost. The open files stay, with their changes: \
             reconnect from the status bar to save them."
        );
        tell(NotificationLevel::Error, text, cx);
        cx.notify();
    }

    /// Disconnect: ends the connection. The folder and the tabs stay.
    pub fn disconnect_remote(&mut self, cx: &mut Context<Self>) {
        if let Some(connection) = &self.remote_connection {
            connection.close();
            self.remote_state = RemoteState::NotConnected;
            cx.notify();
        }
    }

    /// Reconnect: a new connection to the machine of the window, and its files through
    /// it. ssh asks in the window what it must. Nothing while one is being made.
    pub fn reconnect_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(old) = self.remote_connection.clone() else {
            return;
        };
        if self.remote_state == RemoteState::Connecting {
            return;
        }
        self.remote_state = RemoteState::Connecting;
        cx.notify();
        let answers = self.ssh_answers(window, cx);
        let connected = connect(
            ssh(cx),
            old.destination().clone(),
            Cancel::default(),
            answers,
        );
        cx.spawn_in(window, async move |this, cx| {
            let connected = connected.recv().await;
            let _ = this.update_in(cx, |this, _, cx| {
                // The folder was closed meanwhile: what was made ends here.
                if this.remote_connection.as_ref() != Some(&old) {
                    return;
                }
                match connected {
                    Ok(Ok((connection, files, _))) => {
                        old.close();
                        this.set_files(Arc::new(files));
                        this.keep_remote(connection, cx);
                        this.refresh_project(cx);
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

    /// What the status bar says of the connection; nothing in a window of this machine.
    pub(crate) fn remote_status(&self) -> Option<SharedString> {
        let machine = self.machine()?;
        self.remote_connection.as_ref()?;
        Some(match self.remote_state {
            RemoteState::Connected => format!("SSH: {machine}").into(),
            RemoteState::Connecting => format!("SSH: {machine} (connecting...)").into(),
            RemoteState::NotConnected => format!("SSH: {machine} (not connected)").into(),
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
