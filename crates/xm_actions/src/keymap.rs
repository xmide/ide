//! Which keys run which action.

use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use gpui::{
    Action, App, BorrowAppContext, Global, KeyBinding, KeyBindingContextPredicate, Keystroke,
    SharedString,
};

use crate::ActionRegistry;

/// A list of key bindings that refer to actions by id.
///
/// Keystrokes use GPUI's notation: modifiers and key joined by `-` (`cmd-b`,
/// `cmd-shift-p`), several keystrokes separated by spaces for a sequence (`cmd-k cmd-s`).
///
/// What the user says of their keys ([`Self::set_user_keys`]) is laid over the bindings of the
/// application and its plugins, which are kept: they are back when the user no longer says it.
#[derive(Clone, Debug, Default)]
pub struct Keymap {
    /// Those of the application.
    bindings: Vec<Binding>,
    /// Those of plugins: they never take keys from those of the application.
    of_plugins: Vec<Binding>,
    user: UserKeys,
    /// What applies: `bindings` without what the user takes away or gives to something else,
    /// and then the user's. Kept, since it is read for every command that is listed.
    applied: Vec<Binding>,
}

/// Keys that run an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub keystrokes: SharedString,
    pub action_id: SharedString,
    /// Where the binding applies: inside an element with this key context. `None`: wherever
    /// the action is handled.
    pub context: Option<SharedString>,
}

/// Who gave keys to an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Giver {
    Application,
    Plugin,
    User,
}

/// Bindings the user does not want: those on some keys, those of an action, or, with both,
/// those of the action on the keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unbinding {
    pub keystrokes: Option<SharedString>,
    pub action_id: Option<SharedString>,
    /// Only those with this context or, with [`EVERYWHERE`], with none. `None`: with any.
    pub context: Option<SharedString>,
}

/// What an [`Unbinding`] says for the bindings that have no context.
pub const EVERYWHERE: &str = "everywhere";

/// What the user says of their keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserKeys {
    /// They win over the others on the same keys.
    pub bindings: Vec<Binding>,
    /// Bindings that are not the user's own and go.
    pub unbindings: Vec<Unbinding>,
}

impl Binding {
    /// Whether its keys and its context can be read.
    ///
    /// # Errors
    /// If they cannot.
    pub fn check(&self) -> Result<(), KeymapError> {
        check_keystrokes(&self.keystrokes)?;
        self.predicate().map(drop)
    }

    fn predicate(&self) -> Result<Option<Rc<KeyBindingContextPredicate>>, KeymapError> {
        let Some(context) = &self.context else {
            return Ok(None);
        };
        let predicate = KeyBindingContextPredicate::parse(context);
        let invalid = |_| KeymapError::InvalidContext {
            context: context.clone(),
        };
        Ok(Some(Rc::new(predicate.map_err(invalid)?)))
    }
}

impl UserKeys {
    /// Whether the user does not want `binding`, which is not theirs.
    fn takes_away(&self, binding: &Binding) -> bool {
        self.unbindings.iter().any(|it| it.is_for(binding))
    }
}

impl Unbinding {
    fn is_for(&self, binding: &Binding) -> bool {
        let same =
            |keys: &SharedString| parse_keystrokes(keys) == parse_keystrokes(&binding.keystrokes);
        let action = self.action_id.as_ref();
        let place = self.context.as_ref();
        self.keystrokes.as_ref().is_none_or(same)
            && action.is_none_or(|action| *action == binding.action_id)
            && place.is_none_or(|place| match &binding.context {
                Some(context) => place == context,
                None => place.as_ref() == EVERYWHERE,
            })
    }
}

/// Whether `keystrokes` can be read.
///
/// # Errors
/// If they cannot.
pub fn check_keystrokes(keystrokes: &SharedString) -> Result<(), KeymapError> {
    let invalid = || KeymapError::InvalidKeystrokes {
        keystrokes: keystrokes.clone(),
    };
    parse_keystrokes(keystrokes).map(drop).ok_or_else(invalid)
}

