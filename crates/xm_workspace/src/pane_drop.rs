//! Files dropped on the editor area: from Finder (or any other app) or from the Explorer.
//!
//! While something that can be dropped is dragged over a pane, the part of the pane it would
//! land in is highlighted: the whole pane, or, near an edge, the half on that side. Dropped
//! on the whole pane, the files open in it; on an edge, in a new pane split off on that side.
//! The edges only split once the editor area is split: with one pane, a drop anywhere opens
//! in it, so the files fill the editor.
//! A folder opens as the project when none is open, and is left alone when one is.
//!
//! A tab dragged from a pane lands in the same places: on the whole of another pane it moves
//! there, and on an edge of any pane it goes to a new pane split off on that side, also with
//! one pane, as that is how a split is made with the mouse. Over the tabs of a pane it is
//! for the pane to say where it lands: see [`Pane`].

use std::path::PathBuf;

use gpui::{
    Bounds, Context, Div, DragMoveEvent, Entity, EntityId, ExternalPaths, Pixels, Point,
    PromptLevel, Window, div, prelude::*, relative,
};

use crate::explorer::DraggedEntry;
use crate::pane::DraggedTab;
use crate::tabs::EDITOR_TABS_HEIGHT;
use crate::{Direction, Pane, Workspace};

/// How close to an edge of a pane, as a part of its width or height, a drop splits it.
const EDGE: f32 = 0.25;

/// Where a drop being dragged over the editor area would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaneDrop {
    /// The pane under the pointer.
    pub pane: EntityId,
    /// The edge the pointer is near, or `None` for the middle of the pane.
    pub side: Option<Direction>,
}

/// The edge of `bounds` that `position` is near, or `None` if it is in the middle.
pub(crate) fn drop_side(position: Point<Pixels>, bounds: Bounds<Pixels>) -> Option<Direction> {
    let x = f32::from(position.x - bounds.origin.x) / f32::from(bounds.size.width);
    let y = f32::from(position.y - bounds.origin.y) / f32::from(bounds.size.height);
    [
        (x, Direction::Left),
        (1.0 - x, Direction::Right),
        (y, Direction::Up),
        (1.0 - y, Direction::Down),
    ]
    .into_iter()
    .filter(|(distance, _)| *distance < EDGE)
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map(|(_, side)| side)
}

