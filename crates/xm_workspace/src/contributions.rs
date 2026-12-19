//! What the shell shows without knowing in advance: side panels and status bar items.
//!
//! Each kind has a registry stored as a GPUI global. Whoever has something to show adds an
//! entry at startup (today the binary, later plugins) and the workspace draws whatever is
//! registered. The workspace never names a specific panel or item.

use std::fmt;
use std::rc::Rc;

use gpui::{AnyView, App, Global, SharedString, WeakEntity, Window};
use xm_icons::Icon;
use xm_project::ProjectRoot;

use crate::{PanelButton, Workspace};

/// Returned when registering an id that is already taken.
#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateId(pub SharedString);

impl fmt::Display for DuplicateId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "id `{}` is already registered", self.0)
    }
}

impl std::error::Error for DuplicateId {}

/// Makes the view of a side panel for one workspace.
///
/// It is called once per window, the first time the panel is shown there, and the view is
/// kept for as long as the window lives, so what the user did in a panel is still there when
/// they come back to it. The workspace is given as a weak reference: a panel that needs it
/// (the Explorer needs the project) keeps it and asks later, and must not read it while
/// being built.
pub type BuildPanelView = Rc<dyn Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView>;

/// Gives the keyboard to the view a panel's [`BuildPanelView`] made.
pub type FocusPanelView = Rc<dyn Fn(&AnyView, &mut Window, &mut App)>;

/// What stands for a panel in the rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelIcon {
    /// A drawing of the IDE's own.
    Drawing(Icon),
    /// The icon of who contributes the panel, or the first letter of its name without one:
    /// see [`crate::OwnerIcons`].
    Owner {
        id: SharedString,
        name: SharedString,
    },
}

impl From<Icon> for PanelIcon {
    fn from(icon: Icon) -> Self {
        Self::Drawing(icon)
    }
}

/// The kinds of project a panel is for: see [`SidePanelRegistry::set_projects`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelProjects {
    /// Who registered the kinds in the [`ProjectKindRegistry`](crate::ProjectKindRegistry).
    pub owner: SharedString,
    pub kinds: Vec<SharedString>,
}

/// A panel the side dock can show, with its entry in the rail.
#[derive(Clone)]
pub struct SidePanel {
    /// Stable identifier, for example `explorer`.
    pub id: SharedString,
    /// Name shown to the user, for example "Explorer".
    pub title: SharedString,
    /// What the rail draws for this panel.
    pub icon: PanelIcon,
    /// Builds what the side dock shows for this panel.
    pub build_view: BuildPanelView,
    /// How the view takes the keyboard, for a panel that has a place for it: see
    /// [`SidePanelRegistry::set_focus`].
    pub focus_view: Option<FocusPanelView>,
    /// Its buttons in the header: see [`SidePanelRegistry::set_buttons`].
    pub buttons: Vec<PanelButton>,
    /// The count shown on its icon or its tab: see [`SidePanelRegistry::set_badge`].
    pub badge: Option<usize>,
    /// The projects it is for. `None`: it is shown whatever is open.
    pub projects: Option<PanelProjects>,
    /// Different for every registration, also of the same id again: how a workspace knows
    /// that a view it built belongs to a panel that has since been removed or replaced.
    pub(crate) registration: u64,
}

impl SidePanel {
    /// Whether a window whose folder has these projects shows the panel.
    pub(crate) fn is_for(&self, roots: &[ProjectRoot]) -> bool {
        let Some(projects) = &self.projects else {
            return true;
        };
        roots.iter().any(|root| {
            let is_kind = |kind: &SharedString| kind.as_ref() == &*root.kind;
            projects.owner.as_ref() == &*root.owner && projects.kinds.iter().any(is_kind)
        })
    }
}

/// The side panels, in registration order. The rail has them in that order too, but those
/// with an icon of the IDE's own before those of plugins.
#[derive(Default)]
pub struct SidePanelRegistry {
    panels: Vec<SidePanel>,
    /// How many panels have been registered so far.
    registered: u64,
}

impl Global for SidePanelRegistry {}

impl SidePanelRegistry {
    pub fn register(
        &mut self,
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: impl Into<PanelIcon>,
        build_view: impl Fn(WeakEntity<Workspace>, &mut Window, &mut App) -> AnyView + 'static,
    ) -> Result<(), DuplicateId> {
        let id = id.into();
        if self.get(&id).is_some() {
            return Err(DuplicateId(id));
        }
        self.registered += 1;
        self.panels.push(SidePanel {
            id,
            title: title.into(),
            icon: icon.into(),
            build_view: Rc::new(build_view),
            focus_view: None,
            buttons: Vec::new(),
            badge: None,
            projects: None,
            registration: self.registered,
        });
        Ok(())
    }

    /// Removes a panel, as when the plugin that added it is unloaded. Returns whether it was
    /// registered. Each workspace drops the view it built for it the next time it is drawn
    /// (`cx.refresh_windows()` makes that now).
    pub fn unregister(&mut self, id: &str) -> bool {
        let before = self.panels.len();
        self.panels.retain(|panel| panel.id.as_ref() != id);
        self.panels.len() != before
    }

