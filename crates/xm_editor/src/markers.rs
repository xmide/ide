//! Gutter markers: small icons next to the line numbers, such as a breakpoint's dot.
//!
//! The editor does not know what a marker means. A feature, its *owner*, gives the document
//! the markers it wants on which lines ([`Document::set_gutter_markers`]), and the editors
//! showing the document draw them in a column of the gutter, each owner in a lane of its own
//! so several can mark one line. The markers belong to the document: they follow its text as
//! it is edited, and the owner reads back where they are now
//! ([`Document::gutter_markers`]). The gutter only has the column while some owner uses it.
//!
//! What the pointer does in the column is told to whoever listens to the editor, with the
//! owner of the lane and the line: [`EditorEvent::GutterClicked`],
//! [`EditorEvent::GutterMenuRequested`] (the right button) and
//! [`EditorEvent::GutterHovered`]. An owner can also give a *ghost*, drawn faded on the line
//! of its lane the pointer is over when that line has no marker: what a click would put
//! there.

use std::collections::{BTreeMap, HashMap};

use gpui::{Context, Div, MouseDownEvent, MouseMoveEvent, Pixels, SharedString, Stateful};
use gpui::{MouseButton, Window, div, prelude::*, px};
use xm_text::{Buffer, Point};
use xm_theme::{Color, ThemeColors};

use crate::document::{Change, Document, DocumentEvent};
use crate::editor::{Editor, EditorEvent};

/// Width of one owner's lane in the gutter.
pub(crate) const LANE_WIDTH: Pixels = px(16.0);

/// A feature that puts markers in the gutter. Lanes are drawn from left to right in the
/// order of their owners: by `order`, then by `name`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarkerOwner {
    pub order: u8,
    pub name: SharedString,
}

/// The shape of a marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkerIcon {
    Dot,
    Ring,
    /// A character drawn in the editor's font, like `▶`.
    Glyph(SharedString),
}

/// How a marker looks. The colour is the owner's to choose, and follows the theme.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerLook {
    pub icon: MarkerIcon,
    pub color: Color,
    /// Shown next to the marker while the pointer is on it.
    pub tooltip: Option<SharedString>,
}

/// A marker on a line (the first line is 0).
#[derive(Clone, Debug, PartialEq)]
pub struct GutterMarker {
    pub line: usize,
    pub look: MarkerLook,
}

/// A lane of the marker column, on a line: what a click or the pointer was on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GutterPlace {
    pub owner: MarkerOwner,
    pub line: usize,
}

#[derive(Default)]
struct Lane {
    markers: Vec<GutterMarker>,
    ghost: Option<MarkerLook>,
}

/// The markers of a document, by owner.
#[derive(Default)]
pub(crate) struct GutterMarkers {
    lanes: BTreeMap<MarkerOwner, Lane>,
}

impl GutterMarkers {
    pub(crate) fn is_empty(&self) -> bool {
        self.lanes.is_empty()
    }

    /// The owners using the gutter, in the order their lanes are drawn.
    pub(crate) fn owners(&self) -> impl Iterator<Item = &MarkerOwner> {
        self.lanes.keys()
    }

    fn markers(&self, owner: &MarkerOwner) -> &[GutterMarker] {
        self.lanes.get(owner).map_or(&[], |lane| &lane.markers)
    }

    /// Changes one owner's lane, which is gone once it has no markers and no ghost.
    fn update(&mut self, owner: MarkerOwner, change: impl FnOnce(&mut Lane)) {
        let lane = self.lanes.entry(owner.clone()).or_default();
        change(lane);
        if lane.markers.is_empty() && lane.ghost.is_none() {
            self.lanes.remove(&owner);
        }
    }

    /// Moves every marker to where its line went: `changes` were made one after another
    /// and turned the text `old` into `new`. A marker goes with the start of its line, so
    /// it stays when text is put in or taken out above or inside the line, moves down with
    /// the line when a line break is typed at its start, and ends up on the line its own
    /// was joined to when it is deleted.
    pub(crate) fn follow(&mut self, old: &Buffer, changes: &[Change], new: &Buffer) {
        let lanes = self.lanes.values_mut();
        for marker in lanes.flat_map(|lane| &mut lane.markers) {
            marker.line = line_after(marker.line, old, changes, new);
        }
    }
}

