//! Run and debug, at the right of the editor's tabs (decision-39): once, over the pane at the
//! top right. The configuration to run is shown by its name, with a menu to choose another,
//! and two buttons run it and debug it; while it runs, the first stops it. What is run is
//! what the Debug panel lists: the configurations that were found (see
//! `run_configurations.rs`) and the user's compounds. Until the user chooses, it is the first
//! of them; with none, there are no controls.
//!
//! While something is being debugged they are instead those of the selected session: see
//! `debug_control.rs`.

use std::path::PathBuf;
use xm_theme::OneLine;

use gpui::{
    Action, Context, Div, MouseButton, MouseDownEvent, Pixels, SharedString, Stateful,
    Subscription, WeakEntity, Window, div, point, prelude::*, px,
};
use xm_icons::{Icon, icon};

use crate::debug_control::DebugControl;
use crate::debug_sessions::DebugSessionState;
use crate::icon_button::icon_button;
use crate::tabs::EDITOR_TABS_HEIGHT;
use crate::window_frame::SURFACE_BORDER;
use crate::{
    CommandPalette, ContextMenuItem, PaletteEvent, RunConfigurations, RunStatus, Workspace,
};

const BUTTON: Pixels = px(30.0);
const GAP: Pixels = px(2.0);
const PADDING: Pixels = px(8.0);

/// What is drawn, and how many buttons there are in it.
type Controls = (Div, usize);

/// Something the user can choose to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunChoice {
    /// The configuration `id` that `owner` found in `root`.
    Configuration {
        owner: String,
        root: PathBuf,
        id: String,
    },
    /// The compound with this name.
    Compound(String),
}

impl RunChoice {
    /// As it is written with what is remembered of the folder.
    pub(crate) fn to_saved(&self) -> xm_project::ChosenRun {
        match self.clone() {
            Self::Configuration { owner, root, id } => {
                xm_project::ChosenRun::Configuration { owner, root, id }
            }
            Self::Compound(name) => xm_project::ChosenRun::Compound { name },
        }
    }

    pub(crate) fn from_saved(saved: &xm_project::ChosenRun) -> Self {
        match saved.clone() {
            xm_project::ChosenRun::Configuration { owner, root, id } => {
                Self::Configuration { owner, root, id }
            }
            xm_project::ChosenRun::Compound { name } => Self::Compound(name),
        }
    }
}

/// Chooses what the run and debug buttons beside the tabs are for.
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = workspace, no_json)]
pub struct ChooseRun(pub RunChoice);

/// The controls: a view of its own, drawn by the pane that has them.
pub(crate) struct RunControls {
    workspace: WeakEntity<Workspace>,
    _runs_changed: Subscription,
}

impl RunControls {
    pub(crate) fn new(workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        Self {
            workspace,
            _runs_changed: cx.observe_global::<RunConfigurations>(|_, cx| cx.notify()),
        }
    }
}

impl Render for RunControls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = self.workspace.update(cx, |workspace, cx| {
            let debugging = workspace.render_debug_controls(cx);
            debugging.or_else(|| workspace.render_run_controls(cx))
        });
        let Some((mut controls, buttons)) = controls.ok().flatten() else {
            return div();
        };
        // In a narrow pane the words give way, and after them the tabs; never the buttons.
        controls.style().flex_shrink = Some(1000.0);
        controls
            .min_w((BUTTON + GAP) * buttons as f32 + PADDING)
            .flex()
            .items_center()
            .justify_end()
            .gap(GAP)
            .pr(PADDING)
            // A press that hits no button does not take the keyboard either.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }
}

/// A button of the controls.
pub(crate) fn control_button(
    id: &'static str,
    title: String,
    drawing: Icon,
    color: gpui::Hsla,
) -> Stateful<Div> {
    icon_button(id.into(), title.into(), (BUTTON, drawing, px(18.0)), color)
}

