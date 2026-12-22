//! Open Folder in Container...: a container that is running is chosen, then a folder in
//! it, as for a machine reached with ssh (decision-54).

use gpui::{AppContext, Context, SharedString, Window};
use xm_container::Docker;

use crate::remote_open::{connect_container, tell};
use crate::{CommandPalette, NotificationLevel, PaletteEvent, Workspace};

impl Workspace {
    /// Open Folder in Container...: lists the containers that are running, to choose
    /// from. Only in a window with no folder and no file: a window has one machine.
    pub fn choose_container(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asks_in_new_window(|it, window, cx| it.choose_container(window, cx), cx) {
            return;
        }
        let listing = cx.background_spawn(async { Docker::default().containers() });
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let containers = match listed {
                    Ok(containers) if !containers.is_empty() => containers,
                    Ok(_) => {
                        let text = "No container is running: start one, and try again.";
                        return tell(NotificationLevel::Info, text.into(), cx);
                    }
                    Err(why) => {
                        let text = format!("The containers were not listed: {why}");
                        return tell(NotificationLevel::Error, text, cx);
                    }
                };
                let rows = containers.iter().map(|it| {
                    let title = format!("{} ({})", it.name, it.image);
                    (SharedString::from(it.id.clone()), title.into())
                });
                let rows: Vec<_> = rows.collect();
                let picker = cx.new(|cx| {
                    CommandPalette::pick(rows, "A container that is running", window, cx)
                });
                let subscription = cx.subscribe_in(
                    &picker,
                    window,
                    move |this, _, event: &PaletteEvent, window, cx| {
                        this.close_command_palette(window, cx);
                        let PaletteEvent::Confirmed(id) = event else {
                            return;
                        };
                        if let Some(chosen) = containers.iter().find(|it| it.id == id.as_ref()) {
                            this.connect_container(&chosen.id, &chosen.name, window, cx);
                        }
                    },
                );
                this.file_finder = None;
                this.search_everywhere = None;
                this.command_palette = Some((picker, subscription));
                cx.notify();
            });
        })
        .detach();
    }

    /// Looks at the container `id`, which the user knows as `name`: with the commands
    /// its files take, the folder its programs start in is shown to choose from; without
    /// them, which are missing is said.
    pub(crate) fn connect_container(
        &mut self,
        id: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connected = connect_container(Docker::default(), id.to_owned());
        let name = name.to_owned();
        let shown = self.wait_remote(&format!("Looking at {name}"), |_| {}, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let connected = connected.recv().await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.end_remote_wait(shown, window, cx) {
                    return;
                }
                match connected {
                    Ok(Ok((container, files, home))) => {
                        this.keep_remote(container, window, cx);
                        this.browse_remote(files, name, home, window, cx);
                    }
                    Ok(Err(why)) => {
                        let text = format!("{name} was not opened: {why}");
                        tell(NotificationLevel::Error, text, cx);
                    }
                    Err(_) => {}
                }
            });
        })
        .detach();
    }
}
