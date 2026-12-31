//! The settings in the window: where the user's file is, the settings of the open folder, and
//! telling the user what is wrong in a file. What settings are is in `xm_settings`.

use std::path::{Path, PathBuf};

use gpui::{App, Context, Window};
use xm_settings::{Problem, Settings, SettingsEvent, SettingsRegistry};

use crate::settings_tab::Scope;
use crate::user_run_configurations::ensure_file;
use crate::{Notification, NotificationLevel, Workspace, notify};

/// Environment variable that names the user's settings file, in place of their own.
pub const SETTINGS_FILE_VARIABLE: &str = "XMIDE_SETTINGS_FILE";

/// What a settings file is made with: how it is written, all of it in comments.
const NEW_FILE: &str = "\
# Settings, in groups. The Settings tab lists all there are. For example:
#
# [editor]
# font_size = 14
#
# Those in .xmide/settings.toml of a project go before the user's.
";

/// The user's settings file: the one [`SETTINGS_FILE_VARIABLE`] names, or
/// `xmide/settings.toml` in the user's data folder. `None` if the system has no such folder.
pub fn user_settings_file() -> Option<PathBuf> {
    match std::env::var_os(SETTINGS_FILE_VARIABLE) {
        Some(file) if !file.is_empty() => Some(PathBuf::from(file)),
        _ => Some(
            xm_project::user_data_dir()?
                .join("xmide")
                .join("settings.toml"),
        ),
    }
}

/// Makes the application's settings, with the values of `user_file`. What is wrong in a
/// settings file, this or a project's, is shown to the user whenever the file changes.
pub fn init_settings(registry: SettingsRegistry, user_file: Option<PathBuf>, cx: &mut App) {
    let settings = Settings::init(registry, user_file, cx);
    cx.subscribe(&settings, |_, event, cx| {
        if let SettingsEvent::Problems(problems) = event {
            tell(problems, cx);
        }
    })
    .detach();
    // Those the file starts with are not told by an event.
    let problems: Vec<Problem> = settings.read(cx).problems().cloned().collect();
    if !problems.is_empty() {
        tell(&problems, cx);
    }
}

fn tell(problems: &[Problem], cx: &mut App) {
    let text: Vec<String> = problems.iter().map(describe).collect();
    let level = NotificationLevel::Warning;
    notify(Notification::new(level, "Settings", text.join("\n")), cx);
}

fn describe(problem: &Problem) -> String {
    let file = problem.file.display();
    match &problem.key {
        Some(key) => format!("{file}: '{key}' is ignored: {}", problem.reason),
        None => format!("{file} cannot be read: {}", problem.reason),
    }
}

impl Workspace {
    /// The settings of `folder`, which was opened, are read from now on, and those of the
    /// folder that was open are not. The editors of the window follow.
    pub(crate) fn open_project_settings(
        &mut self,
        folder: &Path,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_project = Settings::global(cx)
            .map(|settings| settings.update(cx, |settings, cx| settings.open_project(folder, cx)));
        xm_editor::set_window_project(window, self.settings_project.as_ref(), cx);
    }

    /// Whether what is started for the open folder is to wait a moment for its settings: see
    /// [`Settings::is_awaited`].
    pub(crate) fn awaits_settings(&self, cx: &App) -> bool {
        let settings = Settings::global(cx);
        let project = self.settings_project.as_deref();
        let both = settings.zip(project);
        both.is_some_and(|(settings, project)| settings.read(cx).is_awaited(project, cx))
    }

    /// The folder was closed: only the user's settings are left.
    pub(crate) fn close_project_settings(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.settings_project = None;
        xm_editor::set_window_project(window, None, cx);
    }

    /// Shows the settings file of `scope` in a tab, made first if there is none.
    pub fn open_settings_file(
        &mut self,
        scope: Scope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.settings_project.as_deref();
        let project = project.filter(|_| scope == Scope::Project);
        let settings = Settings::global(cx);
        let file = settings.and_then(|it| it.read(cx).file(project).map(Path::to_path_buf));
        let Some(file) = file else {
            return;
        };
        match ensure_file(&file, NEW_FILE) {
            // Made on this machine just now, whatever machine the window works on.
            Ok(()) => self.open_local_file(&file, window, cx),
            Err(error) => {
                let text = format!("{} could not be written: {error}", file.display());
                let level = NotificationLevel::Error;
                notify(Notification::new(level, "Settings", text), cx);
            }
        }
    }
}
