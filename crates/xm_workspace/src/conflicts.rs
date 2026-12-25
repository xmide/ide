//! Conflicts: the places of a file where two versions could not be put together, as tools
//! that merge text leave them, both sides one after the other between lines of markers:
//!
//! ```text
//! <<<<<<< what the current side is called
//! ||||||| what both began from, which not every tool says
//! =======
//! >>>>>>> what the incoming side is called
//! ```
//!
//! Each side is drawn on a colour of its own and says which one it is, and what can be done
//! is above the conflict: to accept one side, or both, and to compare them. The markers are
//! looked for when a file is opened and after each change of its text, away from this
//! thread; until they are found the document moves what is drawn with what is typed.

use std::ops::Range;

use gpui::{App, AppContext, Context, Entity, Subscription, Task};
use xm_editor::{
    DecorationOwner, Document, DocumentEvent, Editor, LineText, RangeDecoration, RangeStyle,
    TextAbove,
};
use xm_text::{Buffer, Selection};
use xm_theme::Color;

use crate::Workspace;
use crate::diff_tab::{DiffContent, DiffSide};

/// Behind the lines of each side, and behind its marker.
const CURRENT: Color = Color::Rgba(0x3fb98a26);
const CURRENT_MARKER: Color = Color::Rgba(0x3fb98a59);
const INCOMING: Color = Color::Rgba(0x409fff26);
const INCOMING_MARKER: Color = Color::Rgba(0x409fff59);

/// Whose the decorations of the text are.
pub(crate) fn owner() -> DecorationOwner {
    DecorationOwner {
        order: 0,
        name: "conflicts".into(),
    }
}

/// One of the two versions in a conflict, in offsets of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Side {
    /// The line that marks it, without how it ends.
    marker: Range<usize>,
    /// What the marker calls it.
    name: String,
    /// Its lines, each with how it ends.
    lines: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Conflict {
    /// All of it, with its markers.
    range: Range<usize>,
    /// The first of its lines.
    line: usize,
    current: Side,
    incoming: Side,
    /// The line of the marker of the incoming side.
    last_line: usize,
    /// Whether only one line can be the one between the sides. Another may be text, as what
    /// underlines a title is, and nothing tells which.
    is_clear: bool,
}

/// A conflict whose end was not read yet.
struct Begun {
    marker: Range<usize>,
    name: String,
    /// Where what both sides began from starts, if the tool says it.
    base: Option<usize>,
    /// The lines that may be the one between the sides.
    between: Vec<Range<usize>>,
}

/// The name after a marker: `line` is seven times `of`, alone or with a name after a space.
fn marker(line: &str, of: char) -> Option<&str> {
    let rest = line.strip_prefix(&of.to_string().repeat(7))?;
    match rest.strip_prefix(' ') {
        Some(name) => Some(name.trim()),
        None => rest.is_empty().then_some(""),
    }
}

/// The conflicts of a text, in its order. One that is not whole is none: another that begins
/// before it ends takes its place.
fn conflicts(buffer: &Buffer) -> Vec<Conflict> {
    let text = buffer.text();
    let mut found = Vec::new();
    // Nearly every text is told by this alone.
    if !text.contains("<<<<<<<") {
        return found;
    }
    let mut begun: Option<Begun> = None;
    let mut start = 0;
    for whole in text.split_inclusive('\n') {
        let end = start + whole.len();
        let line = whole.trim_end_matches(['\n', '\r']);
        let its_marker = start..start + line.len();
        if let Some(name) = marker(line, '<') {
            begun = Some(Begun {
                marker: its_marker,
                name: name.to_owned(),
                base: None,
                between: Vec::new(),
            });
        } else if let Some(open) = &mut begun {
            if line == "=======" {
                open.between.push(start..end);
            } else if open.base.is_none() && marker(line, '|').is_some() {
                open.base = Some(start);
                // Those before it are of the current side: a title may be underlined so.
                open.between.clear();
            } else if let Some(name) = marker(line, '>')
                && let Some(between) = open.between.first().cloned()
            {
                let line_of = |offset| buffer.offset_to_point(offset).map_or(0, |it| it.line);
                let after = text[open.marker.end..].find('\n').unwrap_or_default();
                found.push(Conflict {
                    range: open.marker.start..end,
                    line: line_of(open.marker.start),
                    current: Side {
                        marker: open.marker.clone(),
                        name: std::mem::take(&mut open.name),
                        lines: open.marker.end + after + 1..open.base.unwrap_or(between.start),
                    },
                    incoming: Side {
                        name: name.to_owned(),
                        lines: between.end..start,
                        marker: its_marker,
                    },
                    last_line: line_of(start),
                    is_clear: open.between.len() == 1,
                });
                begun = None;
            }
        }
        start = end;
    }
    found
}

