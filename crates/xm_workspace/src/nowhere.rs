//! The keyboard while it is for nobody: a question over the window went without an answer of the
//! user, who may still be typing one, as a passphrase (decision-107). What comes then goes to
//! no prompt, file or terminal, until the user chooses a place: with a click, with a command
//! that moves the keyboard, or with Escape, which gives it back to where it was.
//!
//! What xmide does by itself meanwhile, as to show the file where a program stops, does not get
//! the keyboard, and takes it from no question either (TASK-751). Whatever moves it is not asked
//! who it is: before a window is drawn, which is before its next key, the keyboard goes back to
//! what keeps it, unless the last thing the user did was a click or a command. A command says so
//! by being handled with [`Commands::command`]; one that does not is only not given the keyboard.
//!
//! A question that comes while the user writes does not have the keyboard at all: it stays where
//! they write, and the question is beside it until they go to it (TASK-752, [`Keys`]). They write
//! if what they did last was to type, just now: who gave a command, clicked, pressed Enter
//! in a terminal or a prompt, or waits, is asked as they expect.
//! Of what ssh, git and xmide ask only a yes or no is beside a text: who types an answer without
//! looking would have it there, and an Enter sends it to an agent or runs it, also a secret. Who
//! writes loses a few letters, and is told. A plugin does not say whether its text is a secret.

use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, Context, DispatchPhase, Div, FocusHandle, KeyDownEvent, KeyUpEvent,
    MouseDownEvent, SharedString, Subscription, WeakFocusHandle, Window, WindowId, canvas, div,
    prelude::*, px,
};
use xm_actions::{Keymap, display_keystrokes};
use xm_editor::LastWritten;

use crate::Workspace;
use crate::folder_window::workspaces;

/// Said in a question that does not take what is typed yet, as that may be for the one before.
pub(crate) const ANOTHER: &str = "This is another question. Press Tab or click here to answer it.";
/// The same, if it could not be left where the user was writing.
pub(crate) const WERE_WRITING: &str = "You were writing. Press Tab or click here to answer.";
/// Said while the keyboard is nowhere.
const NOWHERE: &str = "The question is not asked any more, and what you type goes nowhere. Click \
                       where you want to write, or press Escape to go back.";
/// A key that is held comes again sooner than this, however slow the system is set to repeat it.
const REPEATED: Duration = Duration::from_secs(2);
/// Who pauses for less than this may be in the middle of a password.
const IN_WORD: Duration = Duration::from_secs(1);
/// Who typed nothing for so long is not in the middle of a word, but waits or reads.
const WRITES: Duration = Duration::from_secs(2);

/// Whose is what is typed while a question is shown.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keys {
    /// The question's.
    Its,
    /// Nobody's until Tab or a click, for the reason said.
    Nobodys(&'static str),
    /// Of the place where the user writes, which has the keyboard until they go to the question.
    OfText,
}

impl Keys {
    /// What the question says of it.
    pub fn said(self, cx: &App) -> Option<SharedString> {
        match self {
            Self::Its => None,
            Self::Nobodys(why) => Some(why.into()),
            Self::OfText => {
                let keymap = cx.try_global::<Keymap>();
                let keys = keymap.and_then(|it| it.keystrokes_for("workspace.answer_question"));
                let keys = keys.map(|it| format!(" or press {}", display_keystrokes(it)));
                let keys = keys.unwrap_or_default();
                Some(format!("You can go on writing. Click here{keys} to answer.").into())
            }
        }
    }
}

pub(crate) struct Nowhere {
    /// Has the keyboard then. Each window of the workspace has it.
    focus: FocusHandle,
    /// What had it before, and in which window.
    before: Option<(WindowId, WeakFocusHandle)>,
    /// The window whose keyboard is nowhere until the user chooses, whatever has it now.
    kept_in: Option<WindowId>,
    /// The user was choosing in a popup before, to which Escape goes back.
    was_choosing: bool,
    /// The last thing the user did was a click or a command, and not to type: what takes the
    /// keyboard is meant, also if it comes later.
    is_chosen: bool,
    /// Takes the Enter that answered a question for as long as it is held.
    held_enter: Option<Subscription>,
    _hears_keys: Subscription,
}

impl Nowhere {
    pub fn new(cx: &mut App) -> Self {
        // Before the keymap: a key may be a command, which then says that it is.
        let hears_keys = cx.intercept_keystrokes(|event, _, cx| {
            let key = &event.keystroke;
            match key.key.as_str() {
                // It sends what was written. That of a text of lines says that it is written.
                "enter" => LastWritten::is_over(cx),
                "escape" | "shift" | "control" | "alt" | "platform" | "function" => {}
                _ if key.modifiers.platform || key.modifiers.control => {}
                _ => LastWritten::now(cx),
            }
        });
        Self {
            focus: cx.focus_handle(),
            before: None,
            kept_in: None,
            was_choosing: false,
            is_chosen: false,
            held_enter: None,
            _hears_keys: hears_keys,
        }
    }

