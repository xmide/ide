//! Changing keys from the Key Bindings tab: a box takes the keys that are pressed for a
//! command, and a row has its keys taken away or its command put back as it was. It is
//! written in the user's file, and works as any other change of it.

use std::time::{Duration, Instant};

use gpui::{
    App, Context, FocusHandle, Focusable, KeystrokeEvent, SharedString, Stateful, Subscription,
    Window, div, prelude::*, px,
};
use xm_actions::{Binding, Giver, Keymap, display_keystrokes, searched_keystrokes};

use crate::keys_tab::{KeysTab, Row, key_signs, text_of};
use crate::user_keys::change_user_keys;
use crate::user_keys_write::{Says, with_entries, with_other_keys};

/// How many key presses one after another are taken: one more starts again.
const MOST_PRESSES: usize = 2;

/// The same press this soon after the last is not another one: the keys are held. The
/// system repeats them, and GPUI does not say which presses are that.
const REPEATED: Duration = Duration::from_millis(120);

/// The box that takes the keys for a command, while it is open.
pub(crate) struct Recording {
    /// The command, with the keys that go if it had some.
    row: Row,
    pub presses: Vec<String>,
    /// When the last of them was.
    pressed: Instant,
    /// Why the keys were not written.
    refused: Option<String>,
    focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

impl Recording {
    fn press(&mut self, press: String) {
        let is_same = self.presses.last() == Some(&press);
        let is_held = is_same && self.pressed.elapsed() < REPEATED;
        self.pressed = Instant::now();
        let is_full = self.presses.len() == MOST_PRESSES;
        if is_held {
            // The first time it was repeated came after a while, as a second press.
            self.presses.dedup();
        } else if !(is_full && is_same) {
            if is_full {
                self.presses.clear();
            }
            self.presses.push(press);
        }
    }
}

/// What a button of a row does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Keys,
    Remove,
    Reset,
}

impl KeysTab {
    /// Opens the box that takes the keys of `row`.
    pub(crate) fn record(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        let tab = cx.weak_entity();
        let (its_window, its_focus) = (window.window_handle(), focus.clone());
        // Before the keymap: what the keys do now is not done.
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() == its_window && its_focus.is_focused(window) {
                cx.stop_propagation();
                let _ = tab.update(cx, |tab, cx| tab.key_pressed(event, window, cx));
            }
        });
        let its_focus = focus.clone();
        let left = cx.on_blur(&focus, window, move |tab, window, cx| {
            // Another application is in front: the box is still there to come back to.
            if !its_focus.is_focused(window) {
                tab.recording = None;
                cx.notify();
            }
        });
        focus.focus(window);
        self.recording = Some(Recording {
            row,
            presses: Vec::new(),
            pressed: Instant::now(),
            refused: None,
            focus,
            _subscriptions: [keys, left],
        });
        cx.notify();
    }

    fn key_pressed(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(recording) = &mut self.recording else {
            return;
        };
        let press = event.keystroke.unparse();
        match press.as_str() {
            "escape" => return self.stop_recording(window, cx),
            "enter" if !recording.presses.is_empty() => {
                let (row, keys) = (recording.row.clone(), recording.presses.join(" "));
                match give_keys(&row, &keys, cx) {
                    Ok(()) => return self.stop_recording(window, cx),
                    Err(reason) => recording.refused = Some(reason),
                }
            }
            _ => {
                recording.refused = None;
                recording.press(press);
            }
        }
        cx.notify();
    }

    fn stop_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = None;
        self.query.focus_handle(cx).focus(window);
        cx.notify();
    }

    /// The other commands that have `keys` now, or keys that start as they do.
    pub(crate) fn others_with(&self, keys: &str, command: &str) -> Vec<String> {
        let keys = searched_keystrokes(keys);
        let starts = |one: &str, other: &str| format!("{one} ").starts_with(&format!("{other} "));
        let others = self.rows.iter().filter(|row| {
            let own = searched_keystrokes(text_of(&row.keys));
            let shared = starts(&own, &keys) || starts(&keys, &own);
            !own.is_empty() && shared && row.command.as_ref() != command
        });
        let others = others.map(|row| {
            let keys = display_keystrokes(text_of(&row.keys));
            let place = row.place.as_ref();
            let place = place
                .map(|place| format!(" in {place}"))
                .unwrap_or_default();
            format!("{keys} is for {}{place}", row.title)
        });
        others.collect()
    }

    pub(crate) fn change(
        &mut self,
        row: &Row,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done = match change {
            Change::Keys => return self.record(row.clone(), window, cx),
            Change::Remove => remove_keys(row, cx),
            Change::Reset => reset(row, cx),
        };
        if let Err(reason) = done {
            crate::user_keys::tell(&[reason], cx);
        }
    }

    pub(crate) fn render_recording(&self, cx: &mut Context<Self>) -> Option<Stateful<gpui::Div>> {
        let recording = self.recording.as_ref()?;
        let colors = xm_theme::colors(cx);
        let keys = recording.presses.join(" ");
        let others = match keys.is_empty() {
            true => Vec::new(),
            false => self.others_with(&keys, &recording.row.command),
        };
        let muted = || div().text_color(colors.text_muted);
        let more = others.len().saturating_sub(MOST_OTHERS);
        let more = (more > 0).then(|| muted().child(format!("and {more} more")));
        let others = others.into_iter().take(MOST_OTHERS);
        let others = others.map(|other| div().text_color(colors.notification_warning).child(other));
        let refused = recording.refused.clone().map(|reason| {
            let reason = format!("Not changed: {reason}");
            div().text_color(colors.notification_error).child(reason)
        });
        let pressed = match recording.presses.is_empty() {
            true => muted().child("…"),
            false => key_signs(&keys, cx),
        };
        let shown = xm_theme::popup(cx)
            .track_focus(&recording.focus)
            .debug_selector(|| "keys-recording".into())
            .occlude()
            .w(px(440.0))
            .p(px(18.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .child(format!("Press the keys for {}", recording.row.title))
            .child(div().h(px(28.0)).flex().items_center().child(pressed))
            .children(others)
            .children(more)
            .children(refused)
            .child(muted().child("Enter to give them, Escape to leave it"));
        Some(
            div()
                .id("keys-recording-around")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(90.0))
                .on_click(cx.listener(|tab, _, window, cx| tab.stop_recording(window, cx)))
                .child(shown),
        )
    }
}

