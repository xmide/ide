//! The tab of a profile: that it is being recorded, and then what was found, as a flame graph
//! (see `flame_graph.rs`) and as a table of functions. Both lead to the source.

use std::cell::Cell;
use std::cmp::Reverse;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, FocusHandle, Focusable, KeyDownEvent,
    MouseMoveEvent, Pixels, Point, ScrollStrategy, SharedString, Stateful, Subscription,
    UniformListScrollHandle, WeakEntity, Window, canvas, div, prelude::*, px, uniform_list,
};
use xm_profile::{Function, Profile, Unit};
use xm_theme::{Appearance, OneLine};

use crate::flame_graph::{self, Look, ROW_HEIGHT, Rows};
use crate::profilers::{ProfileId, stop_profile};
use crate::{Notification, NotificationLevel, Workspace, notify};

const TABLE_ROW: Pixels = px(26.0);
const WEIGHT_WIDTH: Pixels = px(150.0);

/// How far the profile is.
enum State {
    Recording { stopping: bool },
    Failed(SharedString),
    Found(Rc<Profile>),
}

/// What is shown of a profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    FlameGraph,
    Functions,
}

/// The weight the functions are sorted by, the heaviest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    Own,
    Total,
}

pub(crate) struct ProfileTab {
    profile: ProfileId,
    workspace: WeakEntity<Workspace>,
    /// The folder of the project: what is in it is the user's own.
    root: PathBuf,
    state: State,
    /// Of each function, whether it is of the project and not of a library.
    own: Rc<[bool]>,
    pub(crate) shown: Shown,
    /// The call that has the whole width of the flame graph.
    pub(crate) zoomed: Option<usize>,
    /// The call under the pointer.
    pub(crate) hovered: Option<usize>,
    /// The width there is for the flame graph, once it was drawn, and what is drawn in it: with
    /// the width and the zoom that it is for.
    width: Pixels,
    pub(crate) rows: Option<(Pixels, Option<usize>, Rc<Rows>)>,
    /// Where the flame graph was last painted.
    origin: Rc<Cell<Point<Pixels>>>,
    pub(crate) by: By,
    /// The functions that weigh something, sorted.
    pub(crate) functions: Vec<usize>,
    chosen: usize,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    _closed: Subscription,
}

impl Focusable for ProfileTab {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ProfileTab {
    /// A tab for `profile`, which is being recorded in the project at `root`.
    pub(crate) fn new(
        profile: ProfileId,
        workspace: WeakEntity<Workspace>,
        root: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            profile,
            workspace,
            root,
            state: State::Recording { stopping: false },
            own: Rc::default(),
            shown: Shown::FlameGraph,
            zoomed: None,
            hovered: None,
            width: px(0.0),
            rows: None,
            origin: Rc::default(),
            by: By::Own,
            functions: Vec::new(),
            chosen: 0,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            // Closed, nobody is waiting for it. Does nothing if it is over.
            _closed: cx.on_release(move |_, cx| stop_profile(profile, cx)),
        }
    }

    /// It was recorded, or was not.
    pub(crate) fn finish(&mut self, result: Result<Profile, String>, cx: &mut Context<Self>) {
        self.state = match result {
            Ok(profile) if profile.total() == 0 => {
                State::Failed("Nothing was recorded: the program may have ended too soon.".into())
            }
            Ok(profile) => {
                let is_own = |it: &Function| {
                    let file = it.frame.file.as_ref();
                    file.is_some_and(|file| file.starts_with(&self.root))
                };
                self.own = profile.functions().iter().map(is_own).collect();
                State::Found(Rc::new(profile))
            }
            Err(error) => State::Failed(error.into()),
        };
        self.sort(cx);
    }

    fn profile(&self) -> Option<&Rc<Profile>> {
        match &self.state {
            State::Found(profile) => Some(profile),
            _ => None,
        }
    }

    fn sort(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.profile().cloned() else {
            return cx.notify();
        };
        let all = profile.functions();
        let mut functions: Vec<usize> = (0..all.len()).filter(|at| all[*at].total > 0).collect();
        functions.sort_by_key(|at| {
            let Function { own, total, .. } = all[*at];
            match self.by {
                By::Own => Reverse((own, total)),
                By::Total => Reverse((total, own)),
            }
        });
        self.functions = functions;
        self.choose(0, cx);
    }

    fn sort_by(&mut self, by: By, cx: &mut Context<Self>) {
        self.by = by;
        self.sort(cx);
    }

