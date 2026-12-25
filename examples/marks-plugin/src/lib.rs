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
            only_at_cursor: false,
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
}

xm_plugin_api::export_plugin!(Marks);
