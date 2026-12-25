//! Files with errors or warnings are marked where their names are: in the Explorer, with how
//! many there are, and on their tabs. The folders that hold one are marked too, so that a
//! closed one says there is something in it.
//!
//! The setting `problems.mark_files` turns the marks off. The marks are worked out from
//! [`Workspace::problems`] when the names are drawn, so they go when the problems do.

use std::collections::HashMap;
use std::path::Path;

use gpui::{App, Context, Hsla};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};
use xm_theme::ThemeColors;

use crate::line_messages::{LINE_MESSAGE_KEY, line_message_setting};
use crate::{Severity, Workspace};

const MARK_FILES_KEY: &str = "problems.mark_files";

/// Registers the settings of how problems are shown: the marks, and the messages after the
/// lines (`line_messages.rs`).
///
/// # Errors
/// If one of their keys is taken.
pub fn register_problem_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: MARK_FILES_KEY.into(),
        kind: Kind::Bool,
        default: Value::Bool(true),
        description: "Whether the names of files with errors or warnings are marked in the \
                      Explorer and on their tabs."
            .into(),
        per_language: false,
    })?;
    registry.register(line_message_setting())
}

/// What is wrong in a file, or in the files of a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProblemMark {
    /// Never less than a warning.
    pub(crate) worst: Severity,
    /// The errors and the warnings.
    pub(crate) count: usize,
}

/// The colour of a name with something wrong in it. It goes before any other colour a name
/// may have, as that of what happened to the file in its repository.
pub(crate) fn mark_color(worst: Severity, colors: &ThemeColors) -> Hsla {
    match worst {
        Severity::Error => colors.notification_error,
        _ => colors.notification_warning,
    }
}

impl Workspace {
    /// The marks and the messages follow their settings from now on.
    pub(crate) fn keep_problem_marks(cx: &mut Context<Self>) {
        if let Some(settings) = Settings::global(cx) {
            cx.subscribe(&settings, |this, _, event, cx| {
                if crate::excludes::changes(event, &[MARK_FILES_KEY]) {
                    cx.notify();
                }
                if crate::excludes::changes(event, &[LINE_MESSAGE_KEY]) {
                    this.show_line_messages(cx);
                }
            })
            .detach();
        }
    }

    /// The marks of the files with errors or warnings and of the folders above them, up to
    /// the open one, which has none unless there are several. Empty if the setting turns them off.
    pub(crate) fn problem_marks(&self, cx: &App) -> HashMap<&Path, ProblemMark> {
        let project = self.settings_project.as_deref();
        let wanted = Settings::global(cx)
            .and_then(|settings| settings.read(cx).get::<bool>(MARK_FILES_KEY, project));
        let mut marks = HashMap::new();
        if wanted == Some(false) {
            return marks;
        }
        let project = self.project.as_ref();
        let several = project.is_some_and(|project| project.folders().len() > 1);
        for (path, problems) in self.problems() {
            let severities = problems.iter().map(|it| it.problem.severity);
            let severities = severities.filter(|it| *it <= Severity::Warning);
            let Some(worst) = severities.clone().min() else {
                continue;
            };
            let count = severities.count();
            let root = project.and_then(|it| Some(it.entry(it.folder_of(path)?).path()));
            let inside = |above: &&Path| {
                root.is_some_and(|root| above.starts_with(root) && (several || *above != root))
            };
            let above = path.ancestors().skip(1).take_while(inside);
            for marked in std::iter::once(path).chain(above) {
                let mark = marks.entry(marked);
                let mark = mark.or_insert(ProblemMark { worst, count: 0 });
                mark.worst = mark.worst.min(worst);
                mark.count += count;
            }
        }
        marks
    }

    /// Tells the panes of every window which of their tabs show a file with a mark. Called
    /// before they are drawn.
    pub(crate) fn mark_tabs(&self, cx: &mut Context<Self>) {
        let marks = self.problem_marks(cx);
        // The problems name a file as its server does, which its tab may not.
        let documents = || self.language_servers.iter().flat_map(|it| &it.documents);
        let mark_of = |path: &Path| {
            let known = documents().find(|open| open.path == path);
            let path = match known {
                Some(open) => &open.real_path,
                None => self.server_path(path),
            };
            marks.get(path).map(|mark| mark.worst)
        };
        let mut tabs = Vec::new();
        for file in &self.open_files {
            let mark = mark_of(&file.path);
            tabs.extend(file.views.iter().map(|view| (*view, mark)));
        }
        for pane in self.all_panes() {
            pane.update(cx, |pane, _| {
                for (view, mark) in &tabs {
                    pane.set_problem(*view, *mark);
                }
            });
        }
    }
}
