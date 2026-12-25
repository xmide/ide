//! Named actions and the keys bound to them.
//!
//! An *action* is something the user can ask xmide to do ("toggle the side bar", "quit").
//! GPUI already dispatches actions as Rust values; this crate adds what GPUI does not have:
//!
//! - [`ActionRegistry`]: every action under a stable string id with a human title, so that
//!   keymaps, the command palette and (later) plugins can refer to actions by name.
//! - [`Keymap`]: a list of "these keys run that action id", turned into GPUI key bindings.
//!
//! Ids are ours (`area.verb_noun`, for example `workspace.toggle_side_dock`), not Rust type
//! names, so renaming a type never breaks a user's keymap or a plugin.

mod keymap;
mod registry;

pub use keymap::{
    Binding, EVERYWHERE, Giver, Keymap, KeymapError, Unbinding, UserKeys, apply_keymap,
    check_keystrokes, display_keystrokes, searched_keystrokes,
};
pub use registry::{ActionEntry, ActionRegistry, DuplicateActionId};
