//! The project's breakpoints, kept by the workspace: see [`xm_project::Breakpoints`].
//!
//! They are saved with the folder's session and come back with it. While a file is open its
//! breakpoints are markers in the gutter of its document (`xm_editor`'s `markers`), which
//! keeps them on their lines as the text is edited; after each edit the workspace takes the
//! lines back from there. A file that is renamed or moved takes its breakpoints along.
//!
//! The lines are those of the text as it is in the editor: a file closed without saving
//! keeps the breakpoints where its unsaved text had them.
//!
//! Which files can have breakpoints at all is for debuggers to say, by language
//! (decision-30): see [`BreakpointLanguages`] and [`breakpoints_allowed`]. Only those files
//! have the breakpoints' lane in the gutter: a faded dot under the pointer, and a click
//! that puts a breakpoint on the line or takes it away, as Toggle Breakpoint does for the
//! line of the cursor.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AnyView, App, Context, Entity, EntityId, Global, SharedString, Window};
use xm_editor::{
    Document, DocumentEvent, Editor, GutterMarker, MarkerIcon, MarkerLook, MarkerOwner,
};
use xm_project::{Breakpoint, BreakpointId, BreakpointShown, Breakpoints};
use xm_text::Selection;
use xm_theme::Color;

use crate::breakpoint_edit::{BreakpointOption, UNSUPPORTED};
use crate::{Notification, NotificationLevel, Workspace, language_id, notify};

/// The gutter lane of the breakpoints: the first one.
pub const BREAKPOINT_MARKERS: MarkerOwner = MarkerOwner {
    order: 0,
    name: SharedString::new_static("breakpoints"),
};

/// The languages in whose files breakpoints can be set, as the debuggers that can stop in
/// them say (a plugin, from its manifest). A global, read by every workspace.
#[derive(Default)]
pub struct BreakpointLanguages(Vec<(Arc<str>, Arc<str>)>);

impl Global for BreakpointLanguages {}

impl BreakpointLanguages {
    /// From now on `owner` has a debugger for the language `language`, by its id.
    pub fn register(&mut self, owner: &str, language: &str) {
        self.0.push((owner.into(), language.into()));
    }

    /// Removes what `owner` registered, as when a plugin is unloaded.
    pub fn unregister_owner(&mut self, owner: &str) {
        self.0.retain(|(of, _)| &**of != owner);
    }

    /// Whether some debugger can stop in the language `language`.
    pub fn allows(&self, language: &str) -> bool {
        self.0.iter().any(|(_, allowed)| &**allowed == language)
    }
}

/// Whether breakpoints can be set in the file at `path`: it is written in a language (see
/// [`language_id`]) that a debugger known now can stop in. Nothing needs to be running.
pub fn breakpoints_allowed(path: &Path, cx: &App) -> bool {
    let languages = cx.try_global::<BreakpointLanguages>();
    let language = language_id(path, cx);
    languages
        .zip(language)
        .is_some_and(|(languages, language)| languages.allows(&language))
}

/// What a breakpoint was given to say besides its line: its condition, hit count and log
/// message, each with its name, and that it does nothing if it is one of `unsupported`.
/// Empty for a plain one.
pub(crate) fn breakpoint_says(breakpoint: &Breakpoint, unsupported: &[BreakpointOption]) -> String {
    let says = BreakpointOption::ALL.into_iter().filter_map(|option| {
        let (name, text) = (option.label(), option.text_of(breakpoint)?);
        Some(match unsupported.contains(&option) {
            true => format!("{name}: {text} ({UNSUPPORTED})"),
            false => format!("{name}: {text}"),
        })
    });
    says.collect::<Vec<_>>().join(" · ")
}

impl Workspace {
    /// Every breakpoint of the project.
    pub fn breakpoints(&self) -> &Breakpoints {
        &self.breakpoints
    }

    /// For what debug sessions learn about the breakpoints, to be followed by
    /// [`Self::refresh_breakpoints`]; set and remove them with [`Self::set_breakpoint`] and
    /// [`Self::remove_breakpoint`], which also show and save.
    pub fn breakpoints_mut(&mut self) -> &mut Breakpoints {
        &mut self.breakpoints
    }

    /// Draws the breakpoints of every open file again: after a debug session changed what
    /// is known about them, or the files that can have them changed (a plugin came or
    /// went, a file has another name).
    pub fn refresh_breakpoints(&mut self, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = self.open_files.iter().map(|f| f.path.clone()).collect();
        for file in files {
            self.show_breakpoints(&file, cx);
        }
        cx.notify();
    }

    /// Puts a breakpoint on `line` of `file`, or takes away the one that is shown there.
    pub fn toggle_breakpoint(&mut self, file: &Path, line: usize, cx: &mut Context<Self>) {
        let file = self.breakpoint_file(file);
        match self.breakpoints.shown_on_line(&file, line) {
            Some(id) => self.remove_breakpoint(id, cx),
            None => drop(self.set_breakpoint(&file, Breakpoint::at(line), cx)),
        }
    }

