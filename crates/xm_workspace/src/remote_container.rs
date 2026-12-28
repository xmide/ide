//! Open Folder in Container...: a container that is running is chosen, then a folder in
//! it, as for a machine reached with ssh (decision-54).

use gpui::{App, AppContext, Context, SharedString, Window};
use xm_container::Docker;
use xm_project::RecentFolder;
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};

use crate::remote_open::{connect_container, tell};
use crate::{CommandPalette, NotificationLevel, PaletteEvent, Workspace};

pub(crate) const CONTAINER_COMMAND_KEY: &str = "containers.command";

/// Adds the setting of the command that containers are reached with to the registry.
///
/// # Errors
/// If its key is taken.
pub fn register_container_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: CONTAINER_COMMAND_KEY.into(),
        kind: Kind::Text,
        default: Value::Text("docker".into()),
        description: "The command that containers are reached with: docker, or another that \
                      takes the same arguments, such as podman. A name in the PATH, or a path."
            .into(),
        per_language: false,
    })
}

/// The command the user reaches containers with. Their own setting only: a folder does
/// not say which program is run to open it.
pub(crate) fn container_command(cx: &App) -> Docker {
    let set = Settings::global(cx).and_then(|settings| {
        let set = settings.read(cx).get::<String>(CONTAINER_COMMAND_KEY, None);
        set.filter(|set| !set.trim().is_empty())
    });
    set.map_or_else(Docker::default, |program| Docker::new(program.trim()))
}

impl Workspace {
    /// Open Folder in Container...: lists the containers that are running, to choose
    /// from. Only in a window with no folder and no file: a window has one machine.
    pub fn choose_container(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asks_in_new_window(|it, window, cx| it.choose_container(window, cx), cx) {
            return;
        }
        let docker = container_command(cx);
        let listing = cx.background_spawn(async move { docker.containers() });
        // Up to a minute, if Docker is just starting or does not answer.
        let shown = self.wait_remote("Looking for containers", |_| {}, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !this.end_remote_wait(shown, window, cx) {
                    return;
                }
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
                            this.connect_container(&chosen.id, &chosen.name, None, window, cx);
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
    /// them, which are missing is said. With `recent`, its folder is opened instead.
    pub(crate) fn connect_container(
        &mut self,
        id: &str,
        name: &str,
        recent: Option<RecentFolder>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connected = connect_container(container_command(cx), id.to_owned());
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
                        match recent {
                            Some(recent) => this.open_remote_at(files, name, recent, window, cx),
                            None => this.browse_remote(files, name, home, window, cx),
                        }
                    }
                    Ok(Err(why)) => {
                        let text = format!("{name} was not opened: {why}");
                        this.tell_not_opened(text, recent, window, cx);
                    }
                    Err(_) => {}
                }
            });
        })
        .detach();
    }
}
