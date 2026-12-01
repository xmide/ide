//! Which keys run which action.

use std::fmt;

use gpui::{App, KeyBinding, SharedString};

use crate::ActionRegistry;

/// A list of key bindings that refer to actions by id.
///
/// Keystrokes use GPUI's notation: modifiers and key joined by `-` (`cmd-b`,
/// `cmd-shift-p`), several keystrokes separated by spaces for a sequence (`cmd-k cmd-s`).
#[derive(Clone, Debug, Default)]
pub struct Keymap {
    bindings: Vec<(SharedString, SharedString)>,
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
        }
    }
}

impl std::error::Error for KeymapError {}

impl Keymap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a binding. Later bindings for the same keys take precedence in GPUI.
    pub fn bind(mut self, keystrokes: &'static str, action_id: &'static str) -> Self {
        self.bindings.push((keystrokes.into(), action_id.into()));
        self
    }

    /// The keys bound to an action, if any. With several bindings, the last one added.
    pub fn keystrokes_for(&self, action_id: &str) -> Option<&SharedString> {
        self.bindings
            .iter()
            .rev()
            .find(|(_, id)| id.as_ref() == action_id)
            .map(|(keystrokes, _)| keystrokes)
    }

    /// Hands every binding to GPUI. Nothing is installed if any binding is invalid.
    pub fn install(&self, registry: &ActionRegistry, cx: &mut App) -> Result<(), KeymapError> {
        let mut key_bindings = Vec::with_capacity(self.bindings.len());
        for (keystrokes, action_id) in &self.bindings {
            let entry = registry
                .get(action_id)
                .ok_or_else(|| KeymapError::UnknownAction {
                    keystrokes: keystrokes.clone(),
                    action_id: action_id.clone(),
                })?;
            let key_binding = KeyBinding::load(
                keystrokes,
                entry.build(),
                None,  // no context: the binding works wherever the action is handled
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