    pub fn has_keyboard(&self, window: &Window) -> bool {
        self.focus.is_focused(window) || (self.is_kept_in(window) && !self.is_chosen)
    }

    fn is_kept_in(&self, window: &Window) -> bool {
        self.kept_in == Some(window.window_handle().window_id())
    }

    /// The user typed, or something new has the keyboard: what takes it now is not meant.
    pub fn is_typed_in(&mut self) {
        self.is_chosen = false;
    }

    pub fn is_chosen(&self) -> bool {
        self.is_chosen
    }

    /// The user clicked, or gave a command.
    pub fn is_asked_for(&mut self, cx: &mut App) {
        self.is_chosen = true;
        LastWritten::is_over(cx);
    }

    /// The user answered what came meanwhile.
    pub fn is_answered(&mut self, cx: &mut App) {
        self.let_go();
        LastWritten::is_over(cx);
    }

    fn let_go(&mut self) {
        self.kept_in = None;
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
    in_use(cx, |it, window, _| it.nowhere.has_keyboard(window))
}

/// Why what is typed is nobody's in a question that comes in the window `its`: `None` if that is
/// for its window to say. To be known before that one comes to the front.
pub(crate) fn nobodys(its: AnyWindowHandle, cx: &mut App) -> Option<&'static str> {
    if is_keyboard_nowhere(cx) {
        return Some(ANOTHER);
    }
    // It is not seen where they write.
    let elsewhere = cx.active_window().is_some_and(|it| it != its);
    (elsewhere && writes(cx)).then_some(WERE_WRITING)
}

/// Whether the user is in the middle of what they type.
pub(crate) fn writes(cx: &App) -> bool {
    LastWritten::is_within(WRITES, cx)
}

/// The user gave a command that no window of a workspace handles.
pub fn user_gave_command(cx: &mut App) {
    // The window it was given in is not to be had before.
    cx.defer(|cx| {
        for (it, _) in workspaces(cx) {
            it.update(cx, |it, cx| it.nowhere.is_asked_for(cx));
        }
    });
}

/// Whether the user may be typing in the window in use what is for nothing else. No other window
/// comes to the front by itself then.
pub(crate) fn is_keyboard_kept(cx: &mut App) -> bool {
    in_use(cx, |it, window, cx| {
        !it.nowhere.is_chosen && it.keeps(window, cx).is_some()
    })
}

/// Whether `is_so` of a workspace, for the window in use.
fn in_use(cx: &mut App, is_so: impl Fn(&Workspace, &Window, &App) -> bool) -> bool {
    let all = workspaces(cx);
    let any = cx.active_window().and_then(|active| {
        let any = |window: &mut Window, cx: &mut App| {
            all.iter().any(|(it, _)| is_so(it.read(cx), window, cx))
        };
        active.update(cx, |_, window, cx| any(window, cx)).ok()
    });
    any.unwrap_or_default()
}

/// How the root of a window handles a command: as a `listener`, and it is known that the user
/// asked for what it does.
pub(crate) trait Commands {
    fn command<A>(
        &self,
        act: impl Fn(&mut Workspace, &A, &mut Window, &mut Context<Workspace>) + 'static,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static;
}

impl Commands for Context<'_, Workspace> {
    fn command<A>(
        &self,
        act: impl Fn(&mut Workspace, &A, &mut Window, &mut Context<Workspace>) + 'static,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        self.listener(move |this, action, window, cx| {
            this.nowhere.is_asked_for(cx);
            act(this, action, window, cx);
        })
    }
}

impl Workspace {
    /// Whose is what is typed when a question comes now in `window`, if `nobodys` does not say.
    pub(crate) fn keys_for_question(
        &self,
        nobodys: Option<&'static str>,
        window: &Window,
        cx: &App,
    ) -> Keys {
        let is_open = self.nowhere.has_keyboard(window) || self.is_question_open(cx);
        let writes = cx.active_window() == Some(window.window_handle()) && writes(cx);
        match nobodys.or(is_open.then_some(ANOTHER)) {
            Some(why) => Keys::Nobodys(why),
            None if writes => Keys::OfText,
            None => Keys::Its,
        }
    }

