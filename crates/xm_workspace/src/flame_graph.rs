//! Where the boxes of a flame graph are, and how they are painted: a box for each call of a
//! profile, as wide as it weighs, under the one that called it.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, Hsla, Pixels, Point, SharedString, TextRun, Window, fill, hsla,
    outline, point, px, size,
};
use xm_profile::Profile;

/// How high a row is, with the space under it.
pub(crate) const ROW_HEIGHT: Pixels = px(20.0);
/// Between a box and its neighbours.
const GAP: Pixels = px(1.0);
/// No narrower boxes are drawn, nor what is under them: they could not be told apart, and a
/// large profile has a great many.
const NARROWEST: f64 = 2.0;
/// Narrower boxes have no name.
const NAMED: Pixels = px(28.0);
const TEXT_SIZE: Pixels = px(11.5);

/// A call and where its box is in its row, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FlameBox {
    pub(crate) call: usize,
    pub(crate) left: f32,
    pub(crate) width: f32,
}

/// The boxes of each row, the outermost calls first, from left to right.
pub(crate) type Rows = Vec<Vec<FlameBox>>;

/// What is drawn of `profile` in `width` pixels: all of it, or with `zoomed` that call at full
/// width, with what it called under it and what led to it over it.
pub(crate) fn rows(profile: &Profile, zoomed: Option<usize>, width: f32) -> Rows {
    let calls = profile.calls();
    let mut rows = Rows::new();
    // Each call that has a box, with its row and place: from there its own are placed.
    let mut next: Vec<(usize, usize, f64)> = Vec::new();
    let of_all = f64::from(width);
    let whole = match zoomed {
        Some(zoomed) => {
            let up = |call: &usize| calls[*call].parent;
            let mut led: Vec<usize> = std::iter::successors(Some(zoomed), up).collect();
            led.reverse();
            let full = |call| FlameBox {
                call,
                left: 0.0,
                width,
            };
            rows.extend(led.iter().map(|call| vec![full(*call)]));
            next.push((zoomed, rows.len() - 1, 0.0));
            calls[zoomed].total
        }
        None => profile.total(),
    };
    if whole == 0 {
        return rows;
    }
    let scale = of_all / whole as f64;
    let mut place = |inside: &[usize], row: usize, mut left: f64, next: &mut Vec<_>| {
        // They are the heaviest first.
        for call in inside {
            let width = calls[*call].total as f64 * scale;
            if width < NARROWEST {
                break;
            }
            if rows.len() == row {
                rows.push(Vec::new());
            }
            rows[row].push(FlameBox {
                call: *call,
                left: left as f32,
                width: width as f32,
            });
            next.push((*call, row, left));
            left += width;
        }
    };
    if zoomed.is_none() {
        place(profile.roots(), 0, 0.0, &mut next);
        // The last is taken first, and the rows are from left to right.
        next.reverse();
    }
    while let Some((call, row, left)) = next.pop() {
        let first = next.len();
        place(&calls[call].children, row + 1, left, &mut next);
        next[first..].reverse();
    }
    rows
}

/// The call whose box is at `at`, from the top left of the graph.
pub(crate) fn call_at(rows: &Rows, at: Point<Pixels>) -> Option<usize> {
    if at.x < px(0.0) || at.y < px(0.0) {
        return None;
    }
    let row = rows.get((at.y / ROW_HEIGHT) as usize)?;
    let x = f32::from(at.x);
    let after = row.partition_point(|it| it.left <= x);
    let it = row.get(after.checked_sub(1)?)?;
    (x < it.left + it.width).then_some(it.call)
}

/// How the boxes look.
pub(crate) struct Look {
    pub(crate) is_dark: bool,
    pub(crate) font: gpui::Font,
    pub(crate) mark: Hsla,
}

/// The colour of the box of a function: warm for the project's own, so that they stand out,
/// and each a little different, always the same.
fn color(name: &str, is_own: bool, is_dark: bool) -> Hsla {
    let hash = name.bytes().fold(5381_u32, |hash, byte| {
        hash.wrapping_mul(33) ^ u32::from(byte)
    });
    let shade = (hash % 100) as f32 / 100.0;
    let lightness = if is_dark { 0.32 } else { 0.74 } + shade * 0.06;
    match is_own {
        true => hsla(0.02 + shade * 0.10, 0.62, lightness, 1.0),
        false => hsla(0.58 + shade * 0.06, 0.16, lightness, 1.0),
    }
}

