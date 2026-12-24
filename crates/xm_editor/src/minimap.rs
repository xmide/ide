//! The minimap: the text drawn small in a column at the right, between it and the scroll
//! bar, to see the shape of the whole file and where in it the editor is.
//!
//! Each row of the editor (a wrapped line has several, a folded line none) is two pixels
//! of the map, and each character one: its text is drawn as blocks, a block for each run
//! of characters of one colour, in the colours of its syntax. A *band* lies over the rows
//! the editor shows. A file with more rows than fit in the column is scrolled in the map
//! in step with the editor, so the band is always in it; a click goes to that place, and
//! dragging the band scrolls. The rows the scroll bar marks (problems, the matches of
//! Find) have their colour across the map.
//!
//! Only the rows that fit are worked out, whatever the size of the file, and they are
//! kept until the text, its colours, its rows or the part of it the map shows change.

use std::ops::Range;

use gpui::{
    Bounds, Context, DispatchPhase, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Stateful, Window, canvas, div, fill, point, prelude::*, px, size,
};
use xm_text::{HighlightSpan, Point, SyntaxKind};

use crate::editor::Editor;
use crate::scrollbar::EDITOR_GROUP;
use crate::wrap::{columns_of_row, line_breaks};

/// How wide the map is: a character of the text is a pixel of it.
pub(crate) const MAP_WIDTH: Pixels = px(80.0);
/// How high a row is in the map.
const ROW: f32 = 2.0;
/// How high the block of a row is: the rest is the gap to the next.
const BLOCK: f32 = 1.5;
/// How much of its colour a mark has behind the text of its row.
const MARK_OPACITY: f32 = 0.45;

/// Which rows of the text the map shows, and where its band is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MapView {
    /// The rows the text has.
    pub rows: usize,
    /// How many rows fit in the map.
    pub fit: usize,
    /// How many rows the editor shows.
    pub in_sight: f32,
    /// How far the editor is scrolled, in rows: the last can be at the top.
    pub scrolled: f32,
}

impl MapView {
    /// How far the editor is scrolled of all it can be: from 0 to 1.
    fn fraction(&self) -> f32 {
        match self.rows > 1 {
            true => (self.scrolled / (self.rows - 1) as f32).clamp(0.0, 1.0),
            false => 0.0,
        }
    }

    /// The first row the map shows, as far through those that do not fit as the editor
    /// is through the text.
    pub fn first(&self) -> f32 {
        self.fraction() * self.rows.saturating_sub(self.fit) as f32
    }

    /// The rows the map shows.
    pub fn shown(&self) -> Range<usize> {
        let first = self.first().floor() as usize;
        first..(first + self.fit + 1).min(self.rows)
    }

    /// Where the band begins, in pixels of the map, and how high it is.
    pub fn band(&self) -> (f32, f32) {
        ((self.scrolled - self.first()) * ROW, self.in_sight * ROW)
    }

    /// How far the band can go: it is at the end of this when the editor is at its end.
    fn travel(&self) -> f32 {
        (self.rows.min(self.fit).max(1) - 1) as f32 * ROW
    }

    /// How far the editor is scrolled, in rows, when the band begins at `top`.
    pub fn scrolled_at(&self, top: f32) -> f32 {
        match self.travel() > 0.0 {
            true => (top / self.travel()).clamp(0.0, 1.0) * (self.rows - 1) as f32,
            false => 0.0,
        }
    }

    /// The row of the text that is at `y` of the map.
    pub fn row_at(&self, y: f32) -> f32 {
        (self.first() + y / ROW).clamp(0.0, self.rows.saturating_sub(1) as f32)
    }
}

/// A block of the map: where it begins in its row and how wide it is, in cells, and what
/// its characters are, if the syntax says.
pub(crate) type Block = (u16, u16, Option<SyntaxKind>);

