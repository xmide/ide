//! Where the editor is scrolled to, and which lines that puts on screen. Pure arithmetic in
//! pixels, no GPUI.

use std::ops::Range;

/// How far the content is scrolled: the distance, in pixels, between the top-left corner of
/// the text and the top-left corner of the area showing it. Never negative.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Scroll {
    pub x: f32,
    pub y: f32,
}

/// The furthest the content can be scrolled in each direction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ScrollLimits {
    pub max_x: f32,
    pub max_y: f32,
}

impl ScrollLimits {
    /// Vertically, the last line can be scrolled up to the top of the editor
    /// so there is always room to read the end of a file comfortably. Horizontally,
    /// scrolling stops when the end of the widest line reaches the right edge.
    pub fn new(
        line_count: usize,
        line_height: f32,
        content_width: f32,
        viewport_width: f32,
    ) -> Self {
        Self {
            max_x: (content_width - viewport_width).max(0.0),
            max_y: line_count.saturating_sub(1) as f32 * line_height,
        }
    }
}

impl Scroll {
    /// The position after scrolling by a distance, kept within the limits.
    pub fn scrolled_by(self, dx: f32, dy: f32, limits: ScrollLimits) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
        }
        .clamped(limits)
    }

    /// The same position brought within the limits, for when the limits shrink (the window
    /// grew, or text was removed).
    pub fn clamped(self, limits: ScrollLimits) -> Self {
        Self {
            x: self.x.clamp(0.0, limits.max_x),
            y: self.y.clamp(0.0, limits.max_y),
        }
    }
}

/// The lines to draw for a vertical scroll position.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VisibleRows {
    /// Buffer lines to draw, top to bottom.
    pub rows: Range<usize>,
    /// How many pixels of the first row are hidden above the top edge. The rows are drawn
    /// shifted up by this much, which is what makes scrolling smooth instead of line by line.
    pub offset: f32,
}

/// Which lines are at least partly inside a viewport `viewport_height` tall.
pub(crate) fn visible_rows(
    scroll_y: f32,
    line_height: f32,
    viewport_height: f32,
    line_count: usize,
) -> VisibleRows {
    let first = ((scroll_y / line_height).floor() as usize).min(line_count.saturating_sub(1));
    let offset = scroll_y - first as f32 * line_height;
    // Enough rows to cover the viewport from the shifted start, partial last row included.
    let count = ((offset + viewport_height) / line_height).ceil() as usize;
    VisibleRows {
        rows: first..(first + count.max(1)).min(line_count),
        offset,
    }
}

/// The scroll position, along one axis, that shows the stretch `start..start + len` of the
/// content in a viewport, moving as little as possible from `scroll`: not at all if it is
/// already in view, otherwise just until it touches the nearest edge.
pub(crate) fn revealing(scroll: f32, start: f32, len: f32, viewport: f32) -> f32 {
    if start < scroll {
        start
    } else if start + len > scroll + viewport {
        // If the stretch is longer than the viewport, show its start.
        (start + len - viewport).min(start)
    } else {
        scroll
    }
}