/// What a press on a button of the controls does, leaving the keyboard where it is.
pub(crate) fn pressed(
    cx: &mut Context<Workspace>,
    act: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
        cx.stop_propagation();
        window.prevent_default();
        act(this, window, cx);
        cx.notify();
    })
}

/// Why a program is stopped, in words, from the reason its adapter gave.
pub(crate) fn paused_text(reason: Option<&str>) -> &'static str {
    match reason {
        Some(reason) if reason.contains("breakpoint") => "Paused on breakpoint",
        Some("exception") => "Paused on exception",
        Some("entry") => "Paused on entry",
        Some("step") => "Paused after a step",
        _ => "Paused",
    }
}

impl Workspace {
    /// What can be chosen, with the name of each: the compounds, then the configurations.
    /// With several project roots, a configuration's name has its root's after it.
    pub fn run_choices(&self, cx: &gpui::App) -> Vec<(RunChoice, String)> {
        let all = cx.try_global::<RunConfigurations>();
        let of_root = |(owner, root)| {
            let said = all.and_then(|all| all.of(owner, root)).unwrap_or_default();
            said.iter().map(move |it| (owner, root, it))
        };
        let found: Vec<_> = self.run_roots().flat_map(of_root).collect();
        let several = found.iter().any(|(_, root, _)| *root != found[0].1);
        let configurations = found.into_iter().map(|(owner, root, it)| {
            let choice = RunChoice::Configuration {
                owner: owner.into(),
                root: root.into(),
                id: it.id.clone(),
            };
            let folder = root.file_name().unwrap_or(root.as_os_str());
            let name = match several {
                true => format!("{} ({})", it.label, folder.to_string_lossy()),
                false => it.label.clone(),
            };
            (choice, name)
        });
        let compounds = self.run_compounds().iter();
        let compounds = compounds.map(|it| (RunChoice::Compound(it.name.clone()), it.name.clone()));
        compounds.chain(configurations).collect()
    }

    /// What the run and debug buttons are for, and its name: what the user chose, or the
    /// first there is if it cannot be run now.
    pub fn chosen_run(&self, cx: &gpui::App) -> Option<(RunChoice, String)> {
        let mut choices = self.run_choices(cx);
        let chosen = |(choice, _): &(RunChoice, String)| Some(choice) == self.chosen_run.as_ref();
        let at = choices.iter().position(chosen).unwrap_or(0);
        (at < choices.len()).then(|| choices.swap_remove(at))
    }

    pub(crate) fn choose_run(&mut self, choice: RunChoice, cx: &mut Context<Self>) {
        self.chosen_run = Some(choice);
        // Kept with what else is remembered of the folder.
        self.save_session(cx);
        cx.notify();
    }

    /// Whether `choice` is running, and whether it says how it is debugged.
    fn run_choice_state(&self, choice: &RunChoice, cx: &gpui::App) -> (bool, bool) {
        match choice {
            RunChoice::Compound(name) => self.compound_state(name, cx),
            RunChoice::Configuration { owner, root, id } => {
                let all = cx.try_global::<RunConfigurations>();
                let said = all.and_then(|all| all.of(owner, root)).unwrap_or_default();
                (
                    self.run_status(owner, root, id)
                        .is_some_and(RunStatus::is_going),
                    said.iter().any(|it| it.id == *id && it.debug.is_some()),
                )
            }
        }
    }

