//! Which keys run which action.

use std::fmt;

use std::rc::Rc;

use gpui::{App, Global, KeyBinding, KeyBindingContextPredicate, SharedString};

use crate::ActionRegistry;

/// A list of key bindings that refer to actions by id.
///
/// Keystrokes use GPUI's notation: modifiers and key joined by `-` (`cmd-b`,
/// `cmd-shift-p`), several keystrokes separated by spaces for a sequence (`cmd-k cmd-s`).
#[derive(Clone, Debug, Default)]
pub struct Keymap {
    bindings: Vec<Binding>,
}

#[derive(Clone, Debug)]
struct Binding {
    keystrokes: SharedString,
    action_id: SharedString,
    /// Where the binding applies. `None`: wherever the action is handled.
    context: Option<SharedString>,
}

/// Why a keymap could not be installed.
#[derive(Debug, PartialEq, Eq)]
pub enum KeymapError {
    /// A binding names an action id that is not in the registry.
    UnknownAction {
        keystrokes: SharedString,
        action_id: SharedString,
    },
    /// The keystrokes could not be parsed.
    InvalidKeystrokes { keystrokes: SharedString },
    /// The context of a binding could not be parsed.
    InvalidContext { context: SharedString },
}

impl fmt::Display for KeymapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownAction {
                keystrokes,
                action_id,
            } => write!(f, "`{keystrokes}` is bound to unknown action `{action_id}`"),
            Self::InvalidKeystrokes { keystrokes } => {
                write!(f, "`{keystrokes}` is not a valid keystroke")
            }
            Self::InvalidContext { context } => {
                write!(f, "`{context}` is not a valid key context")
            }
        }
    }
}

impl std::error::Error for KeymapError {}

/// The application stores the active keymap as a GPUI global (`cx.global::<Keymap>()`), so
/// that views can show which keys run an action.
impl Global for Keymap {}

/// Keystrokes the way macOS shows them in menus: `cmd-shift-p` becomes `⌘⇧P`.
pub fn display_keystrokes(keystrokes: &str) -> String {
    let display_keystroke = |keystroke: &str| -> String {
        keystroke
            .split('-')
            .map(|part| match part {
                "cmd" => "⌘".to_string(),
                "shift" => "⇧".to_string(),
                "alt" => "⌥".to_string(),
                "ctrl" => "⌃".to_string(),
                "enter" => "↩".to_string(),
                "escape" => "⎋".to_string(),
                key => key.to_uppercase(),
            })
            .collect()
    };
    keystrokes
        .split_whitespace()
        .map(display_keystroke)
        .collect::<Vec<_>>()
        .join(" ")
}

impl Keymap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a binding. Later bindings for the same keys take precedence in GPUI.
    pub fn bind(mut self, keystrokes: &'static str, action_id: &'static str) -> Self {
        self.bindings.push(Binding {
            keystrokes: keystrokes.into(),
            action_id: action_id.into(),
            context: None,
        });
        self
    }

    /// Adds a binding that only applies while the keyboard focus is inside an element
    /// carrying that key context (GPUI's `.key_context("Editor")`). This is how the arrow
    /// keys can move the cursor in an editor and do something else in a list.
    pub fn bind_in(
        mut self,
        context: &'static str,
        keystrokes: &'static str,
        action_id: &'static str,
    ) -> Self {
        self.bindings.push(Binding {
            keystrokes: keystrokes.into(),
            action_id: action_id.into(),
            context: Some(context.into()),
        });
        self
    }

    /// The keys bound to an action, if any. With several bindings, the last one added.
    pub fn keystrokes_for(&self, action_id: &str) -> Option<&SharedString> {
        self.bindings
            .iter()
            .rev()
            .find(|binding| binding.action_id.as_ref() == action_id)
            .map(|binding| &binding.keystrokes)
    }

    /// Hands every binding to GPUI. Nothing is installed if any binding is invalid.
    pub fn install(&self, registry: &ActionRegistry, cx: &mut App) -> Result<(), KeymapError> {
        let mut key_bindings = Vec::with_capacity(self.bindings.len());
        for binding in &self.bindings {
            let Binding {
                keystrokes,
                action_id,
                context,
            } = binding;
            let context = match context {
                Some(context) => Some(Rc::new(
                    KeyBindingContextPredicate::parse(context).map_err(|_| {
                        KeymapError::InvalidContext {
                            context: context.clone(),
                        }
                    })?,
                )),
                None => None,
            };
            let entry = registry
                .get(action_id)
                .ok_or_else(|| KeymapError::UnknownAction {
                    keystrokes: keystrokes.clone(),
                    action_id: action_id.clone(),
                })?;
            let key_binding = KeyBinding::load(
                keystrokes,
                entry.build(),
                context,
                false, // match the key's character, not its physical position
                None,
                cx.keyboard_mapper().as_ref(),
            )
            .map_err(|_| KeymapError::InvalidKeystrokes {
                keystrokes: keystrokes.clone(),
            })?;
            key_bindings.push(key_binding);
        }
        cx.bind_keys(key_bindings);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keystrokes_are_found_by_action_id() {
        let keymap = Keymap::new()
            .bind("cmd-b", "workspace.toggle_side_dock")
            .bind("cmd-j", "workspace.toggle_bottom_dock");

        assert_eq!(
            keymap.keystrokes_for("workspace.toggle_bottom_dock"),
            Some(&"cmd-j".into())
        );
        assert_eq!(keymap.keystrokes_for("app.quit"), None);
    }

    #[test]
    fn keystrokes_are_displayed_with_symbols() {
        assert_eq!(display_keystrokes("cmd-b"), "⌘B");
        assert_eq!(display_keystrokes("cmd-shift-p"), "⌘⇧P");
        assert_eq!(display_keystrokes("cmd-k cmd-s"), "⌘K ⌘S");
        assert_eq!(display_keystrokes("ctrl-alt-f5"), "⌃⌥F5");
    }

    #[test]
    fn last_binding_for_an_action_wins() {
        let keymap = Keymap::new()
            .bind("cmd-b", "workspace.toggle_side_dock")
            .bind("ctrl-b", "workspace.toggle_side_dock");

        assert_eq!(
            keymap.keystrokes_for("workspace.toggle_side_dock"),
            Some(&"ctrl-b".into())
        );
    }
}
