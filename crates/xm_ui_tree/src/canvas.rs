//! The canvas nodes of a view (decision-43): drawings made of commands.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, BorderStyle, Bounds, ContentMask, Context, Corners, DispatchPhase, Edges,
    Font, FontWeight, Hitbox, HitboxBehavior, Modifiers, MouseButton, MouseDownEvent,
    MouseExitEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Path, Pixels, Point, ScrollWheelEvent,
    SharedString, Size, Task, TextRun, WeakEntity, Window, canvas, div, font, point, prelude::*,
    px, size, transparent_black,
};
use lyon::algorithms::measure::{PathMeasurements, SampleType};
use lyon::tessellation::{
    BuffersBuilder, FillOptions, FillTessellator, FillVertex, StrokeOptions, StrokeTessellator,
    StrokeVertex, VertexBuffers,
};
use xm_theme::{Color, ThemeColors};

use crate::{Event, NodeId, NodeKind, PointerAction, TreeView};

const MAX_ELEMENTS: usize = 50_000;
/// A command takes longer to draw than a point of a path.
const MAX_COMMANDS: usize = 10_000;
/// A path is drawn as triangles with at most 65 536 corners, a few for each point.
const MAX_COMMAND_ELEMENTS: usize = 10_000;
const MAX_NUMBER: f32 = 100_000.0;
/// How long building a drawing may take.
const MAX_BUILDING: Duration = Duration::from_secs(2);
const TOO_COMPLEX: &str = "its paths are too complex";

/// While a canvas changes its size, how often the plugin is told.
const TELL_INTERVAL: Duration = Duration::from_millis(50);

/// Curves are built for a zoom of 1: much closer, their corners would be seen.
const MAX_ZOOM: f32 = 4.0;
const MIN_ZOOM: f32 = 0.1;
/// Scrolling this far zooms by a factor of e, about 2.7.
const ZOOM_DISTANCE: f32 = 200.0;
/// A line of a mouse wheel that does not count in points.
const SCROLL_LINE: Pixels = px(20.0);
/// What can be seen beyond a drawing that is larger than its canvas.
const MARGIN: f32 = 20.0;

/// How long a dash is, and the gap after it.
const DASH: f32 = 5.0;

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
    /// Whether what the pointer does on it is reported.
    pub pointer: bool,
    /// Whether the user can pan and zoom it.
    pub navigable: bool,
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
    const TOO_MANY: &str = "it has too many elements";
    if commands.len() > MAX_COMMANDS {
        return Err(TOO_MANY);
    }
    let mut total = 0;
    for command in commands {
        let elements = command.elements().ok_or("a number in it is out of range")?;
        total += elements;
        if elements > MAX_COMMAND_ELEMENTS || total > MAX_ELEMENTS {
            return Err(TOO_MANY);
        }
    }
    Ok(())
}

/// Three corners each, in points from the top left corner of the canvas.
type Triangles = Vec<[Position; 3]>;

/// A drawing ready to draw.
struct Drawing {
    commands: Arc<[Command]>,
    /// The fill and the stroke of each path, in the order of the commands.
    paths: Vec<[Triangles; 2]>,
    /// The corners of what it covers. The size of its texts is only about right.
    extent: [Position; 2],
}

/// How a drawing is placed: its commands are zoomed, then shifted.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Camera {
    shift: Point<Pixels>,
    zoom: f32,
}

impl Camera {
    /// As the commands say.
    const STILL: Self = Self {
        shift: Point {
            x: px(0.0),
            y: px(0.0),
        },
        zoom: 1.0,
    };

    /// Where a position of the commands is.
    fn place(self, position: Position) -> Point<Pixels> {
        self.shift + point(px(position.x), px(position.y)) * self.zoom
    }

    /// The position of the commands that is at a place.
    fn position(self, place: Point<Pixels>) -> Position {
        let from = place - self.shift;
        Position {
            x: f32::from(from.x) / self.zoom,
            y: f32::from(from.y) / self.zoom,
        }
    }

    /// Zooms with what is at a place staying there.
    fn zoomed(self, by: f32, place: Point<Pixels>) -> Self {
        let zoom = (self.zoom * by).clamp(MIN_ZOOM, MAX_ZOOM);
        let from = place - self.shift;
        Self {
            shift: place - from * (zoom / self.zoom),
            zoom,
        }
    }

    /// The nearest that does not lose the drawing. What there is to see is the canvas as it
    /// is without pan and zoom, and what the drawing has beyond it: the canvas stays inside
    /// that or, when it is zoomed out to be the smaller one, that inside the canvas.
    fn kept(self, canvas: Size<Pixels>, [from, to]: [Position; 2]) -> Self {
        let keep = |shift: Pixels, canvas: Pixels, from: f32, to: f32| {
            let canvas = f32::from(canvas);
            let from = if from < 0.0 { from - MARGIN } else { 0.0 };
            let to = if to > canvas { to + MARGIN } else { canvas };
            let [start, end] = [-from * self.zoom, canvas - to * self.zoom];
            px(f32::from(shift).clamp(start.min(end), start.max(end)))
        };
        Self {
            shift: point(
                keep(self.shift.x, canvas.width, from.x, to.x),
                keep(self.shift.y, canvas.height, from.y, to.y),
            ),
            ..self
        }
    }
}