    /// Run: Run Configuration: what can be run is listed, for the user to choose one, which
    /// is run without debugging: a compound, all of it.
    pub(crate) fn pick_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choices = self.run_choices(cx);
        if choices.is_empty() {
            return;
        }
        let item = |(index, (_, name)): (usize, &(RunChoice, String))| {
            (index.to_string().into(), SharedString::from(name.clone()))
        };
        let items: Vec<(SharedString, SharedString)> =
            choices.iter().enumerate().map(item).collect();
        self.file_finder = None;
        let picker =
            cx.new(|cx| CommandPalette::pick(items, "Run which configuration", window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let chosen = match event {
                    PaletteEvent::Confirmed(id) => {
                        id.parse().ok().and_then(|it: usize| choices.get(it))
                    }
                    PaletteEvent::Dismissed => None,
                };
                if let Some((choice, _)) = chosen {
                    this.start_choice(choice, false, window, cx);
                }
            },
        );
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }

    fn start_choice(
        &mut self,
        choice: &RunChoice,
        debug: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match choice {
            RunChoice::Compound(name) => self.start_compound(name, debug, window, cx),
            RunChoice::Configuration { owner, root, id } if debug => {
                self.debug_run(owner, root, id, window, cx);
            }
            RunChoice::Configuration { owner, root, id } => {
                self.start_run(owner, root, id, cx);
            }
        }
    }

    /// Debugs what is chosen, for Start Debugging on a file written in `language`, which
    /// is not debugged by itself.
    ///
    /// # Errors
    /// Why not, for the user: there is nothing to run, or what is chosen does not say how
    /// it is debugged.
    pub(crate) fn debug_chosen_run(
        &mut self,
        language: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let alone = format!("A {language} file is not debugged by itself");
        let Some((choice, name)) = self.chosen_run(cx) else {
            return Err(format!("{alone}, and nothing to run was found."));
        };
        if !self.run_choice_state(&choice, cx).1 {
            return Err(format!(
                "{alone}, and {name} does not say how it is debugged: \
                 choose something else beside the tabs."
            ));
        }
        self.start_choice(&choice, true, window, cx);
        Ok(())
    }

    fn stop_choice(&mut self, choice: &RunChoice, cx: &mut Context<Self>) {
        match choice {
            RunChoice::Compound(name) => self.stop_compound(name, cx),
            RunChoice::Configuration { owner, root, id } => {
                self.stop_run(owner, root, id);
                cx.notify();
            }
        }
    }

    /// The chosen configuration with its menu, and its buttons. `None` with nothing to run.
    fn render_run_controls(&self, cx: &mut Context<Self>) -> Option<Controls> {
        let (choice, name) = self.chosen_run(cx)?;
        let (running, debuggable) = self.run_choice_state(&choice, cx);
        let colors = xm_theme::colors(cx);
        let menu_top = xm_theme::sizes(cx).title_bar_height + SURFACE_BORDER + EDITOR_TABS_HEIGHT;
        let chooser = div()
            .debug_selector(|| "run-choice".into())
            .h(px(28.0))
            .max_w(px(200.0))
            .min_w_0()
            .pl(px(9.0))
            .pr(px(6.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .hover(|style| style.bg(colors.border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    let choices = this.run_choices(cx).into_iter();
                    let item = |(choice, name)| ContextMenuItem::new(name, ChooseRun(choice));
                    let position = point(event.position.x, menu_top);
                    this.open_header_menu(choices.map(item).collect(), position, window, cx);
                }),
            )
            .child(div().flex_1().min_w_0().one_line(name.clone()))
            .child(icon(Icon::ChevronDown, px(14.0), colors.text));

        let start = match running {
            true => {
                let choice = choice.clone();
                let title = format!("Stop {name}");
                control_button("run-stop", title, Icon::Square, colors.notification_error)
                    .on_mouse_down(
                        MouseButton::Left,
                        pressed(cx, move |this, _, cx| this.stop_choice(&choice, cx)),
                    )
            }
            false => {
                let choice = choice.clone();
                let title = format!("Run {name}");
                control_button("run-start", title, Icon::Play, colors.test_passed).on_mouse_down(
                    MouseButton::Left,
                    pressed(cx, move |this, window, cx| {
                        this.start_choice(&choice, false, window, cx);
                    }),
                )
            }
        };
        let (title, color) = match debuggable {
            true => (format!("Debug {name}"), colors.test_passed),
            false => (
                format!("{name} does not say how it is debugged"),
                colors.text_muted,
            ),
        };
        let debug =
            control_button("run-debug", title, Icon::Bug, color).when(debuggable, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.border))
                    .on_mouse_down(
                        MouseButton::Left,
                        pressed(cx, move |this, window, cx| {
                            this.start_choice(&choice, true, window, cx);
                        }),
                    )
            });
        let start = start
            .cursor_pointer()
            .hover(|style| style.bg(colors.border));
        // The menu stays in reach too: it counts as a button.
        Some((div().child(chooser).child(start).child(debug), 3))
    }

    /// What the controls say of the selected session: why its program is stopped, if it is,
    /// and with several sessions which one it is.
    pub(crate) fn debug_state_text(&self) -> Option<SharedString> {
        let session = self.selected_session()?;
        let stop = session.stop.as_ref().map(|(_, stop)| stop.reason.as_str());
        let paused = (session.state == DebugSessionState::Stopped).then(|| paused_text(stop));
        let name = (self.debug_sessions.len() > 1).then(|| session.configuration.as_ref());
        match (name, paused) {
            (Some(name), Some(paused)) => Some(format!("{name}: {paused}").into()),
            (name, paused) => Some(paused.or(name)?.to_string().into()),
        }
    }

    /// The controls of the selected session: its state in words, Continue or Pause, the
    /// steps, the two that go back if its adapter can, Restart and Stop. Those that do not
    /// apply now are dimmed, and do nothing. `None` while nothing is being debugged.
    fn render_debug_controls(&self, cx: &mut Context<Self>) -> Option<Controls> {
        let id = self.selected_session()?.id;
        let colors = xm_theme::colors(cx);
        let hover = move |button: Stateful<Div>| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(colors.border))
        };
        // Continue and Pause share a place: only one of them applies at a time.
        let first = match self.debug_control_applies(DebugControl::Pause) {
            true => DebugControl::Pause,
            false => DebugControl::Continue,
        };
        let steps = [
            DebugControl::StepOver,
            DebugControl::StepInto,
            DebugControl::StepOut,
        ];
        let back = [DebugControl::StepBack, DebugControl::ReverseContinue];
        let back = back.into_iter().filter(|_| self.debug_goes_back());
        let mut controls = Vec::new();
        for control in std::iter::once(first).chain(steps).chain(back) {
            let applies = self.debug_control_applies(control);
            let color = match control {
                _ if !applies => colors.text_muted,
                DebugControl::Continue | DebugControl::ReverseContinue => colors.test_passed,
                _ => colors.text,
            };
            let (name, drawing) = control.button();
            let button = control_button(name, control.label().into(), drawing, color);
            controls.push(button.when(applies, |button| {
                let act = pressed(cx, move |this, _, _| this.debug_control(control));
                hover(button).on_mouse_down(MouseButton::Left, act)
            }));
        }
        let restart = control_button(
            "debug-restart",
            "Restart".into(),
            Icon::RotateCw,
            colors.test_passed,
        );
        let act = pressed(cx, move |this, _, _| this.restart_debug_session(id));
        controls.push(hover(restart).on_mouse_down(MouseButton::Left, act));
        let stop = control_button(
            "debug-stop",
            "Stop".into(),
            Icon::Square,
            colors.notification_error,
        );
        let act = pressed(cx, |this, _, _| this.stop_debugging());
        controls.push(hover(stop).on_mouse_down(MouseButton::Left, act));

        let state = self.debug_state_text().map(|text| {
            div()
                .debug_selector(|| "debug-state".into())
                .min_w_0()
                .max_w(px(240.0))
                .text_size(px(12.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(colors.notification_warning)
                // Some room before the buttons, which goes with the text.
                .one_line(format!("{text}  "))
        });
        let buttons = controls.len();
        Some((div().children(state).children(controls), buttons))
    }
}
