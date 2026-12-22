//! Commenting code out and back in: the lines of the selections, or just what is selected.
//!
//! What a comment looks like is for the language of the text to say: see
//! [`Document::set_comments`]. In a text of no known language nothing happens.
//!
//! [`Document::set_comments`]: crate::Document::set_comments

use std::ops::Range;

use gpui::Context;
use xm_text::Point;

use crate::completion::in_word;
use crate::editor::Editor;

/// How comments are written in a language. Either can be missing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommentMarkers {
    /// What starts a comment that goes on to the end of the line (`//`).
    pub line: Option<String>,
    /// What starts and what ends a comment that can be anywhere (`/*` and `*/`).
    pub block: Option<(String, String)>,
}

/// A replacement in the text. A place right where it inserts something goes after what is
/// inserted if the last is `true`, and stays before it otherwise.
pub(crate) type Shift = (Range<usize>, String, bool);

const BLANK: [char; 2] = [' ', '\t'];

/// How much of the start of `line` is indentation.
fn indentation(line: &str) -> usize {
    line.len() - line.trim_start_matches(BLANK).len()
}

/// How long the marker at the start of `text` is, with the space after it. `None` if the
/// text does not start with it. A marker that is a word is a whole one: `rem`, not `remove`.
fn marker_len(text: &str, marker: &str) -> Option<usize> {
    let rest = text.strip_prefix(marker)?;
    if marker.ends_with(in_word) && rest.starts_with(in_word) {
        return None;
    }
    Some(marker.len() + usize::from(rest.starts_with(' ')))
}

/// Takes `marker` from the start of `lines` (where each starts, and its text) if they all
/// have it, or else puts it there, below one another. Empty lines are left alone, unless
/// there is nothing else.
fn toggle_lines(lines: &[(usize, String)], marker: &str) -> Vec<Shift> {
    let is_blank = |text: &str| indentation(text) == text.len();
    let all_blank = lines.iter().all(|(_, text)| is_blank(text));
    let lines = lines
        .iter()
        .filter(|(_, text)| all_blank || !is_blank(text));
    let lines: Vec<_> = lines.collect();

    let taken = lines.iter().map(|(start, text)| {
        let indentation = indentation(text);
        let len = marker_len(&text[indentation..], marker)?;
        let start = start + indentation;
        Some((start..start + len, String::new(), false))
    });
    if let Some(taken) = taken.collect::<Option<Vec<_>>>() {
        return taken;
    }
    // As far in as all of them are indented the same way.
    let shared = lines
        .iter()
        .map(|(_, text)| &text[..indentation(text)])
        .reduce(|a, b| {
            let same = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b);
            &a[..same.count()]
        });
    let shared = shared.map_or(0, str::len);
    let put = |(start, _): &&(usize, String)| {
        let at = start + shared;
        (at..at, format!("{marker} "), true)
    };
    lines.iter().map(put).collect()
}

impl Editor {
    /// Comments the lines of each selection, or the line of a cursor, or uncomments them if
    /// they all are comments. In a language with only block comments, those are used, one
    /// for the lines of a selection.
    pub(crate) fn toggle_line_comment(&mut self, cx: &mut Context<Self>) {
        let markers = self.document().read(cx).comments().clone();
        let mut shifts = Vec::new();
        for lines in self.selected_lines() {
            let lines: Vec<(usize, String)> = lines
                .filter_map(|line| {
                    let start = self.buffer.point_to_offset(Point::new(line, 0)).ok()?;
                    Some((start, self.buffer.line_text(line).ok()?))
                })
                .collect();
            match (&markers.line, &markers.block) {
                (Some(marker), _) => shifts.extend(toggle_lines(&lines, marker)),
                (None, Some(block)) => {
                    // From the first to the last character that is not a space.
                    let is_text = |(_, text): &&(usize, String)| indentation(text) < text.len();
                    let first = lines.iter().find(is_text).or(lines.first());
                    let last = lines.iter().rev().find(is_text).or(lines.first());
                    let (Some((start, first)), Some((end, last))) = (first, last) else {
                        continue;
                    };
                    let start = start + indentation(first);
                    let end = (end + last.trim_end_matches(BLANK).len()).max(start);
                    shifts.extend(self.toggle_block(start..end, block));
                }
                (None, None) => return,
            }
        }
        self.shift_text(shifts, cx);
    }