/// The scroll position, along one axis, that has the stretch `start..start + len` in the
/// middle of a viewport, or as near as the start of the content lets it.
pub(crate) fn centring(start: f32, len: f32, viewport: f32) -> f32 {
    (start - (viewport - len) / 2.0).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: f32 = 20.0;

    #[test]
    fn scrolling_is_clamped_to_the_limits() {
        let limits = ScrollLimits {
            max_x: 100.0,
            max_y: 500.0,
        };
        let scroll = Scroll::default();
        assert_eq!(
            scroll.scrolled_by(30.0, 40.0, limits),
            Scroll { x: 30.0, y: 40.0 }
        );
        assert_eq!(
            scroll.scrolled_by(-5.0, -5.0, limits),
            Scroll { x: 0.0, y: 0.0 }
        );
        assert_eq!(
            scroll.scrolled_by(9999.0, 9999.0, limits),
            Scroll { x: 100.0, y: 500.0 }
        );
    }

    #[test]
    fn limits_let_the_last_line_reach_the_top() {
        let limits = ScrollLimits::new(100, LINE, 300.0, 800.0);
        assert_eq!(limits.max_y, 99.0 * LINE);
        // Content narrower than the viewport: no horizontal scrolling.
        assert_eq!(limits.max_x, 0.0);
        assert_eq!(ScrollLimits::new(1, LINE, 1000.0, 800.0).max_x, 200.0);
        // One line, or none: nothing to scroll vertically.
        assert_eq!(ScrollLimits::new(1, LINE, 0.0, 0.0).max_y, 0.0);
        assert_eq!(ScrollLimits::new(0, LINE, 0.0, 0.0).max_y, 0.0);
    }

    #[test]
    fn shrinking_limits_pull_the_position_back() {
        let scroll = Scroll { x: 80.0, y: 400.0 };
        let limits = ScrollLimits {
            max_x: 10.0,
            max_y: 100.0,
        };
        assert_eq!(scroll.clamped(limits), Scroll { x: 10.0, y: 100.0 });
    }

    #[test]
    fn rows_at_the_top_fill_the_viewport() {
        // 100px tall, 20px lines: exactly five rows.
        let visible = visible_rows(0.0, LINE, 100.0, 1000);
        assert_eq!(
            visible,
            VisibleRows {
                rows: 0..5,
                offset: 0.0
            }
        );
        // A viewport that is not a whole number of lines shows a partial last row.
        assert_eq!(visible_rows(0.0, LINE, 110.0, 1000).rows, 0..6);
    }

    #[test]
    fn scrolling_part_of_a_line_shows_one_more_row() {
        // Scrolled by 2 lines and a half: row 2 is half hidden, so a sixth row peeks in.
        let visible = visible_rows(50.0, LINE, 100.0, 1000);
        assert_eq!(
            visible,
            VisibleRows {
                rows: 2..8,
                offset: 10.0
            }
        );
    }

    #[test]
    fn rows_stop_at_the_end_of_the_buffer() {
        assert_eq!(visible_rows(0.0, LINE, 100.0, 3).rows, 0..3);
        // Scrolled to the very end: only the last line is left, at the top.
        let visible = visible_rows(99.0 * LINE, LINE, 100.0, 100);
        assert_eq!(
            visible,
            VisibleRows {
                rows: 99..100,
                offset: 0.0
            }
        );
        // An empty buffer still has its one empty line.
        assert_eq!(visible_rows(0.0, LINE, 100.0, 1).rows, 0..1);
    }

    #[test]
    fn revealing_moves_only_as_far_as_needed() {
        // Viewport shows 100..200.
        assert_eq!(revealing(100.0, 120.0, 20.0, 100.0), 100.0); // already in view
        assert_eq!(revealing(100.0, 60.0, 20.0, 100.0), 60.0); // above: bring to the top
        assert_eq!(revealing(100.0, 190.0, 20.0, 100.0), 110.0); // below: to the bottom
        assert_eq!(revealing(100.0, 400.0, 20.0, 100.0), 320.0);
        // Too big to fit: its start wins.
        assert_eq!(revealing(0.0, 300.0, 500.0, 100.0), 300.0);
    }

    #[test]
    fn centring_leaves_as_much_on_each_side() {
        assert_eq!(centring(400.0, 20.0, 100.0), 360.0);
        // Near the start there is nothing above to show.
        assert_eq!(centring(20.0, 20.0, 100.0), 0.0);
    }

    #[test]
    fn row_count_does_not_depend_on_buffer_size() {
        let small = visible_rows(200.0, LINE, 600.0, 1_000);
        let huge = visible_rows(200.0, LINE, 600.0, 10_000_000);
        assert_eq!(small.rows, huge.rows);
        assert_eq!(huge.rows.len(), 30);
    }
}
