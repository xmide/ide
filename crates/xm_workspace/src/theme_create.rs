//! Create Theme from Current: a file with every colour of the theme in use, to change by hand.

use std::io::Write;
use std::path::{Component, Path};

use gpui::{App, AppContext, Context, SharedString, Window};
use xm_theme::{Appearance, Theme, theme};

use crate::theme_choices::write_choice;
use crate::themes::{APPEARANCE_KEY, DARK_KEY, LIGHT_KEY, reload_themes, tell, themes_folder};
use crate::{CommandPalette, PaletteEvent, Workspace};

/// What a theme called `name` would be, or why it cannot be.
#[allow(
    clippy::disallowed_methods,
    reason = "the user's themes are files of the IDE, on this machine"
)]
fn check_name(name: &str, cx: &App) -> Result<SharedString, SharedString> {
    let folder = themes_folder(cx).ok_or("There is no folder for themes")?;
    let mut parts = Path::new(name).components();
    let is_one = matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    );
    let built_in = [Theme::dark(), Theme::light()];
    if name.is_empty() {
        Err("Type the name of the new theme".into())
    } else if !is_one || name.starts_with('.') || name.contains(':') {
        Err("A name cannot have / or : nor start with a dot".into())
    } else if built_in.iter().any(|it| it.name.eq_ignore_ascii_case(name))
        || folder.join(format!("{name}.toml")).exists()
    {
        Err(format!("There is a theme \"{name}\" already").into())
    } else {
        Ok(format!("Create \"{name}\" from \"{}\"", theme(cx).name).into())
    }
}

impl Workspace {
    /// Asks for the name of the new theme.
    pub(crate) fn ask_new_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.file_finder = None;
        let placeholder = "Name of the new theme";
        let asking = cx.new(|cx| CommandPalette::ask(placeholder, check_name, window, cx));
        let subscription = cx.subscribe_in(
            &asking,
            window,
            |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                if let PaletteEvent::Confirmed(name) = event {
                    this.create_theme(name, window, cx);
                }
            },
        );
        self.command_palette = Some((asking, subscription));
        cx.notify();
    }

    /// Writes the theme in use as the theme `name`, never over a file, puts it in use and
    /// opens its file.
    #[allow(
        clippy::disallowed_methods,
        reason = "the user's themes are files of the IDE, on this machine"
    )]
    fn create_theme(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = themes_folder(cx) else {
            return;
        };
        let from = theme(cx).clone();
        let file = folder.join(format!("{name}.toml"));
        let written = std::fs::create_dir_all(&folder).and_then(|()| {
            let mut created = std::fs::File::create_new(&file)?;
            created.write_all(from.to_toml().as_bytes())
        });
        if let Err(error) = written {
            tell(
                format!("{} could not be written: {error}", file.display()),
                cx,
            );
            return;
        }
        // Read now: it is in the settings once it is there.
        reload_themes(cx);
        let key = match from.appearance {
            Appearance::Dark => (DARK_KEY, "dark"),
            Appearance::Light => (LIGHT_KEY, "light"),
        };
        write_choice(&[(key.0, name), (APPEARANCE_KEY, key.1)], cx);
        self.open_local_file(&file, window, cx);
    }
}
