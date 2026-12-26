//! Auto save: a file with unsaved changes is written without being asked, a moment after
//! its last edit or when its editor loses the keyboard, as the settings say.
//!
//! Only the text of a file: a tab that has no file yet is left alone, and so is a custom
//! editor that keeps the file's data. The text is written as it is, not formatted first
//! (`lsp_formatting.rs`), which would change it under the user's hands. A file that could
//! not be written is told once, and not tried again until a save of it works. One that another
//! program changed is never replaced by itself: the user is asked, and if they keep what they
//! have, it is theirs to save (`disk_changes.rs`).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::{App, Context, Entity, EntityId, Task, Window};
use xm_editor::{Document, Editor};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};

use crate::Workspace;
use crate::save::SavedBy;

const AUTO_SAVE_KEY: &str = "files.auto_save";
const DELAY_KEY: &str = "files.auto_save_delay";

/// What the first setting can be: the first is its default.
const WHEN: [&str; 3] = ["off", "after_delay", "on_focus_change"];

/// The default of the second, in milliseconds.
const DELAY: i64 = 1000;

/// Registers the settings of auto save.
///
/// # Errors
/// If one of their keys is taken.
pub fn register_auto_save_settings(registry: &mut SettingsRegistry) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: AUTO_SAVE_KEY.into(),
        kind: Kind::Choice(WHEN.map(Into::into).to_vec()),
        default: Value::Text(WHEN[0].into()),
        description: "Whether files with unsaved changes are saved without being asked: \
                      after_delay saves a file a moment after its last edit; on_focus_change \
                      when its editor loses the keyboard, to another tab, a panel or another \
                      program. A file is not formatted first, and a tab that has no file yet \
                      is left alone."
            .into(),
        per_language: false,
    })?;
    registry.register(Setting {
        key: DELAY_KEY.into(),
        kind: Kind::Integer {
            min: 100,
            max: 600_000,
        },
        default: Value::Integer(DELAY),
        description: "How long after the last edit a file is saved where files.auto_save is \
                      after_delay, in milliseconds."
            .into(),
        per_language: false,
    })
}

/// What auto save keeps, by document.
#[derive(Default)]
pub(crate) struct AutoSave {
    /// The saves that wait for their delay. Dropping one gives it up.
    waiting: HashMap<EntityId, Task<()>>,
    /// Those that could not be written: see [`Workspace::auto_saved`].
    failed: HashSet<EntityId>,
    /// Those whose file was not found on another machine, which the user was told.
    missed: HashSet<EntityId>,
}

impl Workspace {
    /// What `files.auto_save` says, and the delay.
    fn auto_save_setting(&self, cx: &App) -> (String, Duration) {
        let project = self.settings_project.as_deref();
        let settings = Settings::global(cx);
        let settings = settings.as_ref().map(|settings| settings.read(cx));
        let when = settings.and_then(|all| all.get::<String>(AUTO_SAVE_KEY, project));
        let delay = settings.and_then(|all| all.get::<i64>(DELAY_KEY, project));
        let delay = Duration::from_millis(delay.unwrap_or(DELAY).max(0) as u64);
        (when.unwrap_or_else(|| WHEN[0].into()), delay)
    }

    /// The text of `editor` was edited: it is saved after the delay, counted from now,
    /// where the settings say so.
    pub(crate) fn auto_save_after_edit(
        &mut self,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = editor.read(cx).document().entity_id();
        let (when, delay) = self.auto_save_setting(cx);
        if when != "after_delay" {
            self.auto_save.waiting.remove(&document);
            return;
        }
        let (view, timer) = (editor.entity_id(), cx.background_executor().timer(delay));
        let saving = cx.spawn_in(window, async move |workspace, cx| {
            timer.await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.auto_save(view, window, cx);
            });
        });
        self.auto_save.waiting.insert(document, saving);
    }

    /// `editor` lost the keyboard: it is saved where the settings say so.
    pub(crate) fn auto_save_on_focus_change(
        &mut self,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.auto_save_setting(cx).0 == "on_focus_change" {
            self.auto_save(editor.entity_id(), window, cx);
        }
    }

    /// Writes the text the tab of `view` shows to its file, if it has one and the text has
    /// unsaved changes. Not to a file that was deleted, which saving would put back, nor
    /// on a machine that is known not to be there, which is told otherwise.
    fn auto_save(&mut self, view: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return;
        };
        if file.differs.is_some() {
            return;
        }
        let (path, format) = (file.path.clone(), file.format.unwrap_or_default());
        let Some(document) = self.view_document(view, cx) else {
            return;
        };
        let id = document.entity_id();
        let deleted = self.pane_of(view, cx).is_some_and(|pane| {
            let pane = pane.read(cx);
            pane.index_of(view)
                .is_some_and(|index| pane.is_tab_deleted(index))
        });
        let modified = document.read(cx).is_modified();
        if !modified || deleted || self.auto_save.failed.contains(&id) {
            return;
        }
        if self.not_connected().is_some() {
            return;
        }
        self.write_document(&document, &path, format, SavedBy::Itself, window, cx)
            .detach();
    }

    /// `document` was not saved while its file was read again, which has the text it had: it is
    /// saved after the delay, where the settings say so.
    pub(crate) fn auto_save_later(
        &mut self,
        document: &Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.editors_of_document(document, cx).first() {
            self.auto_save_after_edit(editor, window, cx);
        }
    }

    /// The document with this id could not be written: it is not tried again.
    pub(crate) fn auto_save_failed(&mut self, document: EntityId) {
        self.auto_save.failed.insert(document);
    }

    /// The file of the document with this id was not found. Whether that is new.
    pub(crate) fn auto_save_missed(&mut self, document: EntityId) -> bool {
        self.auto_save.missed.insert(document)
    }

    /// The document with this id was written: auto save may try it again.
    pub(crate) fn auto_saved(&mut self, document: EntityId) {
        self.auto_save.failed.remove(&document);
        self.auto_save.missed.remove(&document);
    }
}
