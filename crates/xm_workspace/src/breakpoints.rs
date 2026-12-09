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
//! (decision-30): see [`BreakpointLanguages`] and [`breakpoints_allowed`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, Entity, Global};
use xm_editor::{Document, DocumentEvent, GutterMarker, MarkerIcon, MarkerLook, MarkerOwner};
use xm_project::{Breakpoint, BreakpointId, Breakpoints};

use crate::{Workspace, language_id};

/// The gutter lane of the breakpoints: the first one.
pub const BREAKPOINT_MARKERS: MarkerOwner = MarkerOwner {
    order: 0,
    name: "breakpoints",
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

impl Workspace {
    /// Every breakpoint of the project.
    pub fn breakpoints(&self) -> &Breakpoints {
        &self.breakpoints
    }

    /// For what debug sessions learn about the breakpoints; set and remove them with
    /// [`Self::set_breakpoint`] and [`Self::remove_breakpoint`], which also show and save.
    pub fn breakpoints_mut(&mut self) -> &mut Breakpoints {
        &mut self.breakpoints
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
        self.show_breakpoints(&file, cx);
        self.save_session(cx);
        id
    }

    pub fn remove_breakpoint(&mut self, id: BreakpointId, cx: &mut Context<Self>) {
        if let Some((file, _)) = self.breakpoints.remove(id) {
            self.show_breakpoints(&file, cx);
            self.save_session(cx);
        }
    }

    /// Draws the breakpoints of `file` in the gutter of its editors, if it is open as text.
    pub(crate) fn show_breakpoints(&mut self, file: &Path, cx: &mut Context<Self>) {
        let Some(document) = self.document_of(file, cx) else {
            return;
        };
        let color = xm_theme::colors(cx).notification_error;
        let marker = |(_, breakpoint): &(BreakpointId, Breakpoint)| GutterMarker {
            line: breakpoint.line,
            look: MarkerLook {
                icon: match breakpoint.enabled {
                    true => MarkerIcon::Dot,
                    false => MarkerIcon::Ring,
                },
                color,
                tooltip: None,
            },
        };
        // In the order the breakpoints are kept, to know which is which afterwards.
        let markers: Vec<_> = self.breakpoints.in_file(file).iter().map(marker).collect();
        document.update(cx, |document, cx| {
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
            // Two that ended on one line are one now: one marker.
            self.show_breakpoints(&file, cx);
            self.save_session(cx);
        }
    }
}