/// What a canvas node keeps while it exists.
pub(crate) struct CanvasState {
    /// The commands given last.
    wanted: Arc<[Command]>,
    /// The last drawing that was built, or why it could not be. It is shown until the one
    /// wanted is built, so a drawing that changes often does not blink.
    shown: Option<Result<Arc<Drawing>, &'static str>>,
    building: Option<Task<()>>,
    /// Its size as drawn last, and as the plugin was told last.
    size: Size<Pixels>,
    told: Size<Pixels>,
    telling: Option<Task<()>>,
    /// Whether the pointer is over it, as reported last.
    hovered: bool,
    /// The button that went down on it and is not up yet.
    held: Option<MouseButton>,
    camera: Camera,
}

impl CanvasState {
    /// Takes the nearest camera that keeps the drawing in sight. Whether it is another one.
    fn keep_camera(&mut self, camera: Camera) -> bool {
        let extent = match &self.shown {
            Some(Ok(drawing)) => drawing.extent,
            _ => [Position { x: 0.0, y: 0.0 }; 2],
        };
        let before = self.camera;
        self.camera = camera.kept(self.size, extent);
        self.camera != before
    }
}

impl TreeView {
    /// Makes `canvases` match the tree's canvas nodes, and builds the drawings that changed.
    pub(crate) fn sync_canvases(&mut self, cx: &mut Context<Self>) {
        let nodes = self.tree.nodes().filter_map(|node| match &node.kind {
            NodeKind::Canvas(canvas) => Some((node.id, canvas.clone())),
            _ => None,
        });
        let nodes: HashMap<NodeId, Canvas> = nodes.collect();
        self.canvases.retain(|id, _| nodes.contains_key(id));
        for (id, canvas) in nodes {
            let state = self.canvases.entry(id).or_insert_with(|| CanvasState {
                wanted: Arc::new([]),
                shown: None,
                building: None,
                size: Size::default(),
                told: Size::default(),
                telling: None,
                hovered: false,
                held: None,
                camera: Camera::STILL,
            });
            if !canvas.navigable {
                state.camera = Camera::STILL;
            }
            if !Arc::ptr_eq(&state.wanted, &canvas.commands) {
                state.wanted = canvas.commands;
                self.build_canvas(id, cx);
            }
        }
    }

    /// Builds the drawing wanted, away from the interface's thread: a path can take long.
    /// One at a time; those given while one is built are skipped but for the last.
    fn build_canvas(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let Some(state) = self.canvases.get_mut(&id) else {
            return;
        };
        if state.building.is_some() {
            return;
        }
        let commands = state.wanted.clone();
        let built = cx.background_spawn({
            let commands = commands.clone();
            async move { build(commands).map(Arc::new) }
        });
        state.building = Some(cx.spawn(async move |view, cx| {
            let built = built.await;
            let _ = view.update(cx, |view, cx| {
                let Some(state) = view.canvases.get_mut(&id) else {
                    return;
                };
                state.shown = Some(built);
                state.building = None;
                if !Arc::ptr_eq(&state.wanted, &commands) {
                    view.build_canvas(id, cx);
                }
                cx.notify();
            });
        }));
    }