    /// The Answer the Question action: the user goes to the one over `window`.
    pub(crate) fn answer_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let its = window.window_handle();
        // It is drawn in the place of a question of a plugin.
        if self.has_popup() {
            self.close_command_palette(window, cx);
        }
        if self.ssh_question.is_some() && its == self.main_window {
            self.go_to_ssh_question(window, cx);
        } else if let Some((popup, _)) = self.question.as_ref()
            && popup.read(cx).window == its
        {
            let popup = popup.clone();
            popup.update(cx, |it, cx| it.take_keyboard(window, cx));
        }
        self.nowhere.is_typed_in();
    }

    /// A question went that the user did not answer. `before` had the keyboard before it.
    pub(crate) fn leave_keyboard(&mut self, before: Option<FocusHandle>, window: &mut Window) {
        let id = window.window_handle().window_id();
        self.nowhere.before = before.map(|it| (id, it.downgrade()));
        self.nowhere.kept_in = Some(id);
        self.nowhere.was_choosing = self.has_popup();
        self.nowhere.is_chosen = false;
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

    /// What the keyboard of `window` is for until the user chooses something else: the question
    /// over it, or nothing.
    fn keeps(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        let its = window.window_handle();
        let over = self
            .ssh_question
            .as_ref()
            .filter(|it| its == self.main_window && it.keys != Keys::OfText);
        // What is chosen from is drawn in the place of a question of a plugin.
        let asked = self.question.as_ref().filter(|_| !self.has_popup());
        let asked = asked.map(|(popup, _)| popup.read(cx));
        let asked = asked.filter(|it| it.window == its && it.keys != Keys::OfText);
        let nowhere = self.nowhere.is_kept_in(window);
        over.map(|it| it.focus_handle.clone())
            .or_else(|| asked.map(|it| it.keeper(cx)))
            .or_else(|| nowhere.then(|| self.nowhere.focus.clone()))
    }

    /// Gives the keyboard back to what it is for, if something took it by itself. Called before
    /// `window` is drawn.
    pub(crate) fn keep_keyboard_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(keeper) = self.keeps(window, cx) else {
            return;
        };
        if keeper.is_focused(window) {
            return;
        }
        if self.nowhere.is_chosen {
            match &mut self.ssh_question {
                // They go on with something else than to wait.
                Some(shown) if shown.waits() => return self.ssh_question = None,
                // Nothing else has the keyboard while it is there, but this has it after.
                Some(shown) if shown.focus_handle == keeper => {
                    shown.before = window.focused(cx);
                }
                _ => return self.nowhere.let_go(),
            }
        }
        keeper.focus(window);
    }

    /// Gives the keyboard to `before`, or to the tab in front if that is not in the window any
    /// more, whose root is `root`: a file may have come in the place of it.
    pub(crate) fn give_back(
        &self,
        before: Option<FocusHandle>,
        root: &FocusHandle,
        window: &mut Window,
        cx: &App,
    ) {
        match before.filter(|it| root.contains(it, window)) {
            Some(before) => before.focus(window),
            None => self.focus_active_tab(window, cx),
        }
    }

    /// Has `root`, that of a window, hear what the user does: a click, or a key that is no
    /// command.
    pub(crate) fn hear_user(root: Div, cx: &mut Context<Self>) -> Div {
        let this = cx.weak_entity();
        // Also one on what covers the root, as a menu: that one is not over the root.
        let clicks = canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = this.update(cx, |it, cx| it.nowhere.is_asked_for(cx));
                    }
                });
            },
        );
        Self::hear_enter_up(root, cx)
            .child(clicks.absolute().size_0())
            .capture_key_down(cx.listener(|this, _, window, cx| {
                this.nowhere.is_typed_in();
                // They type somewhere else.
                if this.keeps(window, cx).is_none() {
                    this.nowhere.let_go();
                }
            }))
    }

    /// The keyboard is back in the text while the user types on, which may be the rest of a
    /// password: the Enter at its end is for nothing, as it would send that to an agent or run
    /// it. Not after a pause.
    pub(crate) fn wait_for_enter_of_word(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let mut last = cx.background_executor().now();
        self.nowhere.held_enter = Some(cx.intercept_keystrokes(move |event, _, cx| {
            let before = std::mem::replace(&mut last, cx.background_executor().now());
            let is_of_word = last.duration_since(before) < IN_WORD;
            let is_enter = event.keystroke.key == "enter";
            if is_of_word && !is_enter {
                return;
            }
            let _ = this.update(cx, |it, _| it.nowhere.held_enter = None);
            if is_of_word {
                cx.stop_propagation();
                // Once this one was heard, which ends that.
                let this = this.clone();
                cx.defer(move |cx| {
                    let _ = this.update(cx, |it, cx| it.wait_for_enter_up(cx));
                });
            }
        }));
    }

    /// Has `root`, that of a window, hear that the Enter is up; or that it was, as one that goes
    /// down now is not held. That one is lost, but no more: what intercepts keys is not told, and
    /// the first that listens is, also to a key that was stopped.
    fn hear_enter_up(root: Div, cx: &mut Context<Self>) -> Div {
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

    /// Says that the keyboard is nowhere, for as long as it is. `root` is that of the window.
    pub(crate) fn render_nowhere(
        &self,
        root: &FocusHandle,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.nowhere.focus.is_focused(window) {
            return None;
        }
        let root = root.clone();
        let said = xm_theme::popup(cx)
            .debug_selector(|| "keyboard-nowhere".into())
            .track_focus(&self.nowhere.focus)
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.nowhere.is_answered(cx);
                    // What to choose from came meanwhile.
                    let before = this.nowhere.before(window);
                    if this.has_popup() && !this.nowhere.was_choosing {
                        this.close_command_palette(window, cx);
                    }
                    this.give_back(before, &root, window, cx);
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