    /// A click in the breakpoints' lane of the editor in the tab showing `view`.
    pub(crate) fn toggle_breakpoint_in(
        &mut self,
        view: EntityId,
        line: usize,
        cx: &mut Context<Self>,
    ) {
        let mut files = self.open_files.iter();
        let file = files.find(|file| file.views.contains(&view));
        if let Some(file) = file.map(|file| file.path.clone()) {
            self.toggle_breakpoint(&file, line, cx);
        }
    }

    /// Toggle Breakpoint: on the line of the cursor, in the editor of the active tab. Where
    /// there can be none, the user is told why.
    pub fn toggle_breakpoint_at_cursor(&mut self, cx: &mut Context<Self>) {
        if let Some((_, file, line)) = self.breakpoint_place(cx) {
            self.toggle_breakpoint(&file, line, cx);
        }
    }

    /// Where a breakpoint command applies: the editor of the active tab, its file and the
    /// line of the cursor. `None` in a tab that is not a text editor, and in a file that
    /// cannot have breakpoints, of which the user is told why.
    pub(crate) fn breakpoint_place(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<Editor>, PathBuf, usize)> {
        let view = self
            .area
            .pane
            .read(cx)
            .active_view()
            .map(AnyView::entity_id);
        let editor = view.and_then(|view| self.editor_of(view, cx))?;
        let view = editor.entity_id();
        let mut files = self.open_files.iter();
        let file = files.find(|file| file.views.contains(&view));
        let file = file.map(|file| file.path.clone());
        let refusal = match &file {
            None => Some("Save the file first: breakpoints are set in files.".to_string()),
            Some(file) if breakpoints_allowed(file, cx) => None,
            Some(file) => Some(match language_id(file, cx) {
                Some(language) => format!("No installed debugger can stop in {language} files."),
                None => "No installed debugger can stop in this kind of file.".to_string(),
            }),
        };
        if let Some(refusal) = refusal {
            let level = NotificationLevel::Info;
            notify(Notification::new(level, "Breakpoints", refusal), cx);
            return None;
        }
        let shown = editor.read(cx);
        let cursor = shown.buffer().offset_to_point(shown.selection().head());
        Some((editor, file?, cursor.ok()?.line))
    }

    /// `file` as the breakpoints know it: spelled like its tab, if it has one.
    fn breakpoint_file(&self, file: &Path) -> PathBuf {
        let mut open = self.open_files.iter();
        let open = open.find(|open| crate::file_tab::same_file(&open.path, file));
        open.map_or(file, |open| &open.path).to_path_buf()
    }

    /// Puts a breakpoint in `file`, in place of the one on the same line if there is one.
    pub fn set_breakpoint(
        &mut self,
        file: &Path,
        breakpoint: Breakpoint,
        cx: &mut Context<Self>,
    ) -> BreakpointId {
        let file = self.breakpoint_file(file);
        let id = self.breakpoints.set(&file, breakpoint);
        self.send_breakpoints(&file, cx);
        self.show_breakpoints(&file, cx);
        self.save_session(cx);
        cx.notify();
        id
    }

    pub fn remove_breakpoint(&mut self, id: BreakpointId, cx: &mut Context<Self>) {
        if let Some((file, _)) = self.breakpoints.remove(id) {
            self.send_breakpoints(&file, cx);
            self.show_breakpoints(&file, cx);
            self.save_session(cx);
            cx.notify();
        }
    }

    /// Enables the breakpoint `id`, or with `false` keeps it without it stopping anything.
    pub fn enable_breakpoint(&mut self, id: BreakpointId, enabled: bool, cx: &mut Context<Self>) {
        let Some((file, breakpoint)) = self.breakpoints.get(id) else {
            return;
        };
        let (file, mut breakpoint) = (file.to_path_buf(), breakpoint.clone());
        if breakpoint.enabled != enabled {
            breakpoint.enabled = enabled;
            self.set_breakpoint(&file, breakpoint, cx);
        }
    }

    /// The ids of every breakpoint: by file, then in the order they were set.
    fn breakpoint_ids(&self) -> Vec<BreakpointId> {
        let files = self.breakpoints.files();
        let ids = files.flat_map(|file| self.breakpoints.in_file(file).iter().map(|(id, _)| *id));
        ids.collect()
    }

    /// Enables every breakpoint, or none.
    pub fn enable_all_breakpoints(&mut self, enabled: bool, cx: &mut Context<Self>) {
        for id in self.breakpoint_ids() {
            self.enable_breakpoint(id, enabled, cx);
        }
    }

    pub fn remove_all_breakpoints(&mut self, cx: &mut Context<Self>) {
        for id in self.breakpoint_ids() {
            self.remove_breakpoint(id, cx);
        }
    }

