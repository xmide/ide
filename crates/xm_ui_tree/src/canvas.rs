//! The canvas nodes of a view (decision-43): drawings made of commands.

use std::sync::Arc;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, ContentMask, Corners, Edges, Font, FontWeight, Hsla,
    PaintQuad, Path, PathBuilder, Pixels, SharedString, TextRun, Window, canvas, div, font, point,
    prelude::*, px, size, transparent_black,
};
use xm_editor::settings::FONT_FAMILY;
use xm_text::SyntaxKind;
use xm_theme::ThemeColors;

use crate::{NodeId, TreeView};

const MAX_ELEMENTS: usize = 50_000;
/// GPUI draws a path as triangles with at most 65 536 corners, a few for each point.
const MAX_COMMAND_ELEMENTS: usize = 10_000;
const MAX_NUMBER: f32 = 100_000.0;

/// How long a dash is, and the gap after it.
const DASH: f32 = 5.0;

/// A colour of the theme by its role, or a fixed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Text,
    Muted,
    Accent,
    Info,
    Warning,
    Error,
    Border,
    /// Behind something that stands out from what is around it.
    Surface,
    Syntax(SyntaxKind),
    /// As `0xRRGGBBAA`.
    Rgba(u32),
}

impl Color {
    #[must_use]
    pub fn resolve(self, colors: &ThemeColors) -> Hsla {
        match self {
            Self::Text => colors.text,
            Self::Muted => colors.text_muted,
            Self::Accent => colors.accent,
            Self::Info => colors.notification_info,
            Self::Warning => colors.notification_warning,
            Self::Error => colors.notification_error,
            Self::Border => colors.border,
            Self::Surface => colors.elevated_background,
            Self::Syntax(kind) => colors.syntax.color(kind),
            Self::Rgba(rgba) => gpui::rgba(rgba).into(),
        }
    }
}

/// In points, from the top left corner of the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub color: Color,
    pub width: f32,
    pub dashed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathStep {
    MoveTo(Position),
    LineTo(Position),
    QuadraticTo {
        control: Position,
        to: Position,
    },
    CubicTo {
        controls: [Position; 2],
        to: Position,
    },
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Start,
    Middle,
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// A circle is one whose radius is half its sides.
    Rectangle {
        origin: Position,
        width: f32,
        height: f32,
        radius: f32,
        fill: Option<Color>,
        stroke: Option<Stroke>,
    },
    /// A line of straight pieces is one too.
    Path {
        steps: Vec<PathStep>,
        fill: Option<Color>,
        stroke: Option<Stroke>,
    },
    Text {
        at: Position,
        content: String,
        align: TextAlign,
        size: Option<f32>,
        color: Color,
        bold: bool,
        monospace: bool,
    },
}

/// A drawing. Without a size, it takes the room there is.
#[derive(Clone, Debug, PartialEq)]
pub struct Canvas {
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Shared, as a batch of patches copies the nodes.
    pub commands: Arc<[Command]>,
}

impl Command {
    /// How many elements it counts as. `None` if a number in it makes no sense.
    fn elements(&self) -> Option<usize> {
        let known = |numbers: &[f32]| numbers.iter().all(|number| number.abs() <= MAX_NUMBER);
        let known_stroke = |stroke: &Option<Stroke>| stroke.is_none_or(|it| known(&[it.width]));
        match self {
            Self::Rectangle {
                origin,
                width,
                height,
                radius,
                stroke,
                ..
            } => (known(&[origin.x, origin.y, *width, *height, *radius]) && known_stroke(stroke))
                .then_some(1),
            Self::Path { steps, stroke, .. } => {
                let (mut length, mut last) = (0.0, Position { x: 0.0, y: 0.0 });
                for step in steps {
                    // A curve is not longer than the lines through its controls.
                    let passed: &[Position] = match step {
                        PathStep::MoveTo(to) | PathStep::LineTo(to) => &[*to],
                        PathStep::QuadraticTo { control, to } => &[*control, *to],
                        PathStep::CubicTo { controls, to } => &[controls[0], controls[1], *to],
                        PathStep::Close => &[],
                    };
                    for next in passed {
                        if !known(&[next.x, next.y]) {
                            return None;
                        }
                        length += (next.x - last.x).hypot(next.y - last.y);
                        last = *next;
                    }
                }
                let dashes = match stroke {
                    Some(stroke) if stroke.dashed => (length / (2.0 * DASH)) as usize,
                    _ => 0,
                };
                known_stroke(stroke).then_some(1 + steps.len() + dashes)
            }
            Self::Text {
                at, content, size, ..
            } => known(&[at.x, at.y, size.unwrap_or_default()])
                .then_some(1 + content.chars().count()),
        }
    }
}