/// The line that `line` of the text `old` is in `new`, which `changes` made of it one
/// after another: the line its start went to.
pub(crate) fn line_after(line: usize, old: &Buffer, changes: &[Change], new: &Buffer) -> usize {
    let moved = old.point_to_offset(Point::new(line, 0)).ok();
    let moved = moved.map(|start| changes.iter().fold(start, line_start_after));
    let moved = moved.and_then(|start| new.offset_to_point(new.clip_offset(start)).ok());
    moved
        .map_or(line, |point| point.line)
        .min(new.line_count() - 1)
}

/// Where the start of a line, at `offset`, is after `change`. Unlike [`Change::moved`],
/// text put in exactly there pushes it: the line is what comes after.
pub(crate) fn line_start_after(offset: usize, change: &Change) -> usize {
    let Change { range, new_len } = change;
    if offset >= range.end {
        offset - range.len() + new_len
    } else if offset > range.start {
        range.start + new_len
    } else {
        offset
    }
}

impl Document {
    /// The markers `owner` has in the gutter, in the order it gave them, on the lines they
    /// are on now: they have followed every edit when [`DocumentEvent::Changed`] is heard.
    /// Two can have ended up on one line; the first is the one drawn.
    pub fn gutter_markers(&self, owner: MarkerOwner) -> &[GutterMarker] {
        self.markers.markers(&owner)
    }

    /// Replaces the markers `owner` has in the gutter; none takes them away.
    pub fn set_gutter_markers(
        &mut self,
        owner: MarkerOwner,
        markers: Vec<GutterMarker>,
        cx: &mut Context<Self>,
    ) {
        self.markers.update(owner, |lane| lane.markers = markers);
        cx.emit(DocumentEvent::MarkersChanged);
    }

    /// What `owner` has drawn under the pointer, if anything.
    pub fn gutter_ghost(&self, owner: MarkerOwner) -> Option<&MarkerLook> {
        self.markers.lanes.get(&owner)?.ghost.as_ref()
    }

    /// What to draw, faded, on the line of `owner`'s lane the pointer is over when it has
    /// no marker. With a ghost the lane is there even without markers.
    pub fn set_gutter_ghost(
        &mut self,
        owner: MarkerOwner,
        ghost: Option<MarkerLook>,
        cx: &mut Context<Self>,
    ) {
        self.markers.update(owner, |lane| lane.ghost = ghost);
        cx.emit(DocumentEvent::MarkersChanged);
    }
}

fn icon(look: &MarkerLook, ghost: bool, colors: &ThemeColors) -> Div {
    let color = look.color.resolve(colors);
    let color = if ghost { color.opacity(0.4) } else { color };
    let shape = div().size(px(9.0)).rounded_full();
    match &look.icon {
        MarkerIcon::Dot => shape.bg(color),
        MarkerIcon::Ring => shape.border_1().border_color(color),
        MarkerIcon::Glyph(glyph) => div().text_color(color).child(glyph.clone()),
    }
}

impl Editor {
    /// How wide the marker column is: nothing while no owner uses it.
    pub(crate) fn marker_column_width(&self, cx: &Context<Self>) -> Pixels {
        LANE_WIDTH * self.document().read(cx).markers.lanes.len() as f32
    }

    /// The lane and line of the marker column at a point of the window.
    fn gutter_place(
        &self,
        position: gpui::Point<Pixels>,
        cx: &Context<Self>,
    ) -> Option<GutterPlace> {
        let x = position.x - (self.text_origin.x - self.gutter_width);
        let y = f32::from(position.y - self.text_origin.y) + self.scroll.y;
        let row = (y / f32::from(self.options.line_height)).floor();
        if x < px(0.0) || row < 0.0 || row as usize >= self.rows.row_count() {
            return None;
        }
        // Any row of a line is the line; the one before it that is not of its text is not.
        if self.rows.is_extra(row as usize) {
            return None;
        }
        let (line, _) = self.rows.line_at(row as usize);
        if line >= self.buffer.line_count() {
            return None;
        }
        let markers = &self.document().read(cx).markers;
        let owner = markers.owners().nth((x / LANE_WIDTH) as usize)?.clone();
        Some(GutterPlace { owner, line })
    }

