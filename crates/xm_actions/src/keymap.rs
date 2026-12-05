//! Which keys run which action.

use std::fmt;

use std::rc::Rc;

use gpui::{Action, App, Global, KeyBinding, KeyBindingContextPredicate, Keystroke, SharedString};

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
    /// The keys, or the keys they start with, already run another action.
    KeysTaken {
        keystrokes: SharedString,
        action_id: SharedString,
    },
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
            Self::KeysTaken {
                keystrokes,
                action_id,
            } => write!(f, "`{keystrokes}` is already used by `{action_id}`"),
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

    /// Adds one binding to a keymap that is already installed and hands it to GPUI, unless
    /// its keys are taken: by the same keys, or by a binding one of the two would hide
    /// (`cmd-k` and `cmd-k cmd-s`), in any context. This is how something added while the
    /// application runs (a plugin's command) gets its default key without changing what the
    /// user's keys already do.
    pub fn bind_unused(
        &mut self,
        keystrokes: impl Into<SharedString>,
        action_id: impl Into<SharedString>,
        action: Box<dyn Action>,
        cx: &mut App,
    ) -> Result<(), KeymapError> {
        let keystrokes = keystrokes.into();
        let invalid = || KeymapError::InvalidKeystrokes {
            keystrokes: keystrokes.clone(),
        };
        let wanted = parse_keystrokes(&keystrokes).ok_or_else(invalid)?;
        let taken = self.bindings.iter().find(|binding| {
            parse_keystrokes(&binding.keystrokes).is_some_and(|bound| {
                let shared = wanted.len().min(bound.len());
                wanted[..shared] == bound[..shared]
            })
        });
        if let Some(taken) = taken {
            return Err(KeymapError::KeysTaken {
                keystrokes,
                action_id: taken.action_id.clone(),
            });
        }

        let mapper = cx.keyboard_mapper().clone();
        let key_binding = KeyBinding::load(&keystrokes, action, None, false, None, mapper.as_ref())
            .map_err(|_| invalid())?;
        cx.bind_keys([key_binding]);
        self.bindings.push(Binding {
            keystrokes,
            action_id: action_id.into(),
            context: None,
        });
        Ok(())
    }

    /// Removes the bindings of an action that were added with [`Self::bind_unused`] or
    /// before, so its keys are free again. GPUI cannot forget one binding, so it is given
    /// the whole keymap anew: `registry` must still hold every other bound action. Nothing
    /// changes if that fails.
    pub fn unbind(
        &mut self,
        action_id: &str,
        registry: &ActionRegistry,
        cx: &mut App,
    ) -> Result<(), KeymapError> {
        let bound = |binding: &Binding| binding.action_id.as_ref() == action_id;
        if !self.bindings.iter().any(bound) {
            return Ok(());
        }
        let mut without = self.clone();
        without.bindings.retain(|binding| !bound(binding));
        let key_bindings = without.key_bindings(registry, cx)?;
        cx.clear_key_bindings();
        cx.bind_keys(key_bindings);
        *self = without;
        Ok(())
    }

    /// Hands every binding to GPUI. Nothing is installed if any binding is invalid.
    pub fn install(&self, registry: &ActionRegistry, cx: &mut App) -> Result<(), KeymapError> {
        let key_bindings = self.key_bindings(registry, cx)?;
        cx.bind_keys(key_bindings);
        Ok(())
    }

    /// Every binding as GPUI wants it.
    fn key_bindings(
        &self,
        registry: &ActionRegistry,
        cx: &App,
    ) -> Result<Vec<KeyBinding>, KeymapError> {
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
        Ok(key_bindings)
    }
}