/// Why a drawing is not one to draw.
fn check(commands: &[Command]) -> Result<(), &'static str> {
    let mut total = 0;
    for command in commands {
        let elements = command.elements().ok_or("a number in it is out of range")?;
        total += elements;
        if elements > MAX_COMMAND_ELEMENTS || total > MAX_ELEMENTS {
            return Err("it has too many elements");
        }
    }
    Ok(())
}

impl TreeView {
    pub(crate) fn render_canvas(
        &self,
        id: NodeId,
        drawing: &Canvas,
        colors: &ThemeColors,
    ) -> AnyElement {
        let place = div()
            .debug_selector(|| format!("ui-node-{id}"))
            .min_w_0()
            .min_h_0();
        if let Err(reason) = check(&drawing.commands) {
            let text = format!("This drawing cannot be shown: {reason}.");
            return crate::image::problem(place, text, colors);
        }
        let commands = drawing.commands.clone();
        let (colors, font, font_size) = (*colors, self.font.clone(), self.font_size);
        let drawn = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for command in commands.iter() {
                        paint(command, bounds, &colors, &font, font_size, window, cx);
                    }
                });
            },
        );
        let place = match drawing.width {
            Some(width) => place.w(px(width as f32)).max_w_full(),
            None => place.w_full(),
        };
        let place = match drawing.height {
            Some(height) => place.h(px(height as f32)).flex_none(),
            None => place.flex_1(),
        };
        place.child(drawn.size_full()).into_any_element()
    }
}

