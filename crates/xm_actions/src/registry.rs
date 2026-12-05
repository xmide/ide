//! The list of actions xmide knows about.

use std::fmt;

use gpui::{Action, Global, SharedString};

/// One registered action.
pub struct ActionEntry {
    id: SharedString,
    title: SharedString,
    /// A value of the action, cloned every time the action has to be dispatched.
    prototype: Box<dyn Action>,
}

impl ActionEntry {
    /// Stable identifier, for example `workspace.toggle_side_dock`.
    pub fn id(&self) -> &SharedString {
        &self.id
    }

    /// Text shown to the user, for example "Toggle Side Bar".
    pub fn title(&self) -> &SharedString {
        &self.title
    }

    /// A fresh action value, ready to be dispatched or bound to keys.
    pub fn build(&self) -> Box<dyn Action> {
        self.prototype.boxed_clone()
    }
}

/// Returned when registering an id that is already taken.
#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateActionId(pub SharedString);

impl fmt::Display for DuplicateActionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "action id `{}` is already registered", self.0)
    }
}

impl std::error::Error for DuplicateActionId {}

/// All registered actions, in registration order.
///
/// The application stores one registry as a GPUI global (`cx.global::<ActionRegistry>()`).
#[derive(Default)]
pub struct ActionRegistry {
    entries: Vec<ActionEntry>,
}

impl Global for ActionRegistry {}

impl ActionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an action. Ids must be unique; the first registration wins and a second one is
    /// reported as an error.
    pub fn register(
        &mut self,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        action: impl Action,
    ) -> Result<(), DuplicateActionId> {
        let id = id.into();
        if self.get(&id).is_some() {
            return Err(DuplicateActionId(id));
        }
        self.entries.push(ActionEntry {
            id,
            title: title.into(),
            prototype: Box::new(action),
        });
        Ok(())
    }

    /// Removes an action, as when the plugin that added it is unloaded. Returns whether it
    /// was registered. Its keys are not touched: see `Keymap::unbind`.
    pub fn unregister(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id.as_ref() != id);
        self.entries.len() != before
    }

    pub fn get(&self, id: &str) -> Option<&ActionEntry> {
        self.entries.iter().find(|entry| entry.id.as_ref() == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &ActionEntry> {
        self.entries.iter()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::actions;

    actions!(registry_test, [First, Second]);

    #[test]
    fn registered_action_is_found_by_id() {
        let mut registry = ActionRegistry::new();
        registry
            .register("test.first", "First Thing", First)
            .unwrap();

        let entry = registry.get("test.first").expect("action should be found");
        assert_eq!(entry.id().as_ref(), "test.first");
        assert_eq!(entry.title().as_ref(), "First Thing");
    }

    #[test]
    fn build_returns_the_registered_action() {
        let mut registry = ActionRegistry::new();
        registry
            .register("test.first", "First Thing", First)
            .unwrap();
        registry
            .register("test.second", "Second Thing", Second)
            .unwrap();

        let built = registry.get("test.second").unwrap().build();
        assert!(built.partial_eq(&Second));
        assert!(!built.partial_eq(&First));
    }

    #[test]
    fn an_unregistered_action_is_gone_and_its_id_free() {
        let mut registry = ActionRegistry::new();
        registry.register("test.first", "First", First).unwrap();
        registry.register("test.second", "Second", Second).unwrap();

        assert!(registry.unregister("test.first"));
        assert!(!registry.unregister("test.first"));
        assert!(registry.get("test.first").is_none());
        assert_eq!(registry.len(), 1);
        registry.register("test.first", "Again", First).unwrap();
    }

    #[test]
    fn unknown_id_is_not_found() {
        let registry = ActionRegistry::new();
        assert!(registry.get("test.missing").is_none());
        assert!(registry.is_empty());
    }

    #[test]
    fn duplicate_id_is_rejected_and_first_registration_kept() {
        let mut registry = ActionRegistry::new();
        registry
            .register("test.first", "First Thing", First)
            .unwrap();

        let error = registry
            .register("test.first", "Other", Second)
            .unwrap_err();
        assert_eq!(error, DuplicateActionId("test.first".into()));
        assert_eq!(registry.len(), 1);
        assert_eq!(
            registry.get("test.first").unwrap().title().as_ref(),
            "First Thing"
        );
    }

    #[test]
    fn iteration_follows_registration_order() {
        let mut registry = ActionRegistry::new();
        registry
            .register("test.second", "Second Thing", Second)
            .unwrap();
        registry
            .register("test.first", "First Thing", First)
            .unwrap();

        let ids: Vec<&str> = registry.iter().map(|entry| entry.id().as_ref()).collect();
        assert_eq!(ids, ["test.second", "test.first"]);
    }
}