/// The blocks of the row that shows `columns` of `line`, a line that begins at
/// `line_start` of the text: a block for each run of characters, other than white space,
/// of the same kind in `spans`, which are those of the text in its order. Cut at `width`
/// cells; a tab goes to the next of its stops.
pub(crate) fn row_blocks(
    line: &str,
    line_start: usize,
    columns: Range<usize>,
    spans: &[HighlightSpan],
    tab_size: usize,
    width: usize,
) -> Vec<Block> {
    // The spans that reach this row.
    let from = spans.partition_point(|span| span.range.end <= line_start + columns.start);
    let mut spans = spans[from..].iter().peekable();
    let mut blocks: Vec<Block> = Vec::new();
    let mut cell = 0;
    let text = line.get(columns.clone()).unwrap_or_default();
    for (at, c) in text.char_indices() {
        if cell >= width {
            break;
        }
        let cells = match c {
            '\t' => tab_size.max(1) - cell % tab_size.max(1),
            _ => 1,
        };
        if !c.is_whitespace() {
            let offset = line_start + columns.start + at;
            while spans.peek().is_some_and(|span| span.range.end <= offset) {
                spans.next();
            }
            let kind = spans.peek().filter(|span| span.range.start <= offset);
            let kind = kind.map(|span| span.kind);
            match blocks.last_mut() {
                Some((start, len, of)) if *of == kind && (*start + *len) as usize == cell => {
                    *len += 1
                }
                _ => blocks.push((cell as u16, 1, kind)),
            }
        }
        cell += cells;
    }
    blocks
}

/// What the blocks that are kept were worked out for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MapKey {
    document: u64,
    highlights: u64,
    rows: (u64, Option<usize>, usize),
    shown: Range<usize>,
}

/// The blocks of the rows the map shows, as last worked out.
#[derive(Default)]
pub(crate) struct MapBlocks {
    key: Option<MapKey>,
    /// For each row shown, its blocks.
    rows: Vec<Vec<Block>>,
    /// How many times they were worked out, for the tests.
    #[cfg(test)]
    pub(crate) built: usize,
}

impl Editor {
    /// Whether the map is drawn: what the settings say, or what Toggle Minimap chose for
    /// this editor. Never in a text field.
    pub fn shows_minimap(&self) -> bool {
        !self.single_line && self.minimap_override.unwrap_or(self.options.minimap)
    }

    /// Draws the map in this editor, or no longer, whatever the settings say.
    pub fn toggle_minimap(&mut self, cx: &mut Context<Self>) {
        self.minimap_override = Some(!self.shows_minimap());
        cx.notify();
    }

    /// What the map shows now.
    pub(crate) fn map_view(&self) -> MapView {
        let line_height = f32::from(self.options.line_height);
        let height = f32::from(self.text_area.height);
        MapView {
            rows: self.rows.row_count(),
            fit: (height / ROW).floor() as usize,
            in_sight: height / line_height,
            scrolled: self.scroll.y / line_height,
        }
    }

    /// The blocks of the rows `shown`, worked out if they are not the ones kept.
    pub(crate) fn map_blocks(&mut self, shown: Range<usize>) -> &[Vec<Block>] {
        let key = MapKey {
            document: self.document_version,
            highlights: self.highlights_version,
            rows: self.rows_key,
            shown: shown.clone(),
        };
        if self.map_blocks.key.as_ref() != Some(&key) {
            let (tab_size, width) = (self.options.tab_size, f32::from(MAP_WIDTH) as usize);
            let mut rows = Vec::with_capacity(shown.len());
            // The line of the row before, with where it begins and where it breaks.
            let mut last: Option<(usize, String, usize, Vec<usize>)> = None;
            for row in shown {
                let (line, of_line) = self.rows.line_at(row);
                if self.rows.is_above(row) {
                    rows.push(Vec::new());
                    continue;
                }
                if last.as_ref().is_none_or(|(of, ..)| *of != line) {
                    let text = self.buffer.line_text(line).unwrap_or_default();
                    let start = self
                        .buffer
                        .point_to_offset(Point::new(line, 0))
                        .unwrap_or(0);
                    let breaks = match self.wrap_width {
                        Some(width) => line_breaks(&text, width, tab_size),
                        None => Vec::new(),
                    };
                    last = Some((line, text, start, breaks));
                }
                let Some((_, text, start, breaks)) = &last else {
                    continue;
                };
                let columns = columns_of_row(breaks, text.len(), of_line);
                let spans = self.highlights();
                rows.push(row_blocks(text, *start, columns, spans, tab_size, width));
            }
            self.map_blocks.rows = rows;
            self.map_blocks.key = Some(key);
            #[cfg(test)]
            {
                self.map_blocks.built += 1;
            }
        }
        &self.map_blocks.rows
    }

