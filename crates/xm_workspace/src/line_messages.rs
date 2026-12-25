//! The message of the worst problem of a line, drawn after its text in the colour of its
//! severity, so that it is read without the pointer.
//!
//! The setting `problems.line_message` chooses the lines: none, that of the cursor or every
//! one. The messages are texts put after lines ([`LineText`]): they are not in the file, and
//! nothing that works on its text knows of them. They are given again whenever the
//! underlines of the problems are.

use std::collections::BTreeMap;

use gpui::Context;
use xm_editor::{DecorationOwner, LineText, ShownAt};
use xm_settings::{Kind, Setting, Settings, Value};
use xm_text::Buffer;
use xm_theme::Color;

use crate::{Diagnostic, Severity, Workspace};

pub(crate) const LINE_MESSAGE_KEY: &str = "problems.line_message";

const OFF: &str = "off";
const CURSOR: &str = "cursor";
const EVERY: &str = "every";

pub(crate) fn line_message_setting() -> Setting {
    Setting {
        key: LINE_MESSAGE_KEY.into(),
        kind: Kind::Choice([OFF, CURSOR, EVERY].map(Into::into).to_vec()),
        default: Value::Text(OFF.into()),
        description: "Whether the message of the worst problem of a line is shown after its \
                      text: off, for the line of the cursor, or for every line."
            .into(),
        per_language: false,
    }
}

/// Whose texts they are. Before those of plugins, which come after.
pub(crate) fn owner() -> DecorationOwner {
    DecorationOwner {
        order: 0,
        name: "problems".into(),
    }
}

/// The first line of the message of the worst problem that starts on each line of `buffer`,
/// the first of those that are as bad. `diagnostics` are in the order of the text.
fn messages(diagnostics: &[Diagnostic], buffer: &Buffer, shown: ShownAt) -> Vec<LineText> {
    let mut worst: BTreeMap<usize, (Severity, &str)> = BTreeMap::new();
    for Diagnostic { range, problem } in diagnostics {
        let message = problem.message.trim().lines().next().unwrap_or_default();
        if message.is_empty() || problem.is_shown_by_its_tag() {
            continue;
        }
        let Ok(place) = buffer.offset_to_point(range.start) else {
            continue;
        };
        let found = (problem.severity, message);
        let kept = worst.entry(place.line).or_insert(found);
        if found.0 < kept.0 {
            *kept = found;
        }
    }
    let text = |(line, (severity, message)): (usize, (Severity, &str))| LineText {
        line,
        text: message.to_owned().into(),
        color: Some(match severity {
            Severity::Error => Color::Error,
            Severity::Warning => Color::Warning,
            Severity::Information | Severity::Hint => Color::Info,
        }),
        hover: None,
        action: None,
        shown,
    };
    worst.into_iter().map(text).collect()
}

impl Workspace {
    /// Gives the document of every open file the messages of its problems as they are now:
    /// none, if the setting is off.
    pub(crate) fn show_line_messages(&self, cx: &mut Context<Self>) {
        let project = self.settings_project.as_deref();
        let lines = Settings::global(cx)
            .and_then(|settings| settings.read(cx).get::<String>(LINE_MESSAGE_KEY, project));
        let lines = lines.filter(|lines| lines != OFF);
        for file in &self.open_files {
            // The editors of a file share its document.
            let mut views = file.views.iter();
            let Some(editor) = views.find_map(|view| self.editor_of(*view, cx)) else {
                continue;
            };
            let diagnostics = match lines {
                Some(_) => self.diagnostics_of(&file.path),
                None => Vec::new(),
            };
            let shown = match lines.as_deref() == Some(CURSOR) {
                true => ShownAt::Cursor,
                false => ShownAt::EveryLine,
            };
            let document = editor.read(cx).document().clone();
            document.update(cx, |document, cx| {
                let texts = messages(&diagnostics, document.buffer(), shown);
                document.set_line_texts(owner(), texts, cx);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Problem;
    use xm_lsp::lsp_types::DiagnosticTag;

    #[test]
    fn a_line_has_the_first_line_of_its_worst_message() {
        let found = |start: usize, severity, message: &str| {
            let mut problem = Problem::error(message.into(), "test");
            problem.severity = severity;
            let range = start..start + 1;
            Diagnostic { range, problem }
        };
        let mut unused = found(9, Severity::Hint, "not needed");
        unused.problem.tags = vec![DiagnosticTag::UNNECESSARY];
        let diagnostics = [
            found(0, Severity::Warning, "a warning"),
            found(1, Severity::Error, "\n  mismatched types\nexpected u8"),
            found(2, Severity::Error, "as bad, but later"),
            found(5, Severity::Hint, "a hint"),
            found(5, Severity::Error, " "),
            unused,
            // Past the end, as while the text and its problems are not of the same moment.
            found(99, Severity::Error, "nowhere"),
        ];
        let buffer = Buffer::from("one\ntwo\nthree");
        let shown: Vec<_> = messages(&diagnostics, &buffer, ShownAt::Cursor)
            .into_iter()
            .map(|it| {
                (
                    it.line,
                    it.text.to_string(),
                    it.color,
                    it.shown == ShownAt::Cursor,
                )
            })
            .collect();
        let expected = [
            (0, "mismatched types".to_owned(), Some(Color::Error), true),
            (1, "a hint".to_owned(), Some(Color::Info), true),
        ];
        assert_eq!(shown, expected);
    }
}