/// What can be done to a conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Accept(Accepted),
    Compare,
}

/// What a conflict becomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Accepted {
    Current,
    Incoming,
    Both,
}

/// What each is called, and how a click on it says which one it is.
const ACTS: [(&str, &str, Act); 4] = [
    ("Accept Current", "current", Act::Accept(Accepted::Current)),
    (
        "Accept Incoming",
        "incoming",
        Act::Accept(Accepted::Incoming),
    ),
    ("Accept Both", "both", Act::Accept(Accepted::Both)),
    ("Compare", "compare", Act::Compare),
];

impl Conflict {
    /// The text that `accepted` leaves in its place.
    fn accepted(&self, text: &str, accepted: Accepted) -> String {
        let (current, incoming) = (self.current.lines.clone(), self.incoming.lines.clone());
        match accepted {
            Accepted::Current => text[current].to_owned(),
            Accepted::Incoming => text[incoming].to_owned(),
            Accepted::Both => [&text[current], &text[incoming]].concat(),
        }
    }
}

/// Draws the conflicts of a document; none takes away what was drawn.
fn show(document: &mut Document, found: &[Conflict], cx: &mut Context<Document>) {
    let behind = |range: Range<usize>, color| RangeDecoration {
        range,
        style: RangeStyle {
            line_background: Some(color),
            ..RangeStyle::default()
        },
        hover: None,
    };
    let clear = || found.iter().filter(|it| it.is_clear);
    let sides = clear().flat_map(|it| {
        let (current, incoming) = (&it.current, &it.incoming);
        [
            behind(current.marker.clone(), CURRENT_MARKER),
            behind(current.lines.clone(), CURRENT),
            behind(incoming.lines.clone(), INCOMING),
            behind(incoming.marker.clone(), INCOMING_MARKER),
        ]
    });
    document.set_range_decorations(owner(), sides.collect(), cx);
    // Beside the name in the marker, which says nothing of which side it is.
    let says = |line: usize, text: &'static str| LineText {
        line,
        text: text.into(),
        color: None,
        hover: None,
        action: None,
        shown: xm_editor::ShownAt::EveryLine,
    };
    let names = found
        .iter()
        .flat_map(|it| [says(it.line, "(current)"), says(it.last_line, "(incoming)")]);
    document.set_line_texts(owner(), names.collect(), cx);
    // Which one is told by its place among them: its line may be another when it is clicked.
    let acts = clear().enumerate().flat_map(|(at, it)| {
        ACTS.map(|(title, id, _)| TextAbove {
            line: it.line,
            text: title.into(),
            action: Some(format!("{id}:{at}").into()),
        })
    });
    let others = found.iter().filter(|it| !it.is_clear);
    let others = others.map(|it| TextAbove {
        line: it.line,
        text: "Several lines of ======= could be the one between the sides".into(),
        action: None,
    });
    document.set_texts_above(owner(), acts.chain(others).collect(), cx);
}

/// Whether conflicts are drawn in a document.
pub(crate) fn has_conflicts(document: &Document) -> bool {
    !document.texts_above(&owner()).is_empty()
}

impl Workspace {
    /// Shows the conflicts of a file that was just opened, now and as its text changes, for
    /// as long as what this returns is kept.
    pub(crate) fn track_conflicts(
        document: &Entity<Document>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        // Dropped, and with it given up, when there is another text to look at.
        let mut looking = Some(look(document, cx));
        cx.subscribe(document, move |_, document, event: &DocumentEvent, cx| {
            if matches!(event, DocumentEvent::Changed(_)) {
                drop(looking.replace(look(&document, cx)));
            }
        })
    }