    /// The pointer is on `place` of the marker column, or left it.
    pub(crate) fn set_gutter_hover(&mut self, place: Option<GutterPlace>, cx: &mut Context<Self>) {
        if place != self.gutter_hover {
            self.gutter_hover = place.clone();
            cx.emit(EditorEvent::GutterHovered(place));
            cx.notify();
        }
    }

    /// The marker column for `rows`, the rows that are drawn: the line each is of and
    /// whether it is the line's first, which is the one that has its marker. And the tooltip
    /// of the marker the pointer is on, with which of those rows it belongs to.
    pub(crate) fn render_markers(
        &self,
        rows: &[(usize, bool)],
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, Option<(usize, SharedString)>) {
        let colors = xm_theme::colors(cx);
        let mut tooltip = None;
        let mut column = div().flex();
        for (owner, lane) in &self.document().read(cx).markers.lanes {
            // Only the markers on screen, and the first of each line.
            let mut on_line = HashMap::new();
            let lines = self.visible_lines();
            let visible = |marker: &&GutterMarker| lines.contains(&marker.line);
            for marker in lane.markers.iter().filter(visible).rev() {
                on_line.insert(marker.line, &marker.look);
            }
            let hovered = self.gutter_hover.as_ref();
            let hovered = hovered.filter(|place| place.owner == *owner);
            let cells = rows.iter().enumerate().map(|(row, &(line, first))| {
                let pointed = first && hovered.is_some_and(|place| place.line == line);
                let marker = on_line.get(&line).copied().filter(|_| first);
                let ghost = lane.ghost.as_ref().filter(|_| pointed && marker.is_none());
                let shown = marker.or(ghost);
                if let Some(text) = shown
                    .filter(|_| pointed)
                    .and_then(|look| look.tooltip.clone())
                {
                    tooltip = Some((row, text));
                }
                let cell = div()
                    .h(self.options.line_height)
                    .flex()
                    .items_center()
                    .justify_center();
                cell.children(shown.map(|look| icon(look, marker.is_none(), &colors)))
            });
            column = column.child(div().w(LANE_WIDTH).flex_none().children(cells));
        }
        let moved =
            |editor: &mut Self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>| {
                editor.set_gutter_hover(editor.gutter_place(event.position, cx), cx);
            };
        let left = |editor: &mut Self, over: &bool, _: &mut Window, cx: &mut Context<Self>| {
            if !over {
                editor.set_gutter_hover(None, cx);
            }
        };
        let pressed =
            |editor: &mut Self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(place) = editor.gutter_place(event.position, cx) {
                    cx.emit(EditorEvent::GutterClicked(place));
                }
            };
        let menu =
            |editor: &mut Self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(place) = editor.gutter_place(event.position, cx) {
                    cx.emit(EditorEvent::GutterMenuRequested(place));
                }
            };
        let column = column
            .id("gutter-markers")
            .flex_none()
            .on_mouse_move(cx.listener(moved))
            .on_hover(cx.listener(left))
            .on_mouse_down(MouseButton::Left, cx.listener(pressed))
            .on_mouse_down(MouseButton::Right, cx.listener(menu));
        (column, tooltip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::LINE_HEIGHT;

    const OWNER: MarkerOwner = MarkerOwner {
        order: 0,
        name: SharedString::new_static("test"),
    };

    /// Markers on `lines` of `old`, after the one replacement that turns it into `new`.
    fn lines_after(
        old: &str,
        lines: &[usize],
        range: std::ops::Range<usize>,
        text: &str,
    ) -> Vec<usize> {
        let look = MarkerLook {
            icon: MarkerIcon::Dot,
            color: Color::Text,
            tooltip: None,
        };
        let marker = |&line| GutterMarker {
            line,
            look: look.clone(),
        };
        let mut markers = GutterMarkers::default();
        markers.update(OWNER, |lane| {
            lane.markers = lines.iter().map(marker).collect()
        });
        let old = Buffer::from(old);
        let mut new = old.clone();
        new.edit(range.clone(), text).unwrap();
        let change = Change {
            range,
            new_len: text.len(),
        };
        markers.follow(&old, &[change], &new);
        let lines = markers.markers(&OWNER).iter().map(|marker| marker.line);
        lines.collect()
    }

    // Lines start at 0, 4, 8 and 12.
    const TEXT: &str = "one\ntwo\ntri\nfor";

    #[test]
    fn a_marker_is_drawn_in_the_colour_its_role_has_in_the_theme() {
        let ring = MarkerLook {
            icon: MarkerIcon::Ring,
            color: Color::Warning,
            tooltip: None,
        };
        let themes = [xm_theme::Theme::dark(), xm_theme::Theme::light()];
        let [dark, light] = themes.map(|theme| {
            let color = theme.colors.notification_warning;
            let drawn = |ghost| icon(&ring, ghost, &theme.colors).style().border_color;
            assert_eq!(drawn(false), Some(color));
            assert_eq!(drawn(true), Some(color.opacity(0.4)));
            color
        });
        assert_ne!(dark, light);
    }

    #[test]
    fn markers_follow_lines_put_in_and_taken_out_above() {
        assert_eq!(lines_after(TEXT, &[0, 2], 3..3, "\nnew"), [0, 3]);
        assert_eq!(lines_after(TEXT, &[0, 2, 3], 0..4, ""), [0, 1, 2]);
        // A line break at the very start of the line pushes it down, marker and all.
        assert_eq!(lines_after(TEXT, &[1, 2], 4..4, "new\n"), [2, 3]);
    }

    #[test]
    fn markers_stay_when_their_line_is_edited() {
        assert_eq!(lines_after(TEXT, &[1], 4..4, "x"), [1]);
        assert_eq!(lines_after(TEXT, &[1], 5..7, "wenty"), [1]);
        // Splitting the line leaves the marker on its first half, and what is typed
        // below does not move it.
        assert_eq!(lines_after(TEXT, &[1, 2], 6..6, "\n"), [1, 3]);
        assert_eq!(lines_after(TEXT, &[1], 9..11, "a\nb\nc"), [1]);
    }

    #[test]
    fn a_marker_of_a_deleted_line_goes_to_the_joined_line() {
        // The whole line with its line break: the next one takes its place.
        assert_eq!(lines_after(TEXT, &[1, 2], 4..8, ""), [1, 1]);
        // From inside the line above to inside the line below.
        assert_eq!(lines_after(TEXT, &[1, 2, 3], 2..9, ""), [0, 0, 1]);
        // Backspace at the start of the line joins it to the one above.
        assert_eq!(lines_after(TEXT, &[2, 3], 7..8, ""), [1, 2]);
        // Everything replaced.
        assert_eq!(lines_after(TEXT, &[0, 3], 0..15, "x"), [0, 0]);
    }

    #[gpui::test]
    fn any_row_of_a_wrapped_line_is_that_line_in_the_gutter(cx: &mut gpui::TestAppContext) {
        use gpui::{Modifiers, point};
        use std::{cell::RefCell, rc::Rc};

        let long = "word ".repeat(300);
        let (editor, cx) = crate::editor::tests::open_editor(&format!("{long}\nend"), cx);
        crate::editor::tests::click_in_the_editor(cx);
        cx.simulate_keystrokes("alt-z");
        let clicked = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let clicked = clicked.clone();
            let listen = move |_, event: &EditorEvent, _: &mut gpui::App| {
                if let EditorEvent::GutterClicked(place) = event {
                    clicked.borrow_mut().push(place.line);
                }
            };
            cx.subscribe(&editor, listen).detach();
        });
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        document.update(cx, |document, cx| {
            let look = MarkerLook {
                icon: MarkerIcon::Ring,
                color: Color::Text,
                tooltip: None,
            };
            document.set_gutter_ghost(OWNER, Some(look), cx);
        });
        cx.run_until_parked();
        let (origin, gutter, rows) = editor.read_with(cx, |editor, _| {
            (
                editor.text_origin,
                editor.gutter_width,
                editor.rows.rows_of(0),
            )
        });
        assert!(rows > 2);
        // Its first row, its last, the row of the line after it, and below the text.
        for row in [0, rows - 1, rows, rows + 1] {
            let down = LINE_HEIGHT * (row as f32 + 0.5);
            let position = origin + point(LANE_WIDTH * 0.5 - gutter, down);
            cx.simulate_click(position, Modifiers::default());
        }
        assert_eq!(*clicked.borrow(), [0, 0, 1]);
    }

    #[gpui::test]
    fn the_gutter_has_lanes_while_used_and_says_what_the_pointer_does(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{Modifiers, point};
        use std::{cell::RefCell, rc::Rc};

        let (editor, cx) = crate::editor::tests::open_editor(TEXT, cx);
        let heard = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let heard = heard.clone();
            let listen = move |_, event: &EditorEvent, _: &mut gpui::App| {
                heard.borrow_mut().push(event.clone());
            };
            cx.subscribe(&editor, listen).detach();
        });
        let look = |icon| MarkerLook {
            icon,
            color: Color::Text,
            tooltip: Some("a marker".into()),
        };
        let second = MarkerOwner {
            order: 1,
            name: "second".into(),
        };
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let width = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.gutter_width)
        };
        let plain = width(cx);
        document.update(cx, |document, cx| {
            let marker = GutterMarker {
                line: 2,
                // A glyph can be made at run time.
                look: look(MarkerIcon::Glyph(format!("{}", 7).into())),
            };
            document.set_gutter_markers(second.clone(), vec![marker], cx);
            document.set_gutter_ghost(OWNER, Some(look(MarkerIcon::Ring)), cx);
        });
        assert_eq!(width(cx), plain + LANE_WIDTH * 2.0);

        // The pointer and a click on the second lane of the third line, then on the first
        // lane of the second line, where there is only the ghost.
        let at = |lane: f32, line: f32, cx: &mut gpui::VisualTestContext| {
            let editor =
                editor.read_with(cx, |editor, _| (editor.text_origin, editor.gutter_width));
            editor.0 + point(LANE_WIDTH * lane - editor.1, LINE_HEIGHT * line)
        };
        for (lane, line) in [(1.5, 2.5), (0.5, 1.5)] {
            let position = at(lane, line, cx);
            cx.simulate_mouse_move(position, None, Modifiers::default());
            cx.simulate_click(position, Modifiers::default());
        }
        // The right button there asks for the place's menu.
        let position = at(0.5, 1.5, cx);
        cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
        let place = |owner, line| GutterPlace { owner, line };
        let (on_marker, on_ghost) = (place(second.clone(), 2), place(OWNER, 1));
        let expected = [
            EditorEvent::GutterHovered(Some(on_marker.clone())),
            EditorEvent::GutterClicked(on_marker),
            EditorEvent::GutterHovered(Some(on_ghost.clone())),
            EditorEvent::GutterClicked(on_ghost.clone()),
            EditorEvent::GutterMenuRequested(on_ghost),
        ];
        assert_eq!(*heard.borrow(), expected);

        // The marker follows what is typed above it, and an undo.
        let line = |cx: &mut gpui::VisualTestContext| {
            document.read_with(cx, |document, _| {
                document.gutter_markers(second.clone())[0].line
            })
        };
        document.update(cx, |document, cx| document.replace(&[(0..0, "a\nb\n")], cx));
        assert_eq!(line(cx), 4);
        document.update(cx, |document, cx| document.undo(cx));
        assert_eq!(line(cx), 2);

        // Without markers or a ghost the gutter is as it was.
        document.update(cx, |document, cx| {
            document.set_gutter_markers(second, Vec::new(), cx);
            document.set_gutter_ghost(OWNER, None, cx);
        });
        assert_eq!(width(cx), plain);
    }

    #[test]
    fn a_lane_is_there_while_it_has_markers_or_a_ghost() {
        let look = MarkerLook {
            icon: MarkerIcon::Ring,
            color: Color::Text,
            tooltip: None,
        };
        let mut markers = GutterMarkers::default();
        markers.update(OWNER, |lane| lane.ghost = Some(look));
        assert_eq!(markers.owners().collect::<Vec<_>>(), [&OWNER]);
        markers.update(OWNER, |lane| lane.ghost = None);
        assert!(markers.is_empty());
    }
}
