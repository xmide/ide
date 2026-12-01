//! What the shell shows without knowing in advance: side panels and status bar items.
//!
//! Each kind has a registry stored as a GPUI global. Whoever has something to show adds an
//! entry at startup (today the binary, later plugins) and the workspace draws whatever is
//! registered. The workspace never names a specific panel or item.

use std::fmt;

use gpui::{Global, SharedString};

/// Returned when registering an id that is already taken.
#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateId(pub SharedString);

impl fmt::Display for DuplicateId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "id `{}` is already registered", self.0)
    }
}

impl std::error::Error for DuplicateId {}

/// A panel the side dock can show, with its entry in the activity bar.
///
/// Panels have no content of their own yet: the side dock shows the title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidePanel {
    /// Stable identifier, for example `explorer`.
    pub id: SharedString,
    /// Name shown to the user, for example "Explorer".
    pub title: SharedString,
    /// What the activity bar draws for this panel. A short text until icon themes exist.
    pub icon: SharedString,
}

/// The side panels, in registration order, which is also their order in the activity bar.
#[derive(Default)]
pub struct SidePanelRegistry {
    panels: Vec<SidePanel>,
}

impl Global for SidePanelRegistry {}

impl SidePanelRegistry {
    pub fn register(
        &mut self,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: impl Into<SharedString>,
    ) -> Result<(), DuplicateId> {
        let id = id.into();
        if self.get(&id).is_some() {
            return Err(DuplicateId(id));
        }
        self.panels.push(SidePanel {
            id,
            title: title.into(),
            icon: icon.into(),
        });
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&SidePanel> {
        self.panels.iter().find(|panel| panel.id.as_ref() == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &SidePanel> {
        self.panels.iter()
    }
}

/// Which end of the status bar an item sits at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusAlignment {
    Left,
    Right,
}

/// A piece of text in the status bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusItem {
    pub id: SharedString,
    pub text: SharedString,
    pub alignment: StatusAlignment,
}

/// The status bar items, in registration order. Within each side, items are drawn left to
/// right in that order.
#[derive(Default)]
pub struct StatusBarRegistry {
    items: Vec<StatusItem>,
}

impl Global for StatusBarRegistry {}

impl StatusBarRegistry {
    pub fn register(
        &mut self,
        id: impl Into<SharedString>,
        text: impl Into<SharedString>,
        alignment: StatusAlignment,
    ) -> Result<(), DuplicateId> {
        let id = id.into();
        if self.items.iter().any(|item| item.id == id) {
            return Err(DuplicateId(id));
        }
        self.items.push(StatusItem {
            id,
            text: text.into(),
            alignment,
        });
        Ok(())
    }

    /// The items on one side, in the order they are drawn.
    pub fn aligned(&self, alignment: StatusAlignment) -> impl Iterator<Item = &StatusItem> {
        self.items
            .iter()
            .filter(move |item| item.alignment == alignment)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_panels_keep_registration_order_and_are_found_by_id() {
        let mut registry = SidePanelRegistry::default();
        registry.register("explorer", "Explorer", "E").unwrap();
        registry.register("search", "Search", "S").unwrap();

        let ids: Vec<&str> = registry.iter().map(|panel| panel.id.as_ref()).collect();
        assert_eq!(ids, ["explorer", "search"]);
        assert_eq!(registry.get("search").unwrap().title.as_ref(), "Search");
        assert!(registry.get("debug").is_none());
    }

    #[test]
    fn duplicate_side_panel_id_is_rejected() {
        let mut registry = SidePanelRegistry::default();
        registry.register("explorer", "Explorer", "E").unwrap();

        let error = registry.register("explorer", "Other", "O").unwrap_err();
        assert_eq!(error, DuplicateId("explorer".into()));
        assert_eq!(registry.iter().count(), 1);
    }

    #[test]
    fn status_items_are_split_by_side_in_registration_order() {
        let mut registry = StatusBarRegistry::default();
        registry
            .register("branch", "main", StatusAlignment::Left)
            .unwrap();
        registry
            .register("encoding", "UTF-8", StatusAlignment::Right)
            .unwrap();
        registry
            .register("problems", "0 problems", StatusAlignment::Left)
            .unwrap();

        let texts = |alignment| -> Vec<&str> {
            registry
                .aligned(alignment)
                .map(|item| item.text.as_ref())
                .collect()
        };
        assert_eq!(texts(StatusAlignment::Left), ["main", "0 problems"]);
        assert_eq!(texts(StatusAlignment::Right), ["UTF-8"]);
    }

    #[test]
    fn duplicate_status_item_id_is_rejected() {
        let mut registry = StatusBarRegistry::default();
        registry
            .register("branch", "main", StatusAlignment::Left)
            .unwrap();
        assert!(
            registry
                .register("branch", "dev", StatusAlignment::Right)
                .is_err()
        );
    }
}
