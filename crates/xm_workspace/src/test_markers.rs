//! Tests in the editor: a marker in the gutter on the line of each test of an open file,
//! showing how it last went, which a click runs.
//!
//! The tests are those the model has for this workspace's roots (see `test_explorer.rs`)
//! that say which file and line they are written on. The model learns lines only when
//! the tests are found again, so between two findings the markers follow the edits, as
//! every gutter marker does: the workspace remembers which marker is which test.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{Context, EntityId, SharedString};
use xm_editor::{GutterMarker, GutterPlace, MarkerIcon, MarkerLane, MarkerLook, MarkerOwner};
use xm_tests::TestState;
use xm_theme::Color;

use crate::{Tests, Workspace, run_tests};

/// The gutter lane of the tests: after those of debugging.
pub const TEST_MARKERS: MarkerOwner = MarkerOwner {
    order: 3,
    lane: MarkerLane::Own,
    name: SharedString::new_static("tests"),
};

/// A test that has a marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MarkedTest {
    owner: String,
    root: PathBuf,
    id: String,
    /// The line the model has it on, counted from zero.
    line: usize,
}

/// For each open file with tests, the test of each of its markers, in their order.
pub(crate) type TestMarks = HashMap<PathBuf, Vec<MarkedTest>>;

impl Workspace {
    /// Brings the test markers of the open files in step with the model: one on the line
    /// of each test written in the file, looking as the test stands, saying its name and
    /// what a failed one said. While the tests of a file are the same, on the same lines
    /// of the model, the markers stay on the lines the edits took them to.
    pub(crate) fn sync_test_markers(&mut self, cx: &mut Context<Self>) {
        // What the tests ran, if it was measured, is the model's too.
        self.sync_coverage_markers(cx);
        let mut found: HashMap<PathBuf, Vec<(MarkedTest, MarkerLook)>> = HashMap::new();
        let tests = cx.try_global::<Tests>().map(Tests::explorer);
        let roots = self.test_roots();
        let roots = roots.filter_map(|(owner, root)| tests?.root(owner, root));
        for root in roots {
            for item in root.items() {
                let (Some(file), Some(line)) = (&item.file, item.line) else {
                    continue;
                };
                if !self.open_files.iter().any(|open| open.path == *file) {
                    continue;
                }
                let name = &item.label;
                let state = root.state(&item.id);
                let (glyph, color, tooltip) = match state {
                    None => ("\u{25b7}", Color::Muted, format!("Run {name}")),
                    Some(TestState::Running) => {
                        let says = format!("{name} is running");
                        ("\u{25d4}", Color::Info, says)
                    }
                    Some(TestState::Passed) => {
                        let says = format!("{name} passed. Click to run it again");
                        ("\u{2713}", Color::TestPassed, says)
                    }
                    Some(TestState::Skipped) => {
                        let says = format!("{name} was skipped. Click to run it");
                        ("\u{2298}", Color::Muted, says)
                    }
                    Some(TestState::Failed) => {
                        let result = root.result(&item.id);
                        let message = result.and_then(|result| result.message.as_deref());
                        let says = match message {
                            Some(message) => format!("{name} failed: {message}"),
                            None => format!("{name} failed. Click to run it again"),
                        };
                        ("\u{2717}", Color::TestFailed, says)
                    }
                };
                let look = MarkerLook {
                    icon: MarkerIcon::Glyph(glyph.into()),
                    color,
                    tooltip: Some(tooltip.into()),
                    line_background: None,
                };
                let test = MarkedTest {
                    owner: root.owner().into(),
                    root: root.root().into(),
                    id: item.id.clone(),
                    line: line as usize,
                };
                found.entry(file.clone()).or_default().push((test, look));
            }
        }

        // Files that had markers and have no tests now lose them.
        let mut files: Vec<PathBuf> = self.test_marks.keys().cloned().collect();
        files.extend(
            found
                .keys()
                .filter(|file| !self.test_marks.contains_key(*file))
                .cloned(),
        );
        for file in files {
            let (tests, looks): (Vec<_>, Vec<_>) =
                found.remove(&file).unwrap_or_default().into_iter().unzip();
            let Some(document) = self.document_of(&file, cx) else {
                self.test_marks.remove(&file);
                continue;
            };
            let same = self.test_marks.get(&file) == Some(&tests);
            document.update(cx, |document, cx| {
                let shown = document.gutter_markers(TEST_MARKERS);
                let last = document.buffer().line_count() - 1;
                // Where each marker is now, if they are the markers of these tests.
                let followed = same && shown.len() == tests.len();
                let line = |index: usize, test: &MarkedTest| match followed {
                    true => shown[index].line,
                    false => test.line.min(last),
                };
                let tests = tests.iter().enumerate();
                let markers: Vec<_> = tests
                    .zip(looks)
                    .map(|((index, test), look)| GutterMarker {
                        line: line(index, test),
                        look,
                    })
                    .collect();
                if shown != markers {
                    document.set_gutter_markers(TEST_MARKERS, markers, cx);
                }
            });
            match tests.is_empty() {
                true => self.test_marks.remove(&file),
                false => self.test_marks.insert(file, tests),
            };
        }
    }

    /// A click on the tests' lane of the editor `view`: the test whose marker is on that
    /// line is run, with everything under it.
    pub(crate) fn test_marker_clicked(
        &mut self,
        view: EntityId,
        place: &GutterPlace,
        cx: &mut Context<Self>,
    ) {
        let mut files = self.open_files.iter();
        let Some(file) = files.find(|file| file.views.contains(&view)) else {
            return;
        };
        let Some(document) = self.view_document(view, cx) else {
            return;
        };
        let markers = document.read(cx).gutter_markers(TEST_MARKERS);
        let clicked = markers.iter().position(|marker| marker.line == place.line);
        let tests = self.test_marks.get(&file.path);
        let Some(test) = clicked.and_then(|index| tests?.get(index)).cloned() else {
            return;
        };
        run_tests(&test.owner, &test.root, vec![test.id], cx);
    }
}
