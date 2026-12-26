//! Files in tabs: opening a file of the project in an editor, in its language's colours.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    AnyView, AnyWindowHandle, App, Context, Entity, EntityId, FocusHandle, Focusable, SharedString,
    Window, div, prelude::*,
};
use xm_editor::{Document, DocumentEvent, Editor};
use xm_project::{FileFormat, FileStamp, LineEnding, OpenError, TextFile};
use xm_syntax::{Language, SyntaxTree};
use xm_text::Buffer;

use crate::changed_lines::ChangeMarks;
use crate::disk_changes::Differs;
use crate::files::in_open_window;
use crate::grammars::embed_languages;
use crate::{CustomEditorRegistry, Pane, Workspace, custom_editors::OpenWith};

/// A file that has a tab, or several: one in each pane it was split into. They are editors
/// of the same document, so what is typed in one shows in the others.
pub(crate) struct OpenFile {
    pub(crate) path: PathBuf,
    /// The views in its tabs, to find the tabs again. Beside a custom editor there may be
    /// those where the file is compared, which are text editors.
    pub(crate) views: Vec<EntityId>,
    /// How the file was written when it was read, for writing it back the same way.
    /// `None` for a file that could not be shown.
    pub(crate) format: Option<FileFormat>,
    /// How the file looked on disk when it was read or last saved here, to notice that
    /// another program changed it. See `disk_changes.rs`.
    pub(crate) disk: Option<FileStamp>,
    /// Why what is on disk is not what was read or saved here, if it is not.
    pub(crate) differs: Option<Differs>,
    /// The saves of the user that wait until the file is read: dropped, they go on.
    pub(crate) waiting: Vec<async_channel::Sender<()>>,
    /// What the file is highlighted with, if xmide has its language's grammar and it is
    /// loaded. Kept up to date by [`Workspace::sync_colours`].
    pub(crate) language: Option<Arc<Language>>,
    /// The file's text as that language understands it, made the first time the file is
    /// highlighted and brought up to date after each edit.
    pub(crate) syntax: Option<SyntaxTree>,
    /// The custom editor its tabs show instead of a text editor, by id and registration.
    /// See `custom_editors.rs`.
    pub(crate) custom_editor: Option<(SharedString, u64)>,
    /// The user asked for the file as text (Reopen With): it stays text, whatever editor
    /// is or becomes the default for it.
    pub(crate) as_text: bool,
    /// Keeps the conflicts in its text shown: see `conflicts.rs`.
    pub(crate) conflicts: Option<gpui::Subscription>,
    /// What its lines are compared with, to mark those that changed: see `changed_lines.rs`.
    pub(crate) changes: ChangeMarks,
    /// The file's text, when a text-backed custom editor shows it. (The document of a text
    /// editor's tab is the editor's.)
    pub(crate) document: Option<Entity<Document>>,
}

impl OpenFile {
    /// One of which nothing is known but where it is, and with no tab yet.
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            views: Vec::new(),
            format: None,
            disk: None,
            differs: None,
            waiting: Vec::new(),
            language: None,
            syntax: None,
            custom_editor: None,
            as_text: false,
            conflicts: None,
            changes: ChangeMarks::default(),
            document: None,
        }
    }
}

/// The text of a file that is already open, for the tab that takes over from its tabs.
pub(crate) struct LoadedText {
    pub(crate) document: Entity<Document>,
    pub(crate) format: FileFormat,
    pub(crate) disk: Option<FileStamp>,
}

/// The text of a file that was read, for its first tab.
pub(crate) fn loaded_text(read: TextFile, disk: Option<FileStamp>, cx: &mut App) -> LoadedText {
    LoadedText {
        document: cx.new(|_| Document::new(Buffer::from(read.text.as_str()))),
        format: read.format,
        disk,
    }
}

/// What is to be done with the editor of a file once it is shown.
pub(crate) type InEditor =
    Box<dyn FnOnce(&mut Workspace, &Entity<Editor>, &mut Context<Workspace>)>;

/// What a tab shows for a file that cannot be opened as text, or is being opened: the
/// reason, or that it is.
pub struct FileMessage {
    message: SharedString,
    /// Whether the file is being read: the tab will show it, or why not.
    reading: bool,
    /// The first of the tabs that say this of the same file, or this one.
    first: EntityId,
    focus_handle: FocusHandle,
}

