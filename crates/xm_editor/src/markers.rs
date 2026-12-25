//! Gutter markers: small icons next to the line numbers, such as a breakpoint's dot.
//!
//! The editor does not know what a marker means. A feature, its *owner*, gives the document
//! the markers it wants on which lines ([`Document::set_gutter_markers`]), and the editors
//! showing the document draw them in the gutter, where the owner says ([`MarkerLane`]): in the
//! first lane, which is always there, in one of its own while it uses it, or after the line
//! numbers, in the fold column. The markers belong to the document: they follow its text as
//! it is edited, and the owner reads back where they are now
//! ([`Document::gutter_markers`]).
//!
//! What the pointer does in the gutter is told to whoever listens to the editor, with the
//! owner of the lane and the line: [`EditorEvent::GutterClicked`],
//! [`EditorEvent::GutterMenuRequested`] (the right button) and
//! [`EditorEvent::GutterHovered`]. An owner can also give a *ghost*, drawn faded on the line
//! of its lane the pointer is over when that line has no marker: what a click would put
//! there.

use std::collections::{BTreeMap, HashMap};

use gpui::{Context, Div, MouseDownEvent, MouseMoveEvent, Pixels, SharedString, Stateful};
use gpui::{MouseButton, PathBuilder, Window, canvas, div, point, prelude::*, px};
use xm_text::{Buffer, Point};
use xm_theme::{Color, ThemeColors};

use crate::document::{Change, Document, DocumentEvent};
use crate::editor::{Editor, EditorEvent};
use crate::folding::FOLD_COLUMN;

/// Width of one lane of the gutter.
pub(crate) const LANE_WIDTH: Pixels = px(16.0);

/// The empty space before the first lane, so that a marker is not against the border.
const LANES_MARGIN: Pixels = px(6.0);

/// How big a marker is alone, and when one is drawn over another: the one under is bigger,
/// so that it is seen around the one over it.
const ICON_SIZE: Pixels = px(9.0);
const UNDER_SIZE: Pixels = px(14.0);
const OVER_SIZE: Pixels = px(7.0);

/// Where in the gutter the markers of an owner are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MarkerLane {
    /// In the first lane, with those of the other owners that have it, drawn one over
    /// another. It is always there, so nothing moves when a marker comes or goes. What the
    /// pointer does there is told as the first owner's.
    First,
    /// In a lane of their own, which is there while it has markers or a ghost.
    Own,
    /// Between the line numbers and the text, where the chevrons that fold are: it is always
    /// there, so nothing moves. A chevron is drawn instead of a marker.
    FoldColumn,
}

/// A feature that puts markers in the gutter. Lanes are drawn from left to right in the
/// order of their owners, and in the one they share, from the bottom up: by `order`, then by
/// `name`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarkerOwner {
    pub order: u8,
    pub lane: MarkerLane,
    pub name: SharedString,
}

impl MarkerOwner {
    /// Whether the markers of both are in one lane.
    fn same_lane(&self, other: &Self) -> bool {
        let first = |owner: &Self| owner.lane == MarkerLane::First;
        self == other || first(self) && first(other)
    }
}

/// The shape of a marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkerIcon {
    Dot,
    Ring,
    /// An arrow head to the right, whose middle is that of its place: solid, or its outline.
    Arrow,
    ArrowOutline,
    /// A character drawn in the editor's font, like `✦`.
    Glyph(SharedString),
}

/// How a marker looks. The colour is the owner's to choose, and follows the theme.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerLook {
    pub icon: MarkerIcon,
    pub color: Color,
    /// Shown next to the marker while the pointer is on it.
    pub tooltip: Option<SharedString>,
    /// Behind the whole of its line, to the right side of the editor, for one that says
    /// something of the line itself. It should let through what is behind.
    pub line_background: Option<Color>,
}

/// A marker on a line (the first line is 0).
#[derive(Clone, Debug, PartialEq)]
pub struct GutterMarker {
    pub line: usize,
    pub look: MarkerLook,
}

/// A lane of the gutter, on a line: what a click or the pointer was on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GutterPlace {
    pub owner: MarkerOwner,
    pub line: usize,
}

