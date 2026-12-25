//! The editor area of a window: its panes, how they are arranged and which one the user is
//! working in.
//!
//! It is what is of a window in the Workspace's panes, apart from what is of the project:
//! the open files and their documents stay with the Workspace. The main window has one. A
//! window detached from it has one of its own, of the same Workspace (decision-69), so
//! what is done with "the active pane" is done in the area of the window the user is in.
//!
//! A pane is listened to bound to the window of its area, so the focus goes, and the
//! questions are asked, in the window the pane is drawn in: see [`EditorArea::new_pane`].

use gpui::{AnyWindowHandle, Bounds, Context, Entity, EntityId, Pixels, Window, prelude::*};

use crate::pane_drop::PaneDrop;
use crate::{Pane, PaneEvent, PaneGroup, Workspace};

pub(crate) struct EditorArea {
    /// The window it is drawn in.
    pub(crate) window: AnyWindowHandle,
    /// It is of a window detached from the main one, which draws nothing else.
    pub(crate) detached: bool,
    /// The pane the user is working in, one of `panes`: tab actions apply to it and new tabs
    /// open in it.
    pub(crate) pane: Entity<Pane>,
    /// Every pane of the area. See `panes.rs`.
    pub(crate) panes: Vec<Entity<Pane>>,
    /// How those panes are arranged, each named by its entity id.
    pub(crate) group: PaneGroup<EntityId>,
    /// Where what is being dragged over the area would land. See `pane_drop.rs`.
    pub(crate) drop: Option<PaneDrop>,
    /// The divider between panes being dragged: its [`Divider::index`](crate::Divider).
    pub(crate) dragged_divider: Option<usize>,
    /// Where the area is in its window, measured while painting.
    pub(crate) bounds: Bounds<Pixels>,
}

impl EditorArea {
    /// An area for `window`, with one empty pane.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let pane = Self::new_pane(window, cx);
        Self {
            window: window.window_handle(),
            detached: false,
            panes: vec![pane.clone()],
            group: PaneGroup::new(pane.entity_id()),
            pane,
            drop: None,
            dragged_divider: None,
            bounds: Bounds::default(),
        }
    }

    /// Makes a pane for an area of `window` and has the Workspace listen to it, bound to
    /// that window. The pane reports what happened in it; the Workspace decides what a new
    /// tab contains, whether a tab may close and where the focus goes.
    pub(crate) fn new_pane(window: &mut Window, cx: &mut Context<Workspace>) -> Entity<Pane> {
        let pane = cx.new(|cx| Pane::new(cx));
        // Where the text of its active tab is, under the tabs.
        let workspace = cx.entity();
        let crumbs = cx.new(|cx| crate::breadcrumbs::Breadcrumbs::new(&workspace, &pane, cx));
        pane.update(cx, |pane, _| pane.set_under_tabs(Some(crumbs.into())));
        cx.subscribe_in(
            &pane,
            window,
            |this, pane, event: &PaneEvent, window, cx| {
                // Whatever happened, it happened in that pane: the user is there.
                this.activate_pane(pane, cx);
                match event {
                    PaneEvent::NewTabRequested => this.open_untitled_tab(window, cx),
                    PaneEvent::CloseRequested(view) => this.request_close(*view, window, cx),
                    PaneEvent::ClosePaneRequested => this.remove_empty_pane(pane, window, cx),
                    PaneEvent::TabDropped { tab, at } => {
                        this.drop_tab(tab, pane, Some(*at), None, window, cx)
                    }
                    // What was pressed may have taken the keyboard: it keeps it.
                    PaneEvent::Activated if pane.read(cx).has_focus_inside(window, cx) => {}
                    PaneEvent::ActiveTabChanged | PaneEvent::Activated => {
                        this.focus_active_tab(window, cx)
                    }
                }
            },
        )
        .detach();
        // A tab opened, closed, moved or gone to: what is open is written down again.
        cx.observe(&pane, |this, _, cx| {
            this.save_session(cx);
            this.note_place(cx);
            this.look_for_outline(cx);
            this.look_for_inlay_hints(cx);
            this.look_for_semantic_tokens(cx);
            this.look_for_code_lenses(cx);
            this.look_for_histories(cx);
        })
        .detach();
        pane
    }
}