/// Paints the rows that can be seen, and tells `origin` where the graph is.
pub(crate) fn paint(
    (profile, rows): (&Profile, &Rows),
    (hovered, is_own): (Option<usize>, &dyn Fn(usize) -> bool),
    (look, origin): (&Look, &Rc<Cell<Point<Pixels>>>),
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    origin.set(bounds.origin);
    let seen = window.content_mask().bounds;
    let row_at = |y: Pixels| ((y - bounds.top()) / ROW_HEIGHT).max(0.0) as usize;
    let first = row_at(seen.top()).min(rows.len());
    let last = (row_at(seen.bottom()) + 1).clamp(first, rows.len());
    let text_color = match look.is_dark {
        true => hsla(0.0, 0.0, 0.96, 1.0),
        false => hsla(0.0, 0.0, 0.10, 1.0),
    };
    for (row, boxes) in rows.iter().enumerate().take(last).skip(first) {
        let top = bounds.top() + ROW_HEIGHT * row as f32;
        for it in boxes {
            let function = profile.calls()[it.call].function;
            let name = &profile.functions()[function].frame.name;
            let area = Bounds::new(
                point(bounds.left() + px(it.left), top),
                size((px(it.width) - GAP).max(GAP), ROW_HEIGHT - GAP),
            );
            let color = color(name, is_own(function), look.is_dark);
            window.paint_quad(fill(area, color).corner_radii(px(2.0)));
            if hovered == Some(it.call) {
                let mark = outline(area, look.mark, gpui::BorderStyle::Solid);
                window.paint_quad(mark.corner_radii(px(2.0)));
            }
            if area.size.width < NAMED {
                continue;
            }
            // No more of it than can be seen: a name may be very long.
            let fits = (area.size.width / TEXT_SIZE) as usize * 4 + 8;
            let shown = name.chars().take(fits);
            // A line that is shaped has no breaks.
            let shown: String = shown
                .map(|it| if matches!(it, '\n' | '\r') { ' ' } else { it })
                .collect();
            let run = TextRun {
                len: shown.len(),
                font: look.font.clone(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let system = window.text_system();
            let line = system.shape_line(SharedString::from(shown), TEXT_SIZE, &[run], None);
            let mask = ContentMask { bounds: area };
            window.with_content_mask(Some(mask), |window| {
                let at = area.origin + point(px(5.0), px(0.0));
                let _ = line.paint(at, area.size.height, window, cx);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xm_profile::{Builder, Frame, Unit};

    /// main (100) calls deal (75: 25 in shuffle, 1 in cut) and score (20).
    fn profile() -> Profile {
        let mut builder = Builder::new(Unit::Count);
        let frame = |name: &str| Frame {
            name: name.into(),
            module: None,
            file: None,
            line: None,
        };
        let frames = ["main", "deal", "shuffle", "cut", "score"].map(frame);
        builder.add_frames(frames.into()).unwrap();
        for (stack, weight) in [
            (&[0][..], 5),
            (&[0, 1], 49),
            (&[0, 1, 2], 25),
            (&[0, 1, 3], 1),
            (&[0, 4], 20),
        ] {
            builder.add_sample(stack, weight).unwrap();
        }
        builder.finish()
    }

    /// The names of the boxes of each row, with their place and width.
    fn said(profile: &Profile, rows: &Rows) -> Vec<String> {
        let said = |it: &FlameBox| {
            let function = profile.calls()[it.call].function;
            let name = &profile.functions()[function].frame.name;
            format!("{name} {}+{}", it.left.round(), it.width.round())
        };
        let row = |row: &Vec<FlameBox>| row.iter().map(said).collect::<Vec<_>>().join(", ");
        rows.iter().map(row).collect()
    }

    #[test]
    fn a_box_is_as_wide_as_its_call_weighs_and_is_under_its_parent() {
        let profile = profile();
        let wide = rows(&profile, None, 1000.0);
        let expected = [
            "main 0+1000",
            "deal 0+750, score 750+200",
            "shuffle 0+250, cut 250+10",
        ];
        assert_eq!(said(&profile, &wide), expected);
        // What is too narrow is left out.
        let narrow = rows(&profile, None, 100.0);
        assert_eq!(said(&profile, &narrow)[2], "shuffle 0+25");

        let at = |x: f32, y: f32| {
            let call = call_at(&wide, point(px(x), px(y)))?;
            let function = profile.calls()[call].function;
            Some(profile.functions()[function].frame.name.as_str())
        };
        assert_eq!(at(3.0, 5.0), Some("main"));
        assert_eq!(at(749.0, 25.0), Some("deal"));
        assert_eq!(at(751.0, 25.0), Some("score"));
        // Beside the last box of a row, under the last row, and outside.
        assert_eq!(at(951.0, 25.0), None);
        assert_eq!(at(3.0, 65.0), None);
        assert_eq!(at(-1.0, 5.0), None);
    }

    #[test]
    fn a_zoomed_call_has_the_whole_width_under_what_led_to_it() {
        let profile = profile();
        let deal = profile.calls()[profile.roots()[0]].children[0];
        let zoomed = rows(&profile, Some(deal), 750.0);
        let expected = ["main 0+750", "deal 0+750", "shuffle 0+250, cut 250+10"];
        assert_eq!(said(&profile, &zoomed), expected);
        let nothing = rows(&Builder::new(Unit::Count).finish(), None, 100.0);
        assert!(nothing.is_empty());
    }

    #[test]
    fn the_rows_of_several_branches_are_from_left_to_right() {
        let mut builder = Builder::new(Unit::Count);
        let frames = ["a", "b", "x", "y"].map(|name| Frame {
            name: name.into(),
            module: None,
            file: None,
            line: None,
        });
        builder.add_frames(frames.into()).unwrap();
        for (stack, weight) in [
            (&[0, 2, 0][..], 30),
            (&[0, 3, 1], 20),
            (&[1, 2, 0], 10),
            (&[1, 3, 1], 40),
        ] {
            builder.add_sample(stack, weight).unwrap();
        }
        let rows = rows(&builder.finish(), None, 100.0);
        assert_eq!(rows.len(), 3);
        for row in rows {
            assert!(row.is_sorted_by(|a, b| a.left + a.width <= b.left + 0.01));
        }
    }
}