#[derive(Default)]
struct Lane {
    /// In the order they were given, by which their owner can know them.
    markers: Vec<GutterMarker>,
    /// Whether that is by line.
    by_line: bool,
    ghost: Option<MarkerLook>,
}

impl Lane {
    /// The markers of a line. Found quickly where they were given by line, as whoever has a
    /// great many does: following an edit leaves them so.
    fn of_line(&self, line: usize) -> impl Iterator<Item = &GutterMarker> {
        let range = match self.by_line {
            true => {
                let start = self.markers.partition_point(|marker| marker.line < line);
                start..self.markers.partition_point(|marker| marker.line <= line)
            }
            false => 0..self.markers.len(),
        };
        let markers = self.markers[range].iter();
        markers.filter(move |marker| marker.line == line)
    }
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

    /// The lanes left of the line numbers, from left to right, each with the owners that
    /// have it: the first one, which can have none, and those of one owner.
    fn columns(&self) -> Vec<Vec<(&MarkerOwner, &Lane)>> {
        let mut columns = vec![Vec::new()];
        for (owner, lane) in &self.lanes {
            match owner.lane {
                MarkerLane::First => columns[0].push((owner, lane)),
                MarkerLane::Own => columns.push(vec![(owner, lane)]),
                MarkerLane::FoldColumn => {}
            }
        }
        columns
    }

    /// The marker of `line` in the fold column, and its owner.
    fn in_fold_column(&self, line: usize) -> Option<(&MarkerOwner, &MarkerLook)> {
        let mut lanes = self.lanes.iter();
        lanes.find_map(|(owner, lane)| {
            let is_there = owner.lane == MarkerLane::FoldColumn;
            let marker = is_there.then(|| lane.of_line(line).next()).flatten()?;
            Some((owner, &marker.look))
        })
    }

    /// What is behind the whole of `line`: what the first owner that says so wants.
    pub(crate) fn line_background(&self, line: usize) -> Option<Color> {
        let mut markers = self.lanes.values().flat_map(|lane| lane.of_line(line));
        markers.find_map(|marker| marker.look.line_background)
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
        let by_line = markers.is_sorted_by_key(|marker| marker.line);
        self.markers.update(owner, |lane| {
            (lane.markers, lane.by_line) = (markers, by_line);
        });
        cx.emit(DocumentEvent::MarkersChanged);
    }

    /// What `owner` has drawn under the pointer, if anything.
    pub fn gutter_ghost(&self, owner: MarkerOwner) -> Option<&MarkerLook> {
        self.markers.lanes.get(&owner)?.ghost.as_ref()
    }

    /// What to draw, faded, on the line of `owner`'s lane the pointer is over when it has
    /// no marker. With a ghost a lane of its own is there even without markers.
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

/// An arrow head to the right in a square of `size`, with its middle, which is a third of
/// the way from its back to its tip, in that of the square. With a `rim`, on that colour, which
/// goes round it.
pub(crate) fn arrow(
    size: Pixels,
    color: gpui::Hsla,
    outline: bool,
    rim: Option<gpui::Hsla>,
) -> impl IntoElement {
    let paint = move |bounds: gpui::Bounds<Pixels>, _, window: &mut Window, _: &mut gpui::App| {
        let (middle, width) = (bounds.center(), size * 0.9);
        let back = middle.x - width / 3.0;
        let mut draw = |mut path: PathBuilder, color| {
            path.move_to(point(back, middle.y - size / 2.0));
            path.line_to(point(middle.x + width * 2.0 / 3.0, middle.y));
            path.line_to(point(back, middle.y + size / 2.0));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        };
        if let Some(rim) = rim {
            draw(PathBuilder::stroke(px(2.0)), rim);
            draw(PathBuilder::fill(), rim);
        }
        match outline {
            true => draw(PathBuilder::stroke(px(1.0)), color),
            false => draw(PathBuilder::fill(), color),
        }
    };
    canvas(|_, _, _| (), paint).size(size).flex_none()
}

/// `size` is how big a dot is: 9 pixels, but for markers drawn one over another.
fn icon(look: &MarkerLook, ghost: bool, size: Pixels, colors: &ThemeColors) -> Div {
    let color = look.color.resolve(colors);
    let color = if ghost { color.opacity(0.4) } else { color };
    let shape = div().size(size).flex_none().rounded_full();
    // Over another marker, whose colour may be close to its own.
    let rim = (size == OVER_SIZE).then_some(colors.editor_background);
    match &look.icon {
        MarkerIcon::Dot => shape.bg(color),
        MarkerIcon::Ring => shape.border_1().border_color(color),
        MarkerIcon::Arrow => div().child(arrow(size, color, false, rim)),
        MarkerIcon::ArrowOutline => div().child(arrow(size, color, true, rim)),
        MarkerIcon::Glyph(glyph) => {
            let glyph = div().text_color(color).child(glyph.clone());
            // Alone it is as big as the text.
            glyph.when(size != ICON_SIZE, |glyph| glyph.text_size(size * 1.2))
        }
    }
}

impl Editor {
    /// How wide the lanes left of the line numbers are, with the margin before them.
    pub(crate) fn lanes_width(&self, cx: &Context<Self>) -> Pixels {
        LANES_MARGIN + LANE_WIDTH * self.document().read(cx).markers.columns().len() as f32
    }

