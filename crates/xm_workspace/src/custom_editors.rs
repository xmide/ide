//! Custom editors: views that open some files in a tab in place of the text editor, such as
//! a notebook for `*.ipynb`.
//!
//! They come from [`CustomEditorRegistry`], a GPUI global filled by whoever has one (plugins,
//! later). The workspace asks it when a file is opened: the first editor registered as the
//! default for that file builds the tab's view, and the tab is otherwise a file's tab like
//! any other. The setting `editor.associations` goes before that: it names, for a pattern
//! of a file's name, the editor that opens it, or `text`. When several default editors
//! claim a file that the setting says nothing of, the user is asked which one opens files of
//! its kind, and the answer is written there. When an editor leaves the registry, the files it was showing are opened again
//! as text. The Reopen With action lets the user move the active file between the text
//! editor and the custom editors that are for it.
//!
//! For most custom editors the workspace only knows the file's path: it does not read the
//! file, and the tab has no unsaved changes as far as it can tell. An editor registered as
//! *text-backed* works on the file's text instead: the workspace reads the file as it does
//! for the text editor and gives the view the [`Document`]. The modified mark, saving,
//! closing, changes on disk and undo are then the workspace's, as for a text tab, and the
//! document goes along when the file moves to the text editor or back.
//!
//! An editor that keeps the file's data itself (a picture, a notebook's cells) can still have
//! unsaved changes: its view then comes with a [`CustomEditorData`]. Through it the editor
//! says whether it has any, which marks the tab, and the workspace asks it to save, to undo
//! and redo, and to read the file again ([`EditorRequest`]). Every tab has its own.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext, Context, Entity, EntityId, FocusHandle, Focusable, Global, Render,
    SharedString, Task, Window,
};
use xm_settings::{Kind, RegisterError, Setting, Settings, SettingsRegistry, Value};

use xm_editor::Document;

use crate::{
    CommandPalette, DuplicateId, Notification, NotificationLevel, PaletteEvent, Workspace,
    file_tab::{LoadedText, OpenFile, tab_title},
};

/// What Reopen With calls the editor every file can open in.
const TEXT_EDITOR: &str = "Text Editor";

/// The setting that says which editor opens the files of a name.
pub(crate) const ASSOCIATIONS_KEY: &str = "editor.associations";

/// What that setting calls the text editor.
const TEXT_ID: &str = "text";

/// The item of Reopen With that chooses the editor of the files of a kind: no editor's id.
const SET_DEFAULT: &str = "\0default";

/// Registers the setting of the editor associations.
///
/// # Errors
/// If its key is taken.
pub fn register_editor_association_settings(
    registry: &mut SettingsRegistry,
) -> Result<(), RegisterError> {
    registry.register(Setting {
        key: ASSOCIATIONS_KEY.into(),
        kind: Kind::Map { lists: false },
        default: Value::Map(BTreeMap::new()),
        description: "The editor that opens the files of a name, where plugins bring more \
                      than one: a pattern of the name, as *.png, and the id of the editor, or \
                      text for the text editor. Reopen With writes it for you."
            .into(),
        per_language: false,
    })
}

/// The pattern an answer about the file at `path` is kept under: its extension, as `*.png`,
/// or its whole name if it has none.
fn kind_of(path: &Path) -> String {
    let name = tab_title(path).to_string();
    match name.rsplit_once('.') {
        Some((before, extension)) if !before.is_empty() => format!("*.{extension}"),
        _ => name,
    }
}

/// What `associations` say opens the file at `path`: the id under the longest pattern that
/// is of its name.
fn associated<'a>(associations: &'a BTreeMap<String, Value>, path: &Path) -> Option<&'a str> {
    let name = tab_title(path);
    let of_name =
        |(pattern, _): &(&String, &Value)| crate::file_nesting::capture(pattern, &name).is_some();
    let found = associations.iter().filter(of_name);
    match found.max_by_key(|(pattern, _)| pattern.len())?.1 {
        Value::Text(id) => Some(id),
        _ => None,
    }
}

/// What a file that has no tab yet opens in.
pub(crate) enum OpenWith {
    /// The editor that is the default for it, or else the text editor.
    Default,
    Text,
    /// The custom editor with this id.
    Editor(SharedString),
}

/// What the workspace asks of a custom editor that keeps the file's data itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorRequest {
    /// Write the data to the file. Answered once it is written, or with why it was not.
    Save,
    /// Take back the last change, if there is one.
    Undo,
    /// Make again the change last taken back, if there is one.
    Redo,
    /// The file was changed by another program: read it again, dropping unsaved changes.
    Reload,
}

/// How a custom editor answers an [`EditorRequest`]: later, with the reason if it could not. That
/// of [`EditorRequest::Save`] is empty if the user knows it, and is not told then.
pub type AnswerEditorRequest = Rc<dyn Fn(EditorRequest, &mut App) -> Task<Result<(), String>>>;