impl Workspace {
    /// Makes the pane `pane`, drawn by `element`, take drops, and highlights where one would
    /// land while it is dragged over it.
    pub(crate) fn pane_drop_target(
        &self,
        element: Div,
        pane: EntityId,
        drop: Option<PaneDrop>,
        cx: &mut Context<Self>,
    ) -> Div {
        let highlight = drop
            .filter(|drop| drop.pane == pane && cx.has_active_drag())
            .map(|drop| {
                let colors = xm_theme::colors(cx);
                let zone = div().absolute().bg(colors.accent.opacity(0.2));
                match drop.side {
                    None => zone.size_full(),
                    Some(Direction::Left) => zone.left_0().top_0().h_full().w(relative(0.5)),
                    Some(Direction::Right) => zone.right_0().top_0().h_full().w(relative(0.5)),
                    Some(Direction::Up) => zone.left_0().top_0().w_full().h(relative(0.5)),
                    Some(Direction::Down) => zone.left_0().bottom_0().w_full().h(relative(0.5)),
                }
            });
        element
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<ExternalPaths>, window, cx| {
                    // From another program: no press said which window the user is in.
                    this.window_activated(window, cx);
                    this.track_pane_drop(pane, event.event.position, event.bounds, cx)
                },
            ))
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DraggedEntry>, _, cx| {
                    this.track_pane_drop(pane, event.event.position, event.bounds, cx)
                }),
            )
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    let tab = event.drag(cx).clone();
                    let place =
                        this.tab_drop_place(&tab, pane, event.event.position, event.bounds, cx);
                    this.set_pane_drop(pane, place, cx)
                }),
            )
            .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
                let drop = this.area.drop.take().filter(|drop| drop.pane == pane);
                let target = this
                    .area
                    .panes
                    .iter()
                    .find(|p| p.entity_id() == pane)
                    .cloned();
                if let (Some(drop), Some(target)) = (drop, target) {
                    this.drop_tab(tab, &target, None, drop.side, window, cx);
                }
                cx.notify();
            }))
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                this.drop_on_pane(pane, paths.paths().to_vec(), true, window, cx)
            }))
            .on_drop(cx.listener(move |this, entry: &DraggedEntry, window, cx| {
                let project = this.project.as_ref();
                let path = project.map(|project| project.entry(entry.id).path().to_path_buf());
                this.drop_on_pane(pane, path.into_iter().collect(), false, window, cx)
            }))
            .children(highlight)
    }

    /// A drag moved: over the pane `pane`, whose bounds are `bounds`, or not.
    fn track_pane_drop(
        &mut self,
        pane: EntityId,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        // One pane: the whole editor, never a split.
        let split = self.area.panes.len() > 1;
        let drop = bounds.contains(&position).then(|| PaneDrop {
            pane,
            side: drop_side(position, bounds).filter(|_| split),
        });
        self.set_pane_drop(pane, drop, cx);
    }

    /// Where the tab `tab`, dragged to `position`, would land in the pane `pane`, whose
    /// bounds are `bounds`: nowhere over its tabs, which say so themselves, nor where it
    /// would stay as it is.
    fn tab_drop_place(
        &self,
        tab: &DraggedTab,
        pane: EntityId,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        cx: &Context<Self>,
    ) -> Option<PaneDrop> {
        let over_tabs = position.y < bounds.top() + EDITOR_TABS_HEIGHT;
        if !bounds.contains(&position) || over_tabs {
            return None;
        }
        let side = drop_side(position, bounds);
        let own = tab.pane == pane;
        let source = self.area.panes.iter().find(|p| p.entity_id() == tab.pane)?;
        let alone = source.read(cx).tab_count() == 1;
        let stays = own && (side.is_none() || alone);
        (!stays).then_some(PaneDrop { pane, side })
    }

    /// What a drag move says of the pane `pane`: where a drop would land in it, or that it
    /// is not over it.
    fn set_pane_drop(&mut self, pane: EntityId, drop: Option<PaneDrop>, cx: &mut Context<Self>) {
        if drop.is_none() && self.area.drop.is_none_or(|drop| drop.pane != pane) {
            return;
        }
        if self.area.drop != drop {
            self.area.drop = drop;
            cx.notify();
        }
    }

    /// A drop on the pane `pane`, where the last drag move said. `outside` is whether the
    /// paths come from outside the window: they are then of this machine, and not for a
    /// window that works on another.
    pub(crate) fn drop_on_pane(
        &mut self,
        pane: EntityId,
        paths: Vec<PathBuf>,
        outside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drop = self.area.drop.take();
        if outside && self.opens_elsewhere(&paths, cx) {
            return cx.notify();
        }
        let side = drop
            .filter(|drop| drop.pane == pane)
            .and_then(|drop| drop.side);
        let pane = self
            .area
            .panes
            .iter()
            .find(|p| p.entity_id() == pane)
            .cloned();
        if let Some(pane) = pane {
            self.drop_paths(paths, &pane, side, window, cx);
        }
        cx.notify();
    }

    /// Opens what was dropped on `pane`: the files in tabs of that pane, or of a new pane
    /// split off on `side`, the last one active; a file already open goes to its tab. A
    /// folder opens as the project if none is open.
    #[allow(
        clippy::disallowed_methods,
        reason = "what is dropped on the window comes from this machine"
    )]
    pub(crate) fn drop_paths(
        &mut self,
        paths: Vec<PathBuf>,
        pane: &Entity<Pane>,
        side: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (folders, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| path.is_dir());
        if let Some(folder) = folders.first() {
            let error = match self.project {
                None => self
                    .open_folder(folder, window, cx)
                    .err()
                    .map(|e| e.to_string()),
                Some(_) => Some("A folder is already open; only files open in tabs.".into()),
            };
            if let Some(error) = error {
                // Nothing depends on the answer: the message only has to be seen.
                let message = "The folder was not opened.";
                drop(window.prompt(PromptLevel::Info, message, Some(&error), &["OK"], cx));
            }
        }
        if files.is_empty() {
            return;
        }
        self.activate_pane(pane, cx);
        let target = match side {
            Some(side) => self.split_pane(side, window, cx),
            None => pane.clone(),
        };
        for file in files {
            // A file open in another pane goes there: come back for the next one.
            self.activate_pane(&target, cx);
            self.open_file(file, window, cx);
        }
        if target != *pane {
            // Every file was open elsewhere: the new pane got nothing.
            self.remove_empty_pane(&target, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn a_drop_near_an_edge_splits_on_that_side_and_in_the_middle_does_not() {
        let bounds = Bounds::new(point(px(100.0), px(0.0)), size(px(400.0), px(200.0)));
        let side = |x: f32, y: f32| drop_side(point(px(x), px(y)), bounds);
        assert_eq!(side(300.0, 100.0), None);
        assert_eq!(side(110.0, 100.0), Some(Direction::Left));
        assert_eq!(side(490.0, 100.0), Some(Direction::Right));
        assert_eq!(side(300.0, 10.0), Some(Direction::Up));
        assert_eq!(side(300.0, 190.0), Some(Direction::Down));
        // In a corner, the nearer edge.
        assert_eq!(side(105.0, 30.0), Some(Direction::Left));
        assert_eq!(side(150.0, 2.0), Some(Direction::Up));
    }
}