/// Hands GPUI the keymap again, after actions came or went: the user can have given keys to
/// one that was not there. For the globals of the application; nothing if there are none.
///
/// # Errors
/// If an action of the application or of a plugin that has keys is not registered.
pub fn apply_keymap(cx: &mut App) -> Result<(), KeymapError> {
    if !cx.has_global::<ActionRegistry>() || !cx.has_global::<Keymap>() {
        return Ok(());
    }
    cx.update_global::<ActionRegistry, _>(|registry, cx| {
        cx.update_global::<Keymap, _>(|keymap, cx| keymap.apply(registry, cx))
    })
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
        // `ctrl--` is the minus with ctrl.
        let (modifiers, minus) = match keystroke.strip_suffix("--") {
            Some(modifiers) => (modifiers, Some("-")),
            None if keystroke == "-" => ("", Some("-")),
            None => (keystroke, None),
        };
        modifiers
            .split('-')
            .chain(minus)
            .map(|part| match part {
                "cmd" => "⌘".to_string(),
                "shift" => "⇧".to_string(),
                "alt" => "⌥".to_string(),
                "ctrl" => "⌃".to_string(),
                "enter" => "↩".to_string(),
                "escape" => "⎋".to_string(),
                "up" => "↑".to_string(),
                "down" => "↓".to_string(),
                "left" => "←".to_string(),
                "right" => "→".to_string(),
                "backspace" => "⌫".to_string(),
                "tab" => "⇥".to_string(),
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

/// Keystrokes, or a part of them, written in one way, to look for them: in lower case, their
/// modifiers in one order, and the signs of [`display_keystrokes`] as words.
pub fn searched_keystrokes(text: &str) -> String {
    const MODIFIERS: [(&str, &str); 4] =
        [("⌃", "ctrl"), ("⌥", "alt"), ("⇧", "shift"), ("⌘", "cmd")];
    let one = |press: &str| {
        let mut rest = press.to_lowercase();
        for (sign, name) in MODIFIERS {
            rest = rest.replace(sign, &format!("{name}-"));
        }
        let mut held = [false; MODIFIERS.len()];
        while let Some(index) = MODIFIERS.iter().position(|(_, name)| {
            let left = rest.strip_prefix(name);
            left.is_some_and(|left| left.is_empty() || left.starts_with('-'))
        }) {
            held[index] = true;
            let left = &rest[MODIFIERS[index].1.len()..];
            rest = left.strip_prefix('-').unwrap_or(left).to_owned();
        }
        let held = MODIFIERS.iter().zip(held).filter(|(_, held)| *held);
        let parts = held.map(|((_, name), _)| *name);
        let parts = parts.chain((!rest.is_empty()).then_some(rest.as_str()));
        parts.collect::<Vec<_>>().join("-")
    };
    let presses = text.split_whitespace().map(one);
    presses.collect::<Vec<_>>().join(" ")
}

impl Keymap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a binding. Later bindings for the same keys take precedence in GPUI.
    pub fn bind(self, keystrokes: &'static str, action_id: &'static str) -> Self {
        self.with(Binding {
            keystrokes: keystrokes.into(),
            action_id: action_id.into(),
            context: None,
        })
    }

    /// Before the user says anything: a binding that is added applies.
    fn with(mut self, binding: Binding) -> Self {
        self.applied.push(binding.clone());
        self.bindings.push(binding);
        self
    }

    /// Adds a binding that only applies while the keyboard focus is inside an element
    /// carrying that key context (GPUI's `.key_context("Editor")`). This is how the arrow
    /// keys can move the cursor in an editor and do something else in a list.
    pub fn bind_in(
        self,
        context: &'static str,
        keystrokes: &'static str,
        action_id: &'static str,
    ) -> Self {
        self.with(Binding {
            keystrokes: keystrokes.into(),
            action_id: action_id.into(),
            context: Some(context.into()),
        })
    }

    /// The bindings that apply, the user's last, with who gave each.
    pub fn applied(&self) -> impl Iterator<Item = (&Binding, Giver)> {
        self.applied.iter().map(|binding| {
            let giver = match binding {
                it if self.user.bindings.contains(it) => Giver::User,
                it if self.of_plugins.contains(it) => Giver::Plugin,
                _ => Giver::Application,
            };
            (binding, giver)
        })
    }

    /// The bindings to actions of `registry` that do nothing because of another one, each
    /// with that one: it is to another action, was added later, and has the same keys, or
    /// keys that start them, where the first works. One that only works in a part of that
    /// place is no conflict on the same keys: it says what they do there. Nor are those of
    /// the application among them, which has some, as Escape, for actions that cannot be used
    /// at the same time.
    ///
    /// A place inside another that is not said in the binding, as a field of the find bar
    /// for one of every editor, is not known here.
    pub fn conflicts(&self, registry: &ActionRegistry) -> Vec<(&Binding, &Binding)> {
        let applied = self.applied().filter_map(|(binding, giver)| {
            registry.get(&binding.action_id)?;
            let place = binding.predicate().ok()?;
            Some((
                binding,
                giver,
                parse_keystrokes(&binding.keystrokes)?,
                place,
            ))
        });
        let applied: Vec<_> = applied.collect();
        // Whether what works at the first place works at the other too.
        type Place = Option<Rc<KeyBindingContextPredicate>>;
        let is_within = |inner: &Place, outer: &Place| match (inner, outer) {
            (_, None) => true,
            (None, Some(_)) => false,
            (Some(inner), Some(outer)) => outer.is_superset(inner),
        };
        let mut conflicts = Vec::new();
        for (index, (hidden, giver, keys, place)) in applied.iter().enumerate() {
            let mut later = applied[index + 1..].iter();
            let by = later.find(|(other, its_giver, its, its_place)| {
                let both_own = [giver, its_giver]
                    .iter()
                    .all(|it| **it == Giver::Application);
                hidden.action_id != other.action_id
                    && keys.starts_with(its)
                    && match keys.len() == its.len() {
                        true => !both_own && is_within(place, its_place),
                        // GPUI does not wait for more keys then, wherever it is.
                        false => is_within(place, its_place) || is_within(its_place, place),
                    }
            });
            conflicts.extend(by.map(|(by, ..)| (*hidden, *by)));
        }
        conflicts
    }

    /// Whether `unbinding` takes keys from an action, which the application or a plugin gave
    /// it, or names it.
    pub fn takes_from(&self, unbinding: &Unbinding, action_id: &str) -> bool {
        let mut given = self.bindings.iter().chain(&self.of_plugins);
        unbinding
            .action_id
            .as_ref()
            .is_some_and(|it| it.as_ref() == action_id)
            || given.any(|it| it.action_id.as_ref() == action_id && unbinding.is_for(it))
    }

    /// What takes away `binding`, of the application or of a plugin, and no other: its place
    /// is said if the same keys run the same action in another one.
    pub fn unbinding_of(&self, binding: &Binding) -> Unbinding {
        let mut unbinding = Unbinding {
            keystrokes: Some(binding.keystrokes.clone()),
            action_id: Some(binding.action_id.clone()),
            context: None,
        };
        let mut others = self.bindings.iter().chain(&self.of_plugins);
        if others.any(|it| it.context != binding.context && unbinding.is_for(it)) {
            let place = binding.context.clone();
            unbinding.context = place.or_else(|| Some(EVERYWHERE.into()));
        }
        unbinding
    }

    /// What `unbinding` takes from other actions than `action_id`, one by one: to put in its
    /// place when that action is to have its keys back.
    pub fn takes_from_others(&self, unbinding: &Unbinding, action_id: &str) -> Vec<Unbinding> {
        let given = self.bindings.iter().chain(&self.of_plugins);
        let others = given.filter(|it| it.action_id.as_ref() != action_id && unbinding.is_for(it));
        let mut taken = Vec::new();
        for other in others {
            let other = self.unbinding_of(other);
            if !taken.contains(&other) {
                taken.push(other);
            }
        }
        taken
    }

    /// What the user says of their keys.
    pub fn user_keys(&self) -> &UserKeys {
        &self.user
    }

    /// Lays `user` over the other bindings, in place of what the user said before, and hands
    /// the result to GPUI. A binding to an action that is not registered does nothing until
    /// it is: see [`apply_keymap`].
    ///
    /// # Errors
    /// If some keys or a context cannot be read. Nothing changes then: see
    /// [`Binding::check`].
    pub fn set_user_keys(
        &mut self,
        user: UserKeys,
        registry: &ActionRegistry,
        cx: &mut App,
    ) -> Result<(), KeymapError> {
        for binding in &user.bindings {
            binding.check()?;
        }
        let mut keymap = self.clone();
        keymap.user = user;
        keymap.work_out();
        keymap.apply(registry, cx)?;
        *self = keymap;
        Ok(())
    }

    /// Works out what applies.
    fn work_out(&mut self) {
        let of_user = self.user.bindings.iter();
        let given: Vec<_> = of_user
            .map(|binding| (parse_keystrokes(&binding.keystrokes), &binding.context))
            .collect();
        let applies = |binding: &&Binding| {
            let its = parse_keystrokes(&binding.keystrokes);
            // Where the user's applies everywhere, or in the same place.
            let given = given.iter().any(|(keys, place)| {
                *keys == its && (place.is_none() || **place == binding.context)
            });
            !given && !self.user.takes_away(binding)
        };
        let mut applied: Vec<Binding> = self.bindings.iter().filter(applies).cloned().collect();
        for binding in self.of_plugins.iter().filter(applies) {
            // Not taken when it was added: the user had taken them away from their action.
            if !applied.iter().any(|it| share_keys(it, binding)) {
                applied.push(binding.clone());
            }
        }
        applied.extend(self.user.bindings.iter().cloned());
        self.applied = applied;
    }

    /// Hands GPUI what applies, in place of what it had. GPUI cannot forget one binding.
    fn apply(&self, registry: &ActionRegistry, cx: &mut App) -> Result<(), KeymapError> {
        let key_bindings = self.key_bindings(registry, cx)?;
        cx.clear_key_bindings();
        cx.bind_keys(key_bindings);
        Ok(())
    }

    /// The keys bound to an action, if any. With several bindings, the last one added of
    /// those that work everywhere; or else, of those the application itself has for a place,
    /// as an editor for what is done in one; or else of all. In each, those of one press
    /// before those of several, which the menu bar cannot show.
    pub fn keystrokes_for(&self, action_id: &str) -> Option<&SharedString> {
        let its = |binding: &&Binding| binding.action_id.as_ref() == action_id;
        let its: Vec<&Binding> = self.applied.iter().filter(its).collect();
        self.shown(&its).map(|binding| &binding.keystrokes)
    }

    /// Of all the bindings of an action, the one whose keys are shown.
    fn shown<'a>(&self, its: &[&'a Binding]) -> Option<&'a Binding> {
        let last = |is_one: &dyn Fn(&Binding) -> bool| {
            let one_press = |it: &&&Binding| is_one(it) && !it.keystrokes.trim().contains(' ');
            let one = its.iter().rfind(one_press);
            one.or_else(|| its.iter().rfind(|it| is_one(it))).copied()
        };
        last(&|it| it.context.is_none())
            .or_else(|| last(&|it| self.bindings.contains(it)))
            .or_else(|| last(&|_| true))
    }

    /// What goes before the bindings that apply, for the menu bar of macOS. GPUI gives an item
    /// of it the first keys of its action, if it is only one, and they then work everywhere,
    /// whatever the place the user gave them for. So the first are those that are shown, once
    /// more; or, if those are for such a place, two that no keyboard has.
    fn keys_for_menus(&self) -> Vec<Binding> {
        let mut of_action: HashMap<&SharedString, Vec<&Binding>> = HashMap::new();
        for binding in &self.applied {
            let its = of_action.entry(&binding.action_id).or_default();
            its.push(binding);
        }
        let first = of_action.into_iter().filter_map(|(id, its)| {
            let shown = self.shown(&its)?;
            let is_for_menus = shown.context.is_none() || self.bindings.contains(shown);
            if is_for_menus {
                return (its[0] != shown).then(|| shown.clone());
            }
            Some(Binding {
                keystrokes: NOT_FOR_MENUS.into(),
                action_id: id.clone(),
                context: None,
            })
        });
        first.collect()
    }

    /// Adds one binding to a keymap that is already installed and hands it to GPUI, unless
    /// its keys are taken: by the same keys, or by a binding one of the two would hide
    /// (`cmd-k` and `cmd-k cmd-s`), in any context. This is how something added while the
    /// application runs (a plugin's command) gets its default key without changing what the
    /// keys already do. If the user took it away, or gave its keys to something, it is only
    /// remembered.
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
        check_keystrokes(&keystrokes)?;
        let binding = Binding {
            keystrokes: keystrokes.clone(),
            action_id: action_id.into(),
            context: None,
        };
        let mut others = self.bindings.iter().chain(&self.of_plugins);
        let taken = others.find(|it| !self.user.takes_away(it) && share_keys(it, &binding));
        if let Some(taken) = taken {
            return Err(KeymapError::KeysTaken {
                keystrokes,
                action_id: taken.action_id.clone(),
            });
        }

        let mapper = cx.keyboard_mapper().clone();
        let key_binding = KeyBinding::load(&keystrokes, action, None, false, None, mapper.as_ref())
            .map_err(|_| invalid())?;
        self.of_plugins.push(binding.clone());
        self.work_out();
        if self.applied.contains(&binding) {
            cx.bind_keys([key_binding]);
        }
        Ok(())
    }

    /// Removes the bindings of an action that were added with [`Self::bind_unused`] or
    /// before, so its keys are free again; what the user says of it stays, for when it is
    /// back. `registry` must still hold every other bound action. Nothing changes if that
    /// fails.
    pub fn unbind(
        &mut self,
        action_id: &str,
        registry: &ActionRegistry,
        cx: &mut App,
    ) -> Result<(), KeymapError> {
        let bound = |binding: &Binding| binding.action_id.as_ref() == action_id;
        if !self.of_plugins.iter().chain(&self.bindings).any(bound) {
            return Ok(());
        }
        let mut without = self.clone();
        without.bindings.retain(|binding| !bound(binding));
        without.of_plugins.retain(|binding| !bound(binding));
        without.work_out();
        without.apply(registry, cx)?;
        *self = without;
        Ok(())
    }

    /// Hands every binding to GPUI. Nothing is installed if any binding is invalid.
    pub fn install(&self, registry: &ActionRegistry, cx: &mut App) -> Result<(), KeymapError> {
        let key_bindings = self.key_bindings(registry, cx)?;
        cx.bind_keys(key_bindings);
        Ok(())
    }

    /// Every binding that applies as GPUI wants it, but for those of the user to actions
    /// that are not there now.
    fn key_bindings(
        &self,
        registry: &ActionRegistry,
        cx: &App,
    ) -> Result<Vec<KeyBinding>, KeymapError> {
        let mut key_bindings = Vec::with_capacity(self.applied.len());
        for binding in self.keys_for_menus().iter().chain(&self.applied) {
            let Binding {
                keystrokes,
                action_id,
                ..
            } = binding;
            let context = binding.predicate()?;
            let entry = match registry.get(action_id) {
                Some(entry) => entry,
                None if *keystrokes == NOT_FOR_MENUS || self.user.bindings.contains(binding) => {
                    continue;
                }
                None => {
                    return Err(KeymapError::UnknownAction {
                        keystrokes: keystrokes.clone(),
                        action_id: action_id.clone(),
                    });
                }
            };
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

/// Keys that no keyboard has, for [`Keymap::keys_for_menus`].
const NOT_FOR_MENUS: &str = "f35 f35";

/// The keystrokes of a binding, one per key press. `None` if any is not valid, or there is
/// none.
fn parse_keystrokes(keystrokes: &str) -> Option<Vec<Keystroke>> {
    // GPUI takes anything as the name of a key, also what no key gives: `cmd+b`, `cmd-esc`.
    let is_key = |keystroke: &Keystroke| {
        let key = keystroke.key.as_str();
        let number = key.strip_prefix('f').and_then(|it| it.parse().ok());
        key.chars().count() == 1
            || NAMED_KEYS.contains(&key)
            || number.is_some_and(|number: u8| (1..=35).contains(&number))
    };
    let parsed: Option<Vec<Keystroke>> = keystrokes
        .split_whitespace()
        .map(|keystroke| Keystroke::parse(keystroke).ok().filter(is_key))
        .collect();
    parsed.filter(|keystrokes| !keystrokes.is_empty())
}

/// The keys that have a name, as GPUI calls them, but for F1 to F35.
const NAMED_KEYS: [&str; 15] = [
    "backspace",
    "delete",
    "down",
    "end",
    "enter",
    "escape",
    "home",
    "insert",
    "left",
    "pagedown",
    "pageup",
    "right",
    "space",
    "tab",
    "up",
];

/// Whether the keys of one binding are those of the other or start them, which would hide it
/// (`cmd-k` and `cmd-k cmd-s`), in any context.
fn share_keys(one: &Binding, other: &Binding) -> bool {
    let keys = [one, other].map(|it| parse_keystrokes(&it.keystrokes));
    let [Some(one), Some(other)] = keys else {
        return false;
    };
    let shared = one.len().min(other.len());
    one[..shared] == other[..shared]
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
                // Some are there once more for the menu bar.
                let mut names: Vec<_> = bindings.iter().map(name).collect();
                names.dedup();
                names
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

    #[gpui::test]
    fn what_the_user_says_is_laid_over_the_other_bindings(cx: &mut TestAppContext) {
        let mut registry = ActionRegistry::new();
        registry.register("test.kept", "Kept", Kept).unwrap();
        let mut keymap = Keymap::new()
            .bind("cmd-b", "test.kept")
            .bind("cmd-j", "test.kept")
            .bind_in("Editor", "cmd-e", "test.kept")
            .bind_in("Editor", "cmd-f", "test.kept")
            .bind("cmd-k cmd-s", "test.kept");
        cx.update(|cx| keymap.install(&registry, cx).unwrap());
        let binding = |keys: &'static str, action: &'static str, context| Binding {
            keystrokes: keys.into(),
            action_id: action.into(),
            context,
        };
        let unbinding = |keys: Option<&'static str>, action: Option<&'static str>| Unbinding {
            keystrokes: keys.map(Into::into),
            action_id: action.map(Into::into),
            context: None,
        };
        // What runs for the keys in an editor, by what GPUI has.
        let runs = |keys: &str, cx: &mut TestAppContext| -> Vec<String> {
            let typed = parse_keystrokes(keys).unwrap();
            let place = [gpui::KeyContext::parse("Editor").unwrap()];
            cx.update(|cx| {
                let keymap = cx.key_bindings();
                let keymap = keymap.borrow();
                let (bindings, _) = keymap.bindings_for_input(&typed, &place);
                let name = |binding: &KeyBinding| binding.action().name().to_owned();
                // Some are there once more for the menu bar.
                let mut names: Vec<_> = bindings.iter().map(name).collect();
                names.dedup();
                names
            })
        };
        let set = |user: UserKeys,
                   keymap: &mut Keymap,
                   registry: &ActionRegistry,
                   cx: &mut TestAppContext| {
            cx.update(|cx| keymap.set_user_keys(user, registry, cx))
        };
        // In the field of the find bar, which is an editor too.
        let runs_in_find = |keys: &str, cx: &mut TestAppContext| {
            let typed = parse_keystrokes(keys).unwrap();
            let place = ["Editor", "FindBar", "Editor"];
            let place = place.map(|it| gpui::KeyContext::parse(it).unwrap());
            cx.update(|cx| {
                let keymap = cx.key_bindings();
                let (bindings, _) = keymap.borrow().bindings_for_input(&typed, &place);
                bindings[0].action().name().to_owned()
            })
        };
        const KEPT: &str = "keymap_test::Kept";
        const ADDED: &str = "keymap_test::Added";

        // An action that is not there yet takes the keys all the same.
        let user = UserKeys {
            bindings: vec![
                binding("cmd-b", "test.added", None),
                binding("cmd-e", "test.added", Some("Terminal".into())),
                binding("cmd-f", "test.added", Some("Editor".into())),
                binding("cmd-y", "test.kept", None),
                binding("cmd-e", "test.added", Some("FindBar > Editor".into())),
            ],
            unbindings: vec![
                unbinding(Some("cmd-j"), None),
                unbinding(Some("cmd-k cmd-s"), Some("test.other")),
            ],
        };
        assert_eq!(set(user.clone(), &mut keymap, &registry, cx), Ok(()));
        assert_eq!(runs("cmd-b", cx), [""; 0]);
        assert_eq!(runs("cmd-j", cx), [""; 0]);
        assert_eq!(runs("cmd-e", cx), [KEPT]);
        assert_eq!(runs("cmd-y", cx), [KEPT]);
        assert_eq!(runs("cmd-k cmd-s", cx), [KEPT]);
        assert_eq!(keymap.keystrokes_for("test.kept"), Some(&"cmd-y".into()));
        // Not those it has last, which are for a place.
        assert_eq!(keymap.keystrokes_for("test.added"), Some(&"cmd-b".into()));
        registry.register("test.added", "Added", Added).unwrap();
        cx.update(|cx| keymap.apply(&registry, cx).unwrap());
        assert_eq!(runs("cmd-b", cx), [ADDED]);
        assert_eq!(runs("cmd-f", cx), [ADDED]);
        assert_eq!(runs("cmd-e", cx), [KEPT]);
        assert_eq!(runs_in_find("cmd-e", cx), ADDED);

        // A key of a plugin that comes later: not one that is taken, nor one the user gave
        // to something or took away, which is there when they no longer want that.
        let later = |keys: &'static str, keymap: &mut Keymap, cx: &mut TestAppContext| {
            cx.update(|cx| keymap.bind_unused(keys, "test.added", Box::new(Added), cx))
        };
        assert!(later("cmd-b", &mut keymap, cx).is_err());
        assert_eq!(later("cmd-y", &mut keymap, cx), Ok(()));
        assert_eq!(runs("cmd-y", cx), [KEPT]);
        let mut user = user;
        user.unbindings = vec![
            unbinding(None, Some("test.added")),
            unbinding(Some("cmd-j"), Some("test.kept")),
        ];
        user.bindings.clear();
        assert_eq!(set(user, &mut keymap, &registry, cx), Ok(()));
        assert_eq!(runs("cmd-b", cx), [KEPT]);
        assert_eq!(later("cmd-u", &mut keymap, cx), Ok(()));
        // Its keys are free, until the user wants again what they took away.
        assert_eq!(later("cmd-j", &mut keymap, cx), Ok(()));
        assert_eq!(runs("cmd-u", cx), [""; 0]);
        assert_eq!(keymap.keystrokes_for("test.added"), None);

        // What cannot be read changes nothing, and with nothing said all is as it was.
        let wrong = UserKeys {
            bindings: vec![binding("cmd-nope-b", "test.kept", None)],
            ..UserKeys::default()
        };
        assert!(set(wrong, &mut keymap, &registry, cx).is_err());
        assert_eq!(runs("cmd-u", cx), [""; 0]);
        assert_eq!(set(UserKeys::default(), &mut keymap, &registry, cx), Ok(()));
        assert_eq!(runs("cmd-u", cx), [ADDED]);
        assert_eq!(runs("cmd-j", cx), [KEPT]);
        assert_eq!(runs("cmd-y", cx), [ADDED]);
    }

    #[gpui::test]
    fn bindings_say_who_gave_them_and_which_ones_hide_others(cx: &mut TestAppContext) {
        let mut registry = ActionRegistry::new();
        for id in ["a", "b", "c", "e"] {
            registry.register(id, id, Kept).unwrap();
        }
        // Those of the application, on the same keys, are for one at a time.
        let own = Keymap::new().bind("escape", "a").bind("escape", "b");
        assert_eq!(own.conflicts(&registry), []);

        let binding =
            |keys: &'static str, action: &'static str, context: Option<&'static str>| Binding {
                keystrokes: keys.into(),
                action_id: action.into(),
                context: context.map(Into::into),
            };
        let set = |bindings: Vec<Binding>| {
            let user = UserKeys {
                bindings,
                ..UserKeys::default()
            };
            let mut keymap = Keymap::new().bind("cmd-k cmd-s", "e");
            cx.update(|cx| {
                keymap.set_user_keys(user, &registry, cx).unwrap();
                let added = keymap.bind_unused("cmd-g", "e", Box::new(Added), cx);
                assert_eq!(added, Ok(()));
            });
            keymap
        };
        let keymap = set(vec![binding("cmd-u", "a", None)]);
        let givers = keymap.applied().map(|(_, giver)| giver);
        let expected = [Giver::Application, Giver::Plugin, Giver::User];
        assert_eq!(givers.collect::<Vec<_>>(), expected);

        // Which of the user's bindings, and `e` of the application, hides which.
        let hidden = |bindings: Vec<Binding>| -> Vec<String> {
            let keymap = set(bindings);
            let conflicts = keymap.conflicts(&registry).into_iter();
            let conflicts =
                conflicts.map(|(it, by)| format!("{} by {}", it.action_id, by.action_id));
            conflicts.collect()
        };
        const EDITOR: Option<&str> = Some("Editor");
        const FIND: Option<&str> = Some("FindBar > Editor");
        // Keys that start others, added later: those never have their second press.
        assert_eq!(hidden(vec![binding("cmd-k", "a", None)]), ["e by a"]);
        assert_eq!(hidden(vec![binding("cmd-k", "a", EDITOR)]), ["e by a"]);
        // Added before, GPUI waits for them.
        let longer = vec![
            binding("cmd-u", "a", None),
            binding("cmd-u cmd-t", "b", None),
        ];
        assert_eq!(hidden(longer), [""; 0]);
        // Of an action that is not there, they do nothing.
        assert_eq!(hidden(vec![binding("cmd-k", "gone", None)]), [""; 0]);
        // The same keys, written in another order too.
        let same = |one, other| {
            vec![
                binding("cmd-shift-u", "a", one),
                binding("shift-cmd-u", "b", other),
            ]
        };
        assert_eq!(hidden(same(None, None)), ["a by b"]);
        assert_eq!(hidden(same(EDITOR, EDITOR)), ["a by b"]);
        assert_eq!(hidden(same(EDITOR, None)), ["a by b"]);
        assert_eq!(hidden(same(FIND, EDITOR)), ["a by b"]);
        assert_eq!(hidden(same(None, EDITOR)), [""; 0]);
        assert_eq!(hidden(same(EDITOR, FIND)), [""; 0]);
        assert_eq!(hidden(same(EDITOR, Some("Explorer"))), [""; 0]);
    }

    #[test]
    fn a_binding_is_taken_away_alone() {
        let binding =
            |keys: &'static str, action: &'static str, context: Option<&'static str>| Binding {
                keystrokes: keys.into(),
                action_id: action.into(),
                context: context.map(Into::into),
            };
        let keymap = Keymap::new()
            .bind("cmd-z", "undo")
            .bind_in("Editor", "cmd-z", "undo")
            .bind("escape", "a")
            .bind("escape", "b");
        // What is left when a binding is taken away.
        let left = |unbindings: Vec<Unbinding>| {
            let mut keymap = keymap.clone();
            keymap.user.unbindings = unbindings;
            keymap.work_out();
            keymap.applied[..keymap.applied.len() - 2].to_vec()
        };
        let (every, inside) = (
            binding("cmd-z", "undo", None),
            binding("cmd-z", "undo", Some("Editor")),
        );
        assert_eq!(
            left(vec![keymap.unbinding_of(&every)]),
            std::slice::from_ref(&inside)
        );
        assert_eq!(left(vec![keymap.unbinding_of(&inside)]), [every]);
        let alone = keymap.unbinding_of(&binding("escape", "a", None));
        assert_eq!(alone.context, None);

        // One for some keys, whatever they run, in others for each action.
        let keys = Unbinding {
            keystrokes: Some("escape".into()),
            action_id: None,
            context: None,
        };
        assert!(keymap.takes_from(&keys, "a") && !keymap.takes_from(&keys, "undo"));
        let others = keymap.takes_from_others(&keys, "a");
        assert_eq!(others, [keymap.unbinding_of(&binding("escape", "b", None))]);
        assert_eq!(keymap.takes_from_others(&alone, "a"), []);
    }

    #[test]
    fn only_keys_that_can_be_pressed_are_valid() {
        let right = "cmd-b ctrl-- f12 cmd-shift-f35 cmd-ñ space cmd-k cmd-+";
        assert_eq!(check_keystrokes(&right.into()), Ok(()));
        for wrong in [
            "",
            "cmd+b",
            "cmd-",
            "cmd-esc",
            "cmd-return",
            "f0",
            "f36",
            "cmd-k cmd",
        ] {
            assert!(check_keystrokes(&wrong.into()).is_err(), "{wrong}");
        }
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
        assert_eq!(display_keystrokes("cmd-k cmd-right"), "⌘K ⌘→");
        assert_eq!(display_keystrokes("ctrl-shift--"), "⌃⇧-");
        assert_eq!(display_keystrokes("-"), "-");
    }

    #[test]
    fn keys_are_the_same_written_in_any_order_or_as_they_are_shown() {
        assert_eq!(searched_keystrokes("shift-alt-f"), "alt-shift-f");
        assert_eq!(searched_keystrokes("⇧⌥F cmd-K"), "alt-shift-f cmd-k");
        assert_eq!(searched_keystrokes("shift-alt"), "alt-shift");
        assert_eq!(searched_keystrokes("shift-ctrl--"), "ctrl-shift--");
        assert_eq!(searched_keystrokes("⌘"), "cmd");
        assert_eq!(searched_keystrokes("side bar"), "side bar");
    }

    #[gpui::test]
    fn the_menu_bar_has_the_keys_that_are_shown_and_none_that_are_for_a_place(
        cx: &mut TestAppContext,
    ) {
        let mut registry = ActionRegistry::new();
        registry.register("test.kept", "Kept", Kept).unwrap();
        // As GPUI looks for the keys of an item (platform/mac/platform.rs).
        let of_menu = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let keymap = cx.key_bindings();
                let keymap = keymap.borrow();
                let place = ["Workspace", "Pane", "Editor"];
                let place = place.map(|it| gpui::KeyContext::parse(it).unwrap());
                let bindings: Vec<_> = keymap.bindings_for_action(&Kept).collect();
                let matches = bindings.iter().find(|binding| {
                    let predicate = binding.predicate();
                    predicate.is_none_or(|predicate| predicate.depth_of(&place).is_some())
                });
                let binding = matches.or(bindings.first())?;
                let [keys] = binding.keystrokes() else {
                    return None;
                };
                Some(keys.unparse())
            })
        };
        let shown = |keymap: &Keymap| keymap.keystrokes_for("test.kept").map(ToString::to_string);
        let user = |keys: &'static str, context: Option<&'static str>| Binding {
            keystrokes: keys.into(),
            action_id: "test.kept".into(),
            context: context.map(Into::into),
        };
        let with = |keymap: &Keymap, bindings: Vec<Binding>, cx: &mut TestAppContext| {
            let user = UserKeys {
                bindings,
                ..UserKeys::default()
            };
            let mut keymap = keymap.clone();
            cx.update(|cx| keymap.set_user_keys(user, &registry, cx).unwrap());
            keymap
        };

        // Several: the last, which is the one the palette shows.
        let given = Keymap::new().bind("cmd-b", "test.kept");
        let keymap = with(&given, vec![user("cmd-j", None)], cx);
        assert_eq!(
            (shown(&keymap), of_menu(cx)),
            (Some("cmd-j".into()), Some("cmd-j".into()))
        );
        // One for a place is not in the way of the one that is for everywhere.
        let keymap = with(&given, vec![user("cmd-e", Some("Editor"))], cx);
        assert_eq!(
            (shown(&keymap), of_menu(cx)),
            (Some("cmd-b".into()), Some("cmd-b".into()))
        );
        // Nor is one of several presses, which an item cannot have.
        let keymap = with(&given, vec![user("cmd-k cmd-b", None)], cx);
        assert_eq!(
            (shown(&keymap), of_menu(cx)),
            (Some("cmd-b".into()), Some("cmd-b".into()))
        );
        // One of an editor's own; the user's for a place, that one or another, is not for
        // the menu, which would give it to all.
        let of_editor = Keymap::new().bind_in("Editor", "cmd-z", "test.kept");
        let keymap = with(&of_editor, Vec::new(), cx);
        assert_eq!(
            (shown(&keymap), of_menu(cx)),
            (Some("cmd-z".into()), Some("cmd-z".into()))
        );
        for place in ["Editor", "Pane"] {
            let keymap = with(&of_editor, vec![user("cmd-y", Some(place))], cx);
            assert_eq!(
                (shown(&keymap), of_menu(cx)),
                (Some("cmd-z".into()), Some("cmd-z".into()))
            );
        }
        // Only the user's for a place: the menu has none.
        for place in ["Editor", "Terminal"] {
            let keymap = with(&Keymap::new(), vec![user("cmd-e", Some(place))], cx);
            assert_eq!((shown(&keymap), of_menu(cx)), (Some("cmd-e".into()), None));
        }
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