fn paint(
    command: &Command,
    canvas: Bounds<Pixels>,
    colors: &ThemeColors,
    base: &Font,
    base_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    match command {
        Command::Rectangle { .. } => {
            if let Some(quad) = quad(command, canvas, colors) {
                window.paint_quad(quad);
            }
        }
        Command::Path {
            steps,
            fill,
            stroke,
        } => {
            if let Some(fill) = fill
                && let Some(path) = path(PathBuilder::fill(), steps, canvas)
            {
                window.paint_path(path, fill.resolve(colors));
            }
            if let Some(stroke) = stroke.filter(|stroke| stroke.width > 0.0) {
                let mut builder = PathBuilder::stroke(px(stroke.width));
                if stroke.dashed {
                    builder = builder.dash_array(&[px(DASH), px(DASH)]);
                }
                if let Some(path) = path(builder, steps, canvas) {
                    window.paint_path(path, stroke.color.resolve(colors));
                }
            }
        }
        Command::Text {
            at,
            content,
            align,
            size,
            color,
            bold,
            monospace,
        } => {
            let size = size.map_or(base_size, |size| px(size.max(1.0)));
            let mut font = if *monospace {
                font(FONT_FAMILY)
            } else {
                base.clone()
            };
            if *bold {
                font.weight = FontWeight::BOLD;
            }
            let content = content.replace(['\n', '\r'], " ");
            let run = TextRun {
                len: content.len(),
                font,
                color: color.resolve(colors),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let system = window.text_system();
            let line = system.shape_line(SharedString::from(content), size, &[run], None);
            let before = match align {
                TextAlign::Start => px(0.0),
                TextAlign::Middle => line.width / 2.0,
                TextAlign::End => line.width,
            };
            let height = size * 1.5;
            let origin = canvas.origin + point(px(at.x) - before, px(at.y) - height / 2.0);
            // What cannot be drawn is left out.
            let _ = line.paint(origin, height, window, cx);
        }
    }
}

/// A rectangle as GPUI draws it, whose border is inside its bounds. `None` for one without
/// a size.
fn quad(command: &Command, canvas: Bounds<Pixels>, colors: &ThemeColors) -> Option<PaintQuad> {
    let Command::Rectangle {
        origin,
        width,
        height,
        radius,
        fill,
        stroke,
    } = command
    else {
        return None;
    };
    if *width <= 0.0 || *height <= 0.0 {
        return None;
    }
    let line = stroke.map_or(0.0, |stroke| stroke.width.max(0.0));
    let around = line / 2.0;
    let corner = match *radius > 0.0 {
        true => radius.min(width.min(*height) / 2.0) + around,
        false => 0.0,
    };
    let bounds = Bounds {
        origin: canvas.origin + point(px(origin.x - around), px(origin.y - around)),
        size: size(px(width + line), px(height + line)),
    };
    let fill = fill.map_or_else(transparent_black, |fill| fill.resolve(colors));
    Some(PaintQuad {
        bounds,
        corner_radii: Corners::all(px(corner)),
        background: fill.into(),
        border_widths: Edges::all(px(line)),
        border_color: stroke.map_or_else(transparent_black, |it| it.color.resolve(colors)),
        border_style: match stroke {
            Some(stroke) if stroke.dashed => BorderStyle::Dashed,
            _ => BorderStyle::Solid,
        },
    })
}

/// `None` for a path that draws nothing.
fn path(
    mut builder: PathBuilder,
    steps: &[PathStep],
    canvas: Bounds<Pixels>,
) -> Option<Path<Pixels>> {
    let at = |position: &Position| canvas.origin + point(px(position.x), px(position.y));
    // A path starts somewhere, whatever its first step is.
    if !matches!(steps.first()?, PathStep::MoveTo(_)) {
        builder.move_to(canvas.origin);
    }
    for step in steps {
        match step {
            PathStep::MoveTo(to) => builder.move_to(at(to)),
            PathStep::LineTo(to) => builder.line_to(at(to)),
            PathStep::QuadraticTo { control, to } => builder.curve_to(at(to), at(control)),
            PathStep::CubicTo { controls, to } => {
                builder.cubic_bezier_to(at(to), at(&controls[0]), at(&controls[1]));
            }
            PathStep::Close => builder.close(),
        }
    }
    builder.build().ok()
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;
    use crate::{Node, NodeKind, Tree};

    const AT: Position = Position { x: 10.0, y: 20.0 };
    const STROKE: Stroke = Stroke {
        color: Color::Border,
        width: 2.0,
        dashed: false,
    };

    fn rectangle(radius: f32, stroke: Option<Stroke>) -> Command {
        Command::Rectangle {
            origin: AT,
            width: 30.0,
            height: 20.0,
            radius,
            fill: Some(Color::Surface),
            stroke,
        }
    }

    fn line(points: usize, stroke: Stroke) -> Command {
        let step = |at| {
            PathStep::LineTo(Position {
                x: at as f32,
                y: 0.0,
            })
        };
        Command::Path {
            steps: (0..points).map(step).collect(),
            fill: None,
            stroke: Some(stroke),
        }
    }

    fn text(content: &str, x: f32) -> Command {
        Command::Text {
            at: Position { x, y: 5.0 },
            content: content.into(),
            align: TextAlign::Middle,
            size: None,
            color: Color::Text,
            bold: true,
            monospace: true,
        }
    }

    #[test]
    fn a_rectangle_has_its_stroke_centred_on_its_edge() {
        let canvas = Bounds::new(point(px(100.0), px(100.0)), size(px(50.0), px(50.0)));
        let colors = xm_theme::Theme::dark().colors;
        let drawn = quad(&rectangle(50.0, Some(STROKE)), canvas, &colors).unwrap();
        let expected = Bounds::new(point(px(109.0), px(119.0)), size(px(32.0), px(22.0)));
        assert_eq!(drawn.bounds, expected);
        // As round as it can be.
        assert_eq!(drawn.corner_radii, Corners::all(px(11.0)));
        assert_eq!(drawn.border_color, colors.border);
        assert_eq!(drawn.background, colors.elevated_background.into());
        let light = xm_theme::Theme::light().colors;
        let drawn = quad(&rectangle(0.0, None), canvas, &light).unwrap();
        assert_eq!(drawn.bounds.size, size(px(30.0), px(20.0)));
        assert_eq!(drawn.background, light.elevated_background.into());
    }

    #[test]
    fn the_longest_line_is_drawn_and_what_is_past_the_limits_is_not() {
        let canvas = Bounds::default();
        let longest = line(MAX_COMMAND_ELEMENTS - 1, STROKE);
        let Command::Path { steps, .. } = &longest else {
            unreachable!()
        };
        assert!(path(PathBuilder::stroke(px(2.0)), steps, canvas).is_some());
        assert!(path(PathBuilder::fill(), &[], canvas).is_none());

        let many = "it has too many elements";
        assert_eq!(check(std::slice::from_ref(&longest)), Ok(()));
        assert_eq!(check(&[line(MAX_COMMAND_ELEMENTS, STROKE)]), Err(many));
        assert_eq!(check(&vec![longest; 6]), Err(many));
        // Few points, and a great many dashes.
        let far = |x| PathStep::LineTo(Position { x, y: 0.0 });
        let dashed = Command::Path {
            steps: vec![far(MAX_NUMBER), far(0.0)],
            fill: None,
            stroke: Some(Stroke {
                dashed: true,
                ..STROKE
            }),
        };
        assert_eq!(check(&[dashed]), Err(many));
        let range = "a number in it is out of range";
        for x in [f32::NAN, f32::INFINITY, -2.0 * MAX_NUMBER] {
            assert_eq!(check(&[text("a", x)]), Err(range));
            assert_eq!(check(&[rectangle(x, None)]), Err(range));
            let stroke = Stroke { width: x, ..STROKE };
            assert_eq!(check(&[line(2, stroke)]), Err(range));
        }
    }

    #[gpui::test]
    fn a_canvas_has_the_size_it_says_or_the_room_there_is(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let node = |id, kind, children: &[NodeId]| Node {
            id,
            kind,
            children: children.to_vec(),
        };
        let canvas = |width, height, commands: &[Command]| {
            NodeKind::Canvas(Canvas {
                width,
                height,
                commands: commands.into(),
            })
        };
        let all = [
            rectangle(4.0, Some(STROKE)),
            line(3, STROKE),
            text("two\nlines", 5.0),
            text("", 5.0),
        ];
        let tree = Tree {
            root: 1,
            nodes: vec![
                node(1, NodeKind::Column, &[2, 3, 4]),
                node(2, canvas(Some(80), Some(40), &all), &[]),
                node(3, canvas(None, None, &all), &[]),
                node(4, canvas(None, Some(10), &[text("a", f32::NAN)]), &[]),
            ],
        };
        let (_view, cx) = cx.add_window_view(|window, cx| TreeView::new(tree, window, cx).unwrap());
        cx.simulate_resize(size(px(416.0), px(616.0)));
        cx.run_until_parked();
        let [fixed, filling, wrong] = ["ui-node-2", "ui-node-3", "ui-node-4"]
            .map(|selector| cx.debug_bounds(selector).expect("drawn").size);
        assert_eq!(fixed, size(px(80.0), px(40.0)));
        assert_eq!(filling.width, px(400.0));
        // All the height but what the others and the two gaps take.
        let gaps = px(12.0);
        assert_eq!(
            filling.height + fixed.height + wrong.height + gaps,
            px(600.0)
        );
        // The reason, in place of the drawing.
        assert!(wrong.height > px(10.0));
    }
}
