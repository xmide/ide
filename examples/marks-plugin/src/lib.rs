//! An example xmide plugin that decorates text: `TODO` and `FIXME` are coloured wherever
//! they are written, and every line says how many words it has.
//!
//! The IDE tells the plugin of each file it decorates that is open as text (the manifest's
//! `contributes.decorations`) and gives it the text, with a version, each time it changes.
//! The plugin answers with named sets of decorations for that version. If the user typed
//! in the meantime the IDE drops them: the newer text is already on its way here.

use xm_plugin_api::guest::{
    self, LogLevel, Plugin,
    decorations::{
        self, Color, DecorationSet, DocumentId, LineText, RangeDecoration, RangeStyle, ThemeColor,
    },
    editor, process, tests,
    view::{Event, Node, NodeKind, Tree},
};

/// The words that are coloured, each with the theme colour it takes and what its hover says.
const MARKS: [(&str, ThemeColor, &str); 2] = [
    ("TODO", ThemeColor::Warning, "Something left to do"),
    ("FIXME", ThemeColor::Error, "Something to fix"),
];

/// A styled range for every mark written in `text`. Offsets count bytes of the text.
fn marks(text: &str) -> Vec<RangeDecoration> {
    let mut ranges = Vec::new();
    for (word, color, hover) in MARKS {
        let color = Some(Color::Theme(color));
        for (start, _) in text.match_indices(word) {
            ranges.push(RangeDecoration {
                start: start as u32,
                end: (start + word.len()) as u32,
                style: RangeStyle {
                    foreground: color,
                    background: None,
                    underline: color,
                },
                hover: Some(hover.into()),
            });
        }
    }
    ranges
}

/// A text after every line that has words, saying how many. Lines count from 0.
fn word_counts(text: &str) -> Vec<LineText> {
    let counted = text.lines().enumerate().filter_map(|(line, words)| {
        let text = match words.split_whitespace().count() {
            0 => return None,
            1 => "1 word".to_owned(),
            words => format!("{words} words"),
        };
        Some(LineText {
            line: line as u32,
            text,
            // Muted, as the theme has it.
            color: None,
            hover: None,
            action: None,
        })
    });
    counted.collect()
}

struct Marks;

impl Plugin for Marks {
    fn activate() {
        guest::log(LogLevel::Info, "marks plugin activated");
    }

    /// The text of a document, after it was opened and after each change: both sets are
    /// worked out again, for this version. A set replaces the one of the same name.
    fn handle_document_text(document: DocumentId, version: u64, text: String) {
        let set = |ranges, line_texts| DecorationSet {
            ranges,
            line_texts,
            inline_texts: Vec::new(),
            gutter_markers: Vec::new(),
        };
        decorations::set(document, version, "marks", &set(marks(&text), Vec::new()));
        decorations::set(
            document,
            version,
            "words",
            &set(Vec::new(), word_counts(&text)),
        );
    }

    // Nothing to prepare or to tidy up: everything is worked out from the text.
    fn handle_document_opened(_: DocumentId, _path: String, _language: Option<String>) {}

    fn handle_document_visible(_: DocumentId, _first: u32, _last: u32) {}

    fn handle_document_action(_: DocumentId, _action: String) {}

    fn handle_document_closed(_: DocumentId) {}

    // This plugin finds no tests.
    fn discover_tests(_root: String, _project: String) {}

    fn run_tests(run: tests::RunId, _root: String, _tests: Vec<String>) {
        tests::finish(run);
    }

    fn debug_test(run: tests::RunId, _root: String, _test: String) {
        tests::finish(run);
    }

    fn cancel_test_run(_: tests::RunId) {}

    // This plugin finds nothing to run.
    fn discover_run_configurations(_root: String, _project: String) {}

    // This plugin has no commands, views, editors, tabs, notifications or processes.
    fn run_command(id: String) -> Result<(), String> {
        Err(format!("unknown command: {id}"))
    }

    fn render_view(_view_id: String) -> Tree {
        nothing()
    }

    fn handle_event(_view_id: String, _event: Event) {}

    fn open_editor(_editor_id: String, _: editor::InstanceId, _path: String) -> Tree {
        nothing()
    }

    fn handle_editor_event(_: editor::InstanceId, _event: Event) {}

    fn handle_editor_text(_: editor::InstanceId, _version: u64, _text: String) {}

    fn handle_editor_request(_: editor::InstanceId, _: editor::Request) -> Result<(), String> {
        Ok(())
    }

    fn handle_editor_moved(_: editor::InstanceId, _path: String) {}

    fn restore_tab(_: editor::InstanceId, _state: String) -> Result<Tree, String> {
        Err("marks has no tabs to restore".into())
    }

    fn close_editor(_: editor::InstanceId) {}

    fn handle_notification_closed(_: guest::NotificationId, _action: Option<u32>) {}

    fn handle_process_output(_: process::ProcessId, _: process::OutputStream, _: Vec<u8>) {}

    fn handle_process_exit(_: process::ProcessId, _exit_code: Option<i32>) {}
}

/// A tree for the views and editors this plugin does not have.
fn nothing() -> Tree {
    let text = NodeKind::Text(String::new());
    let node = Node {
        id: 1,
        kind: text,
        children: Vec::new(),
    };
    Tree {
        root: 1,
        nodes: vec![node],
    }
}

xm_plugin_api::export_plugin!(Marks);
