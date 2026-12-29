//! A field that a secret is typed or pasted in: a dot for each character, up to some. What is typed is
//! in a text of its own and not in an editor, so there is nothing of it to select, copy or undo, and
//! nothing that keeps the state of the window sees it.
//!
//! The text has all its memory from the start, so that none is left behind as it grows, and it is
//! overwritten when it goes, as [`Secret`] is.

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Window, div, prelude::*, px,
};
use xm_editor::{LastWritten, Paste};

use crate::agent_chat::LARGEST_SECRET;
use crate::secrets::Secret;

/// What stands for a secret that is kept. As many for each: how long it is is not said.
pub(crate) const KEPT: &str = "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}";
/// Said while another is typed in its place.
pub(crate) const REPLACED: &str =
    "Type or paste the new value. The one of before is lost when you save.";

/// More dots say nothing more.
const DOTS: usize = 40;

pub(crate) struct SecretField {
    typed: String,
    /// What was pasted last was too large, and was not taken.
    is_too_large: bool,
    /// While it is being kept nothing is taken.
    pub is_locked: bool,
    focus: FocusHandle,
}

/// Something was typed or taken away.
pub(crate) struct SecretTyped;

impl EventEmitter<SecretTyped> for SecretField {}

impl Focusable for SecretField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Drop for SecretField {
    fn drop(&mut self) {
        self.clear();
    }
}

impl SecretField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            typed: String::new(),
            is_too_large: false,
            is_locked: false,
            focus: cx.focus_handle(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.typed.is_empty()
    }

    /// What is typed, for the keychain.
    pub fn secret(&self) -> Secret {
        Secret::new(self.typed.clone())
    }

    /// Has `value` as if it was typed, unless it is too large.
    pub fn set(&mut self, value: &Secret) {
        self.clear();
        self.add(value.expose());
    }

    fn clear(&mut self) {
        drop(Secret::new(std::mem::take(&mut self.typed)));
    }

    fn add(&mut self, text: &str) {
        self.is_too_large = self.typed.len() + text.len() > LARGEST_SECRET;
        if !self.is_too_large {
            self.typed.reserve_exact(LARGEST_SECRET - self.typed.len());
            self.typed.push_str(text);
        }
    }

    /// Also from the menu.
    fn paste(&mut self, _: &Paste, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if !self.is_locked {
            let pasted = cx.read_from_clipboard().and_then(|it| it.text());
            let pasted = Secret::new(pasted.unwrap_or_default());
            // Who copies a line takes its end too. One in the middle can be of a key.
            self.add(pasted.expose().trim_end_matches(['\n', '\r']));
            cx.emit(SecretTyped);
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let is_command = modifiers.platform || modifiers.control;
        match keystroke.key.as_str() {
            _ if self.is_locked => return,
            "backspace" if is_command || modifiers.alt => self.clear(),
            "backspace" => drop(self.typed.pop()),
            "v" if is_command => return self.paste(&Paste, cx),
            _ if is_command => return,
            _ => {
                let typed = keystroke.key_char.as_deref().unwrap_or_default();
                if typed.is_empty() || typed.contains(char::is_control) {
                    return;
                }
                LastWritten::now(cx);
                self.add(typed);
            }
        }
        cx.stop_propagation();
        cx.emit(SecretTyped);
        cx.notify();
    }
}

impl Render for SecretField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let count = self.typed.chars().count();
        let caret = || div().flex_none().w(px(1.0)).h(px(14.0)).bg(colors.text);
        let hint = (count == 0).then(|| {
            div()
                .text_color(colors.text_muted)
                .child("Type or paste it")
        });
        let too_large = self.is_too_large.then(|| {
            let text = format!("Not taken: it is larger than {} KB.", LARGEST_SECRET / 1024);
            div()
                .debug_selector(|| "secret-too-large".into())
                .text_color(colors.notification_error)
                .child(text)
        });
        let field = xm_theme::field(cx)
            .id("secret-field")
            .w_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, paste, _, cx| this.paste(paste, cx)))
            .on_click(cx.listener(|this, _, window, _| this.focus.focus(window)))
            .child("\u{2022}".repeat(count.min(DOTS)))
            .children(self.focus.is_focused(window).then(caret))
            .children(hint);
        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .w_full()
            .child(field)
            .children(too_large)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{ClipboardItem, TestAppContext};

    use super::*;

    #[gpui::test]
    fn it_is_typed_and_pasted_and_never_copied(cx: &mut TestAppContext) {
        cx.update(xm_theme::init);
        let (field, cx) = cx.add_window_view(|_, cx| SecretField::new(cx));
        cx.update(|window, cx| field.focus_handle(cx).focus(window));
        let typed = |cx: &gpui::VisualTestContext| field.read_with(cx, |it, _| it.typed.clone());
        cx.simulate_input("hu sh");
        assert_eq!(typed(cx), "hu sh");
        cx.write_to_clipboard(ClipboardItem::new_string("mine".into()));
        cx.simulate_keystrokes("backspace enter tab cmd-a cmd-c cmd-x cmd-z");
        assert_eq!(typed(cx), "hu s");
        // Of a command nothing is written, also where the system says what its key would.
        let command = gpui::Keystroke {
            modifiers: gpui::Modifiers::command(),
            key: "a".into(),
            key_char: Some("a".into()),
        };
        cx.update(|window, cx| window.dispatch_keystroke(command, cx));
        assert_eq!(typed(cx), "hu s");
        let copied = cx.read_from_clipboard().and_then(|it| it.text());
        assert_eq!(copied.as_deref(), Some("mine"));
        cx.simulate_keystrokes("cmd-backspace");
        // With the end of its line, by the key and by the menu.
        cx.write_to_clipboard(ClipboardItem::new_string("a\nb\r\n".into()));
        cx.simulate_keystrokes("cmd-v");
        cx.dispatch_action(Paste);
        assert_eq!(typed(cx), "a\nba\nb");
        // Not a part of it: nobody would see that the rest is missing.
        let large = "x".repeat(LARGEST_SECRET);
        cx.write_to_clipboard(ClipboardItem::new_string(large.clone()));
        cx.dispatch_action(Paste);
        cx.run_until_parked();
        assert_eq!(typed(cx), "a\nba\nb");
        assert!(cx.debug_bounds("secret-too-large").is_some());
        cx.simulate_keystrokes("cmd-backspace cmd-v");
        assert_eq!(typed(cx), large);
        // While it is being kept it stays what it is.
        field.update(cx, |it, _| it.is_locked = true);
        cx.simulate_keystrokes("backspace");
        cx.dispatch_action(Paste);
        assert_eq!(typed(cx), large);
    }
}