/// The keystrokes of a binding, one per key press. `None` if any is not valid, or there is
/// none.
fn parse_keystrokes(keystrokes: &str) -> Option<Vec<Keystroke>> {
    let parsed: Option<Vec<Keystroke>> = keystrokes
        .split_whitespace()
        .map(|keystroke| Keystroke::parse(keystroke).ok())
        .collect();
    parsed.filter(|keystrokes| !keystrokes.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, actions};

    actions!(keymap_test, [Added, Kept]);

    #[gpui::test]
    fn a_binding_is_added_only_if_its_keys_are_free(cx: &mut TestAppContext) {
        let mut keymap = Keymap::new()
            .bind("cmd-b", "workspace.toggle_side_dock")
            .bind("cmd-k cmd-s", "workspace.save_all");
        let mut bind = |keys: &'static str| {
            cx.update(|cx| keymap.bind_unused(keys, "test.added", Box::new(Added), cx))
        };
        let taken = |keystrokes: &'static str, action_id: &'static str| {
            Err(KeymapError::KeysTaken {
                keystrokes: keystrokes.into(),
                action_id: action_id.into(),
            })
        };

        // The same keys, however they are written, and keys that would hide a sequence or
        // be hidden by one.
        assert_eq!(bind("shift-cmd-b"), Ok(()));
        assert_eq!(bind("cmd-shift-b"), taken("cmd-shift-b", "test.added"));
        assert_eq!(bind("cmd-b"), taken("cmd-b", "workspace.toggle_side_dock"));
        assert_eq!(bind("cmd-k"), taken("cmd-k", "workspace.save_all"));
        assert_eq!(
            bind("cmd-k cmd-s cmd-x"),
            taken("cmd-k cmd-s cmd-x", "workspace.save_all")
        );
        let invalid = |keystrokes: &'static str| {
            Err(KeymapError::InvalidKeystrokes {
                keystrokes: keystrokes.into(),
            })
        };
        assert_eq!(bind("cmd-nope-b"), invalid("cmd-nope-b"));
        assert_eq!(bind(""), invalid(""));

        assert_eq!(
            keymap.keystrokes_for("test.added"),
            Some(&"shift-cmd-b".into())
        );
    }

    #[gpui::test]
    fn unbinding_an_action_frees_its_keys_and_keeps_the_others(cx: &mut TestAppContext) {
        let mut registry = ActionRegistry::new();
        registry.register("test.kept", "Kept", Kept).unwrap();
        registry.register("test.added", "Added", Added).unwrap();
        let mut keymap = Keymap::new().bind("cmd-b", "test.kept");
        cx.update(|cx| keymap.install(&registry, cx).unwrap());
        // What GPUI runs for a key, by action name.
        let bound = |keys: &str, cx: &mut TestAppContext| -> Vec<String> {
            let typed = parse_keystrokes(keys).unwrap();
            cx.update(|cx| {
                let keymap = cx.key_bindings();
                let keymap = keymap.borrow();
                let (bindings, _) = keymap.bindings_for_input(&typed, &[]);
                let name = |binding: &KeyBinding| binding.action().name().to_owned();
                bindings.iter().map(name).collect()
            })
        };

        let bind = |keymap: &mut Keymap, cx: &mut TestAppContext| {
            cx.update(|cx| keymap.bind_unused("cmd-g", "test.added", Box::new(Added), cx))
        };
        assert_eq!(bind(&mut keymap, cx), Ok(()));
        assert_eq!(bound("cmd-g", cx), ["keymap_test::Added"]);

        let unbind = |keymap: &mut Keymap, cx: &mut TestAppContext| {
            cx.update(|cx| keymap.unbind("test.added", &registry, cx))
        };
        assert_eq!(unbind(&mut keymap, cx), Ok(()));
        assert_eq!(keymap.keystrokes_for("test.added"), None);
        assert!(bound("cmd-g", cx).is_empty());
        assert_eq!(bound("cmd-b", cx), ["keymap_test::Kept"]);
        // Nothing to do the second time; and the keys can be given again.
        assert_eq!(unbind(&mut keymap, cx), Ok(()));
        assert_eq!(bind(&mut keymap, cx), Ok(()));
        assert_eq!(bound("cmd-g", cx), ["keymap_test::Added"]);
    }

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
