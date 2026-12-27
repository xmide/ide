//! The keyboard while it is for nobody: a question over the window went without an answer of the
//! user, who may still be typing one, as a passphrase (decision-107). What comes then goes to
//! no prompt, file or terminal, until the user chooses a place: with a click, with a command
//! that moves the keyboard, or with Escape, which gives it back to where it was.

use std::time::Duration;

use gpui::{
    App, Context, Div, FocusHandle, KeyDownEvent, KeyUpEvent, Subscription, WeakFocusHandle,
    Window, WindowId, div, prelude::*, px,
};

use crate::Workspace;
use crate::folder_window::workspaces;

/// Said in a question that does not take what is typed yet, as that may be for the one before.
pub(crate) const ANOTHER: &str = "This is another question. Press Tab or click here to answer it.";
/// Said while the keyboard is nowhere.
const NOWHERE: &str = "The question is not asked any more, and what you type goes nowhere. Click \
                       where you want to write, or press Escape to go back to where you were.";
/// A key that is held comes again sooner than this, however slow the system is set to repeat it.
const REPEATED: Duration = Duration::from_secs(2);

pub(crate) struct Nowhere {
    /// Has the keyboard then. Each window of the workspace has it.
    focus: FocusHandle,
    /// What had it before, and in which window.
    before: Option<(WindowId, WeakFocusHandle)>,
    /// Takes the Enter that answered a question for as long as it is held.
    held_enter: Option<Subscription>,
}

impl Nowhere {
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            before: None,
            held_enter: None,
        }
    }

    pub fn has_keyboard(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// What had the keyboard of `window` before, if it is still there.
    pub fn before(&self, window: &Window) -> Option<FocusHandle> {
        let (its, before) = self.before.as_ref()?;
        let is_here = *its == window.window_handle().window_id();
        before.upgrade().filter(|_| is_here)
    }
}

/// Whether the keyboard of the window in use is nowhere. What is asked then may come over another
/// one, and the user types on there.
pub(crate) fn is_keyboard_nowhere(cx: &mut App) -> bool {
    let all = workspaces(cx);
    let is_so = cx.active_window().and_then(|active| {
        let has_it = |window: &mut Window, cx: &mut App| {
            all.iter()
                .any(|(it, _)| it.read(cx).nowhere.has_keyboard(window))
        };
        active.update(cx, |_, window, cx| has_it(window, cx)).ok()
    });
    is_so.unwrap_or_default()
}

impl Workspace {
    /// A question went that the user did not answer. `before` had the keyboard before it.
    pub(crate) fn leave_keyboard(&mut self, before: Option<FocusHandle>, window: &mut Window) {
        let id = window.window_handle().window_id();
        self.nowhere.before = before.map(|it| (id, it.downgrade()));
        self.nowhere.focus.focus(window);
    }

    /// The user answered a question with Enter: until it is up it is not for what comes next.
    /// That is seen before the keymap, as GPUI does not say to an action, such as the one that
    /// sends a prompt, that its key is held. It may be let go where this does not hear it.
    pub(crate) fn wait_for_enter_up(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let mut last = cx.background_executor().now();
        self.nowhere.held_enter = Some(cx.intercept_keystrokes(move |event, _, cx| {
            let now = cx.background_executor().now();
            if event.keystroke.key == "enter" && now.duration_since(last) < REPEATED {
                last = now;
                return cx.stop_propagation();
            }
            // Only the last key that went down is repeated.
            let _ = this.update(cx, |it, _| it.nowhere.held_enter = None);
        }));
    }

    /// Has `root`, that of a window, hear that the Enter is up; or that it was, as one that goes
    /// down now is not held. That one is lost, but no more: what intercepts keys is not told, and
    /// the first that listens is, also to a key that was stopped.
    pub(crate) fn hear_enter_up(root: Div, cx: &mut Context<Self>) -> Div {
        let root = root.capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, _| {
            if event.keystroke.key == "enter" && !event.is_held {
                this.nowhere.held_enter = None;
            }
        }));
        root.capture_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
            if event.keystroke.key == "enter" {
                this.nowhere.held_enter = None;
            }
        }))
    }

    /// What has the keyboard of `window`, to give it back; or had it before it was nowhere.
    pub(crate) fn has_keyboard(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        match self.nowhere.has_keyboard(window) {
            true => self.nowhere.before(window),
            false => window.focused(cx),
        }
    }

    /// Says that the keyboard is nowhere, for as long as it is.
    pub(crate) fn render_nowhere(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        if !self.nowhere.has_keyboard(window) {
            return None;
        }
        let said = xm_theme::popup(cx)
            .debug_selector(|| "keyboard-nowhere".into())
            .track_focus(&self.nowhere.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    match this.nowhere.before(window) {
                        Some(before) => before.focus(window),
                        None => this.focus_active_tab(window, cx),
                    }
                }
            }))
            .occlude()
            .max_w(px(460.0))
            .px(px(16.0))
            .py(px(10.0))
            .text_xs()
            .child(NOWHERE);
        // What is beside it can be clicked.
        let place = div().absolute().top(px(120.0)).left_0().w_full();
        Some(place.flex().justify_center().child(said))
    }
}