impl FileMessage {
    /// Whether it stands for a file that is being read, and will be shown in its place.
    pub(crate) fn is_reading(&self) -> bool {
        self.reading
    }

    pub fn message(&self) -> &SharedString {
        &self.message
    }
}

impl Render for FileMessage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .text_color(xm_theme::colors(cx).text_muted)
            .child(self.message.clone())
    }
}

impl Focusable for FileMessage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The name a file's tab carries: the file's name, without its folders.
pub(crate) fn tab_title(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Workspace {
    /// Shows a file in a tab named after it. If the file already has a tab, that tab is
    /// activated instead of opening a second one: the one in the active pane if it has one
    /// there, or else the user is taken to the pane that has it.
    ///
    /// A file that cannot be shown (too large, not UTF-8 text, unreadable) still gets a tab,
    /// with the reason in place of an editor. A file that a custom editor is the default
    /// for gets a tab with that editor's view, and is not read here.
    pub fn open_file(
        &mut self,
        path: impl AsRef<Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self.area.pane.clone();
        let tabs = pane.read(cx).tab_count();
        self.open_file_with(path.as_ref(), OpenWith::Default, None, window, cx);
        // Not when the user was only taken to a tab the file had.
        if pane.read(cx).tab_count() > tabs {
            self.close_unused_untitled_tabs(&pane, cx);
        }
        self.sync_decorators(cx);
    }

    /// Closes the untitled tabs of `pane` whose text was never edited: a file was opened
    /// there, which is what the user wanted. One that was typed in stays, also if it is
    /// empty again: there is something to undo.
    pub(crate) fn close_unused_untitled_tabs(&self, pane: &Entity<Pane>, cx: &mut Context<Self>) {
        let is_unused = |view: &AnyView| {
            let id = view.entity_id();
            let has_file = self.open_files.iter().any(|file| file.views.contains(&id));
            let editor = view.clone().downcast::<Editor>().ok();
            !has_file && editor.is_some_and(|it| it.read(cx).document().read(cx).version() == 0)
        };
        let shown = pane.read(cx);
        let views = (0..shown.tab_count()).filter_map(|index| shown.view(index));
        let unused: Vec<EntityId> = views
            .filter(|view| is_unused(view))
            .map(AnyView::entity_id)
            .collect();
        if unused.is_empty() {
            return;
        }
        // The file's tab is the active one and stays so: the keyboard does not move.
        pane.update(cx, |pane, cx| {
            for view in unused {
                if let Some(index) = pane.index_of(view) {
                    pane.close_tab(index);
                }
            }
            cx.notify();
        });
    }

    /// [`Workspace::open_file`], saying what the file opens in if it has no tab yet, and
    /// with its text if that is loaded already.
    pub(crate) fn open_file_with(
        &mut self,
        path: &Path,
        with: OpenWith,
        loaded: Option<LoadedText>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_recent_file(path);
        self.forget_closed_tabs(cx);
        // What was still being read to be shown is not to cover this one.
        self.opening_change = None;
        self.learn_opened_path(path, window, cx);
        // However the path is spelled: one file, one tab. The tab keeps the first spelling.
        if let Some(file) = self
            .open_files
            .iter()
            .find(|file| self.same_file(&file.path, path))
        {
            let own = self.own_tabs(&file.views, cx);
            // It is only compared with another version of it: it gets a tab of its own.
            let Some(&view) = own.first() else {
                let compared = file.views[0];
                return self.open_compared_file(compared, with, window, cx);
            };
            // Its tab may be in another pane: go there.
            if let Some(pane) = self.pane_of(view, cx) {
                self.activate_pane(&pane, cx);
            }
            self.update_pane(window, cx, |pane| pane.activate_view(view));
            return;
        }

        let title = tab_title(path);
        let (editor, ask) = self.editor_with(path, &with, cx);
        // One that reads the file itself does so where the folder of the window is
        // (decision-73): a file of another machine that is outside it opens as text.
        let reached = || self.machine.is_none() || self.reach_of(path).is_some();
        let editor = editor.filter(|editor| editor.text_backed || reached());
        // Several default editors and nothing in the settings: the first opens it, and the
        // user is asked once for its kind which one is to, when the file is open and nothing else is
        // being asked.
        if ask {
            self.ask_default_editor(path, window, cx);
        }
        let mut file = OpenFile {
            as_text: matches!(with, OpenWith::Text),
            ..OpenFile::new(path.to_path_buf())
        };
        // An editor that shows the file its own way: the file is not read here.
        if let Some(editor) = editor.as_ref().filter(|editor| !editor.text_backed) {
            let view = self.open_custom_tab(editor, path, None, title, window, cx);
            file.views.push(view);
            file.custom_editor = Some((editor.id.clone(), editor.registration));
            self.open_files.push(file);
            self.watch_loaded_directories();
            // How it looks now, to notice that another program changes it.
            let then = move |this: &mut Self, disk, _: &mut Window, _: &mut Context<Self>| {
                let of_view = |file: &&mut OpenFile| file.views.contains(&view);
                if let Some(file) = this.open_files.iter_mut().find(of_view) {
                    file.disk = disk;
                }
            };
            let stamp = self.files.stamp(path);
            self.after_files(stamp, window, cx, then).detach();
            return;
        }
        let read = match loaded {
            Some(loaded) => Ok(Ok(loaded)),
            None => {
                let (files, path) = (self.files.clone(), path.to_path_buf());
                // How it looks before reading: a change made while reading is then noticed,
                // not missed.
                let read = async move { (files.stamp(&path).await, files.read_text(&path).await) };
                self.ask_files(Box::pin(read), cx).map(|(disk, read)| {
                    file.disk = disk;
                    read.map(|read| loaded_text(read, disk, cx))
                })
            }
        };
        let loaded = match read {
            Ok(loaded) => loaded,
            // It takes a while: the tab says so until the file is read.
            Err(reading) => {
                let message = self.open_message_tab(title, "Opening…".into(), window, cx);
                message.update(cx, |message, _| message.reading = true);
                file.views.push(message.entity_id());
                self.add_text_file(file, cx);
                cx.spawn_in(window, async move |workspace, cx| {
                    let (disk, read) = reading.await;
                    in_open_window(&workspace, cx, |workspace, window, cx| {
                        workspace.show_read_file(&message, with, disk, read, window, cx)
                    });
                })
                .detach();
                return;
            }
        };
        match (loaded, editor) {
            // A text-backed editor: its view works on the document, which is ours to save.
            (Ok(loaded), Some(editor)) => {
                let document = &loaded.document;
                let view = self.open_custom_tab(&editor, path, Some(document), title, window, cx);
                Self::follow_document_state(document, cx);
                file.views.push(view);
                file.custom_editor = Some((editor.id, editor.registration));
                (file.format, file.disk) = (Some(loaded.format), loaded.disk);
                file.document = Some(loaded.document);
            }
            (Ok(loaded), None) => {
                let editor = self.open_document_tab(title, loaded.document, window, cx);
                file.views.push(editor.entity_id());
                (file.format, file.disk) = (Some(loaded.format), loaded.disk);
            }
            (Err(error), _) => {
                let message = self.open_message_tab(title, error.to_string(), window, cx);
                file.views.push(message.entity_id());
            }
        }
        self.add_text_file(file, cx);
    }

    /// The custom editor that `with` says for the file at `path`, if that is one, and whether
    /// the user is to be asked which.
    fn editor_with(
        &self,
        path: &Path,
        with: &OpenWith,
        cx: &App,
    ) -> (Option<crate::CustomEditor>, bool) {
        match with {
            OpenWith::Default => self.default_editor(path, cx),
            OpenWith::Text => (None, false),
            // Only if it is for this file: a wrong id opens the file as text.
            OpenWith::Editor(id) => {
                let registry = cx.try_global::<CustomEditorRegistry>();
                let editor = registry.and_then(|registry| registry.get(id));
                (editor.filter(|editor| (editor.opens)(path)).cloned(), false)
            }
        }
    }

    /// Opens a tab of its own, in what `with` says, for the file that the tab with the view
    /// `compared` compares and that has none: over the same text. An editor that reads the
    /// file itself would show another text than the one that is edited there: the file opens
    /// as text then.
    pub(crate) fn open_compared_file(
        &mut self,
        compared: EntityId,
        with: OpenWith,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let of_view = |file: &OpenFile| file.views.contains(&compared);
        let editor = self.editor_of(compared, cx);
        let Some((at, shown)) = self.open_files.iter().position(of_view).zip(editor) else {
            return;
        };
        let path = self.open_files[at].path.clone();
        let title = tab_title(&path);
        let document = shown.read(cx).document().clone();
        let (custom, ask) = self.editor_with(&path, &with, cx);
        if ask {
            self.ask_default_editor(&path, window, cx);
        }
        let Some(custom) = custom.filter(|editor| editor.text_backed) else {
            let copy = self.open_document_tab(title, document, window, cx);
            self.add_editor_of_file(&shown, &copy, cx);
            let position = shown.read(cx).view_position();
            copy.update(cx, |copy, cx| copy.set_view_position(position, cx));
            self.open_files[at].as_text |= matches!(with, OpenWith::Text);
            return;
        };
        let view = self.open_custom_tab(&custom, &path, Some(&document), title, window, cx);
        let file = &mut self.open_files[at];
        file.views.push(view);
        file.custom_editor = Some((custom.id, custom.registration));
        file.as_text = false;
        // It was had before, if the file had such a tab that is closed.
        if file.document.replace(document.clone()).is_none() {
            Self::follow_document_state(&document, cx);
        }
        self.show_document_state(&document, cx);
    }

    /// Marks the tabs of the custom editor of `document` when it is modified, or not any more.
    fn follow_document_state(document: &Entity<Document>, cx: &mut Context<Self>) {
        cx.subscribe(document, |this, document, event: &DocumentEvent, cx| {
            if matches!(event, DocumentEvent::ModifiedChanged) {
                this.show_document_state(&document, cx);
            }
        })
        .detach();
    }

    /// Does `then` with the editor of the active tab: now, if it has one; or, if the tab
    /// says that its file is being read, once the file is shown there. What was asked
    /// for the same tab before is forgotten, and all of it if the tab is closed or the
    /// file cannot be read. Whether it was done now. For what opens a file and then puts
    /// the cursor somewhere in it.
    pub(crate) fn in_active_editor(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &Entity<Editor>, &mut Context<Self>) + 'static,
    ) -> bool {
        let Some(view) = self.area.pane.read(cx).active_view().cloned() else {
            return false;
        };
        match self.active_editor(cx) {
            Some(editor) => {
                then(self, &editor, cx);
                true
            }
            None => {
                let message = view.downcast::<FileMessage>().ok();
                if let Some(message) = message.filter(|message| message.read(cx).reading) {
                    self.wanted_in_editor
                        .insert(message.entity_id(), Box::new(then));
                }
                false
            }
        }
    }

    /// Whether the active tab says that its file is being read.
    pub(crate) fn is_reading_active_file(&self, cx: &App) -> bool {
        let view = self.area.pane.read(cx).active_view().cloned();
        let message = view.and_then(|view| view.downcast::<FileMessage>().ok());
        message.is_some_and(|message| message.read(cx).reading)
    }

    /// Opens a tab that says something about a file in place of showing it.
    fn open_message_tab(
        &mut self,
        title: String,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<FileMessage> {
        let message = cx.new(|cx| FileMessage {
            message: message.into(),
            reading: false,
            first: cx.entity_id(),
            focus_handle: cx.focus_handle(),
        });
        self.area.pane.update(cx, |pane, cx| {
            pane.open_tab(title, message.clone(), cx);
            cx.notify();
        });
        self.focus_active_tab(window, cx);
        message
    }

    /// Opens in the active pane one more tab that says what `message` says, of the same
    /// file: once that is read both show it.
    pub(crate) fn copy_message_here(
        &mut self,
        title: String,
        message: &Entity<FileMessage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (text, reading, first) = {
            let message = message.read(cx);
            (message.message.to_string(), message.reading, message.first)
        };
        let copy = self.open_message_tab(title, text, window, cx);
        copy.update(cx, |copy, _| (copy.reading, copy.first) = (reading, first));
        let of_message = |file: &&mut OpenFile| file.views.contains(&message.entity_id());
        if let Some(file) = self.open_files.iter_mut().find(of_message) {
            file.views.push(copy.entity_id());
        }
    }

    /// The message that the tab with `view` shows in place of its file, if it does.
    fn message_of(&self, view: EntityId, cx: &App) -> Option<Entity<FileMessage>> {
        let pane = self.pane_of(view, cx)?;
        let pane = pane.read(cx);
        let shown = pane.view(pane.index_of(view)?)?;
        shown.clone().downcast::<FileMessage>().ok()
    }

    /// The file whose tab said that it was being opened was read, or could not be: the tab
    /// shows it, or why not, where it is and without taking the user to it. The keyboard
    /// stays where it is, unless it was in that tab. Nothing happens if the tab was closed
    /// meanwhile.
    fn show_read_file(
        &mut self,
        message: &Entity<FileMessage>,
        with: OpenWith,
        disk: Option<FileStamp>,
        read: Result<TextFile, OpenError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.forget_closed_tabs(cx);
        // The tabs that say so: the one that was asked for may be closed, and others not.
        let first = message.read(cx).first;
        let messages_of = |file: &OpenFile| {
            let views = file.views.iter();
            let messages = views.filter_map(|view| self.message_of(*view, cx));
            let messages = messages.filter(|it| it.read(cx).first == first);
            Some(messages.collect::<Vec<_>>()).filter(|messages| !messages.is_empty())
        };
        let mut files = self.open_files.iter().enumerate();
        let found = files.find_map(|(at, file)| Some((at, messages_of(file)?)));
        let Some((at, messages)) = found else {
            return;
        };
        self.open_files[at].disk = disk;
        let path = self.open_files[at].path.clone();
        // What was to be done in the editor of each; with no editor, nothing.
        let views = messages.iter().map(Entity::entity_id);
        let wanted = views.map(|view| (view, self.wanted_in_editor.remove(&view)));
        let mut wanted: Vec<_> = wanted.collect();
        let read = match read {
            Ok(read) => read,
            Err(error) => {
                for message in messages {
                    message.update(cx, |message, cx| {
                        message.message = error.to_string().into();
                        message.reading = false;
                        cx.notify();
                    });
                }
                return;
            }
        };
        let loaded = loaded_text(read, disk, cx);
        // The user's pane, that of each other window, and what each pane has in front.
        let used: Vec<_> = self.areas().map(|area| area.pane.clone()).collect();
        let front = |pane: &Entity<Pane>| pane.read(cx).active_id();
        let panes = self.all_panes().into_iter();
        let fronts: Vec<_> = panes
            .filter_map(|pane| Some((front(&pane)?, pane)))
            .collect();
        let left = messages.iter();
        let left = left.filter_map(|it| self.window_with_keyboard_in(it, window, cx));
        let left: Vec<_> = left.collect();
        // What is being chosen stays open, also if the file is of another window.
        let chosen = (
            self.command_palette.take(),
            self.file_finder.take(),
            self.palette_over.take(),
            self.palette_from.take(),
            self.question.take(),
        );
        self.keyboard_stays = true;
        let (view, wanted_first) = wanted.remove(0);
        self.replace_file_tabs(&path, vec![view], with, Some(loaded), window, cx);
        // The file may turn out to be open by another path.
        let mut files = self.open_files.iter();
        let file = files.find(|file| self.same_file(&file.path, &path));
        let shown = file.and_then(|file| file.views.first().copied());
        // What came in the place of each message.
        let mut replaced = HashMap::from([(view, shown)]);
        let mut wanted_in = vec![(shown, wanted_first)];
        for (view, wanted) in wanted {
            let copy = shown.and_then(|shown| self.replace_with_copy(view, shown, window, cx));
            replaced.insert(view, copy);
            wanted_in.push((copy, wanted));
        }
        for (view, wanted) in wanted_in {
            let editor = view.and_then(|view| self.editor_of(view, cx));
            if let (Some(wanted), Some(editor)) = (wanted, editor) {
                wanted(self, &editor, cx);
            }
        }
        for (front, pane) in fronts {
            let Some(front) = replaced.get(&front).copied().unwrap_or(Some(front)) else {
                continue;
            };
            pane.update(cx, |pane, cx| {
                pane.activate_view(front);
                cx.notify();
            });
        }
        for pane in used.iter().rev() {
            self.activate_pane(pane, cx);
        }
        self.keyboard_stays = false;
        (
            self.command_palette,
            self.file_finder,
            self.palette_over,
            self.palette_from,
            self.question,
        ) = chosen;
        // What would give the keyboard back to a message gives it to the tab in front.
        let focus = messages.iter().map(|it| it.read(cx).focus_handle.clone());
        let focus: Vec<_> = focus.collect();
        if let Some(popup) = &mut self.status_popup {
            popup.before.take_if(|before| focus.contains(before));
        }
        if let Some(question) = &mut self.ssh_question {
            question.before.take_if(|before| focus.contains(before));
        }
        for area in self.areas().filter(|area| left.contains(&area.window)) {
            self.give_keyboard(&area.pane, area.window, window, cx);
        }
    }

    /// Puts one more tab of what the tab with the view `shown` shows in the place of the one
    /// with `view`, in its pane. Returns the view of the new tab.
    fn replace_with_copy(
        &mut self,
        view: EntityId,
        shown: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let pane = self.pane_of(view, cx)?;
        let place = pane.read(cx).index_of(view)?;
        self.activate_pane(&pane, cx);
        // Before the other closes, so that the pane is not left empty in between.
        self.copy_tab_here(shown, window, cx);
        let copy = pane.read(cx).active_id()?;
        self.close_view(view, window, cx);
        pane.update(cx, |pane, cx| {
            if let Some(from) = pane.index_of(copy) {
                pane.move_tab(from, place);
            }
            pane.activate_view(copy);
            cx.notify();
        });
        Some(copy)
    }

    /// The window where the keyboard is in the tab that shows `message`, if it is there in
    /// one. `window` is the one at hand.
    fn window_with_keyboard_in(
        &self,
        message: &Entity<FileMessage>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyWindowHandle> {
        let view = message.entity_id();
        let pane = self.pane_of(view, cx)?;
        let area = self.areas().find(|area| area.panes.contains(&pane))?;
        let its = area.window;
        let focus = message.read(cx).focus_handle.clone();
        let is_shown = pane.read(cx).active_id() == Some(view);
        let is_in = |window: &Window, cx: &App| {
            focus.is_focused(window) || is_shown && pane.read(cx).has_focus_in_view(window, cx)
        };
        let is_in = match its == window.window_handle() {
            true => is_in(window, cx),
            false => its.update(cx, |_, window, cx| is_in(window, cx)).ok()?,
        };
        is_in.then_some(its)
    }

    /// Reads again the files whose tab says that they could not be read: for when the
    /// machine they are on is back. Each tab shows its file, or why not, where it is.
    pub(crate) fn read_unread_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut unread = Vec::new();
        for file in &self.open_files {
            // Its other tabs, if it has them, show it with this one.
            let mut views = file.views.iter();
            let message = views.find_map(|view| self.message_of(*view, cx));
            unread.extend(message.map(|message| (file.path.clone(), message)));
        }
        for (path, message) in unread {
            let files = self.files.clone();
            let read = async move { (files.stamp(&path).await, files.read_text(&path).await) };
            let shows = move |this: &mut Self,
                              (disk, read): (Option<FileStamp>, Result<TextFile, OpenError>),
                              window: &mut Window,
                              cx: &mut Context<Self>| {
                this.show_read_file(&message, OpenWith::Default, disk, read, window, cx)
            };
            self.after_files(Box::pin(read), window, cx, shows).detach();
        }
    }

    /// `file` has its tabs, which show it as text: it is an open file from now on, with
    /// all that comes with it. For a file that was opened, and for a new text that was
    /// given a file to be saved in.
    pub(crate) fn add_text_file(&mut self, file: OpenFile, cx: &mut Context<Self>) {
        let (path, view) = (file.path.clone(), file.views.first().copied());
        self.open_files.push(file);
        self.sync_colours(cx);
        if let Some(view) = view {
            self.check_run_file(view, cx);
        }
        self.track_breakpoints(&path, cx);
        let document = self.document_of(&path, cx);
        let conflicts = document.map(|document| Self::track_conflicts(&document, cx));
        if let Some(file) = self.open_files.iter_mut().find(|file| file.path == path) {
            file.conflicts = conflicts;
        }
        self.sync_changed_lines(cx);
        // What the tests ran of it, if that was measured, is marked from the start.
        self.sync_coverage_markers(cx);
        self.tell_languages(cx);
        // Its folder is watched from now on, wherever it is.
        self.watch_loaded_directories();
    }

    /// Colours the editors of the file that the tab showing `view` belongs to, according to
    /// the file's language. Called when its language is known and after every edit: the first
    /// time the whole text is parsed, after that only what the edit changed (nothing, when
    /// another editor of the file already reported that edit). Does nothing for a tab
    /// without a file or a file without a known language.
    ///
    /// What can be folded in them follows the text as well: see `lsp_folding.rs`.
    pub(crate) fn highlight_view(&mut self, view: EntityId, cx: &mut Context<Self>) {
        self.colour_view(view, cx);
        self.give_fold_blocks(view, cx);
    }

    fn colour_view(&mut self, view: EntityId, cx: &mut Context<Self>) {
        let Some(editor) = self.editor_of(view, cx) else {
            return;
        };
        let of_view = |file: &&mut OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter_mut().find(of_view) else {
            return;
        };
        let Some(language) = file.language.clone() else {
            return;
        };
        let text = editor.read(cx).buffer().text();
        match &mut file.syntax {
            Some(syntax) => syntax.update(&text),
            None => file.syntax = SyntaxTree::new(language, &text),
        }
        let Some(syntax) = &mut file.syntax else {
            return;
        };
        embed_languages(syntax, cx);
        let spans = syntax.spans().to_vec();
        for view in file.views.clone() {
            if let Some(editor) = self.editor_of(view, cx) {
                editor.update(cx, |editor, cx| editor.set_highlights(spans.clone(), cx));
            }
        }
    }

    /// The editors showing `document` in a tab, in whichever pane.
    pub(crate) fn editors_of_document(
        &self,
        document: &Entity<Document>,
        cx: &App,
    ) -> Vec<Entity<Editor>> {
        let mut editors = Vec::new();
        for pane in &self.all_panes() {
            let pane = pane.read(cx);
            let its = (0..pane.tab_count()).filter_map(|index| pane.editor(index));
            let its = its.filter(|editor| editor.read(cx).document() == document);
            editors.extend(its.cloned());
        }
        editors
    }

    /// Tabs are closed inside the pane without telling us, so files whose tab is gone are
    /// forgotten when it matters, by calling this.
    pub(crate) fn forget_closed_tabs(&mut self, cx: &App) {
        let panes = self.all_panes();
        let has_tab = |view: &EntityId| panes.iter().any(|pane| pane.read(cx).has_view(*view));
        self.open_files.retain_mut(|file| {
            file.views.retain(has_tab);
            !file.views.is_empty()
        });
        // Those that are only compared now are shown by no other editor. That one's document
        // stays: it is that of the comparison.
        let compared = |file: &OpenFile| {
            file.custom_editor.is_some() && self.own_tabs(&file.views, cx).is_empty()
        };
        let compared: Vec<_> = self.open_files.iter().map(compared).collect();
        for (file, compared) in self.open_files.iter_mut().zip(compared) {
            if compared {
                file.custom_editor = None;
            }
        }
        self.editor_data.retain(|view, _| has_tab(view));
        self.editor_moves.retain(|view, _| has_tab(view));
        self.wanted_in_editor.retain(|view, _| has_tab(view));
        self.view_states.retain(|view, _| has_tab(view));
    }

    /// After `from` was renamed to `to`: the open files at `from`, or inside it, take the
    /// new path, their tabs its name, and their highlighting its language.
    pub(crate) fn move_open_files(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        self.move_histories(from, to, cx);
        let mut moved = Vec::new();
        for file in &mut self.open_files {
            let Ok(inside) = file.path.strip_prefix(from) else {
                continue;
            };
            file.path = match inside.as_os_str().is_empty() {
                true => to.to_path_buf(),
                false => to.join(inside),
            };
            moved.push((file.path.clone(), file.views.clone()));
        }
        for recent in &mut self.recent_files {
            if let Ok(inside) = recent.strip_prefix(from) {
                *recent = match inside.as_os_str().is_empty() {
                    true => to.to_path_buf(),
                    false => to.join(inside),
                };
            }
        }
        for (path, views) in moved {
            for &view in &views {
                self.name_tab_after(view, &path, cx);
                // A custom editor may hold the path: it is told the new one.
                if let Some(editor_moved) = self.editor_moves.get(&view).cloned() {
                    editor_moved(&path, cx);
                }
            }
        }
        // Their folders are watched, wherever they now are.
        self.watch_loaded_directories();
        let inside = |file: &&Path| file.starts_with(from);
        let before: Vec<PathBuf> = self
            .breakpoints
            .files()
            .filter(inside)
            .map(Into::into)
            .collect();
        self.breakpoints.rename(from, to);
        // What is being debugged has none where they were, and has them where they are.
        for file in before {
            self.send_breakpoints(&file, cx);
            if let Ok(rest) = file.strip_prefix(from) {
                let empty = rest.as_os_str().is_empty();
                let file = if empty {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                };
                self.send_breakpoints(&file, cx);
            }
        }
        // Under another name a file may be of another language.
        self.refresh_breakpoints(cx);
        self.tell_languages(cx);
        self.sync_colours(cx);
        self.save_session(cx);
    }

    /// Whether the file at `path` has a tab.
    pub(crate) fn has_tab(&mut self, path: &Path, cx: &App) -> bool {
        self.forget_closed_tabs(cx);
        self.open_files
            .iter()
            .any(|file| self.same_file(&file.path, path))
    }

    /// The text editor of the tab showing `view`, in whichever pane, if it has one: see
    /// [`Pane::editor`].
    pub(crate) fn editor_of(&self, view: EntityId, cx: &App) -> Option<Entity<Editor>> {
        let pane = self.pane_of(view, cx)?;
        let pane = pane.read(cx);
        pane.editor(pane.index_of(view)?).cloned()
    }

    /// What the user knows the text in the tab of `view` by: the name of its file, or the
    /// title of the tab of one without a file.
    pub(crate) fn name_of_text(&self, view: EntityId, cx: &App) -> Option<String> {
        if let Some(file) = self.open_files.iter().find(|it| it.views.contains(&view)) {
            return Some(tab_title(&file.path));
        }
        let pane = self.pane_of(view, cx)?;
        let pane = pane.read(cx);
        Some(pane.title(pane.index_of(view)?)?.to_string())
    }

    /// The first of the views of a file that is a text editor.
    pub(crate) fn text_view(&self, file: &OpenFile, cx: &App) -> Option<EntityId> {
        let mut views = file.views.iter().copied();
        views.find(|view| self.editor_of(*view, cx).is_some())
    }

    /// The tabs of those showing the views `views` of a file that show only it, those of
    /// the active pane first: not where it is compared.
    pub(crate) fn own_tabs(&self, views: &[EntityId], cx: &App) -> Vec<EntityId> {
        let own = views.iter().filter(|view| !self.is_diff(**view, cx));
        let mut own: Vec<_> = own.copied().collect();
        own.sort_by_key(|view| !self.area.pane.read(cx).has_view(*view));
        own
    }

    /// The file of the tab showing `view` is at `path` now: the tab says so.
    pub(crate) fn name_tab_after(&mut self, view: EntityId, path: &Path, cx: &mut Context<Self>) {
        let title = match self.diff_of(view, cx) {
            Some(diff) => diff.update(cx, |diff, cx| diff.file_moved(path, cx)),
            None => tab_title(path),
        };
        self.set_tab_title(view, title, cx);
    }

    /// The line ending remembered for an open file. `None` if the file has no editor tab.
    pub fn line_ending_of(&self, path: impl AsRef<Path>) -> Option<LineEnding> {
        let path = path.as_ref();
        let file = self.open_files.iter().find(|file| file.path == path)?;
        file.format.map(|format| format.line_ending)
    }
}