    /// Goes to the function at `index` of the table.
    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        self.chosen = index;
        self.scroll.scroll_to_item(index, ScrollStrategy::Top);
        cx.notify();
    }

    pub(crate) fn show(&mut self, shown: Shown, cx: &mut Context<Self>) {
        self.shown = shown;
        self.hovered = None;
        cx.notify();
    }

    pub(crate) fn zoom(&mut self, call: Option<usize>, cx: &mut Context<Self>) {
        self.zoomed = call;
        self.hovered = None;
        cx.notify();
    }

    /// Goes to the source of a function, if that is known.
    fn show_source(&self, function: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.profile() else {
            return;
        };
        let frame = &profile.functions()[function].frame;
        let Some(file) = frame.file.clone() else {
            return;
        };
        let line = frame.line.unwrap_or(0) as usize;
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                let stamp = workspace.files.stamp(&file);
                let go =
                    workspace.after_files(stamp, window, cx, move |this, stamp, window, cx| {
                        if stamp.is_some() {
                            this.show_line(&file, line, window, cx);
                            return;
                        }
                        // As that of a library that was built on another machine.
                        let text = format!("The source is not on this machine: {}", file.display());
                        notify(
                            Notification::new(NotificationLevel::Info, "Profile", text),
                            cx,
                        );
                    });
                go.detach();
            });
        });
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() || self.profile().is_none() {
            return;
        }
        let last = self.functions.len().saturating_sub(1);
        match (self.shown, event.keystroke.key.as_str()) {
            (Shown::FlameGraph, "escape") if self.zoomed.is_some() => self.zoom(None, cx),
            (Shown::Functions, "up") => self.choose(self.chosen.saturating_sub(1), cx),
            (Shown::Functions, "down") => self.choose((self.chosen + 1).min(last), cx),
            (Shown::Functions, "home") => self.choose(0, cx),
            (Shown::Functions, "end") => self.choose(last, cx),
            (Shown::Functions, "enter") => {
                if let Some(function) = self.functions.get(self.chosen) {
                    self.show_source(*function, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The boxes of the flame graph in the width there is.
    pub(crate) fn rows(&mut self) -> Rc<Rows> {
        let drawn = self.rows.as_ref();
        let drawn = drawn.filter(|it| (it.0, it.1) == (self.width, self.zoomed));
        if let Some((_, _, rows)) = drawn {
            return rows.clone();
        }
        let rows = match self.profile() {
            Some(profile) => flame_graph::rows(profile, self.zoomed, f32::from(self.width)),
            None => Rows::new(),
        };
        let rows = Rc::new(rows);
        self.rows = Some((self.width, self.zoomed, rows.clone()));
        rows
    }

    fn call_at(&mut self, at: Point<Pixels>) -> Option<usize> {
        flame_graph::call_at(&self.rows(), at - self.origin.get())
    }

    /// While it is recorded: that it is, and a button to have seen enough.
    fn render_recording(&self, stopping: bool, cx: &mut Context<Self>) -> Div {
        let text = match stopping {
            true => "Reading what was recorded\u{2026}",
            false => "Recording. It is shown when the program ends, or when you stop it.",
        };
        let stop = (!stopping).then(|| {
            xm_theme::button(true, cx)
                .id("profile-stop")
                .debug_selector(|| "profile-stop".into())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state = State::Recording { stopping: true };
                    let profile = this.profile;
                    // Once this can be changed: it may be over at once.
                    cx.defer(move |cx| stop_profile(profile, cx));
                    cx.notify();
                }))
                .child("Stop and Show")
        });
        let text = div()
            .text_color(xm_theme::colors(cx).text_muted)
            .child(text);
        div()
            .p_3()
            .flex()
            .items_center()
            .gap_3()
            .child(text)
            .children(stop)
    }

    fn render_header(&self, profile: &Profile, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let choice = |name: &'static str, shown: Shown, cx: &mut Context<Self>| {
            let is_chosen = self.shown == shown;
            div()
                .id(name)
                .debug_selector(move || format!("profile-{name}"))
                .px_2()
                .py(px(3.0))
                .rounded(px(5.0))
                .cursor_pointer()
                .when(is_chosen, |it| it.bg(colors.list_selection_background))
                .when(!is_chosen, |it| it.text_color(colors.text_muted))
                .on_click(cx.listener(move |this, _, _, cx| this.show(shown, cx)))
                .child(name)
        };
        let is_zoomed = self.shown == Shown::FlameGraph && self.zoomed.is_some();
        let reset = is_zoomed.then(|| {
            xm_theme::button(false, cx)
                .id("profile-reset")
                .debug_selector(|| "profile-reset".into())
                .on_click(cx.listener(|this, _, _, cx| this.zoom(None, cx)))
                .child("Reset Zoom")
        });
        let total = format!("{} in all", weight_text(profile.total(), profile.unit()));
        div()
            .flex_none()
            .h(px(40.0))
            .px_3()
            .flex()
            .items_center()
            .gap_1()
            .border_b_1()
            .border_color(colors.surface_border)
            .child(choice("Flame Graph", Shown::FlameGraph, cx))
            .child(choice("Functions", Shown::Functions, cx))
            .child(div().pl_2().text_color(colors.text_muted).child(total))
            .child(div().flex_1())
            .children(reset)
    }

    fn render_flame_graph(&mut self, profile: Rc<Profile>, cx: &mut Context<Self>) -> Div {
        let rows = self.rows();
        let height = ROW_HEIGHT * rows.len() as f32;
        // How wide it can be is known only when it is laid out.
        let this = cx.entity();
        let measure = canvas(
            move |bounds: Bounds<Pixels>, _, cx| {
                let id = this.entity_id();
                this.update(cx, |this, cx| {
                    if this.width != bounds.size.width {
                        this.width = bounds.size.width;
                        // While the window is drawn a notify asks for no other frame.
                        cx.defer(move |cx| cx.notify(id));
                    }
                });
            },
            |_, (), _, _| {},
        );
        let look = Look {
            is_dark: xm_theme::theme(cx).appearance == Appearance::Dark,
            font: gpui::font(".SystemUIFont"),
            mark: xm_theme::colors(cx).text,
        };
        let own = self.own.clone();
        let (hovered, origin) = (self.hovered, self.origin.clone());
        let graph = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                let is_own = |function: usize| own[function];
                let what = (&*profile, &*rows);
                let how = (&look, &origin);
                flame_graph::paint(what, (hovered, &is_own), how, bounds, window, cx);
            },
        );
        let hover = cx.listener(|this, event: &MouseMoveEvent, _, cx| {
            let hovered = this.call_at(event.position);
            if this.hovered != hovered {
                this.hovered = hovered;
                cx.notify();
            }
        });
        let click = cx.listener(|this, event: &ClickEvent, window, cx| {
            this.focus.focus(window);
            let Some(call) = this.call_at(event.position()) else {
                return;
            };
            match event.modifiers().secondary() {
                true => {
                    let Some(profile) = this.profile() else {
                        return;
                    };
                    let function = profile.calls()[call].function;
                    this.show_source(function, window, cx);
                }
                // The outermost of a program with one is all of it.
                false => this.zoom(Some(call), cx),
            }
        });
        div().relative().flex_1().min_h_0().p_2().child(
            div()
                .id("flame-graph")
                .debug_selector(|| "flame-graph".into())
                .size_full()
                .overflow_y_scroll()
                .cursor_pointer()
                .on_mouse_move(hover)
                .on_hover(cx.listener(|this, is_over: &bool, _, cx| {
                    if !is_over && this.hovered.take().is_some() {
                        cx.notify();
                    }
                }))
                .on_click(click)
                .child(measure.w_full().h(px(0.0)))
                .child(graph.w_full().h(height)),
        )
    }

    /// What the pointer is on, or what can be done.
    fn render_said(&self, profile: &Profile, cx: &App) -> Div {
        let colors = xm_theme::colors(cx);
        let strip = div()
            .debug_selector(|| "profile-said".into())
            .flex_none()
            .h(px(28.0))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .border_t_1()
            .border_color(colors.surface_border)
            .text_color(colors.text_muted);
        let Some(call) = self.hovered.or(self.zoomed) else {
            let key = match cfg!(target_os = "macos") {
                true => "\u{2318}",
                false => "Ctrl+",
            };
            return strip.child(format!("Click to zoom, {key}click to go to the source."));
        };
        let call = &profile.calls()[call];
        let function = &profile.functions()[call.function];
        let of = |weight| share_text(weight, profile);
        let name = div().one_line().text_color(colors.text);
        strip
            .child(name.child(function.frame.name.clone()))
            .child(div().flex_none().child(format!("{} total", of(call.total))))
            .child(div().flex_none().child(format!("{} own", of(call.own))))
            .child(div().one_line().child(self.place_text(function)))
    }

    /// Where a function is: from the project's folder, or the library it is in.
    fn place_text(&self, function: &Function) -> SharedString {
        let frame = &function.frame;
        let Some(file) = &frame.file else {
            return frame.module.clone().unwrap_or_default().into();
        };
        let file = file.strip_prefix(&self.root).unwrap_or(file);
        match frame.line {
            Some(line) => format!("{}:{}", file.display(), line + 1).into(),
            None => file.display().to_string().into(),
        }
    }

    fn render_functions(&self, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let title = |name: &'static str, by: By, cx: &mut Context<Self>| {
            let is_it = self.by == by;
            div()
                .id(name)
                .debug_selector(move || format!("profile-by-{name}"))
                .flex_none()
                .w(WEIGHT_WIDTH)
                .text_right()
                .cursor_pointer()
                .when(is_it, |it| it.text_color(colors.text))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(by, cx)))
                .child(format!("{name}{}", if is_it { " \u{2193}" } else { "" }))
        };
        let titles = div()
            .flex_none()
            .h(TABLE_ROW)
            .px_3()
            .flex()
            .items_center()
            .text_color(colors.text_muted)
            .child(div().flex_1().child("Function"))
            .child(title("Own", By::Own, cx))
            .child(title("Total", By::Total, cx));
        let rows = cx.processor(|this: &mut Self, range: std::ops::Range<usize>, _, cx| {
            let rows = range.filter_map(|index| this.render_function(index, cx));
            rows.collect::<Vec<_>>()
        });
        let list = uniform_list("profile-functions", self.functions.len(), rows)
            .track_scroll(self.scroll.clone())
            .size_full();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(titles)
            .child(div().flex_1().min_h_0().child(list))
    }

    fn render_function(&self, index: usize, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let colors = xm_theme::colors(cx);
        let profile = self.profile()?;
        let at = *self.functions.get(index)?;
        let function = &profile.functions()[at];
        let weight = |weight: u64| {
            let text = div().flex_none().w(WEIGHT_WIDTH).text_right();
            text.child(share_text(weight, profile))
        };
        let is_chosen = self.chosen == index;
        let has_source = function.frame.file.is_some();
        let row = div()
            .id(("profile-function", index))
            .debug_selector(move || format!("profile-function-{index}"))
            .w_full()
            .h(TABLE_ROW)
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .when(is_chosen, |row| row.bg(colors.list_selection_background))
            .hover(|row| row.bg(colors.list_selection_background))
            .when(has_source, |row| row.cursor_pointer())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window);
                this.chosen = index;
                this.show_source(at, window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap_3()
                    .child(div().one_line().child(function.frame.name.clone()))
                    .child(
                        div()
                            .flex_1()
                            .one_line()
                            .text_color(colors.text_muted)
                            .child(self.place_text(function)),
                    ),
            )
            .child(weight(function.own))
            .child(weight(function.total));
        Some(row)
    }
}