    /// One of the texts above a conflict of `editor` was clicked: `action` is what it was
    /// drawn with.
    pub(crate) fn conflict_clicked(
        &mut self,
        editor: &Entity<Editor>,
        action: &str,
        cx: &mut Context<Self>,
    ) {
        let document = editor.read(cx).document().clone();
        let Some((id, _)) = action.split_once(':') else {
            return;
        };
        let Some((_, _, act)) = ACTS.iter().find(|(_, its, _)| *its == id) else {
            return;
        };
        // Where that text is now, and what is there now.
        let drawn = document.read(cx).texts_above(&owner()).iter();
        let mut drawn = drawn.filter(|it| it.action.as_ref().is_some_and(|its| its == action));
        let line = drawn.next().map(|it| it.line);
        let text = document.read(cx).buffer().text();
        let mut found = conflicts(document.read(cx).buffer()).into_iter();
        let Some(conflict) = found.find(|it| it.is_clear && Some(it.line) == line) else {
            return;
        };
        match act {
            Act::Compare => self.compare_sides(&document, &conflict, &text, cx),
            Act::Accept(_) if editor.read(cx).is_read_only() => {}
            Act::Accept(accepted) => accept(&document, &text, &[conflict], *accepted, cx),
        }
    }

    /// Accept All: each conflict of the file of the active editor becomes the same side, or
    /// both, all as one step to undo.
    pub(crate) fn accept_conflicts(&mut self, accepted: Accepted, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        if editor.read(cx).is_read_only() {
            return;
        }
        let document = editor.read(cx).document().clone();
        let text = document.read(cx).buffer().text();
        let found = conflicts(document.read(cx).buffer());
        accept(&document, &text, &found, accepted, cx);
    }

    /// Next Conflict and Previous Conflict: the cursor goes to the nearest one on that side,
    /// around and around.
    pub(crate) fn step_conflict(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let cursor = editor.selection().head();
            let found = conflicts(editor.buffer());
            let next = match forward {
                true => found.iter().find(|it| it.range.start > cursor),
                false => found.iter().rfind(|it| it.range.start < cursor),
            };
            let around = match forward {
                true => found.first(),
                false => found.last(),
            };
            if let Some(next) = next.or(around) {
                editor.jump_to(Selection::cursor(next.range.start), cx);
            }
        });
    }

    /// Compare: the two sides of a conflict beside one another, in a tab.
    fn compare_sides(
        &mut self,
        document: &Entity<Document>,
        conflict: &Conflict,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let mut files = self.open_files.iter();
        let file = files.find(|it| self.document_of(&it.path, cx).as_ref() == Some(document));
        let Some(path) = file.map(|file| file.path.clone()) else {
            return;
        };
        let side = |side: &Side, which: &str| DiffSide {
            title: match side.name.is_empty() {
                true => which.to_owned().into(),
                false => format!("{} ({which})", side.name).into(),
            },
            path: path.clone(),
            content: DiffContent::Text(text[side.lines.clone()].to_owned()),
        };
        let sides = [
            side(&conflict.current, "current"),
            side(&conflict.incoming, "incoming"),
        ];
        // An event of an editor does not say its window; it is the one that was clicked in.
        let (window, this) = (self.area.window, cx.entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| this.compare_texts(sides, window, cx));
            });
        });
    }
}

/// Looks for the conflicts of a document as it is now, and shows them.
fn look(document: &Entity<Document>, cx: &App) -> Task<()> {
    let version = document.read(cx).version();
    let buffer: Buffer = document.read(cx).buffer().clone();
    let finding = cx.background_spawn(async move { conflicts(&buffer) });
    let document = document.downgrade();
    cx.spawn(async move |cx| {
        let found = finding.await;
        let _ = document.update(cx, |document, cx| {
            if document.version() == version {
                show(document, &found, cx);
            }
        });
    })
}