    /// The pointer is pressed on the map: on the band it takes hold of it, elsewhere the
    /// editor goes to that place, with it in the middle, and the band is held there.
    fn press_map(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let view = self.map_view();
        let at = f32::from(event.position.y - self.map_bounds.origin.y);
        let (top, height) = view.band();
        if !(top..top + height).contains(&at) {
            let row = view.row_at(at) - view.in_sight / 2.0;
            self.scroll_to_row(row, cx);
        }
        let (top, _) = self.map_view().band();
        self.map_held = Some(at - top);
        cx.notify();
    }

    /// The band is held and the pointer is at `y` of the window: the editor is scrolled
    /// to where that puts the band.
    fn drag_map(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(held) = self.map_held else {
            return;
        };
        let top = f32::from(y - self.map_bounds.origin.y) - held;
        let row = self.map_view().scrolled_at(top);
        self.scroll_to_row(row, cx);
    }

    /// Scrolls so that `row`, which can be between two, is at the top.
    fn scroll_to_row(&mut self, row: f32, cx: &mut Context<Self>) {
        let scroll =
            (row * f32::from(self.options.line_height)).clamp(0.0, self.scroll_limits.max_y);
        if scroll != self.scroll.y {
            self.scroll.y = scroll;
            self.hide_hover(cx);
            self.hide_completions(cx);
            cx.notify();
        }
    }

