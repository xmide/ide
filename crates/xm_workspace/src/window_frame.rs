//! The frame of the window, and the surface in it (decision-39).
//!
//! The frame is a gradient over the whole window: title bar, activity bar and status bar are
//! drawn straight on it. The docks and the editor area make one surface, with a thin border
//! and rounded corners.
//!
//! GPUI clips what is inside an element to a rectangle, so whatever is in a corner of the
//! surface (an editor, the view of a plugin) would be drawn over the round corner. Rather
//! than have each of them round its own, the corners are painted over, last, in the colour
//! the frame has there.

use gpui::{
    Background, Bounds, Canvas, Div, Hsla, PathBuilder, Pixels, Point, Window, canvas, div,
    linear_color_stop, linear_gradient, point, prelude::*, px,
};
use xm_theme::{Theme, ThemeColors};

/// The line around the surface.
pub(crate) const SURFACE_BORDER: Pixels = px(1.0);

/// Where the gradient goes, in degrees: 180 is straight down.
const ANGLE: f32 = 165.0;

/// The background of the whole window.
pub(crate) fn frame_background(colors: &ThemeColors) -> Background {
    linear_gradient(
        ANGLE,
        linear_color_stop(colors.frame_start, 0.0),
        linear_color_stop(colors.frame_end, 1.0),
    )
}

/// How far along the gradient a point of the window is, from 0 to 1. As GPUI does it when it
/// draws one (`fill_color` in its shaders), which is not quite as CSS does.
fn along_the_gradient(at: Point<Pixels>, window: gpui::Size<Pixels>) -> f32 {
    let (width, height) = (f32::from(window.width), f32::from(window.height));
    let (mut y, mut x) = (ANGLE - 90.0).to_radians().sin_cos();
    match width > height {
        true => y *= height / width,
        false => x *= width / height,
    }
    let (from_x, from_y) = (
        f32::from(at.x) - width / 2.0,
        f32::from(at.y) - height / 2.0,
    );
    let distance = (from_x * x + from_y * y) / x.hypot(y);
    let side = if x.abs() > y.abs() { width } else { height };
    (distance / side + 0.5).clamp(0.0, 1.0)
}

/// The colour of the frame at a point of the window.
fn frame_color(at: Point<Pixels>, window: gpui::Size<Pixels>, colors: &ThemeColors) -> Hsla {
    let (start, end) = (colors.frame_start.to_rgb(), colors.frame_end.to_rgb());
    let along = along_the_gradient(at, window);
    let mix = |start: f32, end: f32| start + (end - start) * along;
    let color = gpui::Rgba {
        r: mix(start.r, end.r),
        g: mix(start.g, end.g),
        b: mix(start.b, end.b),
        a: 1.0,
    };
    color.into()
}

/// The surface: `content` side by side, with what is in its corners cut round.
pub(crate) fn surface(theme: &Theme, content: Div) -> Div {
    let colors = theme.colors;
    div()
        .debug_selector(|| "surface".into())
        .flex_1()
        .min_w_0()
        .mr(theme.sizes.surface_margin)
        .flex()
        .relative()
        .overflow_hidden()
        .rounded(theme.sizes.corner_radius)
        .border(SURFACE_BORDER)
        .border_color(colors.surface_border)
        .child(content.size_full())
        .child(corners(theme.sizes.corner_radius - SURFACE_BORDER, colors))
}

/// Paints over what is outside the round corners of the area it fills.
fn corners(radius: Pixels, colors: ThemeColors) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |area, (), window: &mut Window, _| {
            for (corner, inwards) in corners_of(area) {
                let color = frame_color(corner, window.viewport_size(), &colors);
                // Between the two sides and the quarter of a circle that joins them.
                let across = point(corner.x + radius * inwards.x, corner.y);
                let down = point(corner.x, corner.y + radius * inwards.y);
                let mut path = PathBuilder::fill();
                path.move_to(corner);
                path.line_to(across);
                let clockwise = inwards.x * inwards.y < 0.0;
                path.arc_to(point(radius, radius), px(0.0), false, clockwise, down);
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The corners of an area, each with the way to its inside.
fn corners_of(area: Bounds<Pixels>) -> [(Point<Pixels>, Point<f32>); 4] {
    [
        (area.origin, point(1.0, 1.0)),
        (area.top_right(), point(-1.0, 1.0)),
        (area.bottom_left(), point(1.0, -1.0)),
        (area.bottom_right(), point(-1.0, -1.0)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn the_colour_of_the_frame_goes_from_one_to_the_other() {
        let colors = Theme::dark().colors;
        for window in [
            size(px(1440.0), px(900.0)),
            size(px(700.0), px(1200.0)),
            size(px(3000.0), px(400.0)),
        ] {
            let at = |x: f32, y: f32| point(window.width * x, window.height * y);
            let along = |x, y| along_the_gradient(at(x, y), window);
            assert!((along(0.5, 0.5) - 0.5).abs() < 1e-5);
            // Down and a little to the right, the same on both sides of the middle.
            assert!(along(0.5, 0.2) < along(0.5, 0.8));
            assert!(along(0.2, 0.5) < along(0.8, 0.5));
            assert!((along(0.3, 0.4) + along(0.7, 0.6) - 1.0).abs() < 1e-5);
            let close = |one: Hsla, other: Hsla| {
                let (one, other) = (one.to_rgb(), other.to_rgb());
                (one.r - other.r).abs() < 0.01 && (one.b - other.b).abs() < 0.01
            };
            assert!(close(
                frame_color(at(0.0, 0.0), window, &colors),
                colors.frame_start
            ));
            assert!(close(
                frame_color(at(1.0, 1.0), window, &colors),
                colors.frame_end
            ));
        }
    }
}