    /// The owner and line of what is at a point of the window, over the gutter: that of the
    /// lane there, or in the fold column, that of the marker drawn there.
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
        let columns = markers.columns();
        // The margin before the lanes is the first one's.
        let lane = ((x - LANES_MARGIN).max(px(0.0)) / LANE_WIDTH) as usize;
        let owner = if let Some(column) = columns.get(lane) {
            column.first()?.0
        } else if x < self.gutter_width - FOLD_COLUMN {
            return None;
        } else {
            let (owner, _) = markers.in_fold_column(line)?;
            let chevron = self.chevron_of(line, &self.foldable_lines());
            chevron.is_none().then_some(owner)?
        };
        let owner = owner.clone();
        Some(GutterPlace { owner, line })
    }

    /// The pointer is on `place` of the gutter, or on none.
    pub(crate) fn set_gutter_hover(&mut self, place: Option<GutterPlace>, cx: &mut Context<Self>) {
        if place != self.gutter_hover {
            self.gutter_hover = place.clone();
            cx.emit(EditorEvent::GutterHovered(place));
            cx.notify();
        }
    }

    /// The lanes for `rows`, the rows that are drawn: the line each is of and whether
    /// it is the line's first, which is the one that has its markers.
    pub(crate) fn render_markers(&self, rows: &[(usize, bool)], cx: &Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let visible = self.visible_lines();
        let columns = self.document().read(cx).markers.columns();
        let columns = columns.into_iter().map(|column| {
            // Only the markers on screen, and the first of each line.
            let lanes = column.into_iter().map(|(owner, lane)| {
                let mut on_line = HashMap::new();
                let markers = lane.markers.iter();
                for marker in markers.filter(|it| visible.contains(&it.line)).rev() {
                    on_line.insert(marker.line, &marker.look);
                }
                (owner, lane, on_line)
            });
            let lanes: Vec<_> = lanes.collect();
            let cells = rows.iter().map(|&(line, first)| {
                let shown = lanes.iter().filter_map(|(owner, lane, on_line)| {
                    let marker = on_line.get(&line).copied();
                    let pointed = self.pointed_in_gutter(owner, line);
                    let ghost = lane.ghost.as_ref().filter(|_| pointed);
                    let look = marker.or(ghost).filter(|_| first)?;
                    Some((look, marker.is_none()))
                });
                let shown: Vec<_> = shown.collect();
                let last = shown.len().saturating_sub(1);
                let shown = shown.iter().enumerate().map(|(index, &(look, ghost))| {
                    let size = match index {
                        _ if last == 0 => ICON_SIZE,
                        _ if index == last => OVER_SIZE,
                        _ => UNDER_SIZE,
                    };
                    // One over another, in the middle of the cell.
                    let place = div().absolute().inset_0().flex();
                    let place = place.items_center().justify_center();
                    place.child(icon(look, ghost, size, &colors))
                });
                let cell = div().relative().h(self.options.line_height);
                cell.children(shown.collect::<Vec<_>>())
            });
            let cells: Vec<_> = cells.collect();
            div().w(LANE_WIDTH).flex_none().children(cells)
        });
        div()
            .flex()
            .flex_none()
            .pl(LANES_MARGIN)
            .children(columns.collect::<Vec<_>>())
    }