    /// Makes what is selected a comment, at every selection, or takes away the markers of
    /// the comment that it is or is in. At a cursor, starts an empty one.
    pub(crate) fn toggle_block_comment(&mut self, cx: &mut Context<Self>) {
        let Some(block) = self.document().read(cx).comments().block.clone() else {
            return;
        };
        let mut shifts: Vec<Shift> = Vec::new();
        for selection in self.selections.iter() {
            let toggled = self.toggle_block(selection.range(), &block);
            // Two cursors in one comment take its markers away once.
            let done = shifts.last().map_or(0, |(range, ..)| range.end);
            if toggled[0].0.start >= done {
                shifts.extend(toggled);
            }
        }
        self.shift_text(shifts, cx);
    }

    /// Takes the markers around `range` away, or puts them there: what to do at its start
    /// and at its end.
    fn toggle_block(&self, range: Range<usize>, (open, close): &(String, String)) -> [Shift; 2] {
        let inside = self.commented(range.clone(), open, close);
        let Some(inside) = inside else {
            return [
                (range.start..range.start, format!("{open} "), true),
                (range.end..range.end, format!(" {close}"), false),
            ];
        };
        // With a space at each side, as they are put.
        let text = self.buffer.text_in_range(inside.clone());
        let before = usize::from(text.starts_with(' '));
        let after = usize::from(text.len() > before && text.ends_with(' '));
        let start = inside.start - open.len()..inside.start + before;
        let end = inside.end - after..inside.end + close.len();
        [(start, String::new(), false), (end, String::new(), false)]
    }

    /// What is between the markers of the comment that `range` is, or that it is in. The
    /// markers of one it is in are looked for in the line it starts on and the one it ends on.
    fn commented(&self, range: Range<usize>, open: &str, close: &str) -> Option<Range<usize>> {
        let text = self.buffer.text_in_range(range.clone());
        let trimmed = text.trim();
        let inside = trimmed.strip_prefix(open);
        let inside = inside.and_then(|inside| inside.strip_suffix(close));
        if let Some(inside) = inside.filter(|inside| !inside.contains(close)) {
            let blank = text.len() - text.trim_start().len();
            let start = range.start + blank + open.len();
            return Some(start..start + inside.len());
        }
        if text.contains(open) || text.contains(close) {
            return None;
        }
        let line_at = |offset| {
            let point = self.buffer.offset_to_point(offset).ok()?;
            Some((self.buffer.line_text(point.line).ok()?, point.column))
        };
        let (line, column) = line_at(range.start)?;
        let before = line.get(..column)?;
        let start = before.rfind(open)? + open.len();
        let (line, column) = line_at(range.end)?;
        let after = line.get(column..)?;
        let end = after.find(close)?;
        let in_another = before[start..].contains(close) || after[..end].contains(open);
        (!in_another).then(|| range.start - (before.len() - start)..range.end + end)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::{click_in_the_editor, open_editor};
    use crate::indent::tests::{select, state};

    fn speak(
        line: Option<&str>,
        block: Option<(&str, &str)>,
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) {
        let markers = CommentMarkers {
            line: line.map(Into::into),
            block: block.map(|(open, close)| (open.into(), close.into())),
        };
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, _| document.set_comments(markers));
    }