/// Puts `accepted` in the place of each conflict of `found` whose sides are clear, as one
/// step to undo.
fn accept(
    document: &Entity<Document>,
    text: &str,
    found: &[Conflict],
    accepted: Accepted,
    cx: &mut App,
) {
    let clear = || found.iter().filter(|it| it.is_clear);
    let texts = clear().map(|it| it.accepted(text, accepted));
    let texts: Vec<String> = texts.collect();
    if texts.is_empty() {
        return;
    }
    let edits = clear().zip(&texts);
    let edits: Vec<_> = edits
        .map(|(it, text)| (it.range.clone(), text.as_str()))
        .collect();
    document.update(cx, |document, cx| {
        document.replace(&edits, cx);
        // At once: what is drawn would be of a conflict that is gone.
        show(document, &conflicts(document.buffer()), cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names and the lines of the sides of each conflict, and what is around them.
    fn told(text: &str) -> Vec<[&str; 4]> {
        let found = conflicts(&Buffer::from(text));
        let told = found.iter().filter(|it| it.is_clear).map(|it| {
            let side = |side: &Side| &text[side.lines.clone()];
            let name = |side: &Side| &text[side.marker.clone()][7..];
            assert_eq!(name(&it.current).trim(), it.current.name);
            assert_eq!(name(&it.incoming).trim(), it.incoming.name);
            let lines = text[..it.range.start].matches('\n').count();
            assert_eq!(it.line, lines);
            let lines = text[..it.incoming.marker.start].matches('\n').count();
            assert_eq!(it.last_line, lines);
            let names = [name(&it.current).trim(), name(&it.incoming).trim()];
            [names[0], side(&it.current), names[1], side(&it.incoming)]
        });
        told.collect()
    }

    #[test]
    fn the_sides_of_a_conflict_are_what_is_between_its_markers() {
        let text = "a\n<<<<<<< HEAD\none\ntwo\n=======\nthree\n>>>>>>> topic/x y\nb\n";
        assert_eq!(told(text), [["HEAD", "one\ntwo\n", "topic/x y", "three\n"]]);
        assert_eq!(&text[conflicts(&Buffer::from(text))[0].range.end..], "b\n");
        // What both began from belongs to neither, and other endings of lines are kept.
        let base = "<<<<<<< a\r\n1\r\n||||||| base\r\n0\r\n=======\r\n2\r\n>>>>>>> b";
        assert_eq!(told(base), [["a", "1\r\n", "b", "2\r\n"]]);
        // A side with nothing, and markers without names.
        let empty = "<<<<<<<\n=======\n2\n>>>>>>>\n<<<<<<< c\n3\n=======\n>>>>>>> d\n";
        assert_eq!(told(empty), [["", "", "", "2\n"], ["c", "3\n", "d", ""]]);
    }

    #[test]
    fn what_only_looks_like_a_conflict_is_none() {
        let none: [[&str; 4]; 0] = [];
        // More of the characters, or something before them, or a part missing.
        assert_eq!(told("<<<<<<<< a\n1\n=======\n2\n>>>>>>> b\n"), none);
        assert_eq!(told(" <<<<<<< a\n1\n=======\n2\n>>>>>>> b\n"), none);
        assert_eq!(told("<<<<<<< a\n1\n>>>>>>> b\n"), none);
        assert_eq!(told("<<<<<<< a\n1\n=======\n2\n"), none);
        assert_eq!(told("Title\n=======\n>>>>>>> b\n"), none);
        // One that begins again is the second.
        let again = "<<<<<<< a\n1\n<<<<<<< b\n2\n=======\n3\n>>>>>>> c\n";
        assert_eq!(told(again), [["b", "2\n", "c", "3\n"]]);
    }

    #[test]
    fn a_line_like_the_one_between_the_sides_is_told_from_it_or_nothing_is_offered() {
        // What both began from says that the first is of the current side.
        let base = "<<<<<<< a\nTitle\n=======\n1\n||||||| b\n0\n=======\n2\n>>>>>>> c\n";
        assert_eq!(told(base), [["a", "Title\n=======\n1\n", "c", "2\n"]]);
        // Without it any of them may be.
        let text = "<<<<<<< a\nTitle\n=======\n1\n=======\n2\n>>>>>>> c\n";
        let found = conflicts(&Buffer::from(text));
        assert_eq!((found.len(), found[0].is_clear), (1, false));
    }

    #[test]
    fn lines_are_counted_as_the_editor_does() {
        // A return alone ends a line too.
        let text = "one\r\r\n<<<<<<< a\n1\n=======\n2\n>>>>>>> b\n";
        let buffer = Buffer::from(text);
        let found = &conflicts(&buffer)[0];
        let line = |line| buffer.line_text(line).unwrap();
        assert_eq!(line(found.line), "<<<<<<< a");
        assert_eq!(line(found.last_line), ">>>>>>> b");
    }
}