/// The link between the workspace and a custom editor view that keeps the file's data
/// itself: whether it has unsaved changes, and how to ask it for things.
pub struct CustomEditorData {
    modified: bool,
    answer: AnswerEditorRequest,
}

impl CustomEditorData {
    pub fn new(
        answer: impl Fn(EditorRequest, &mut App) -> Task<Result<(), String>> + 'static,
    ) -> Self {
        Self {
            modified: false,
            answer: Rc::new(answer),
        }
    }

    /// Whether the editor has changes that are not in the file.
    pub fn is_modified(&self) -> bool {
        self.modified
    }

    /// Asks the editor for something. Through the workspace, which looks after what follows
    /// (the tab's mark, telling the user), unless there is none.
    pub fn ask(&self, request: EditorRequest, cx: &mut App) -> Task<Result<(), String>> {
        (self.answer)(request, cx)
    }

    /// For the editor to say whether it has unsaved changes. The workspace clears it itself
    /// after a [`EditorRequest::Save`] or a [`EditorRequest::Reload`] that worked.
    pub fn set_modified(&mut self, modified: bool, cx: &mut Context<Self>) {
        if self.modified != modified {
            self.modified = modified;
            cx.notify();
        }
    }
}

/// How a custom editor is told its file's new path.
pub type EditorMoved = Rc<dyn Fn(&Path, &mut App)>;

/// What a custom editor shows in a tab for one file.
pub struct CustomEditorView {
    pub view: AnyView,
    /// Focusing it gives the keyboard to the view.
    pub focus_handle: FocusHandle,
    /// For an editor that keeps the file's data itself and can have unsaved changes. Not
    /// used for a text-backed editor, whose changes are the document's.
    pub data: Option<Entity<CustomEditorData>>,
    /// Called with the file's new path when the user renames or moves it: the tab stays.
    pub moved: Option<EditorMoved>,
}

impl CustomEditorView {
    pub fn new<V: Render + Focusable>(view: Entity<V>, cx: &App) -> Self {
        Self {
            focus_handle: view.focus_handle(cx),
            view: view.into(),
            data: None,
            moved: None,
        }
    }

    /// Has the editor told when its file is renamed or moved.
    #[must_use]
    pub fn on_moved(mut self, moved: impl Fn(&Path, &mut App) + 'static) -> Self {
        self.moved = Some(Rc::new(moved));
        self
    }

    #[must_use]
    pub fn with_data(mut self, data: Entity<CustomEditorData>) -> Self {
        self.data = Some(data);
        self
    }
}

/// Makes the view of a custom editor for the file at the given path. Called once per tab: a
/// file split into two panes has two views. A text-backed editor is also given the file's
/// document, the same one for every tab of the file: it reads the text there, subscribes to
/// its changes and edits it with [`Document::replace`].
pub type BuildEditorView =
    Rc<dyn Fn(&Path, Option<&Entity<Document>>, &mut Window, &mut App) -> CustomEditorView>;

/// An editor that opens some files in a view of its own.
#[derive(Clone)]
pub struct CustomEditor {
    /// Stable identifier, for example `acme.jupyter.notebook`.
    pub id: SharedString,
    /// Name shown where the user chooses an editor.
    pub title: SharedString,
    /// Whether the files it is for open in it. Otherwise they open as text and it is only
    /// offered for them.
    pub is_default: bool,
    /// Whether it works on the file's text, which the workspace then reads, saves and
    /// watches for it.
    pub text_backed: bool,
    /// Whether it is for the file at this path.
    pub opens: Rc<dyn Fn(&Path) -> bool>,
    pub build_view: BuildEditorView,
    /// Different for every registration, also of the same id again: how a workspace knows
    /// that a tab belongs to an editor that has since been removed or replaced.
    pub(crate) registration: u64,
}

/// The custom editors, in registration order.
#[derive(Default)]
pub struct CustomEditorRegistry {
    editors: Vec<CustomEditor>,
    /// How many editors have been registered so far.
    registered: u64,
}

impl Global for CustomEditorRegistry {}

impl CustomEditorRegistry {
    pub fn register(
        &mut self,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        is_default: bool,
        opens: impl Fn(&Path) -> bool + 'static,
        build_view: impl Fn(&Path, Option<&Entity<Document>>, &mut Window, &mut App) -> CustomEditorView
        + 'static,
    ) -> Result<(), DuplicateId> {
        self.add(
            id.into(),
            title.into(),
            is_default,
            false,
            Rc::new(opens),
            Rc::new(build_view),
        )
    }