    /// What `keys` make of `text` with these selections.
    fn pressed(
        keys: &str,
        text: &str,
        selections: &[(usize, usize)],
        editor: &Entity<Editor>,
        cx: &mut VisualTestContext,
    ) -> String {
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| document.reload(text, cx));
        select(editor, selections, cx);
        cx.simulate_keystrokes(keys);
        state(editor, cx)
    }

    #[gpui::test]
    fn the_lines_at_every_cursor_are_commented_and_uncommented(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let press = |text: &str, selections: &[(usize, usize)], cx: &mut VisualTestContext| {
            pressed("cmd-/", text, selections, &editor, cx)
        };
        // Of no known language.
        assert_eq!(press("a", &[(0, 0)], cx), "|a");
        speak(Some("//"), Some(("/*", "*/")), &editor, cx);
        assert_eq!(press("  ab", &[(3, 3)], cx), "  // a|b");
        assert_eq!(press("  // ab", &[(6, 6)], cx), "  a|b");
        assert_eq!(press("//ab", &[(4, 4)], cx), "ab|");
        // On an empty line, what is typed next is the comment.
        assert_eq!(press("  ", &[(2, 2)], cx), "  // |");

        // Several lines, as far in as the one that is least; empty ones stay so, and the
        // line the selection ends at the start of is not of it.
        let block = "\ta {\n\n\t\tb\n\t}\nc";
        let commented = "\t// [a {\n\n\t// \tb\n\t// }\n>c";
        assert_eq!(press(block, &[(1, 13)], cx), commented);
        // One undo step. And back, but only if all of them are comments.
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(state(&editor, cx), "\t[a {\n\n\t\tb\n\t}\n>c");
        assert_eq!(press("// a\n\n//b", &[(0, 9)], cx), "[a\n\nb>");
        assert_eq!(press("// a\nb", &[(3, 6)], cx), "// // [a\n// b>");

        // Each selection by itself, and a line with two cursors once.
        assert_eq!(
            press("a\n// b\nccc", &[(0, 0), (6, 6), (7, 7), (9, 9)], cx),
            "// |a\nb|\n// |cc|c"
        );

        // A marker that is a word is a whole one.
        speak(Some("rem"), None, &editor, cx);
        assert_eq!(press("remove", &[(6, 6)], cx), "rem remove|");
        assert_eq!(press("rem ove", &[(7, 7)], cx), "ove|");

        // With no marker for a line, those of a block go around the lines.
        speak(None, Some(("<!--", "-->")), &editor, cx);
        assert_eq!(press("  ab ", &[(3, 3)], cx), "  <!-- a|b --> ");
        assert_eq!(press("  <!-- ab --> ", &[(8, 8)], cx), "  a|b ");
        assert_eq!(press("a\n b\n", &[(0, 5)], cx), "<!-- [a\n b -->\n>");
        assert_eq!(press("<!-- a\n b -->\n", &[(5, 14)], cx), "[a\n b\n>");
        assert_eq!(press("", &[(0, 0)], cx), "<!-- | -->");

        editor.update(cx, |editor, _| editor.set_read_only(true));
        assert_eq!(press("a", &[(0, 0)], cx), "|a");
    }

    #[gpui::test]
    fn what_is_selected_is_made_a_block_comment_and_back(cx: &mut TestAppContext) {
        let (editor, cx) = open_editor("", cx);
        click_in_the_editor(cx);
        let press = |text: &str, selections: &[(usize, usize)], cx: &mut VisualTestContext| {
            pressed("shift-alt-a", text, selections, &editor, cx)
        };
        // A language without them.
        speak(Some("#"), None, &editor, cx);
        assert_eq!(press("a", &[(0, 1)], cx), "[a>");
        speak(Some("//"), Some(("/*", "*/")), &editor, cx);
        assert_eq!(press("a bc\nd e", &[(2, 6)], cx), "a /* [bc\nd> */ e");
        // Selected with its markers, without them, in part, or with the cursor in it.
        assert_eq!(press("a /* b */ c", &[(2, 9)], cx), "a [b> c");
        assert_eq!(press("a /* bcd */", &[(5, 8)], cx), "a [bcd>");
        assert_eq!(press("a /*bcd*/", &[(6, 5)], cx), "a b>c[d");
        assert_eq!(press("a /* bcd */", &[(6, 6)], cx), "a b|cd");
        // Between two comments, and with one inside: another.
        assert_eq!(
            press("/*a*/ b /*c*/", &[(6, 7)], cx),
            "/*a*/ /* [b> */ /*c*/"
        );
        assert_eq!(
            press("/*a*/ b /*c*/", &[(0, 13)], cx),
            "/* [/*a*/ b /*c*/> */"
        );

        // An empty one, and nothing left of it.
        assert_eq!(press("a", &[(1, 1)], cx), "a/* | */");
        cx.simulate_keystrokes("shift-alt-a");
        assert_eq!(state(&editor, cx), "a|");
        assert_eq!(press("/* */", &[(2, 2)], cx), "|");

        // At every selection, as one undo step; two cursors in a comment take it away once.
        assert_eq!(press("a b", &[(0, 1), (2, 3)], cx), "/* [a> */ /* [b> */");
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(state(&editor, cx), "[a> [b>");
        assert_eq!(press("/* ab */", &[(3, 3), (4, 4)], cx), "|a|b");
    }
}