    /// A canvas was drawn with a size: tells the plugin if it is another one. At once, and
    /// then only every so often while it keeps changing, as when a dock is dragged.
    fn canvas_drawn(&mut self, id: NodeId, size: Size<Pixels>, cx: &mut Context<Self>) {
        let Some(state) = self.canvases.get_mut(&id) else {
            return;
        };
        if state.size != size {
            state.size = size;
            if state.keep_camera(state.camera) {
                cx.notify();
            }
        }
        let is_empty = size.width <= px(0.0) || size.height <= px(0.0);
        if state.size == state.told || state.telling.is_some() || is_empty {
            return;
        }
        state.told = size;
        state.telling = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(TELL_INTERVAL).await;
            let _ = view.update(cx, |view, cx| {
                if let Some(state) = view.canvases.get_mut(&id) {
                    state.telling = None;
                    let size = state.size;
                    view.canvas_drawn(id, size, cx);
                }
            });
        }));
        let system = cx.text_system();
        let code = system.resolve_font(&font(self.code_font.clone()));
        let character = system.ch_advance(code, px(1.0)).unwrap_or(px(0.6));
        cx.emit(Event::CanvasResized {
            node: id,
            width: size.width.into(),
            height: size.height.into(),
            character_width: character.into(),
        });
    }

    /// The font of code is another one: the plugins are told again how wide its characters
    /// are, with the size, after the next draw.
    pub(crate) fn forget_told_sizes(&mut self) {
        for state in self.canvases.values_mut() {
            state.told = Size::default();
        }
    }

    /// The pointer moved, over the canvas or not.
    fn canvas_moved(
        &mut self,
        id: NodeId,
        event: &MouseMoveEvent,
        origin: Point<Pixels>,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.canvases.get_mut(&id) else {
            return;
        };
        let at = state.camera.position(event.position - origin);
        let mut did = |action, button| {
            cx.emit(pointer(id, action, at, button, event.modifiers));
        };
        // It went up where the window could not see it.
        if event.pressed_button.is_none()
            && let Some(button) = state.held.take()
        {
            did(PointerAction::Released, Some(button));
        }
        let was_hovered = std::mem::replace(&mut state.hovered, hovered || state.held.is_some());
        if state.hovered {
            did(PointerAction::Moved, state.held);
        } else if was_hovered {
            did(PointerAction::Left, None);
        }
    }

    /// Listens to the pointer for as long as this frame is on screen: in the whole window, as
    /// a drag goes on outside the canvas.
    fn listen_to_pointer(
        id: NodeId,
        hitbox: &Hitbox,
        view: &WeakEntity<Self>,
        window: &mut Window,
    ) {
        let origin = hitbox.bounds.origin;
        let (over, this) = (hitbox.clone(), view.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            // Before anything else can keep it.
            if phase == DispatchPhase::Capture {
                let hovered = over.is_hovered(window);
                let _ = this.update(cx, |view, cx| {
                    view.canvas_moved(id, event, origin, hovered, cx);
                });
            }
        });
        let this = view.clone();
        window.on_mouse_event(move |event: &MouseExitEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                let event = MouseMoveEvent {
                    position: event.position,
                    pressed_button: event.pressed_button,
                    modifiers: event.modifiers,
                };
                let _ = this.update(cx, |view, cx| {
                    view.canvas_moved(id, &event, origin, false, cx);
                });
            }
        });
        let (over, this) = (hitbox.clone(), view.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            let known = !matches!(event.button, MouseButton::Navigate(_));
            if phase != DispatchPhase::Bubble || !known || !over.is_hovered(window) {
                return;
            }
            // Not one on what the canvas is in.
            cx.stop_propagation();
            let _ = this.update(cx, |view, cx| {
                let state = view.canvases.get_mut(&id);
                let Some(state) = state.filter(|state| state.held.is_none()) else {
                    return;
                };
                (state.held, state.hovered) = (Some(event.button), true);
                let at = state.camera.position(event.position - origin);
                let button = Some(event.button);
                let mut pressed = pointer(id, PointerAction::Pressed, at, button, event.modifiers);
                if let Event::CanvasPointer { click_count, .. } = &mut pressed {
                    *click_count = event.click_count;
                }
                cx.emit(pressed);
            });
        });
        let this = view.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let _ = this.update(cx, |view, cx| {
                if let Some(state) = view.canvases.get_mut(&id)
                    && state.held == Some(event.button)
                {
                    state.held = None;
                    let at = state.camera.position(event.position - origin);
                    let action = PointerAction::Released;
                    cx.emit(pointer(id, action, at, Some(event.button), event.modifiers));
                }
            });
        });
    }

    /// Scrolled over a navigable canvas. Whether that moved it: if not, it is for what the
    /// canvas is in.
    fn canvas_scrolled(
        &mut self,
        id: NodeId,
        event: &ScrollWheelEvent,
        origin: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.canvases.get_mut(&id) else {
            return false;
        };
        let delta = event.delta.pixel_delta(SCROLL_LINE);
        let place = event.position - origin;
        let mut camera = state.camera;
        let zooms = event.modifiers.secondary();
        if zooms {
            camera = camera.zoomed((f32::from(delta.y) / ZOOM_DISTANCE).exp(), place);
        } else {
            camera.shift += delta;
        }
        let moved = state.keep_camera(camera);
        if moved {
            cx.notify();
            // Another part of the drawing is under the pointer now.
            if state.hovered {
                let at = state.camera.position(place);
                let action = PointerAction::Moved;
                cx.emit(pointer(id, action, at, state.held, event.modifiers));
            }
        }
        moved || zooms
    }

    fn listen_to_scrolling(
        id: NodeId,
        hitbox: &Hitbox,
        view: &WeakEntity<Self>,
        window: &mut Window,
    ) {
        let (over, view) = (hitbox.clone(), view.clone());
        window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !over.should_handle_scroll(window) {
                return;
            }
            let origin = over.bounds.origin;
            let taken = view.update(cx, |view, cx| view.canvas_scrolled(id, event, origin, cx));
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
    }

    pub(crate) fn render_canvas(
        &self,
        id: NodeId,
        drawing: &Canvas,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let place = div()
            .debug_selector(|| format!("ui-node-{id}"))
            .min_w_0()
            .min_h_0();
        let state = self.canvases.get(&id);
        let camera = state.map_or(Camera::STILL, |state| state.camera);
        let shown = state.and_then(|state| state.shown.clone());
        if let Some(Err(reason)) = shown {
            let text = format!("This drawing cannot be shown: {reason}.");
            return crate::image::problem(place, text, colors);
        }
        let shown = shown.and_then(Result::ok);
        let (colors, font_size) = (*colors, self.font_size);
        let fonts = [self.font.clone(), font(self.code_font.clone())];
        let (wants_pointer, navigable) = (drawing.pointer, drawing.navigable);
        let view = cx.entity().downgrade();
        let listener = view.clone();
        let drawn = canvas(
            move |bounds, window, cx| {
                let view = view.clone();
                // After the draw, which the event could otherwise change half way.
                cx.defer(move |cx| {
                    let _ = view.update(cx, |view, cx| view.canvas_drawn(id, bounds.size, cx));
                });
                let listens = wants_pointer || navigable;
                listens.then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal))
            },
            move |bounds, hitbox, window, cx| {
                if let Some(hitbox) = &hitbox {
                    if wants_pointer {
                        Self::listen_to_pointer(id, hitbox, &listener, window);
                    }
                    if navigable {
                        Self::listen_to_scrolling(id, hitbox, &listener, window);
                    }
                }
                let camera = Camera {
                    shift: bounds.origin + camera.shift,
                    ..camera
                };
                let Some(drawing) = shown else {
                    return;
                };
                let mut paths = drawing.paths.iter();
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for command in drawing.commands.iter() {
                        if let Command::Path { fill, stroke, .. } = command {
                            let colors_of = [*fill, stroke.map(|stroke| stroke.color)]
                                .map(|color| color.map(|color| color.resolve(&colors)));
                            let built = paths.next().into_iter().flatten();
                            for (triangles, color) in built.zip(colors_of) {
                                if let Some(color) = color.filter(|_| !triangles.is_empty()) {
                                    window.paint_path(placed(triangles, camera), color);
                                }
                            }
                        } else {
                            paint(command, camera, &colors, &fonts, font_size, window, cx);
                        }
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

/// What the pointer did, `at` a position of the commands.
fn pointer(
    node: NodeId,
    action: PointerAction,
    at: Position,
    button: Option<MouseButton>,
    modifiers: Modifiers,
) -> Event {
    Event::CanvasPointer {
        node,
        action,
        position: at,
        button,
        click_count: 0,
        modifiers,
    }
}

fn paint(
    command: &Command,
    camera: Camera,
    colors: &ThemeColors,
    [base, code]: &[Font; 2],
    base_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    match command {
        Command::Rectangle { .. } => {
            if let Some(quad) = quad(command, camera, colors) {
                window.paint_quad(quad);
            }
        }
        // Drawn from what was built of it.
        Command::Path { .. } => {}
        Command::Text {
            at,
            content,
            align,
            size,
            color,
            bold,
            monospace,
        } => {
            let size = size.map_or(base_size, |size| px(size.max(1.0))) * camera.zoom;
            // Each size has its own pictures of the letters, which are kept: not one for each
            // step of a zoom.
            let size = px((f32::from(size) * 4.0).round() / 4.0);
            let height = size * 1.5;
            let middle = camera.place(*at);
            let seen = window.content_mask().bounds;
            // Too small to be read, or out of sight.
            if size < px(1.0) || middle.y + height < seen.top() || middle.y - height > seen.bottom()
            {
                return;
            }
            let mut font = if *monospace {
                code.clone()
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
            let origin = middle - point(before, height / 2.0);
            // What cannot be drawn is left out.
            let _ = line.paint(origin, height, window, cx);
        }
    }
}

/// A rectangle as GPUI draws it, whose border is inside its bounds. `None` for one without
/// a size.
fn quad(command: &Command, camera: Camera, colors: &ThemeColors) -> Option<PaintQuad> {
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
        origin: camera.place(Position {
            x: origin.x - around,
            y: origin.y - around,
        }),
        size: size(
            px((width + line) * camera.zoom),
            px((height + line) * camera.zoom),
        ),
    };
    let fill = fill.map_or_else(transparent_black, |fill| fill.resolve(colors));
    Some(PaintQuad {
        bounds,
        corner_radii: Corners::all(px(corner * camera.zoom)),
        background: fill.into(),
        border_widths: Edges::all(px(line * camera.zoom)),
        border_color: stroke.map_or_else(transparent_black, |it| it.color.resolve(colors)),
        border_style: match stroke {
            Some(stroke) if stroke.dashed => BorderStyle::Dashed,
            _ => BorderStyle::Solid,
        },
    })
}

/// Checks a drawing and builds its paths, or says why not.
fn build(commands: Arc<[Command]>) -> Result<Drawing, &'static str> {
    check(&commands)?;
    let start = Instant::now();
    let mut paths = Vec::new();
    for command in commands.iter() {
        let Command::Path {
            steps,
            fill,
            stroke,
        } = command
        else {
            continue;
        };
        let path = outline(steps);
        let mut built = [Vec::new(), Vec::new()];
        if fill.is_some() {
            built[0] = filled(&path).ok_or(TOO_COMPLEX)?;
        }
        if let Some(stroke) = stroke.filter(|stroke| stroke.width > 0.0) {
            built[1] = stroked(&path, stroke).ok_or(TOO_COMPLEX)?;
        }
        paths.push(built);
        if start.elapsed() > MAX_BUILDING {
            return Err(TOO_COMPLEX);
        }
    }
    let extent = extent(&commands, &paths);
    Ok(Drawing {
        commands,
        paths,
        extent,
    })
}

fn extent(commands: &[Command], paths: &[[Triangles; 2]]) -> [Position; 2] {
    let mut extent: Option<[Position; 2]> = None;
    let mut cover = |position: Position| {
        let [from, to] = extent.get_or_insert([position; 2]);
        (from.x, from.y) = (from.x.min(position.x), from.y.min(position.y));
        (to.x, to.y) = (to.x.max(position.x), to.y.max(position.y));
    };
    for command in commands {
        let (x, y, width, height) = match command {
            Command::Rectangle {
                origin,
                width,
                height,
                ..
            } => (origin.x, origin.y, *width, *height),
            Command::Text {
                at,
                content,
                align,
                size,
                ..
            } => {
                let size = size.unwrap_or(13.0);
                let width = content.chars().count() as f32 * size * 0.6;
                let before = match align {
                    TextAlign::Start => 0.0,
                    TextAlign::Middle => width / 2.0,
                    TextAlign::End => width,
                };
                (at.x - before, at.y - size / 2.0, width, size)
            }
            Command::Path { .. } => continue,
        };
        cover(Position { x, y });
        cover(Position {
            x: x + width,
            y: y + height,
        });
    }
    paths
        .iter()
        .flatten()
        .flatten()
        .flatten()
        .copied()
        .for_each(cover);
    extent.unwrap_or([Position { x: 0.0, y: 0.0 }; 2])
}

fn outline(steps: &[PathStep]) -> lyon::path::Path {
    let at = |position: &Position| lyon::math::point(position.x, position.y);
    let mut builder = lyon::path::Path::builder().with_svg();
    // A path starts somewhere, whatever its first step is.
    if !matches!(steps.first(), None | Some(PathStep::MoveTo(_))) {
        builder.move_to(lyon::math::point(0.0, 0.0));
    }
    for step in steps {
        match step {
            PathStep::MoveTo(to) => {
                builder.move_to(at(to));
            }
            PathStep::LineTo(to) => {
                builder.line_to(at(to));
            }
            PathStep::QuadraticTo { control, to } => {
                builder.quadratic_bezier_to(at(control), at(to));
            }
            PathStep::CubicTo { controls, to } => {
                builder.cubic_bezier_to(at(&controls[0]), at(&controls[1]), at(to));
            }
            PathStep::Close => builder.close(),
        }
    }
    builder.build()
}

/// The corners are counted with 16 bits, which also limits the time a tangled path takes:
/// `None` for one with more.
fn filled(path: &lyon::path::Path) -> Option<Triangles> {
    let mut buffers = VertexBuffers::<Position, u16>::new();
    let corner = |vertex: FillVertex| position(vertex.position());
    let mut output = BuffersBuilder::new(&mut buffers, corner);
    let mut tessellator = FillTessellator::new();
    tessellator
        .tessellate_path(path, &FillOptions::default(), &mut output)
        .ok()?;
    Some(triangles(&buffers))
}

fn stroked(path: &lyon::path::Path, stroke: Stroke) -> Option<Triangles> {
    let dashed = stroke.dashed.then(|| dashes(path));
    let mut buffers = VertexBuffers::<Position, u16>::new();
    let corner = |vertex: StrokeVertex| position(vertex.position());
    let mut output = BuffersBuilder::new(&mut buffers, corner);
    let options = StrokeOptions::default().with_line_width(stroke.width);
    let mut tessellator = StrokeTessellator::new();
    tessellator
        .tessellate_path(dashed.as_ref().unwrap_or(path), &options, &mut output)
        .ok()?;
    Some(triangles(&buffers))
}

fn dashes(path: &lyon::path::Path) -> lyon::path::Path {
    let mut builder = lyon::path::Path::builder();
    let measured = PathMeasurements::from_path(path, 0.1);
    let length = measured.length();
    if length > 0.0 {
        let mut sampler = measured.create_sampler(path, SampleType::Distance);
        let count = (length / (2.0 * DASH)).ceil() as usize;
        for dash in 0..count {
            let start = dash as f32 * 2.0 * DASH;
            sampler.split_range(start..(start + DASH).min(length), &mut builder);
        }
    }
    builder.build()
}

fn position(point: lyon::math::Point) -> Position {
    Position {
        x: point.x,
        y: point.y,
    }
}

fn triangles(buffers: &VertexBuffers<Position, u16>) -> Triangles {
    let corners = buffers.indices.as_chunks::<3>().0.iter();
    corners
        .map(|corners| corners.map(|corner| buffers.vertices[usize::from(corner)]))
        .collect()
}

/// The triangles of a path as GPUI draws them.
fn placed(triangles: &Triangles, camera: Camera) -> Path<Pixels> {
    let at = |position: Position| camera.place(position);
    let mut path = Path::new(at(triangles[0][0]));
    // All of each triangle is inside: the edges are not curves.
    let inside = (point(0.0, 1.0), point(0.0, 1.0), point(0.0, 1.0));
    for [a, b, c] in triangles {
        path.push_triangle((at(*a), at(*b), at(*c)), inside);
    }
    path
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::TestAppContext;

    use super::*;
    use crate::{Node, Patch, Tree};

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
        let camera = Camera {
            shift: point(px(100.0), px(100.0)),
            zoom: 1.0,
        };
        let colors = xm_theme::Theme::dark().colors;
        let drawn = quad(&rectangle(50.0, Some(STROKE)), camera, &colors).unwrap();
        let expected = Bounds::new(point(px(109.0), px(119.0)), size(px(32.0), px(22.0)));
        assert_eq!(drawn.bounds, expected);
        // As round as it can be.
        assert_eq!(drawn.corner_radii, Corners::all(px(11.0)));
        assert_eq!(drawn.border_color, colors.border);
        assert_eq!(drawn.background, colors.elevated_background.into());
        let light = xm_theme::Theme::light().colors;
        let drawn = quad(&rectangle(0.0, None), camera, &light).unwrap();
        assert_eq!(drawn.bounds.size, size(px(30.0), px(20.0)));
        assert_eq!(drawn.background, light.elevated_background.into());
        // All of it is zoomed, its edge too.
        let twice = Camera {
            zoom: 2.0,
            ..camera
        };
        let drawn = quad(&rectangle(50.0, Some(STROKE)), twice, &colors).unwrap();
        let expected = Bounds::new(point(px(118.0), px(138.0)), size(px(64.0), px(44.0)));
        assert_eq!(drawn.bounds, expected);
        assert_eq!(drawn.corner_radii, Corners::all(px(22.0)));
        assert_eq!(drawn.border_widths, Edges::all(px(4.0)));
    }

    #[test]
    fn the_longest_line_is_drawn_and_what_is_past_the_limits_is_not() {
        let longest = line(MAX_COMMAND_ELEMENTS - 1, STROKE);
        let built = build([longest.clone(), line(0, STROKE)].into()).unwrap();
        assert!(built.paths[0][1].len() > MAX_COMMAND_ELEMENTS);
        assert!(built.paths[1][1].is_empty());

        let many = "it has too many elements";
        assert_eq!(check(std::slice::from_ref(&longest)), Ok(()));
        assert_eq!(check(&[line(MAX_COMMAND_ELEMENTS, STROKE)]), Err(many));
        assert_eq!(check(&vec![longest; 6]), Err(many));
        let mut shapes = vec![rectangle(0.0, None); MAX_COMMANDS];
        assert_eq!(check(&shapes), Ok(()));
        shapes.push(rectangle(0.0, None));
        assert_eq!(check(&shapes), Err(many));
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

    #[test]
    fn a_path_is_built_into_what_covers_it() {
        let at = |x, y| PathStep::LineTo(Position { x, y });
        let square = [
            at(10.0, 0.0),
            at(10.0, 10.0),
            at(0.0, 10.0),
            PathStep::Close,
        ];
        let area = |dashed, fill| {
            let path = Command::Path {
                steps: square.to_vec(),
                fill,
                stroke: Some(Stroke { dashed, ..STROKE }),
            };
            let built = build([path].into()).unwrap();
            let area = |[a, b, c]: &[Position; 3]| {
                ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() / 2.0
            };
            [0, 1].map(|part| built.paths[0][part].iter().map(area).sum::<f32>())
        };
        // A stroke 2 wide centred on the edge: a square of 12 less one of 8.
        let [fill, stroke] = area(false, Some(Color::Text));
        assert!((fill - 100.0).abs() < 0.1 && (stroke - 80.0).abs() < 0.1);
        // Half of it in dashes, and nothing inside.
        let [fill, stroke] = area(true, None);
        assert!(fill == 0.0 && (stroke - 40.0).abs() < 4.0, "{stroke}");

        // Curves this long have more corners than are counted: it is given up.
        let curve = |i: u16| PathStep::CubicTo {
            controls: [900.0, -900.0].map(|y| Position { x: i.into(), y }),
            to: Position { x: 0.0, y: 0.0 },
        };
        let path = Command::Path {
            steps: (0..2000).map(curve).collect(),
            fill: None,
            stroke: Some(STROKE),
        };
        assert_eq!(build([path].into()).err(), Some(TOO_COMPLEX));
    }

    #[gpui::test]
    fn the_plugin_is_told_the_size_and_the_last_drawing_is_shown(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let tree = |commands: Vec<Command>| Tree {
            root: 1,
            nodes: vec![Node {
                id: 1,
                kind: NodeKind::Canvas(Canvas {
                    width: None,
                    height: None,
                    commands: commands.into(),
                    pointer: false,
                    navigable: false,
                }),
                children: Vec::new(),
            }],
        };
        let sizes = Rc::new(RefCell::new(Vec::new()));
        let seen = sizes.clone();
        let first = tree(vec![line(3, STROKE)]);
        let (view, cx) = cx.add_window_view(|window, cx| {
            cx.subscribe(&cx.entity(), move |_, _, event: &Event, _| {
                if let Event::CanvasResized {
                    node: 1,
                    width,
                    height,
                    character_width,
                } = event
                {
                    assert!(*character_width > 0.0);
                    seen.borrow_mut().push((*width, *height));
                }
            })
            .detach();
            TreeView::new(first, window, cx).unwrap()
        });
        let wait = |cx: &mut gpui::VisualTestContext| {
            cx.executor().advance_clock(TELL_INTERVAL);
            cx.run_until_parked();
        };
        wait(cx);
        assert_eq!(sizes.borrow().len(), 1, "{sizes:?}");
        // Several sizes in a moment: the first at once, then the one it ends with.
        for width in [216.0, 316.0, 416.0] {
            cx.simulate_resize(size(px(width), px(116.0)));
        }
        wait(cx);
        assert_eq!(sizes.borrow()[1..], [(200.0, 100.0), (400.0, 100.0)]);

        // Changes that come faster than they are built: the last one is what stays, and the
        // size, which is the same, is not told again.
        let mut last = None;
        for points in 4..8 {
            let tree = tree(vec![line(points, STROKE)]);
            let NodeKind::Canvas(canvas) = &tree.nodes[0].kind else {
                unreachable!()
            };
            last = Some(canvas.commands.clone());
            view.update_in(cx, |view, window, cx| {
                view.apply([Patch::SetTree(tree)], window, cx).unwrap();
                assert!(view.canvases[&1].shown.is_some());
            });
        }
        wait(cx);
        view.read_with(cx, |view, _| {
            let shown = view.canvases[&1].shown.as_ref().unwrap().as_ref();
            let shown = &shown.ok().unwrap().commands;
            assert!(Arc::ptr_eq(shown, last.as_ref().unwrap()));
        });
        assert_eq!(sizes.borrow().len(), 3);
    }

    #[gpui::test]
    fn the_font_of_code_is_that_of_the_settings_and_the_plugin_is_told(cx: &mut TestAppContext) {
        use xm_settings::{READ_INTERVAL, Settings, SettingsRegistry};

        let file = std::env::temp_dir().join(format!("xm-ui-tree-font-{}", std::process::id()));
        let mut registry = SettingsRegistry::default();
        xm_editor::register_settings(&mut registry).unwrap();
        std::fs::write(&file, "editor.font_family = 'Courier'").unwrap();
        cx.update(|cx| {
            xm_theme::init(cx);
            Settings::init(registry, Some(file.clone()), cx);
        });
        let canvas = Canvas {
            width: None,
            height: None,
            commands: Arc::new([]),
            pointer: false,
            navigable: false,
        };
        let node = |id, kind, children| Node { id, kind, children };
        let tree = Tree {
            root: 1,
            nodes: vec![
                node(1, NodeKind::Column, vec![2, 3]),
                node(2, NodeKind::Markdown("`code`".into()), Vec::new()),
                node(3, NodeKind::Canvas(canvas), Vec::new()),
            ],
        };
        let told = Rc::new(RefCell::new(0));
        let seen = told.clone();
        let (view, cx) = cx.add_window_view(|window, cx| {
            cx.subscribe(&cx.entity(), move |_, _, event: &Event, _| {
                if let Event::CanvasResized { node: 3, .. } = event {
                    *seen.borrow_mut() += 1;
                }
            })
            .detach();
            TreeView::new(tree, window, cx).unwrap()
        });
        let wait = |cx: &mut gpui::VisualTestContext| {
            cx.executor().advance_clock(READ_INTERVAL);
            cx.run_until_parked();
            view.read_with(cx, |view, _| view.code_font.to_string())
        };
        assert_eq!((wait(cx).as_str(), *told.borrow()), ("Courier", 1));
        // Its characters may have another width, though the canvas has the same size.
        std::fs::write(&file, "editor.font_family = 'Monaco'").unwrap();
        assert_eq!((wait(cx).as_str(), *told.borrow()), ("Monaco", 2));
        std::fs::write(
            &file,
            "editor.font_family = 'Monaco'\neditor.font_size = 20",
        )
        .unwrap();
        assert_eq!((wait(cx).as_str(), *told.borrow()), ("Monaco", 2));
        let _ = std::fs::remove_file(&file);
    }

    #[gpui::test]
    fn the_pointer_is_reported_to_a_canvas_that_asks_for_it(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let canvas = |id, pointer| Node {
            id,
            kind: NodeKind::Canvas(Canvas {
                width: Some(100),
                height: Some(50),
                commands: Arc::new([]),
                pointer,
                navigable: false,
            }),
            children: Vec::new(),
        };
        let list = Node {
            id: 1,
            kind: NodeKind::List,
            children: vec![2, 3],
        };
        let tree = Tree {
            root: 1,
            nodes: vec![list, canvas(2, true), canvas(3, false)],
        };
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let (_view, cx) = cx.add_window_view(|window, cx| {
            cx.subscribe(&cx.entity(), move |_, _, event: &Event, _| {
                seen.borrow_mut().push(match event {
                    Event::CanvasPointer {
                        node: 2,
                        action,
                        position,
                        button,
                        click_count,
                        modifiers,
                    } => {
                        let button = button.map_or("-".into(), |button| format!("{button:?}"));
                        let shift = if modifiers.shift { " shift" } else { "" };
                        let Position { x, y } = position;
                        format!("{action:?} {x},{y} {button} {click_count}{shift}")
                    }
                    Event::CanvasResized { .. } => return,
                    other => format!("{other:?}"),
                });
            })
            .detach();
            TreeView::new(tree, window, cx).unwrap()
        });
        cx.run_until_parked();
        let [asks, other] = ["ui-node-2", "ui-node-3"].map(|it| {
            // The last one with this name is the canvas, inside its item of the list.
            cx.debug_bounds(it).unwrap().origin
        });
        let at = |x, y| asks + point(px(x), px(y));
        let (left, none) = (MouseButton::Left, Modifiers::default());

        // Hovered, pressed, dragged out of it and released there.
        cx.simulate_mouse_move(at(10.0, 20.0), None, none);
        cx.simulate_mouse_down(at(10.0, 20.0), left, Modifiers::shift());
        cx.simulate_mouse_move(at(-5.0, 300.0), Some(left), none);
        cx.simulate_mouse_up(at(-5.0, 300.0), left, none);
        cx.simulate_mouse_move(at(-5.0, 300.0), None, none);
        cx.simulate_mouse_move(at(-6.0, 300.0), None, none);
        let expected = [
            "Moved 10,20 - 0",
            "Pressed 10,20 Left 1 shift",
            "Moved -5,300 Left 0",
            "Released -5,300 Left 0",
            "Left -5,300 - 0",
        ];
        assert_eq!(events.take(), expected);

        // Released where the window did not see it: the next move says so.
        cx.simulate_mouse_down(at(1.0, 1.0), MouseButton::Right, none);
        cx.simulate_mouse_move(at(2.0, 2.0), None, none);
        let expected = [
            "Pressed 1,1 Right 1",
            "Released 2,2 Right 0",
            "Moved 2,2 - 0",
        ];
        assert_eq!(events.take(), expected);

        // One that does not ask is part of its item of the list.
        cx.simulate_click(other + point(px(5.0), px(5.0)), none);
        assert_eq!(events.take().last().unwrap(), "Click(3)");
    }

    #[gpui::test]
    fn a_navigable_canvas_is_panned_and_zoomed(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        // A canvas of 100 by 50 in the corner, with a drawing of 300 by 40.
        let tree = |navigable, width| Tree {
            root: 1,
            nodes: vec![Node {
                id: 1,
                kind: NodeKind::Canvas(Canvas {
                    width: Some(100),
                    height: Some(50),
                    commands: Arc::new([Command::Rectangle {
                        origin: Position { x: 0.0, y: 0.0 },
                        width,
                        height: 40.0,
                        radius: 0.0,
                        fill: Some(Color::Text),
                        stroke: None,
                    }]),
                    pointer: true,
                    navigable,
                }),
                children: Vec::new(),
            }],
        };
        let moves = Rc::new(RefCell::new(Vec::new()));
        let seen = moves.clone();
        let first = tree(true, 300.0);
        let (view, cx) = cx.add_window_view(|window, cx| {
            cx.subscribe(&cx.entity(), move |_, _, event: &Event, _| {
                if let Event::CanvasPointer { position, .. } = event {
                    let rounded = |it: f32| (it * 10.0).round() / 10.0;
                    seen.borrow_mut()
                        .push((rounded(position.x), rounded(position.y)));
                }
            })
            .detach();
            TreeView::new(first, window, cx).unwrap()
        });
        cx.run_until_parked();
        let corner = cx.debug_bounds("ui-node-1").unwrap().origin;
        let at = corner + point(px(60.0), px(20.0));
        let scroll = |cx: &mut gpui::VisualTestContext, x, y, modifiers| {
            cx.simulate_event(ScrollWheelEvent {
                position: at,
                delta: gpui::ScrollDelta::Pixels(point(px(x), px(y))),
                modifiers,
                ..Default::default()
            });
            cx.run_until_parked();
        };
        let (none, zoom) = (Modifiers::default(), Modifiers::secondary_key());
        cx.simulate_mouse_move(at, None, none);
        assert_eq!(moves.take(), [(60.0, 20.0)]);

        // To the right, and no further than its edge and the margin; down there is nothing.
        scroll(cx, -50.0, -30.0, none);
        assert_eq!(moves.take(), [(110.0, 20.0)]);
        scroll(cx, -5000.0, 0.0, none);
        assert_eq!(moves.take(), [(280.0, 20.0)]);
        scroll(cx, -10.0, -10.0, none);
        assert!(moves.take().is_empty());

        // What is under the pointer stays there while zooming in, up to the limit, and a
        // scroll then moves the drawing by less.
        scroll(cx, 0.0, 100.0, zoom);
        scroll(cx, 0.0, 5000.0, zoom);
        assert_eq!(moves.take(), [(280.0, 20.0); 2]);
        scroll(cx, 40.0, 0.0, none);
        cx.simulate_click(at + point(px(8.0), px(4.0)), none);
        assert_eq!(moves.take(), [(270.0, 20.0), (272.0, 21.0), (272.0, 21.0)]);

        // Zoomed out as far as it goes, all of it is inside the canvas: 32 by 5.
        scroll(cx, 0.0, -5000.0, zoom);
        view.read_with(cx, |view, _| {
            let camera = view.canvases[&1].camera;
            assert!((camera.zoom - MIN_ZOOM).abs() < 1e-6);
            let (x, y) = (f32::from(camera.shift.x), f32::from(camera.shift.y));
            assert!((0.0..=68.0).contains(&x) && (0.0..=45.0).contains(&y));
        });

        // One that is not navigable is as its commands say.
        view.update_in(cx, |view, window, cx| {
            let still = [Patch::SetTree(tree(false, 300.0))];
            view.apply(still, window, cx).unwrap();
        });
        cx.run_until_parked();
        moves.take();
        scroll(cx, -50.0, 0.0, none);
        cx.simulate_mouse_move(at, None, none);
        assert_eq!(moves.take(), [(60.0, 20.0)]);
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
                pointer: false,
                navigable: false,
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
        let gaps = px(16.0);
        assert_eq!(
            filling.height + fixed.height + wrong.height + gaps,
            px(600.0)
        );
        // The reason, in place of the drawing.
        assert!(wrong.height > px(10.0));
    }
}