    /// [`Self::register`] for an editor that works on the file's text: its views are given
    /// the document.
    pub fn register_text_backed(
        &mut self,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        is_default: bool,
        opens: impl Fn(&Path) -> bool + 'static,
        build_view: impl Fn(&Path, Option<&Entity<Document>>, &mut Window, &mut App) -> CustomEditorView
        + 'static,
    ) -> Result<(), DuplicateId> {
        self.add(
            id.into(),
            title.into(),
            is_default,
            true,
            Rc::new(opens),
            Rc::new(build_view),
        )
    }

    fn add(
        &mut self,
        id: SharedString,
        title: SharedString,
        is_default: bool,
        text_backed: bool,
        opens: Rc<dyn Fn(&Path) -> bool>,
        build_view: BuildEditorView,
    ) -> Result<(), DuplicateId> {
        if self.get(&id).is_some() {
            return Err(DuplicateId(id));
        }
        self.registered += 1;
        self.editors.push(CustomEditor {
            id,
            title,
            is_default,
            text_backed,
            opens,
            build_view,
            registration: self.registered,
        });
        Ok(())
    }

    /// Removes an editor, as when the plugin that added it is unloaded. Returns whether it
    /// was registered. The files open in it are opened again as text, in every window.
    pub fn unregister(&mut self, id: &str) -> bool {
        let before = self.editors.len();
        self.editors.retain(|editor| editor.id.as_ref() != id);
        self.editors.len() != before
    }

    pub fn get(&self, id: &str) -> Option<&CustomEditor> {
        self.editors.iter().find(|editor| editor.id.as_ref() == id)
    }

    /// Every editor that is for the file at `path`, default or not, in registration order.
    pub fn for_path<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a CustomEditor> {
        self.editors
            .iter()
            .filter(move |editor| (editor.opens)(path))
    }

    /// The editor the file at `path` opens in: the first one registered as the default for
    /// it. `None` if it opens as text.
    pub fn default_for(&self, path: &Path) -> Option<&CustomEditor> {
        self.editors
            .iter()
            .find(|editor| editor.is_default && (editor.opens)(path))
    }
}

impl Workspace {
    /// What the file at `path` opens in when nothing else says: the editor the settings
    /// name for it, if it is there and for the file, or else the first default editor for
    /// it; `None` is the text editor. Also whether the user is to be asked: several default
    /// editors are for it, and the settings, which there are, name none that can be used.
    pub(crate) fn default_editor(&self, path: &Path, cx: &App) -> (Option<CustomEditor>, bool) {
        let Some(registry) = cx.try_global::<CustomEditorRegistry>() else {
            return (None, false);
        };
        let settings = Settings::global(cx);
        let project = self.settings_project.as_deref();
        let associations = settings
            .as_ref()
            .map(|all| all.read(cx).map(ASSOCIATIONS_KEY, project));
        match associations.as_ref().and_then(|all| associated(all, path)) {
            Some(TEXT_ID) => return (None, false),
            Some(id) => {
                let named = registry.get(id).filter(|editor| (editor.opens)(path));
                if let Some(editor) = named {
                    return (Some(editor.clone()), false);
                }
            }
            None => {}
        }
        let mut defaults = registry.for_path(path).filter(|editor| editor.is_default);
        let first = defaults.next().cloned();
        (first, settings.is_some() && defaults.next().is_some())
    }

    /// [`Self::show_default_editor`] once this is over, unless the user saw that question
    /// about the kind of the file at `path` in this window, or something else is being
    /// asked then: the next file of the kind asks.
    pub(crate) fn ask_default_editor(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // For a file that was being read, it was asked when its tab opened.
        if self.keyboard_stays || self.asked_editors.contains(&kind_of(path)) {
            return;
        }
        let path = path.to_path_buf();
        cx.defer_in(window, move |this, window, cx| {
            let is_free = this.command_palette.is_none() && this.file_finder.is_none();
            if is_free && this.question.is_none() {
                this.show_default_editor(&path, window, cx);
            }
        });
    }

    /// Asks which editor opens the files of the kind of the one at `path` from now on: the
    /// text editor or one of those that are for it. The answer is written to the user's
    /// settings, and the file, if it is open, is shown in that editor.
    pub(crate) fn show_default_editor(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = vec![(SharedString::from(TEXT_ID), SharedString::from(TEXT_EDITOR))];
        if let Some(registry) = cx.try_global::<CustomEditorRegistry>() {
            let editors = registry.for_path(path);
            items.extend(editors.map(|editor| (editor.id.clone(), editor.title.clone())));
        }
        self.file_finder = None;
        let placeholder = format!("Editor that opens {} files from now on", kind_of(path));
        let picker = cx.new(|cx| CommandPalette::pick(items, placeholder, window, cx));
        let path = path.to_path_buf();
        let chosen = move |this: &mut Self,
                           _: &Entity<CommandPalette>,
                           event: &PaletteEvent,
                           window: &mut Window,
                           cx: &mut Context<Self>| {
            this.close_command_palette(window, cx);
            // Answered or not: the user saw the question.
            this.asked_editors.insert(kind_of(&path));
            if let PaletteEvent::Confirmed(id) = event {
                this.set_default_editor(&path, id, window, cx);
            }
        };
        let subscription = cx.subscribe_in(&picker, window, chosen);
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }

    /// Writes `id`, an editor's or that of the text editor, to the user's settings as what
    /// opens the files of the kind of the one at `path`, and shows that file in it if it is
    /// open. A file that cannot go there now, for its unsaved changes, opens in it next time.
    fn set_default_editor(
        &mut self,
        path: &Path,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = Settings::global(cx) else {
            return;
        };
        let (kind, value) = (kind_of(path), Value::Text(id.to_string()));
        let set = settings.update(cx, |all, cx| {
            all.set_entry(ASSOCIATIONS_KEY, &kind, Some(&value), None, cx)
        });
        if let Err(reason) = set {
            let text = format!("The editor of {kind} was not written to the settings: {reason}.");
            let notification = Notification::new(NotificationLevel::Warning, "Reopen With", text);
            return crate::notify(notification, cx);
        }
        let editor = (id.as_ref() != TEXT_ID).then(|| id.clone());
        self.reopen_file(path, editor, window, cx);
    }

    /// Opens a tab in the active pane with a new view of `editor` for the file at `path`,
    /// on the file's `document` if the editor is text-backed, and gives it the keyboard
    /// focus. Returns the view's id.
    pub(crate) fn open_custom_tab(
        &mut self,
        editor: &CustomEditor,
        path: &Path,
        document: Option<&Entity<Document>>,
        title: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let make = |cx: &mut Context<Self>| (editor.build_view)(path, document, window, cx);
        let built = self.making_editor(path, cx, make);
        self.add_view_tab(built, document, title, window, cx)
    }

    /// Opens a tab that is not for a file, showing `built`, in the active pane, and gives
    /// it the keyboard focus: for views that are opened by what made them, such as a
    /// plugin's results. With [`CustomEditorData`] the tab is marked when the view has
    /// unsaved changes, asks before closing, and Save, Undo and Redo are requests to the
    /// view. Returns the view's id, which names the tab in [`Self::set_tab_title`],
    /// [`Self::show_tab`] and [`Self::close_view`].
    pub fn open_view_tab(
        &mut self,
        title: impl Into<SharedString>,
        built: CustomEditorView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        self.add_view_tab(built, None, title, window, cx)
    }

    /// Changes the title of the tab showing `view`, in whichever pane.
    pub fn set_tab_title(
        &mut self,
        view: EntityId,
        title: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.pane_of(view, cx) {
            pane.update(cx, |pane, cx| {
                pane.set_title(view, title);
                cx.notify();
            });
        }
    }

    /// Goes to the tab showing `view`: its pane becomes the active one, the tab the active
    /// tab, and it gets the keyboard focus.
    pub fn show_tab(&mut self, view: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.pane_of(view, cx) {
            self.activate_pane(&pane, cx);
            self.update_pane(window, cx, |pane| pane.activate_view(view));
            self.focus_active_tab(window, cx);
        }
    }

    /// The tab of a custom view, with what the view gave for it.
    fn add_view_tab(
        &mut self,
        built: CustomEditorView,
        document: Option<&Entity<Document>>,
        title: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let view = built.view.entity_id();
        // The document may have unsaved changes already, made in another tab.
        let mut modified = document.is_some_and(|document| document.read(cx).is_modified());
        if let Some(moved) = built.moved {
            self.editor_moves.insert(view, moved);
        }
        if let Some(data) = built.data.filter(|_| document.is_none()) {
            modified = data.read(cx).is_modified();
            // The editor says when it has unsaved changes: its tab shows it.
            cx.observe(&data, move |this, data, cx| {
                let modified = data.read(cx).is_modified();
                if let Some(pane) = this.pane_of(view, cx) {
                    pane.update(cx, |pane, cx| {
                        pane.set_modified(view, modified);
                        cx.notify();
                    });
                }
            })
            .detach();
            self.editor_data.insert(view, data);
        }
        self.area.pane.update(cx, |pane, cx| {
            pane.open_view_tab(title, built.view, built.focus_handle);
            pane.set_modified(view, modified);
            cx.notify();
        });
        self.focus_active_tab(window, cx);
        view
    }