    /// The map, as high as the editor.
    pub(crate) fn render_minimap(&mut self, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let colors = xm_theme::colors(cx);
        let view = self.map_view();
        let shown = view.shown();
        // What of the first row shown is above the map.
        let above = (view.first() - shown.start as f32) * ROW;
        let plain = colors.editor_foreground.opacity(0.45);
        let color = |kind: Option<SyntaxKind>| -> Hsla {
            kind.map_or(plain, |kind| colors.syntax.color(kind).opacity(0.75))
        };
        let blocks: Vec<(f32, f32, f32, Hsla)> = self
            .map_blocks(shown)
            .iter()
            .enumerate()
            .flat_map(|(row, blocks)| {
                let y = row as f32 * ROW - above;
                let block =
                    move |(start, len, kind): &Block| (*start as f32, y, *len as f32, color(*kind));
                blocks.iter().map(block)
            })
            .collect();
        // What the scroll bar marks is marked here too, across the rows the map shows:
        // behind their text, which is still seen.
        let shown = view.shown();
        let marks = self.bar_marks(cx).into_iter();
        let marks: Vec<_> = marks.filter(|mark| shown.contains(&mark.row)).collect();
        #[cfg(test)]
        {
            let drawn = marks.iter().map(|mark| (mark.row, mark.is_match));
            *self.drawn_map_marks.borrow_mut() = drawn.collect();
        }
        let marks: Vec<(f32, Hsla)> = marks
            .iter()
            .map(|mark| {
                let y = (mark.row - shown.start) as f32 * ROW - above;
                (y, mark.color.opacity(MARK_OPACITY))
            })
            .collect();
        let editor = cx.entity();
        let held = self.map_held.is_some().then(|| cx.entity());
        let painted = canvas(
            move |bounds, _, cx| editor.update(cx, |editor, _| editor.map_bounds = bounds),
            move |bounds: Bounds<Pixels>, _, window, _| {
                for (y, color) in &marks {
                    let origin = bounds.origin + point(px(0.0), px(*y));
                    let quad = Bounds::new(origin, size(bounds.size.width, px(ROW)));
                    if quad.bottom() <= bounds.bottom() && quad.top() >= bounds.top() {
                        window.paint_quad(fill(quad, *color));
                    }
                }
                for (x, y, width, color) in &blocks {
                    let origin = bounds.origin + point(px(*x), px(*y));
                    let quad = Bounds::new(origin, size(px(*width), px(BLOCK)));
                    // Not past the map: its last row may be cut.
                    if quad.bottom() <= bounds.bottom() && quad.top() >= bounds.top() {
                        window.paint_quad(fill(quad, *color));
                    }
                }
                // While the band is held the pointer is followed over the whole window.
                let Some(editor) = held else { return };
                let released = editor.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        editor.update(cx, |editor, cx| editor.drag_map(event.position.y, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        released.update(cx, |editor, cx| {
                            editor.map_held = None;
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let (top, height) = view.band();
        let (faint, strong) = (
            colors.text_muted.opacity(0.1),
            colors.text_muted.opacity(0.2),
        );
        let band = div()
            .debug_selector(|| "minimap-band".into())
            .absolute()
            .top(px(top))
            .left_0()
            .w_full()
            .h(px(height))
            .bg(if self.map_held.is_some() {
                strong
            } else {
                faint
            })
            .group_hover(EDITOR_GROUP, |band| band.bg(strong));
        div()
            .id("minimap")
            .debug_selector(|| "minimap".into())
            .flex_none()
            .relative()
            .w(MAP_WIDTH)
            .h_full()
            .overflow_hidden()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_map))
            .child(painted)
            .child(band)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::editor::tests::open_editor;
    use crate::settings::LINE_HEIGHT;

    #[test]
    fn a_row_is_a_block_for_each_run_of_one_colour() {
        let line = "\tlet  x = \"é\"; // done";
        let at = |what: &str| {
            let start = 100 + line.find(what).unwrap();
            start..start + what.len()
        };
        let spans = [
            HighlightSpan::new(at("let"), SyntaxKind::Keyword),
            HighlightSpan::new(at("\"é\""), SyntaxKind::String),
            HighlightSpan::new(at("// done"), SyntaxKind::Comment),
        ];
        let blocks = row_blocks(line, 100, 0..line.len(), &spans, 4, 80);
        let expected = [
            // After the tab, which is four cells.
            (4, 3, Some(SyntaxKind::Keyword)),
            (9, 1, None),
            (11, 1, None),
            (13, 3, Some(SyntaxKind::String)),
            (16, 1, None),
            // The white space inside the comment parts it in two.
            (18, 2, Some(SyntaxKind::Comment)),
            (21, 4, Some(SyntaxKind::Comment)),
        ];
        assert_eq!(blocks, expected);
        // A row of a wrapped line shows its columns only, from the left; and it is cut.
        let from = line.find("//").unwrap();
        let blocks = row_blocks(line, 100, from..line.len(), &spans, 4, 4);
        assert_eq!(
            blocks,
            [
                (0, 2, Some(SyntaxKind::Comment)),
                (3, 1, Some(SyntaxKind::Comment))
            ]
        );
        assert!(row_blocks("   \t ", 0, 0..5, &[], 4, 80).is_empty());
    }

    #[test]
    fn the_map_follows_the_editor_through_a_text_that_does_not_fit() {
        // All of it fits: the map does not move, and the band is where the editor is.
        let short = MapView {
            rows: 100,
            fit: 300,
            in_sight: 30.0,
            scrolled: 20.0,
        };
        assert_eq!((short.first(), short.shown()), (0.0, 0..100));
        assert_eq!(short.band(), (40.0, 60.0));
        assert_eq!(short.row_at(50.0), 25.0);
        // The band at the end of its way is the editor at its end.
        assert_eq!(short.scrolled_at(198.0), 99.0);
        assert_eq!(short.scrolled_at(99.0), 49.5);

        // 1001 rows where 300 fit: half way through the text, the map is half way
        // through the 701 it cannot show, and the band half way down it.
        let long = MapView {
            rows: 1001,
            fit: 300,
            in_sight: 30.0,
            scrolled: 500.0,
        };
        assert_eq!((long.first(), long.shown()), (350.5, 350..651));
        assert_eq!(long.band(), (299.0, 60.0));
        assert_eq!(long.scrolled_at(299.0), 500.0);
        assert_eq!(long.row_at(0.0), 350.5);
        let end = MapView {
            scrolled: 1000.0,
            ..long
        };
        assert_eq!((end.first(), end.band().0), (701.0, 598.0));
        assert_eq!(end.shown(), 701..1001);
    }

    fn band(cx: &mut VisualTestContext) -> (Pixels, Pixels) {
        cx.run_until_parked();
        let band = cx.debug_bounds("minimap-band").expect("the band is drawn");
        (band.origin.y, band.size.height)
    }

    #[gpui::test]
    fn the_map_is_drawn_beside_the_text_and_scrolls_it(cx: &mut TestAppContext) {
        let text = "fn one() {\n\ttwo\n}\n".repeat(17_000);
        let (editor, cx) = open_editor(&text, cx);
        cx.run_until_parked();
        let map = cx.debug_bounds("minimap").expect("the map is drawn");
        let bar = cx.debug_bounds("scrollbar").unwrap();
        let text_area = editor.read_with(cx, |editor, _| (editor.text_origin, editor.text_area));
        assert_eq!(map.size.width, MAP_WIDTH);
        assert_eq!(text_area.0.x + text_area.1.width, map.origin.x);
        assert_eq!(map.origin.x + MAP_WIDTH, bar.origin.x);

        // Of a text of 51 001 rows, only those that fit are worked out, and once while
        // nothing changes.
        let built = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| {
                (editor.map_blocks.rows.len(), editor.map_blocks.built)
            })
        };
        let (rows, times) = built(cx);
        let fit = (f32::from(map.size.height) / ROW) as usize;
        assert_eq!(rows, fit + 1);
        editor.update(cx, |_, cx| cx.notify());
        editor.update(cx, |_, cx| cx.notify());
        assert_eq!(built(cx), (rows, times));
        let first = editor.read_with(cx, |editor, _| editor.map_blocks.rows[..3].to_vec());
        assert_eq!(first[0], [(0, 2, None), (3, 5, None), (9, 1, None)]);
        assert_eq!(first[1], [(4, 3, None)]);
        // The band is over what the editor shows. Pressed beside it, the editor goes
        // there; dragged to the end of the map, to the end of the text.
        let (top, height) = band(cx);
        let in_sight = text_area.1.height / LINE_HEIGHT;
        assert_eq!((top, height), (map.origin.y, px(in_sight * ROW)));
        let x = map.origin.x + px(10.0);
        let scroll = |cx: &mut VisualTestContext| editor.read_with(cx, |editor, _| editor.scroll.y);
        cx.simulate_mouse_down(
            point(x, map.origin.y + px(200.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        // The row that was pressed, the hundredth, is in the middle of what is in sight;
        // the map has moved with the editor, and the band is still in it.
        let view = editor.read_with(cx, |editor, _| editor.map_view());
        assert_eq!(view.scrolled + view.in_sight / 2.0, 100.0);
        let (top, _) = band(cx);
        assert!(
            top > map.origin.y && top < map.origin.y + px(10.0),
            "{top:?}"
        );
        cx.simulate_mouse_move(
            point(x, map.origin.y + px(5000.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        assert_eq!(scroll(cx), f32::from(LINE_HEIGHT) * 51_000.0);
        cx.simulate_mouse_up(
            point(x, map.origin.y),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.simulate_mouse_move(point(x, map.origin.y), None, Modifiers::default());
        assert_eq!(scroll(cx), f32::from(LINE_HEIGHT) * 51_000.0);

        // An edit, and the colours of the text, have them worked out again.
        let (_, before) = built(cx);
        editor.update(cx, |editor, cx| editor.replace_each(vec![(0..0, "x")], cx));
        let (_, after) = built(cx);
        assert_eq!(after, before + 1);
        editor.update(cx, |editor, cx| {
            let spans = vec![HighlightSpan::new(1..3, SyntaxKind::Keyword)];
            editor.set_highlights(spans, cx);
        });
        assert_eq!(built(cx).1, after + 1);

        // Turned off for this editor, the text has its width; and on again.
        cx.simulate_click(point(px(200.0), px(200.0)), Modifiers::default());
        cx.dispatch_action(crate::ToggleMinimap);
        cx.run_until_parked();
        editor.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let (shown, width) = editor.read_with(cx, |editor, _| {
            (editor.shows_minimap(), editor.text_area.width)
        });
        assert_eq!((shown, width), (false, text_area.1.width + MAP_WIDTH));
        cx.dispatch_action(crate::ToggleMinimap);
        assert!(editor.read_with(cx, |editor, _| editor.shows_minimap()));
    }

    #[gpui::test]
    fn a_long_text_takes_no_longer_to_map_than_a_short_one(cx: &mut TestAppContext) {
        // How long the rows that fit take to work out, in the middle of the text.
        let mut times = Vec::new();
        for lines in [900usize, 51_000] {
            let text = "fn one() {\n\ttwo\n}\n".repeat(lines / 3);
            let (editor, cx) = open_editor(&text, cx);
            cx.run_until_parked();
            let middle = lines / 2;
            let start = std::time::Instant::now();
            editor.update(cx, |editor, _| {
                // Two parts of the text in turn: neither is the one that is kept.
                for turn in 0..200 {
                    let first = middle - 300 * (turn % 2);
                    assert_eq!(editor.map_blocks(first..first + 300).len(), 300);
                }
            });
            times.push(start.elapsed());
        }
        // The same but for what the machine was doing meanwhile.
        assert!(times[1] < times[0] * 3, "{times:?}");
    }

    #[gpui::test]
    fn what_the_scroll_bar_marks_is_marked_on_the_map(cx: &mut TestAppContext) {
        let text = "one two\n".repeat(2_000);
        let (editor, cx) = open_editor(&text, cx);
        let marks = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            editor.read_with(cx, |editor, _| editor.drawn_map_marks.borrow().clone())
        };
        assert!(marks(cx).is_empty());
        // What is underlined, at its row; what is past the rows the map shows, not at all.
        editor.update(cx, |editor, cx| {
            let at = |line: usize| crate::Underline {
                range: line * 8..line * 8 + 3,
                color: gpui::red(),
            };
            editor.set_underlines(vec![at(3), at(120), at(1_900)], cx);
        });
        assert_eq!(marks(cx), [(3, false), (120, false)]);
        // A fold takes the rows of its lines, and what is after it comes up.
        editor.update(cx, |editor, cx| {
            editor.set_fold_blocks(Some(std::iter::once(10..=100).collect()), cx);
            editor.set_selections(xm_text::Selection::cursor(10 * 8).into(), cx);
            editor.fold(cx);
        });
        assert_eq!(marks(cx), [(3, false), (30, false)]);
        // An edit moves them with their lines once they are given again; gone with the
        // problems.
        editor.update(cx, |editor, cx| editor.set_underlines(Vec::new(), cx));
        assert!(marks(cx).is_empty());
        // The matches of Find, while its bar is open.
        cx.simulate_click(point(px(200.0), px(200.0)), Modifiers::default());
        editor.update(cx, |editor, cx| {
            editor.unfold_all(cx);
            editor.replace_each(vec![(8..11, "six"), (808..811, "six")], cx);
        });
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("six");
        // The editor went to the second, and the map with it: the first is above it now.
        assert!(editor.read_with(cx, |editor, _| editor.map_view().shown().start > 1));
        assert_eq!(marks(cx), [(101, true)]);
        cx.simulate_keystrokes("escape");
        assert!(marks(cx).is_empty());
    }
}