    /// Whether the pointer is on `line` where the gutter is `owner`'s.
    fn pointed_in_gutter(&self, owner: &MarkerOwner, line: usize) -> bool {
        let hover = self.gutter_hover.as_ref();
        hover.is_some_and(|place| place.owner == *owner && place.line == line)
    }

    /// The marker to draw in the fold column of `line`, if there is one.
    pub(crate) fn fold_column_marker(&self, line: usize, cx: &Context<Self>) -> Option<Div> {
        let (_, look) = self.document().read(cx).markers.in_fold_column(line)?;
        Some(icon(look, false, ICON_SIZE, &xm_theme::colors(cx)))
    }

    /// What is said of what the pointer is on in the gutter, the marker drawn on top first,
    /// and the line it is on.
    pub(crate) fn gutter_tooltip(&self, cx: &Context<Self>) -> Option<(usize, SharedString)> {
        let place = self.gutter_hover.as_ref()?;
        let markers = &self.document().read(cx).markers;
        let lanes = markers.lanes.iter().rev();
        let lanes = lanes.filter(|(owner, _)| owner.same_lane(&place.owner));
        let said = lanes.filter_map(|(owner, lane)| {
            let marker = lane.markers.iter().find(|it| it.line == place.line);
            let ghost = lane.ghost.as_ref().filter(|_| *owner == place.owner);
            marker.map(|it| &it.look).or(ghost)?.tooltip.clone()
        });
        let said: Vec<_> = said.collect();
        (!said.is_empty()).then(|| (place.line, said.join("\n").into()))
    }