    /// The custom editor and the file of the tab showing `view`, if that tab shows a custom
    /// editor that is still registered.
    pub(crate) fn custom_editor_of(
        &self,
        view: EntityId,
        cx: &App,
    ) -> Option<(CustomEditor, PathBuf)> {
        let of_view = |file: &&OpenFile| file.views.contains(&view);
        let file = self.open_files.iter().find(of_view)?;
        let (id, registration) = file.custom_editor.as_ref()?;
        let editor = cx.try_global::<CustomEditorRegistry>()?.get(id)?;
        (editor.registration == *registration).then(|| (editor.clone(), file.path.clone()))
    }

    /// The text a tab shows, if it shows a text: the document of its text editor, or the one
    /// its text-backed custom editor was given.
    pub(crate) fn view_document(&self, view: EntityId, cx: &App) -> Option<Entity<Document>> {
        if let Some(editor) = self.editor_of(view, cx) {
            return Some(editor.read(cx).document().clone());
        }
        let of_view = |file: &&OpenFile| file.views.contains(&view);
        self.open_files.iter().find(of_view)?.document.clone()
    }

    /// Marks the tabs of the custom editor showing `document` as modified or not, as the
    /// document is. (A text editor's tab follows its editor.)
    pub(crate) fn show_document_state(&mut self, document: &Entity<Document>, cx: &mut App) {
        let modified = document.read(cx).is_modified();
        let of_document = |file: &&OpenFile| file.document.as_ref() == Some(document);
        let Some(file) = self.open_files.iter().find(of_document) else {
            return;
        };
        for &view in &file.views {
            if let Some(pane) = self.pane_of(view, cx) {
                pane.update(cx, |pane, cx| {
                    pane.set_modified(view, modified);
                    cx.notify();
                });
            }
        }
    }

    /// Asks a custom editor that keeps the file's data for something. The answer is whether
    /// it did it; after a save or a reload that worked it has no unsaved changes, and after
    /// a save the file on disk is the one we know.
    pub(crate) fn request_of_editor(
        &mut self,
        view: EntityId,
        request: EditorRequest,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let Some(data) = self.editor_data.get(&view).cloned() else {
            return Task::ready(Ok(()));
        };
        let answer = data.read(cx).answer.clone();
        let answer = answer(request, cx);
        cx.spawn(async move |workspace, cx| {
            answer.await?;
            if matches!(request, EditorRequest::Undo | EditorRequest::Redo) {
                return Ok(());
            }
            let of_view = |file: &&mut OpenFile| file.views.contains(&view);
            let stamp = workspace.update(cx, |workspace, cx| {
                data.update(cx, |data, cx| data.set_modified(false, cx));
                let file = workspace.open_files.iter_mut().find(of_view)?;
                Some(cx.background_spawn(workspace.files.stamp(&file.path)))
            });
            if let Ok(Some(stamp)) = stamp {
                let disk = stamp.await;
                let _ = workspace.update(cx, |workspace, _| {
                    if let Some(file) = workspace.open_files.iter_mut().find(of_view) {
                        file.disk = disk;
                    }
                });
            }
            Ok(())
        })
    }

    /// [`Self::request_of_editor`] for when nobody waits for the answer: the user is told
    /// if the editor could not do it.
    pub(crate) fn ask_editor(
        &mut self,
        view: EntityId,
        request: EditorRequest,
        cx: &mut Context<Self>,
    ) {
        let asked = self.request_of_editor(view, request, cx);
        let title = self.pane_of(view, cx).and_then(|pane| {
            let pane = pane.read(cx);
            pane.title(pane.index_of(view)?).cloned()
        });
        cx.spawn(async move |_, cx| {
            if let Err(error) = asked.await {
                let source = title.unwrap_or_default();
                let text = format!("{request:?} did not work: {error}");
                let notification = Notification::new(NotificationLevel::Error, source, text);
                let _ = cx.update(|cx| crate::notify(notification, cx));
            }
        })
        .detach();
    }

    /// Whether a file has a tab where it is compared with another version of it.
    fn is_compared(&self, file: &OpenFile, cx: &App) -> bool {
        file.views.iter().any(|view| self.is_diff(*view, cx))
    }

    /// Undo or Redo arriving at the workspace: nothing in the active tab took it, as a text
    /// editor would. If that tab is a text-backed custom editor, its document goes one step
    /// back or forward; a custom editor that keeps the file's data is asked to.
    pub(crate) fn travel_active_document(&mut self, undo: bool, cx: &mut Context<Self>) {
        let Some(view) = self.area.pane.read(cx).active_id() else {
            return;
        };
        if self.editor_data.contains_key(&view) {
            let request = match undo {
                true => EditorRequest::Undo,
                false => EditorRequest::Redo,
            };
            return self.ask_editor(view, request, cx);
        }
        // The old version in a comparison: there is nothing to undo there.
        if self.is_diff(view, cx) {
            return;
        }
        let of_view = |file: &&OpenFile| file.views.contains(&view);
        let file = self.open_files.iter().find(of_view);
        if let Some(document) = file.and_then(|file| file.document.clone()) {
            document.update(cx, |document, cx| match undo {
                true => document.undo(cx),
                false => document.redo(cx),
            });
        }
    }

