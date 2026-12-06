//! Custom editors: views that open some files in a tab in place of the text editor, such as
//! a notebook for `*.ipynb`.
//!
//! They come from [`CustomEditorRegistry`], a GPUI global filled by whoever has one (plugins,
//! later). The workspace asks it when a file is opened: the first editor registered as the
//! default for that file builds the tab's view, and the tab is otherwise a file's tab like
//! any other. When an editor leaves the registry, the files it was showing are opened again
//! as text. The Reopen With action lets the user move the active file between the text
//! editor and the custom editors that are for it.
//!
//! The workspace only knows the file's path. It does not read the file for a custom editor,
//! and such a tab has no unsaved changes as far as the workspace can tell.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext, Context, Entity, EntityId, FocusHandle, Focusable, Global, Render,
    SharedString, Window,
};

use crate::{
    CommandPalette, DuplicateId, Notification, NotificationLevel, PaletteEvent, Workspace,
    file_tab::{OpenFile, tab_title},
};

/// What Reopen With calls the editor every file can open in.
const TEXT_EDITOR: &str = "Text Editor";

/// What a file that has no tab yet opens in.
pub(crate) enum OpenWith {
    /// The editor that is the default for it, or else the text editor.
    Default,
    Text,
    /// The custom editor with this id.
    Editor(SharedString),
}

/// What a custom editor shows in a tab for one file.
pub struct CustomEditorView {
    pub view: AnyView,
    /// Focusing it gives the keyboard to the view.
    pub focus_handle: FocusHandle,
}

impl CustomEditorView {
    pub fn new<V: Render + Focusable>(view: Entity<V>, cx: &App) -> Self {
        Self {
            focus_handle: view.focus_handle(cx),
            view: view.into(),
        }
    }
}

/// Makes the view of a custom editor for the file at the given path. Called once per tab: a
/// file split into two panes has two views.
pub type BuildEditorView = Rc<dyn Fn(&Path, &mut Window, &mut App) -> CustomEditorView>;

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
        build_view: impl Fn(&Path, &mut Window, &mut App) -> CustomEditorView + 'static,
    ) -> Result<(), DuplicateId> {
        let id = id.into();
        if self.get(&id).is_some() {
            return Err(DuplicateId(id));
        }
        self.registered += 1;
        self.editors.push(CustomEditor {
            id,
            title: title.into(),
            is_default,
            opens: Rc::new(opens),
            build_view: Rc::new(build_view),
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
    /// Opens a tab in the active pane with a new view of `editor` for the file at `path`,
    /// and gives it the keyboard focus. Returns the view's id.
    pub(crate) fn open_custom_tab(
        &mut self,
        editor: &CustomEditor,
        path: &Path,
        title: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let built = (editor.build_view)(path, window, cx);
        let view = built.view.entity_id();
        self.pane.update(cx, |pane, cx| {
            pane.open_view_tab(title, built.view, built.focus_handle);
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
    pub(crate) fn reopen_files_of_removed_editors(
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
        let gone: Vec<(PathBuf, Vec<EntityId>)> = self
            .open_files
            .iter()
            .filter(is_gone)
            .map(|file| (file.path.clone(), file.views.clone()))
            .collect();
        if gone.is_empty() {
            return;
        }
        let active = self.pane.clone();
        for (path, views) in gone {
            self.replace_file_tabs(&path, views, OpenWith::Default, window, cx);
        }
        if self.panes.contains(&active) {
            self.activate_pane(&active, cx);
        }
        self.focus_active_tab(window, cx);
        cx.notify();
    }

    /// Opens the file at `path` again, in what `with` says, in the pane of the first of
    /// `views`, the views of its tabs, and closes those tabs. The user ends up in the new
    /// tab.
    fn replace_file_tabs(
        &mut self,
        path: &Path,
        views: Vec<EntityId>,
        with: OpenWith,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_files.retain(|file| file.path != path);
        if let Some(pane) = self.pane_of(views[0], cx) {
            self.activate_pane(&pane, cx);
        }
        // Opened before the old tabs close, so that no pane is left empty in between.
        self.open_file_with(path, with, window, cx);
        let (pane, new) = (self.pane.clone(), self.pane.read(cx).active_view().cloned());
        for view in views {
            self.close_view(view, window, cx);
        }
        // Closing a tab goes to its pane: back to the new one.
        self.activate_pane(&pane, cx);
        if let Some(new) = new {
            self.update_pane(window, cx, |pane| pane.activate_view(new.entity_id()));
        }
    }

    /// The file of the active tab with the views of all its tabs, that one first, and the
    /// custom editor showing it. `None` if the active tab does not show a file.
    fn active_file(&mut self, cx: &App) -> Option<(PathBuf, Vec<EntityId>, Option<SharedString>)> {
        self.forget_closed_tabs(cx);
        let active = self.pane.read(cx).active_view()?.entity_id();
        let file = self
            .open_files
            .iter()
            .find(|file| file.views.contains(&active))?;
        let mut views = vec![active];
        views.extend(file.views.iter().filter(|view| **view != active));
        let editor = file.custom_editor.as_ref().map(|(id, _)| id.clone());
        Some((file.path.clone(), views, editor))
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
            let editor = (!id.is_empty()).then(|| id.clone());
            self.reopen_active_file(editor, window, cx);
        }
    }

    /// Shows the file of the active tab in the custom editor with this id, or in the text
    /// editor without one, in place of all its tabs. A file with unsaved changes is left as
    /// it is, and the user is told to save it first: the other editor would show what is on
    /// disk.
    pub fn reopen_active_file(
        &mut self,
        editor: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, views, current)) = self.active_file(cx) else {
            return;
        };
        if editor == current {
            return;
        }
        let is_modified = |view: &EntityId| {
            let editor = self.editor_of(*view, cx);
            editor.is_some_and(|editor| editor.read(cx).is_modified(cx))
        };
        if views.iter().any(is_modified) {
            let name = tab_title(&path);
            let text = format!("Save {name} before reopening it with another editor.");
            let notification = Notification::new(NotificationLevel::Warning, "Reopen With", text);
            crate::notify(notification, cx);
            return;
        }
        let with = editor.map_or(OpenWith::Text, OpenWith::Editor);
        self.replace_file_tabs(&path, views, with, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// For registering editors whose view is never built in a test.
    fn no_view(_: &Path, _: &mut Window, _: &mut App) -> CustomEditorView {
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
