//! Coverage in the editor: in a file a run of the tests with coverage measured
//! (decision-86), each line that can be run has a mark in the gutter, of one colour if the
//! tests ran it and of another if they did not.
//!
//! The marks are the model's (see `test_explorer.rs`): they come as a run says what it
//! ran, and go when the coverage is forgotten. A file that is edited is no longer the file
//! that was measured, so what is known of it is forgotten with the first edit.

use std::path::PathBuf;

use gpui::{Context, EntityId, SharedString};
use xm_editor::{GutterMarker, MarkerIcon, MarkerLane, MarkerLook, MarkerOwner};
use xm_theme::Color;

use crate::{Tests, Workspace};

/// The gutter lane of the coverage: after that of the tests.
pub const COVERAGE_MARKERS: MarkerOwner = MarkerOwner {
    order: 4,
    lane: MarkerLane::Own,
    name: SharedString::new_static("coverage"),
};

/// A bar the height of the line.
const BAR: &str = "\u{258d}";

impl Workspace {
    /// Brings the coverage marks of the open files in step with the model.
    pub(crate) fn sync_coverage_markers(&mut self, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = self.open_files.iter().map(|it| it.path.clone()).collect();
        for file in files {
            let Some(document) = self.document_of(&file, cx) else {
                continue;
            };
            let tests = cx.try_global::<Tests>().map(Tests::explorer);
            let measured = tests.and_then(|tests| tests.coverage_of(&file));
            let last = document.read(cx).buffer().line_count() - 1;
            let mark = |(line, hits): (u32, u64)| {
                let (color, says) = match hits {
                    0 => (Color::TestFailed, "Not run by the tests".to_owned()),
                    1 => (Color::TestPassed, "Run once by the tests".to_owned()),
                    hits => (Color::TestPassed, format!("Run {hits} times by the tests")),
                };
                GutterMarker {
                    line: line as usize,
                    look: MarkerLook {
                        icon: MarkerIcon::Glyph(BAR.into()),
                        color,
                        tooltip: Some(says.into()),
                        line_background: None,
                    },
                }
            };
            let marks = measured.into_iter().flat_map(|it| it.lines()).map(mark);
            let marks: Vec<_> = marks.filter(|mark| mark.line <= last).collect();
            document.update(cx, |document, cx| {
                if document.gutter_markers(COVERAGE_MARKERS) != marks {
                    document.set_gutter_markers(COVERAGE_MARKERS, marks, cx);
                }
            });
        }
    }

    /// The file shown in `view` was edited: what was measured of it no longer fits its
    /// lines, and is forgotten.
    pub(crate) fn forget_coverage_of_edited(&mut self, view: EntityId, cx: &mut Context<Self>) {
        let mut files = self.open_files.iter();
        let Some(file) = files.find(|file| file.views.contains(&view)) else {
            return;
        };
        let path = file.path.clone();
        let tests = cx.try_global::<Tests>().map(Tests::explorer);
        // Asked first: taking the model to change it tells everyone who watches it.
        if tests.is_some_and(|tests| tests.coverage_of(&path).is_some()) {
            let tests = cx.default_global::<Tests>().explorer_mut();
            tests.forget_coverage_of(&path);
        }
    }
}