    /// The id of the custom editor showing the file at `path` in this window. `None` if the
    /// file has no tab or is open as text.
    pub fn custom_editor_showing(&self, path: impl AsRef<Path>) -> Option<&SharedString> {
        let path = path.as_ref();
        let file = self.open_files.iter().find(|file| file.path == path)?;
        file.custom_editor.as_ref().map(|(id, _)| id)
    }

    /// Called when the registry changes: the files open in an editor that has been removed,
    /// or removed and registered again, are opened again the way they open now (as text,
    /// unless another editor is their default), where their first tab was. Their other tabs
    /// close. The pane the user was working in stays the active one.
    ///
    /// So are the files open as text that an editor is now the default for: plugins load
    /// after the window, when the files of the last time are open already. A file with
    /// unsaved changes stays as it is, and so does one the user asked for as text. What
    /// compares a file stays too.
    pub(crate) fn reopen_files_of_changed_editors(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_closed_tabs(cx);
        let registry = cx.try_global::<CustomEditorRegistry>();
        let is_gone = |file: &&OpenFile| {
            file.custom_editor
                .as_ref()
                .is_some_and(|(id, registration)| {
                    let editor = registry.and_then(|registry| registry.get(id));
                    editor.map(|editor| editor.registration) != Some(*registration)
                })
        };
        let is_late = |file: &&OpenFile| {
            let document = self.view_document(file.views[0], cx);
            let is_modified = document.is_some_and(|document| document.read(cx).is_modified());
            let (default, _) = self.default_editor(&file.path, cx);
            // One that is compared is only for an editor that shows the same text.
            let is_compared = self.is_compared(file, cx);
            let has_own = !self.own_tabs(&file.views, cx).is_empty();
            let default = default.filter(|it| has_own && (it.text_backed || !is_compared));
            file.custom_editor.is_none() && !file.as_text && !is_modified && default.is_some()
        };
        // The text that is not saved, or that is compared, is not left for another editor.
        let with = |file: &OpenFile| {
            let document = file.views.iter();
            let document = document
                .copied()
                .find_map(|view| self.view_document(view, cx));
            let is_modified = document.is_some_and(|document| document.read(cx).is_modified());
            let is_used = is_modified || self.is_compared(file, cx);
            let (default, _) = self.default_editor(&file.path, cx);
            match default.is_some_and(|it| !it.text_backed) && is_used {
                true => OpenWith::Text,
                false => OpenWith::Default,
            }
        };
        let gone: Vec<(PathBuf, Vec<EntityId>, OpenWith)> = self
            .open_files
            .iter()
            .filter(|file| is_gone(file) || is_late(file))
            .map(|file| (file.path.clone(), file.views.clone(), with(file)))
            .collect();
        // A file that stays in its editor, which is now one of several default ones for
        // it: the user is asked, as when such a file is opened.
        let is_claimed = |file: &&OpenFile| {
            let stays = file.custom_editor.is_some() && !is_gone(file);
            let is_asked = || self.asked_editors.contains(&kind_of(&file.path));
            stays && self.default_editor(&file.path, cx).1 && !is_asked()
        };
        let claimed = self.open_files.iter().find(is_claimed);
        let claimed = claimed.map(|file| file.path.clone());
        if let Some(path) = claimed {
            self.ask_default_editor(&path, window, cx);
        }
        if gone.is_empty() {
            return;
        }
        let active = self.area.pane.clone();
        let tab = active.read(cx).active_id();
        for (path, views, with) in gone {
            self.replace_file_tabs(&path, views, with, None, window, cx);
        }
        // Back to the pane and the tab the user was in, if they are still there.
        if self.all_panes().contains(&active) {
            self.activate_pane(&active, cx);
            if let Some(tab) = tab.filter(|tab| active.read(cx).has_view(*tab)) {
                self.update_pane(window, cx, |pane| pane.activate_view(tab));
            }
        }
        self.focus_active_tab(window, cx);
        cx.notify();
    }