/// A weight as the user reads it.
fn weight_text(weight: u64, unit: Unit) -> String {
    let (steps, size): (&[&str], f64) = match unit {
        Unit::Microseconds => (&["\u{b5}s", "ms", "s"], 1000.0),
        Unit::Bytes => (&["bytes", "KB", "MB", "GB"], 1024.0),
        Unit::Count => return weight.to_string(),
    };
    let mut value = weight as f64;
    let mut step = 0;
    // What would be written as a whole next one is one.
    while step + 1 < steps.len() && value >= size - 0.05 {
        value /= size;
        step += 1;
    }
    match step {
        0 => format!("{weight} {}", steps[0]),
        _ => format!("{value:.1} {}", steps[step]),
    }
}

/// The same, with how much of the whole profile it is.
fn share_text(weight: u64, profile: &Profile) -> String {
    let share = weight as f64 * 100.0 / profile.total().max(1) as f64;
    let weight = weight_text(weight, profile.unit());
    format!("{weight}  {share:.1}%")
}

impl Render for ProfileTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let tab = div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .flex()
            .flex_col()
            .bg(colors.editor_background)
            .text_color(colors.text)
            .text_size(px(13.0));
        let shown: AnyElement = match &self.state {
            State::Recording { stopping } => {
                self.render_recording(*stopping, cx).into_any_element()
            }
            State::Failed(error) => {
                let error = div()
                    .debug_selector(|| "profile-failed".into())
                    .p_3()
                    .child(error.clone());
                error.text_color(colors.text_muted).into_any_element()
            }
            State::Found(profile) => {
                let profile = profile.clone();
                let header = self.render_header(&profile, cx);
                let content = match self.shown {
                    Shown::FlameGraph => self.render_flame_graph(profile.clone(), cx),
                    Shown::Functions => self.render_functions(cx),
                };
                let said =
                    (self.shown == Shown::FlameGraph).then(|| self.render_said(&profile, cx));
                return tab.child(header).child(content).children(said);
            }
        };
        tab.child(shown)
    }
}