    /// Says how the view of a registered panel takes the keyboard when the user asks for the
    /// panel with a command. Without it the keyboard goes to the dock around the view.
    /// Returns whether the panel is registered.
    pub fn set_focus(
        &mut self,
        id: &str,
        focus_view: impl Fn(&AnyView, &mut Window, &mut App) + 'static,
    ) -> bool {
        let panel = self.panels.iter_mut().find(|panel| panel.id.as_ref() == id);
        panel
            .map(|panel| panel.focus_view = Some(Rc::new(focus_view)))
            .is_some()
    }

    /// Gives a registered panel of the side dock its buttons, for the header that is over its
    /// view, from left to right. The other docks have no such header. Returns whether the
    /// panel is registered.
    pub fn set_buttons(&mut self, id: &str, buttons: Vec<PanelButton>) -> bool {
        let panel = self.panels.iter_mut().find(|panel| panel.id.as_ref() == id);
        panel.map(|panel| panel.buttons = buttons).is_some()
    }

    /// Shows `count` on the icon of a registered panel in the rail, or in its tab for the
    /// other docks, or nothing without one. It goes with the panel when that is removed.
    /// Returns whether that changed what is shown: then `cx.refresh_windows()` draws it.
    pub fn set_badge(&mut self, id: &str, count: Option<usize>) -> bool {
        let panel = self.panels.iter_mut().find(|panel| panel.id.as_ref() == id);
        panel.is_some_and(|panel| std::mem::replace(&mut panel.badge, count) != count)
    }

    /// Says that a registered panel is only for some kinds of project: each window shows it
    /// while its folder has a project of one of them, and otherwise leaves it out. Returns
    /// whether the panel is registered.
    pub fn set_projects(&mut self, id: &str, projects: PanelProjects) -> bool {
        let panel = self.panels.iter_mut().find(|panel| panel.id.as_ref() == id);
        panel.map(|panel| panel.projects = Some(projects)).is_some()
    }

    pub fn get(&self, id: &str) -> Option<&SidePanel> {
        self.panels.iter().find(|panel| panel.id.as_ref() == id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &SidePanel> {
        self.panels.iter()
    }

    pub fn len(&self) -> usize {
        self.panels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.panels.is_empty()
    }
}

/// The panels of the secondary side dock, on the right of the editor area: a second registry
/// of the same kind, used the same way. Nothing built in registers a panel there, and the
/// dock is only drawn while it has one.
#[derive(Default)]
pub struct SecondarySidePanelRegistry(SidePanelRegistry);

impl Global for SecondarySidePanelRegistry {}

impl std::ops::Deref for SecondarySidePanelRegistry {
    type Target = SidePanelRegistry;

    fn deref(&self) -> &SidePanelRegistry {
        &self.0
    }
}

impl std::ops::DerefMut for SecondarySidePanelRegistry {
    fn deref_mut(&mut self) -> &mut SidePanelRegistry {
        &mut self.0
    }
}

/// The panels of the bottom dock, under the editor area: a third registry of the same kind.
/// Each panel is a tab of the dock, by its title, in registration order; its `icon` is not
/// shown. While there is none the dock is an empty region. Each also has a command, "Show
/// <title> Panel": see `bottom_dock.rs`.
#[derive(Default)]
pub struct BottomPanelRegistry(SidePanelRegistry);

impl Global for BottomPanelRegistry {}

impl std::ops::Deref for BottomPanelRegistry {
    type Target = SidePanelRegistry;

    fn deref(&self) -> &SidePanelRegistry {
        &self.0
    }
}

impl std::ops::DerefMut for BottomPanelRegistry {
    fn deref_mut(&mut self) -> &mut SidePanelRegistry {
        &mut self.0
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

    /// For registering panels whose view is never built in a test.
    fn no_view(_: WeakEntity<Workspace>, _: &mut Window, _: &mut App) -> AnyView {
        unreachable!("these tests do not show the panels")
    }

    #[test]
    fn side_panels_keep_registration_order_and_are_found_by_id() {
        let mut registry = SidePanelRegistry::default();
        registry
            .register("explorer", "Explorer", Icon::Files, no_view)
            .unwrap();
        registry
            .register("search", "Search", Icon::Search, no_view)
            .unwrap();

        let ids: Vec<&str> = registry.iter().map(|panel| panel.id.as_ref()).collect();
        assert_eq!(ids, ["explorer", "search"]);
        assert_eq!(registry.get("search").unwrap().title.as_ref(), "Search");
        assert!(registry.get("debug").is_none());

        // Removed and added again, a panel goes last and is a new registration.
        let first = registry.get("explorer").unwrap().registration;
        assert!(registry.unregister("explorer"));
        assert!(!registry.unregister("explorer"));
        registry
            .register("explorer", "Explorer", Icon::Files, no_view)
            .unwrap();
        let ids: Vec<&str> = registry.iter().map(|panel| panel.id.as_ref()).collect();
        assert_eq!(ids, ["search", "explorer"]);
        assert_ne!(registry.get("explorer").unwrap().registration, first);
    }

    #[test]
    fn duplicate_side_panel_id_is_rejected() {
        let mut registry = SidePanelRegistry::default();
        registry
            .register("explorer", "Explorer", Icon::Files, no_view)
            .unwrap();

        let error = registry
            .register("explorer", "Other", Icon::Info, no_view)
            .unwrap_err();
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
