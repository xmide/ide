//! The icon theme of the user: a folder of pictures for files, as `xm_icons` reads it, called
//! as the folder. The settings say which. Only the one in use is read, away from the thread of
//! the interface, and again when one of its files changes.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use gpui::{App, AppContext, Context, Entity, Global, Subscription, Task};
use xm_icons::{IconTheme, IconThemeSources, ReadIconTheme};
use xm_settings::{READ_INTERVAL, Settings, SettingsEvent};

use crate::themes::{BUILT_IN_ICONS, ICONS_KEY, tell};

/// How many problems of a theme are told at once: it may have hundreds of pictures.
const MOST_TOLD: usize = 5;

/// The icon theme in use. `None` is the built-in set alone.
#[derive(Default)]
struct ActiveIconTheme(Option<Arc<IconTheme>>);

impl Global for ActiveIconTheme {}

/// The icon theme in use, for `xm_icons` to ask before the built-in set.
pub(crate) fn icon_theme(cx: &App) -> Option<Arc<IconTheme>> {
    cx.try_global::<ActiveIconTheme>()?.0.clone()
}

struct IconThemes {
    /// Where the folders of the themes are.
    folder: Option<PathBuf>,
    /// The name the settings gave last.
    name: Option<String>,
    _settings: Subscription,
    _reading: Task<()>,
}

struct GlobalIconThemes(
    #[expect(dead_code, reason = "kept for as long as the application")] Entity<IconThemes>,
);

impl Global for GlobalIconThemes {}

/// Takes the icon theme the settings say, from now on, of those there are in `folder`. Call it
/// after the settings are there. Until the theme is read the built-in set is drawn.
pub fn init_icon_themes(folder: Option<PathBuf>, cx: &mut App) {
    let Some(settings) = Settings::global(cx) else {
        return;
    };
    let themes = cx.new(|cx| IconThemes {
        folder,
        name: None,
        _settings: cx.subscribe(&settings, |themes: &mut IconThemes, _, event, cx| {
            if matches!(event, SettingsEvent::Changed { project: None, .. }) {
                themes.choose(cx);
            }
        }),
        _reading: Task::ready(()),
    });
    themes.update(cx, IconThemes::choose);
    cx.set_global(GlobalIconThemes(themes));
}

impl IconThemes {
    /// Reads the theme the settings say, if it is another one, for as long as they say it.
    fn choose(&mut self, cx: &mut Context<Self>) {
        let settings = Settings::global(cx);
        let name = settings.and_then(|it| it.read(cx).get::<String>(ICONS_KEY, None));
        if self.name == name {
            return;
        }
        self.name.clone_from(&name);
        self._reading = Task::ready(());
        let Some(name) = name.filter(|name| name != BUILT_IN_ICONS) else {
            return put_in_use(None, cx);
        };
        let mut parts = Path::new(&name).components();
        let is_one = matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(_)), None)
        );
        let folder = self.folder.as_ref().filter(|_| is_one);
        let Some(folder) = folder.map(|folder| folder.join(&name)) else {
            return take(&name, ReadIconTheme::Missing, true, cx);
        };
        self._reading = cx.spawn(async move |themes, cx| {
            let mut sources: Option<Arc<IconThemeSources>> = None;
            loop {
                let (last, folder) = (sources.clone(), folder.clone());
                let read = cx.background_spawn(async move {
                    let is_read = last.is_some_and(|last| last.are_current());
                    (!is_read).then(|| IconTheme::read(&folder))
                });
                if let Some((new, read)) = read.await {
                    let is_first = sources.replace(Arc::new(new)).is_none();
                    let taken = themes.update(cx, |_, cx| take(&name, read, is_first, cx));
                    if taken.is_err() {
                        return;
                    }
                }
                cx.background_executor().timer(READ_INTERVAL).await;
            }
        });
    }
}

/// Puts in use what was read of the theme `name`, and tells what is wrong. One that cannot be
/// read for a moment, as while it is written by hand, stays as it was, unless this is the
/// first time.
fn take(name: &str, read: ReadIconTheme, is_first: bool, cx: &mut App) {
    match read {
        ReadIconTheme::Theme(theme, problems) => {
            put_in_use(Some(theme), cx);
            let more = problems.len().saturating_sub(MOST_TOLD);
            let mut told: Vec<_> = problems.into_iter().take(MOST_TOLD).collect();
            if more > 0 {
                told.push(format!("And {more} more."));
            }
            if !told.is_empty() {
                tell(format!("Icon theme \"{name}\":\n{}", told.join("\n")), cx);
            }
        }
        ReadIconTheme::Wrong(reason) => {
            if is_first {
                put_in_use(None, cx);
            }
            tell(
                format!("Icon theme \"{name}\" cannot be read: {reason}"),
                cx,
            );
        }
        ReadIconTheme::Missing => {
            put_in_use(None, cx);
            let text = format!("There is no icon theme \"{name}\". The built-in one is in use.");
            tell(text, cx);
        }
    }
}

fn put_in_use(theme: Option<Arc<IconTheme>>, cx: &mut App) {
    let last = icon_theme(cx);
    if last.is_none() && theme.is_none() {
        return;
    }
    cx.set_global(ActiveIconTheme(theme));
    for image in last.iter().flat_map(|last| last.images()) {
        cx.drop_image(image.clone(), None);
    }
    cx.refresh_windows();
}