    /// Opens the file at `path` again, in what `with` says, in the pane of the first of
    /// `views`, the views of its tabs, and closes those tabs. The new tab is where the first
    /// of them was, and the user ends up in it. Those of `views` that compare the file stay, if
    /// the text they show is still the one that is edited. If the file's text is loaded, the new tab takes that document rather than read
    /// the file again, so unsaved changes and the undo history go along (unless the new
    /// editor is not one that works on text).
    pub(crate) fn replace_file_tabs(
        &mut self,
        path: &Path,
        views: Vec<EntityId>,
        with: OpenWith,
        loaded: Option<LoadedText>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = self.view_document(views[0], cx);
        let file = self.open_files.iter().find(|file| file.path == path);
        let differs = file.and_then(|file| file.differs);
        let of_file = || {
            let (file, document) = file.zip(document)?;
            Some(LoadedText {
                document,
                format: file.format?,
                disk: file.disk,
            })
        };
        let loaded = loaded.or_else(of_file);
        let text = loaded.as_ref().map(|it| it.document.clone());
        self.open_files.retain(|file| file.path != path);
        let is_diff = |view: &EntityId| self.is_diff(*view, cx);
        let (mut diffs, mut own): (Vec<_>, Vec<_>) = views.iter().copied().partition(is_diff);
        let first = own.first().copied().unwrap_or(views[0]);
        let mut place = None;
        if let Some(pane) = self.pane_of(first, cx) {
            place = pane.read(cx).index_of(first);
            self.activate_pane(&pane, cx);
        }
        // Opened before the old tabs close, so that no pane is left empty in between.
        self.open_file_with(path, with, loaded, window, cx);
        let (pane, new) = (self.area.pane.clone(), self.area.pane.read(cx).active_id());
        let shown = new.and_then(|new| self.view_document(new, cx));
        if text.is_none() || shown != text {
            own.append(&mut diffs);
        } else if let Some(file) = self.open_files.iter_mut().find(|file| file.path == path) {
            file.views.append(&mut diffs);
            // The text is not of what is on disk in the new tab either.
            file.differs = differs;
            self.sync_colours(cx);
        }
        for view in own {
            self.close_view(view, window, cx);
        }
        // Closing a tab goes to its pane: back to the new one.
        self.activate_pane(&pane, cx);
        if let Some(new) = new {
            self.update_pane(window, cx, |pane| {
                if let Some((from, to)) = pane.index_of(new).zip(place) {
                    pane.move_tab(from, to);
                }
                pane.activate_view(new);
            });
        }
    }

    /// The file of the active tab with the views of all its tabs, that one first, and the
    /// custom editor showing it. `None` if the active tab does not show a file.
    fn active_file(&mut self, cx: &App) -> Option<(PathBuf, Vec<EntityId>, Option<SharedString>)> {
        self.forget_closed_tabs(cx);
        let active = self.area.pane.read(cx).active_id()?;
        let file = self
            .open_files
            .iter()
            .find(|file| file.views.contains(&active))?;
        let mut views = vec![active];
        views.extend(file.views.iter().filter(|view| **view != active));
        let editor = file.custom_editor.as_ref().map(|(id, _)| id.clone());
        Some((file.path.clone(), views, editor))
    }

    /// The same for the file at `path`, its first tab first. `None` if it is not open.
    fn open_file_at(
        &mut self,
        path: &Path,
        cx: &App,
    ) -> Option<(PathBuf, Vec<EntityId>, Option<SharedString>)> {
        self.forget_closed_tabs(cx);
        let file = self.open_files.iter().find(|file| file.path == path)?;
        let editor = file.custom_editor.as_ref().map(|(id, _)| id.clone());
        Some((file.path.clone(), file.views.clone(), editor))
    }