    /// Has `gutter` tell what the pointer does in it.
    pub(crate) fn follow_gutter_pointer(
        gutter: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let moved =
            |editor: &mut Self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>| {
                editor.set_gutter_hover(editor.gutter_place(event.position, cx), cx);
            };
        let over = |editor: &mut Self, over: &bool, _: &mut Window, cx: &mut Context<Self>| {
            editor.set_gutter_pointed(*over, cx);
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
        gutter
            .on_mouse_move(cx.listener(moved))
            .on_hover(cx.listener(over))
            .on_mouse_down(MouseButton::Left, cx.listener(pressed))
            .on_mouse_down(MouseButton::Right, cx.listener(menu))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::LINE_HEIGHT;

    const OWNER: MarkerOwner = MarkerOwner {
        order: 0,
        lane: MarkerLane::First,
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
            line_background: None,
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
            line_background: None,
        };
        let themes = [xm_theme::Theme::dark(), xm_theme::Theme::light()];
        let [dark, light] = themes.map(|theme| {
            let color = theme.colors.notification_warning;
            let drawn = |ghost| {
                icon(&ring, ghost, ICON_SIZE, &theme.colors)
                    .style()
                    .border_color
            };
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

    /// Whoever gave markers knows which is which by their order, also after an edit.
    #[gpui::test]
    fn markers_stay_in_the_order_they_were_given(cx: &mut gpui::TestAppContext) {
        let (editor, cx) = crate::editor::tests::open_editor("one\ntwo\nthree", cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        for given in [[2, 0], [0, 2]] {
            let marker = |line| GutterMarker {
                line,
                look: MarkerLook {
                    icon: MarkerIcon::Dot,
                    color: Color::Text,
                    tooltip: None,
                    line_background: Some(Color::Rgba(given[0] as u32)),
                },
            };
            document.update(cx, |document, cx| {
                document.set_gutter_markers(OWNER, given.map(marker).to_vec(), cx);
                document.replace(&[(4..4, "new\n")], cx);
                let lines = document.gutter_markers(OWNER).iter().map(|it| it.line);
                let expected = given.map(|line| if line == 2 { 3 } else { 0 });
                assert_eq!(lines.collect::<Vec<_>>(), expected);
                let has = |line| document.markers.line_background(line).is_some();
                assert_eq!([0, 1, 2, 3].map(has), [true, false, false, true]);
                document.undo(cx);
            });
        }
    }

    #[gpui::test]
    fn any_row_of_a_wrapped_line_is_that_line_in_the_gutter(cx: &mut gpui::TestAppContext) {
        use gpui::Modifiers;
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
                line_background: None,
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
        use gpui::Modifiers;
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
            line_background: None,
        };
        let second = MarkerOwner {
            order: 1,
            lane: MarkerLane::Own,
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
        // One more: the first is always there.
        assert_eq!(width(cx), plain + LANE_WIDTH);

        // The pointer and a click on the second lane of the third line, then on the first
        // lane of the second line, where there is only the ghost.
        let at = |lane: f32, line: f32, cx: &mut gpui::VisualTestContext| {
            let editor =
                editor.read_with(cx, |editor, _| (editor.text_origin, editor.gutter_width));
            let right = LANES_MARGIN + LANE_WIDTH * lane - editor.1;
            editor.0 + point(right, LINE_HEIGHT * line)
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

    #[gpui::test]
    fn a_marker_can_have_the_whole_line_on_a_background(cx: &mut gpui::TestAppContext) {
        use crate::TextAbove;
        use crate::decorations::DecorationOwner;

        let long = format!("one\n{}\ntri", "two ".repeat(200));
        let (editor, cx) = crate::editor::tests::open_editor(&long, cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        // The rows with a background, from the top; each is as wide as the text's column.
        let rows = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            let (at, size, high) = editor.read_with(cx, |editor, _| {
                let high = editor.options.line_height;
                (editor.text_origin, editor.text_area, high)
            });
            let rows = editor.read_with(cx, |editor, _| editor.drawn_backgrounds.borrow().clone());
            for row in &rows {
                let name = format!("line-background-{row}").leak();
                let bounds = cx.debug_bounds(name).unwrap();
                assert_eq!((bounds.left(), bounds.size.width), (at.x, size.width));
                assert_eq!(bounds.top(), at.y + high * *row as f32);
            }
            rows
        };
        let set = |lines: &[usize], cx: &mut gpui::VisualTestContext| {
            let marker = |&line| GutterMarker {
                line,
                look: MarkerLook {
                    line_background: Some(Color::Warning),
                    ..saying("here")
                },
            };
            let markers = lines.iter().map(marker).collect();
            document.update(cx, |document, cx| {
                document.set_gutter_markers(OWNER, markers, cx);
            });
        };
        assert_eq!(rows(cx), [0; 0]);
        set(&[1], cx);
        assert_eq!(rows(cx), [1]);
        // It does not go with the text scrolled across, and follows what is typed above.
        editor.update(cx, |editor, cx| {
            editor.scroll.x = 200.0;
            cx.notify();
        });
        assert_eq!(rows(cx), [1]);
        document.update(cx, |document, cx| document.replace(&[(0..0, "new\n")], cx));
        assert_eq!(rows(cx), [2]);
        document.update(cx, |document, cx| document.undo(cx));
        // The row of what is put above the line is not of it.
        document.update(cx, |document, cx| {
            let owner = DecorationOwner {
                order: 0,
                name: "lenses".into(),
            };
            let text = TextAbove {
                line: 1,
                text: "Run".into(),
                action: None,
            };
            document.set_texts_above(owner, vec![text], cx);
        });
        assert_eq!(rows(cx), [2]);
        // All the rows of a wrapped line have it.
        editor.update(cx, |editor, cx| editor.toggle_word_wrap(cx));
        let wrapped = rows(cx);
        assert!(wrapped.len() > 2, "{wrapped:?}");
        assert_eq!(wrapped, (2..2 + wrapped.len()).collect::<Vec<_>>());
        set(&[], cx);
        assert_eq!(rows(cx), [0; 0]);

        // A range of the text can too, for each line it is on, empty ones among them.
        document.update(cx, |document, cx| {
            let owner = DecorationOwner {
                order: 0,
                name: "lenses".into(),
            };
            document.set_texts_above(owner.clone(), Vec::new(), cx);
            let all = document.buffer().len();
            document.replace(&[(0..all, "one\n\ntwo\nthree\nfour")], cx);
            let behind = |range| crate::RangeDecoration {
                range,
                style: crate::RangeStyle {
                    line_background: Some(Color::Warning),
                    ..Default::default()
                },
                hover: None,
            };
            // To the end of a line, with how it ends: the next is not of it.
            document.set_range_decorations(owner, vec![behind(4..9), behind(16..17)], cx);
        });
        assert_eq!(rows(cx), [1, 2, 4]);
        // What is written inside it is of it.
        document.update(cx, |document, cx| document.replace(&[(5..5, "new\n")], cx));
        assert_eq!(rows(cx), [1, 2, 3, 5]);
    }

    fn saying(text: &'static str) -> MarkerLook {
        MarkerLook {
            icon: MarkerIcon::Ring,
            color: Color::Text,
            tooltip: Some(text.into()),
            line_background: None,
        }
    }

    #[gpui::test]
    fn the_first_lane_is_always_there_and_shared_and_the_fold_column_takes_no_space(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::Modifiers;

        let (editor, cx) = crate::editor::tests::open_editor("a {\n    b\n}\nc\n", cx);
        let document = editor.read_with(cx, |editor, _| editor.document().clone());
        let over = MarkerOwner {
            name: "test-over".into(),
            ..OWNER
        };
        let fix = MarkerOwner {
            lane: MarkerLane::FoldColumn,
            ..OWNER
        };
        let marker = |line, text| GutterMarker {
            line,
            look: saying(text),
        };
        cx.run_until_parked();
        let width = editor.read_with(cx, |editor, _| editor.gutter_width);
        // Moves the pointer to the middle of a line, `right` from the gutter's left side.
        // What is under it: the owner and what is said.
        let point_at = |right: Pixels, line: usize, cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            let position = editor.read_with(cx, |editor, _| {
                let down = LINE_HEIGHT * (line as f32 + 0.5);
                editor.text_origin + point(right - editor.gutter_width, down)
            });
            cx.simulate_mouse_move(position, None, Modifiers::default());
            cx.run_until_parked();
            editor.update(cx, |editor, cx| {
                let owner = editor.gutter_hover.clone().map(|place| place.owner);
                let said = editor.gutter_tooltip(cx).map(|it| it.1.to_string());
                (owner, said)
            })
        };
        let said = |text: &str| Some(text.to_string());
        let (in_lane, in_fold) = (LANES_MARGIN + LANE_WIDTH / 2.0, width - FOLD_COLUMN / 2.0);
        // Nobody has the lane.
        assert_eq!(point_at(in_lane, 1, cx), (None, None));
        document.update(cx, |document, cx| {
            document.set_gutter_ghost(OWNER, Some(saying("add")), cx);
        });
        assert_eq!(point_at(in_lane, 1, cx), (Some(OWNER), said("add")));
        // The margin before the lane is part of it; the number and the fold column are not.
        assert_eq!(point_at(px(1.0), 1, cx), (Some(OWNER), said("add")));
        let on_number = LANES_MARGIN + LANE_WIDTH + px(2.0);
        assert_eq!(point_at(on_number, 1, cx), (None, None));
        assert_eq!(point_at(in_fold, 3, cx), (None, None));
        // A marker in the fold column; a chevron is over it.
        document.update(cx, |document, cx| {
            let markers = vec![marker(0, "fix"), marker(3, "fix")];
            document.set_gutter_markers(fix.clone(), markers, cx);
        });
        assert_eq!(point_at(in_fold, 3, cx), (Some(fix), said("fix")));
        assert_eq!(point_at(in_fold, 0, cx), (None, None));
        // Two on one line of the first lane: both are said, the one on top first, and the
        // lane is the first owner's.
        document.update(cx, |document, cx| {
            document.set_gutter_markers(OWNER, vec![marker(1, "under")], cx);
            document.set_gutter_markers(over, vec![marker(1, "over")], cx);
        });
        assert_eq!(point_at(in_lane, 1, cx), (Some(OWNER), said("over\nunder")));
        // None of it moved the text.
        assert_eq!(editor.read_with(cx, |it, _| it.gutter_width), width);
    }
}
