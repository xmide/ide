//! The mark of quick fixes: the line of the cursor shows, in the gutter, that a language
//! server can mend what is wrong on it, and a click there lists how.
//!
//! When the cursor of the active editor rests on a line where a server found something,
//! the servers of the file are asked for the quick fixes of that line. If there are any
//! the line gets a mark, in a lane of its own. The mark is of that line of that text: it
//! goes when the cursor leaves the line, when the text changes, and when what is wrong on
//! the line does, and the servers are asked again. The lane stays, empty, in every file a
//! server could mend, so that the text does not move sideways with the cursor.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use gpui::{Context, Entity, EntityId, SharedString, Task, WeakEntity, Window};
use xm_editor::{Document, Editor, GutterMarker, MarkerIcon, MarkerLook, MarkerOwner};
use xm_lsp::provides_code_actions;
use xm_text::Point;
use xm_theme::Color;

use crate::Workspace;
use crate::asked_diagnostics::TYPING_PAUSE;
use crate::lsp_code_actions::{NONE, Offered, all_offered};

/// The gutter lane of the quick fixes: the last, next to the line numbers.
pub const QUICK_FIX_MARKERS: MarkerOwner = MarkerOwner {
    order: 4,
    name: SharedString::new_static("quick-fixes"),
};

/// The kind of the actions that mend something.
const QUICK_FIX: &str = "quickfix";

/// What the mark is about: the editor, the line of its cursor, the version of its
/// document, and what is wrong on the line.
type Looked = (EntityId, usize, u64, u64);

/// What is known of the quick fixes of the line of the cursor.
#[derive(Default)]
pub(crate) struct QuickFixes {
    looked: Option<Looked>,
    /// The question: it waits for the cursor to rest, then for the answers.
    looking: Option<Task<()>>,
    /// The document that has the mark, and the fixes of its line.
    found: Option<(WeakEntity<Document>, Vec<Offered>)>,
}

fn mark(line: usize) -> GutterMarker {
    GutterMarker {
        line,
        look: MarkerLook {
            icon: MarkerIcon::Glyph("\u{2726}".into()),
            color: Color::Warning,
            tooltip: Some("Show quick fixes".into()),
        },
    }
}

impl Workspace {
    /// What the servers find wrong in `range` of the text of the file of `view`, as a
    /// number that is another when it changes, and whether a server that has the file open
    /// gives code actions. `None` if nothing is wrong there.
    fn wrong_in(&self, view: EntityId, range: &Range<usize>) -> (Option<u64>, bool) {
        let of_view = |file: &&crate::file_tab::OpenFile| file.views.contains(&view);
        let Some(file) = self.open_files.iter().find(of_view) else {
            return (None, false);
        };
        let (mut said, mut any, mut mends) = (DefaultHasher::new(), false, false);
        for running in &self.language_servers {
            let open = running.documents.iter().find(|open| open.path == file.path);
            let (Some(server), Some(open)) = (&running.server, open) else {
                continue;
            };
            mends |= server.capabilities().is_some_and(provides_code_actions);
            let there = open
                .problems()
                .filter(|it| it.range.start <= range.end && range.start <= it.range.end);
            for diagnostic in there {
                any = true;
                (running.serial, &diagnostic.range).hash(&mut said);
                diagnostic.problem.message.hash(&mut said);
            }
        }
        (any.then(|| said.finish()), mends)
    }

    /// Brings the mark in step with the active editor, if `editor` is that one: called
    /// whenever its cursor may have moved, or its text or what is wrong in it changed.
    /// Nothing is done while all of that is as it was.
    pub(crate) fn look_for_quick_fixes(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        if self.active_editor(cx).as_ref() != Some(editor) {
            return;
        }
        let document = editor.read(cx).document().clone();
        let (line, range) = {
            let editor = editor.read(cx);
            let buffer = editor.buffer();
            let head = editor.selection().head();
            let line = buffer.offset_to_point(head).map_or(0, |point| point.line);
            let start = buffer.point_to_offset(Point::new(line, 0)).unwrap_or(head);
            (
                line,
                start..start + buffer.line_len(line).unwrap_or_default(),
            )
        };
        let (wrong, mends) = self.wrong_in(editor.entity_id(), &range);
        // The lane is there before any mark is.
        if mends && document.read(cx).gutter_ghost(QUICK_FIX_MARKERS).is_none() {
            let nothing = MarkerLook {
                icon: MarkerIcon::Glyph("".into()),
                color: Color::Warning,
                tooltip: None,
            };
            document.update(cx, |document, cx| {
                document.set_gutter_ghost(QUICK_FIX_MARKERS, Some(nothing), cx);
            });
        }
        let version = document.read(cx).version();
        let looked = (editor.entity_id(), line, version, wrong.unwrap_or_default());
        if self.quick_fixes.looked == Some(looked) {
            return;
        }
        self.quick_fixes.looked = Some(looked);
        self.quick_fixes.looking = None;
        if let Some((marked, _)) = self.quick_fixes.found.take() {
            let _ = marked.update(cx, |marked, cx| {
                marked.set_gutter_markers(QUICK_FIX_MARKERS, Vec::new(), cx);
            });
        }
        if wrong.is_none() || !mends {
            return;
        }
        let editor = editor.clone();
        self.quick_fixes.looking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let ask = |this: &mut Self, cx: &mut Context<Self>| {
                this.ask_code_actions(&editor, range, Some(QUICK_FIX), false, cx)
            };
            let Ok(answers) = this.update(cx, ask) else {
                return;
            };
            let offered = all_offered(answers).await;
            let _ = this.update(cx, |this, cx| {
                // Dropped with the question if anything changed since.
                if offered.is_empty() || this.quick_fixes.looked != Some(looked) {
                    return;
                }
                document.update(cx, |document, cx| {
                    document.set_gutter_markers(QUICK_FIX_MARKERS, vec![mark(line)], cx);
                });
                this.quick_fixes.found = Some((document.downgrade(), offered));
            });
        }));
    }

    /// What is wrong in the files may have changed: the mark follows.
    pub(crate) fn look_again_for_quick_fixes(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor(cx) {
            self.look_for_quick_fixes(&editor, cx);
        }
    }

    /// The lane of the quick fixes was clicked on `line` of `editor`: on the mark, its
    /// fixes are listed for the user to choose one.
    pub(crate) fn quick_fix_lane_clicked(
        &mut self,
        editor: &Entity<Editor>,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document = editor.read(cx).document();
        let Some((marked, offered)) = &self.quick_fixes.found else {
            return;
        };
        let markers = document.read(cx).gutter_markers(QUICK_FIX_MARKERS);
        let is_marked = markers.iter().any(|marker| marker.line == line);
        if is_marked && marked.entity_id() == document.entity_id() {
            self.show_code_actions(offered.clone(), NONE, window, cx);
        }
    }

    /// The line that has the mark in the document of `editor`, for tests.
    #[cfg(test)]
    pub(crate) fn quick_fix_mark(&self, editor: &Entity<Editor>, cx: &gpui::App) -> Option<usize> {
        let document = editor.read(cx).document().read(cx);
        let markers = document.gutter_markers(QUICK_FIX_MARKERS);
        markers.first().map(|marker| marker.line)
    }
}