/// How many of the commands that have the keys are said.
const MOST_OTHERS: usize = 4;

/// Whether the user changed the keys of a command: there is something to put back.
pub(crate) fn is_changed(keymap: &Keymap, command: &str) -> bool {
    let user = keymap.user_keys();
    user.bindings
        .iter()
        .any(|it| it.action_id.as_ref() == command)
        || user
            .unbindings
            .iter()
            .any(|it| keymap.takes_from(it, command))
}

/// The binding of a row, if it has keys.
fn binding_of(row: &Row) -> Option<Binding> {
    Some(Binding {
        keystrokes: row.keys.clone()?,
        action_id: row.command.clone(),
        context: row.place.clone(),
    })
}

/// What the file says for a binding that is not the user's not to be.
fn taken_away(binding: &Binding, cx: &App) -> Says {
    Says::Unbind(cx.global::<Keymap>().unbinding_of(binding))
}

/// Gives `keys` to the command of `row`, in place of those of the row, where these work.
fn give_keys(row: &Row, keys: &str, cx: &mut App) -> Result<(), String> {
    let old = binding_of(row);
    let given = Binding {
        keystrokes: SharedString::from(keys.to_owned()),
        action_id: row.command.clone(),
        context: row.place.clone(),
    };
    given.check().map_err(|error| error.to_string())?;
    let same = |old: &Binding| searched_keystrokes(&old.keystrokes) == searched_keystrokes(keys);
    if old.as_ref().is_some_and(same) {
        return Ok(());
    }
    let goes = old.as_ref().map(|old| taken_away(old, cx));
    change_user_keys(
        |text| match (&old, row.from) {
            (Some(old), Some(Giver::User)) => {
                let text = with_other_keys(text, old, keys)?;
                text.ok_or_else(|| NOT_FOUND.to_owned())
            }
            _ => {
                let added: Vec<_> = goes.into_iter().chain([Says::Bind(given)]).collect();
                with_entries(text, |_| false, &added)
            }
        },
        cx,
    )
}

/// Takes the keys of `row` away from its command.
fn remove_keys(row: &Row, cx: &mut App) -> Result<(), String> {
    let Some(old) = binding_of(row) else {
        return Ok(());
    };
    let is_of_user = row.from == Some(Giver::User);
    let added = match is_of_user {
        true => Vec::new(),
        false => vec![taken_away(&old, cx)],
    };
    let it = Says::Bind(old);
    change_user_keys(
        |text| changed(text, with_entries(text, |says| *says == it, &added)?),
        cx,
    )
}

/// Takes out of the file all it says of the keys of the command of `row`.
fn reset(row: &Row, cx: &mut App) -> Result<(), String> {
    let keymap = cx.global::<Keymap>().clone();
    let goes = |says: &Says| match says {
        Says::Bind(it) => it.action_id == row.command,
        Says::Unbind(it) => keymap.takes_from(it, &row.command),
    };
    // What takes keys from other commands too still does.
    let unbindings = keymap.user_keys().unbindings.iter();
    let unbindings = unbindings.filter(|it| keymap.takes_from(it, &row.command));
    let others = unbindings.flat_map(|it| keymap.takes_from_others(it, &row.command));
    let others: Vec<_> = others.map(Says::Unbind).collect();
    change_user_keys(|text| changed(text, with_entries(text, goes, &others)?), cx)
}

const NOT_FOUND: &str =
    "it is no longer in the file, or is written there in a way that is only changed by hand";

/// `new`, if it is not `old`: what was to go was not found, then.
fn changed(old: &str, new: String) -> Result<String, String> {
    match new == old {
        true => Err(NOT_FOUND.to_owned()),
        false => Ok(new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn keys_that_are_held_are_pressed_once(cx: &mut TestAppContext) {
        let row = Row {
            title: "A".into(),
            command: "a".into(),
            keys: None,
            place: None,
            from: None,
            problem: None,
            in_conflict: false,
            is_changed: false,
        };
        let mut recording = cx.update(|cx| Recording {
            row,
            presses: Vec::new(),
            pressed: Instant::now(),
            refused: None,
            focus: cx.focus_handle(),
            _subscriptions: [Subscription::new(|| {}), Subscription::new(|| {})],
        });
        // A press after a while, or after a moment.
        let mut press = |key: &str, after_a_while: bool| {
            if after_a_while {
                recording.pressed -= REPEATED;
            }
            recording.press(key.to_owned());
            recording.presses.join(" ")
        };
        assert_eq!(press("k", true), "k");
        assert_eq!(press("k", true), "k k");
        assert_eq!(press("k", false), "k");
        assert_eq!(press("k", false), "k");
        assert_eq!(press("j", true), "k j");
        assert_eq!(press("j", true), "k j");
        assert_eq!(press("j", false), "k j");
        assert_eq!(press("u", false), "u");
        assert_eq!(press("u", true), "u u");
    }
}