    /// The Reopen With action: lets the user pick, among the text editor and the custom
    /// editors that are for the file of the active tab, the one to show it in. Does nothing
    /// if the active tab does not show a file.
    pub fn show_reopen_with(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, _, current)) = self.active_file(cx) else {
            return;
        };
        // The text editor is the item without an id.
        let mut items = vec![(SharedString::default(), SharedString::from(TEXT_EDITOR))];
        if let Some(registry) = cx.try_global::<CustomEditorRegistry>() {
            let editors = registry.for_path(&path);
            items.extend(editors.map(|editor| (editor.id.clone(), editor.title.clone())));
        }
        for (id, title) in &mut items {
            if current.as_ref().unwrap_or(&SharedString::default()) == id {
                *title = format!("{title} (current)").into();
            }
        }
        // Only where the answer can be kept.
        if Settings::global(cx).is_some() {
            let title = format!("Choose the Editor of {} Files...", kind_of(&path));
            items.push((SET_DEFAULT.into(), title.into()));
        }
        self.file_finder = None;
        let placeholder = "Reopen the file with";
        let picker = cx.new(|cx| CommandPalette::pick(items, placeholder, window, cx));
        let subscription = cx.subscribe_in(&picker, window, Self::on_reopen_with_event);
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }

    fn on_reopen_with_event(
        &mut self,
        _picker: &Entity<CommandPalette>,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_command_palette(window, cx);
        if let PaletteEvent::Confirmed(id) = event {
            if id.as_ref() == SET_DEFAULT {
                if let Some((path, ..)) = self.active_file(cx) {
                    self.show_default_editor(&path, window, cx);
                }
                return;
            }
            let editor = (!id.is_empty()).then(|| id.clone());
            self.reopen_active_file(editor, window, cx);
        }
    }

    /// Shows the file of the active tab in the custom editor with this id, or in the text
    /// editor without one, in place of all its tabs. Between the text editor and text-backed
    /// editors the text goes along as it is. Any other editor would show what is on disk: a
    /// file with unsaved changes is then left as it is, and the user is told to save first.
    /// So is a file with unsaved changes its custom editor keeps to itself.
    pub fn reopen_active_file(
        &mut self,
        editor: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((path, ..)) = self.active_file(cx) {
            self.reopen_file(&path, editor, window, cx);
        }
    }

    /// [`Self::reopen_active_file`] for the file at `path`, if it is open. Its tabs are the
    /// active tab's place if that one is of the file, or else its first tab's.
    fn reopen_file(
        &mut self,
        path: &Path,
        editor: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.active_file(cx).filter(|(active, ..)| active == path);
        let Some((path, views, current)) = active.or_else(|| self.open_file_at(path, cx)) else {
            return;
        };
        if editor == current {
            return;
        }
        let document = self.view_document(views[0], cx);
        let is_modified = document.is_some_and(|document| document.read(cx).is_modified());
        let registry = cx.try_global::<CustomEditorRegistry>();
        let keeps_text = editor.as_ref().is_none_or(|id| {
            let chosen = registry.and_then(|registry| registry.get(id));
            chosen.is_none_or(|chosen| chosen.text_backed)
        });
        let keeps_changes = |view: &EntityId| {
            let data = self.editor_data.get(view);
            data.is_some_and(|data| data.read(cx).is_modified())
        };
        let is_compared = views.iter().any(|view| self.is_diff(*view, cx));
        let is_unsaved = (is_modified && !keeps_text) || views.iter().any(keeps_changes);
        if is_unsaved || (is_compared && !keeps_text) {
            let name = tab_title(&path);
            let text = match is_unsaved {
                true => format!("Save {name} before reopening it with another editor."),
                false => {
                    format!("Close what compares {name} before reopening it with this editor.")
                }
            };
            let notification = Notification::new(NotificationLevel::Warning, "Reopen With", text);
            crate::notify(notification, cx);
            return;
        }
        let with = editor.map_or(OpenWith::Text, OpenWith::Editor);
        self.replace_file_tabs(&path, views, with, None, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// For registering editors whose view is never built in a test.
    fn no_view(
        _: &Path,
        _: Option<&Entity<Document>>,
        _: &mut Window,
        _: &mut App,
    ) -> CustomEditorView {
        unreachable!("these tests do not open the editors")
    }

    fn has_extension(extension: &'static str) -> impl Fn(&Path) -> bool {
        move |path| path.extension().is_some_and(|found| found == extension)
    }

    #[test]
    fn the_first_default_editor_for_a_file_opens_it() {
        let mut registry = CustomEditorRegistry::default();
        let mut register = |id: &'static str, is_default, extension| {
            registry.register(id, id, is_default, has_extension(extension), no_view)
        };
        register("hex", false, "bin").unwrap();
        register("image", true, "png").unwrap();
        register("viewer", true, "bin").unwrap();
        register("other-viewer", true, "bin").unwrap();
        assert_eq!(
            register("hex", true, "txt").unwrap_err(),
            DuplicateId("hex".into())
        );

        let ids = |path: &str| -> Vec<String> {
            let editors = registry.for_path(Path::new(path));
            editors.map(|editor| editor.id.to_string()).collect()
        };
        let default_for = |path: &str| {
            let editor = registry.default_for(Path::new(path));
            editor.map(|editor| editor.id.to_string())
        };
        assert_eq!(ids("/a/data.bin"), ["hex", "viewer", "other-viewer"]);
        assert_eq!(default_for("/a/data.bin").as_deref(), Some("viewer"));
        assert_eq!(default_for("/a/photo.png").as_deref(), Some("image"));
        assert_eq!(default_for("/a/notes.txt"), None);
        assert!(ids("/a/notes.txt").is_empty());
    }

    #[test]
    fn an_editor_registered_again_is_a_new_registration() {
        let mut registry = CustomEditorRegistry::default();
        let register = |registry: &mut CustomEditorRegistry| {
            registry.register("hex", "Hex", true, |_| true, no_view)
        };
        register(&mut registry).unwrap();
        let first = registry.get("hex").unwrap().registration;
        assert!(registry.unregister("hex"));
        assert!(!registry.unregister("hex"));
        assert!(registry.default_for(Path::new("/a/b")).is_none());
        register(&mut registry).unwrap();
        assert_ne!(registry.get("hex").unwrap().registration, first);
    }
}