    /// Shows the file of the breakpoint `id`, in its tab if it has one, with the cursor on
    /// its line.
    pub fn open_breakpoint(
        &mut self,
        id: BreakpointId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((file, breakpoint)) = self.breakpoints.get(id) else {
            return;
        };
        let line = self.breakpoints.shown_line(id).unwrap_or(breakpoint.line);
        let file = file.to_path_buf();
        self.open_file(&file, window, cx);
        let editor = self.area.pane.read(cx).active_view().cloned();
        // A file that cannot be shown as text has no line to go to.
        let Some(editor) = editor.and_then(|view| view.downcast::<Editor>().ok()) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let buffer = editor.buffer();
            let line = line.min(buffer.line_count() - 1);
            if let Ok(offset) = buffer.point_to_offset(xm_text::Point::new(line, 0)) {
                editor.set_selections(Selection::cursor(offset).into(), cx);
            }
        });
    }

    /// Draws the breakpoints of `file` in the gutter of its editors, if it is open as text:
    /// solid, hollow while what is being debugged has not confirmed them, grey when not
    /// enabled; a dot, a dot in a ring for one with a condition or a hit count, a diamond
    /// for a logpoint, with what they say when the pointer is on them; a barred circle
    /// for one with something that what is being debugged cannot honour. A file that cannot
    /// have breakpoints shows none, and has no lane for them. One that what is being
    /// debugged took on another line is drawn there: where the program will stop.
    pub(crate) fn show_breakpoints(&mut self, file: &Path, cx: &mut Context<Self>) {
        let Some(document) = self.document_of(file, cx) else {
            return;
        };
        let unsupported = self.unsupported_breakpoint_options(file, cx);
        let look = |shown: BreakpointShown, breakpoint: &Breakpoint| {
            let hollow = shown == BreakpointShown::Unverified;
            let conditional = breakpoint.condition.is_some() || breakpoint.hit_count.is_some();
            let mut options = unsupported.iter();
            let ignored = options.any(|option| option.text_of(breakpoint).is_some());
            let icon = match (breakpoint.log_message.is_some(), conditional, hollow) {
                // Something of it will not be as the user asked.
                _ if ignored && shown != BreakpointShown::Disabled => MarkerIcon::Glyph("⊘".into()),
                (true, _, false) => MarkerIcon::Glyph("◆".into()),
                (true, _, true) => MarkerIcon::Glyph("◇".into()),
                (false, true, false) => MarkerIcon::Glyph("◉".into()),
                (false, true, true) => MarkerIcon::Glyph("◎".into()),
                (false, false, false) => MarkerIcon::Dot,
                (false, false, true) => MarkerIcon::Ring,
            };
            let color = match shown {
                BreakpointShown::Disabled => Color::BreakpointDisabled,
                _ => Color::Breakpoint,
            };
            let says = breakpoint_says(breakpoint, &unsupported);
            let tooltip = (!says.is_empty()).then(|| SharedString::from(says));
            MarkerLook {
                icon,
                color,
                tooltip,
            }
        };
        let marker = |(id, breakpoint): &(BreakpointId, Breakpoint)| {
            let shown = self.breakpoints.shown(*id);
            GutterMarker {
                line: self.breakpoints.shown_line(*id).unwrap_or(breakpoint.line),
                look: look(shown.unwrap_or(BreakpointShown::Verified), breakpoint),
            }
        };
        let allowed = breakpoints_allowed(file, cx);
        // In the order the breakpoints are kept, to know which is which afterwards.
        let kept = self.breakpoints.in_file(file).iter().filter(|_| allowed);
        let markers: Vec<_> = kept.map(marker).collect();
        let ghost = MarkerLook {
            tooltip: Some("Click to add a breakpoint".into()),
            ..look(BreakpointShown::Verified, &Breakpoint::at(0))
        };
        document.update(cx, |document, cx| {
            document.set_gutter_ghost(BREAKPOINT_MARKERS, allowed.then_some(ghost), cx);
            if document.gutter_markers(BREAKPOINT_MARKERS) != markers {
                document.set_gutter_markers(BREAKPOINT_MARKERS, markers, cx);
            }
        });
    }

    /// `file` was just opened: its breakpoints are shown, and follow its text from now on.
    pub(crate) fn track_breakpoints(&mut self, file: &Path, cx: &mut Context<Self>) {
        let Some(document) = self.document_of(file, cx) else {
            return;
        };
        self.show_breakpoints(file, cx);
        cx.subscribe(&document, |this, document, event: &DocumentEvent, cx| {
            if matches!(event, DocumentEvent::Changed(_)) {
                this.follow_breakpoints(&document, cx);
            }
        })
        .detach();
    }

    /// The text of `document` changed: the breakpoints of its file are where the gutter's
    /// markers went.
    fn follow_breakpoints(&mut self, document: &Entity<Document>, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = self.breakpoints.files().map(Path::to_path_buf).collect();
        let of_document = |file: &PathBuf| self.document_of(file, cx).as_ref() == Some(document);
        let Some(file) = files.into_iter().find(of_document) else {
            return;
        };
        let markers = document.read(cx).gutter_markers(BREAKPOINT_MARKERS);
        let lines: Vec<usize> = markers.iter().map(|marker| marker.line).collect();
        if self.breakpoints.moved_to(&file, &lines) {
            self.send_breakpoints(&file, cx);
            // Two that ended on one line are one now: one marker.
            self.show_breakpoints(&file, cx);
            self.save_session(cx);
            cx.notify();
        }
    }
}
