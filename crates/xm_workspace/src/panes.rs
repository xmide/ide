//! The panes of the editor area: keeping them, arranging them and drawing them.
//!
//! The arrangement is a [`PaneGroup`](crate::PaneGroup) of entity ids; the panes themselves
//! are in `Workspace::panes`. One of them is the active pane, `Workspace::pane`: the one
//! the user last clicked in. Everything that acts on "the tabs" acts on that one.
//!
//! Panes are added by splitting the active one: the new pane shows the same text as the
//! active tab, in an editor of its own. A pane goes away when its last tab is
//! closed or moved out, unless it is the only pane: that one stays, empty.

use gpui::{
    AnyWindowHandle, App, Context, Div, Entity, EntityId, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Window, canvas, div, prelude::*, px, relative,
};

use xm_editor::Editor;

use crate::custom_editors::OpenWith;
use crate::editor_area::EditorArea;
use crate::{Axis, Direction, DraggedTab, FileMessage, Pane, RESIZE_HANDLE_SIZE, Workspace};

/// The least a divider leaves to each side of it.
pub(crate) const PANE_MIN_SIZE: Pixels = px(120.0);

/// The share of a split its first half gets when the divider is dragged to `offset` from
/// the start of the split, which is `size` long. Each half keeps at least `min`; a split too
/// small for that is cut in the middle.
pub(crate) fn ratio_within(offset: f32, size: f32, min: f32) -> f32 {
    if size < min * 2.0 {
        return 0.5;
    }
    (offset / size).clamp(min / size, 1.0 - min / size)
}

impl Workspace {
    /// Every pane of the editor area, in the order they were made.
    pub fn panes(&self) -> &[Entity<Pane>] {
        &self.area.panes
    }

    /// The pane that has a tab showing `view` (`entity.entity_id()`).
    pub(crate) fn pane_of(&self, view: EntityId, cx: &App) -> Option<Entity<Pane>> {
        let has_view = |pane: &Entity<Pane>| pane.read(cx).has_view(view);
        self.all_panes().into_iter().find(has_view)
    }

    /// The views of all the tabs with unsaved changes, pane by pane.
    pub(crate) fn modified_views(&self, cx: &App) -> Vec<EntityId> {
        let modified = |pane: &Entity<Pane>| pane.read(cx).modified_views();
        self.all_panes().iter().flat_map(modified).collect()
    }

    /// Makes `pane` the one the user is working in.
    pub(crate) fn activate_pane(&mut self, pane: &Entity<Pane>, cx: &mut Context<Self>) {
        if self.area.pane == *pane {
            return;
        }
        let set_active = |pane: &Entity<Pane>, is_active, cx: &mut Context<Self>| {
            pane.update(cx, |pane, cx| {
                pane.set_active(is_active);
                cx.notify();
            })
        };
        let left = self.area.pane.clone();
        // A pane of another window: its area is the one in use from now on.
        if !self.area.panes.contains(pane) {
            let of_pane = |area: &&mut EditorArea| area.panes.contains(pane);
            let Some(other) = self.other_areas.iter_mut().find(of_pane) else {
                return;
            };
            std::mem::swap(&mut self.area, other);
            // What was being chosen was for the window the user has left.
            self.command_palette = None;
            self.file_finder = None;
            self.palette_over = None;
            self.palette_from = None;
            // Unless they are still there, and a file is shown in this one by itself.
            let asked_in = self.question.as_ref().map(|(it, _)| it.read(cx).window);
            if self.nowhere.is_chosen() || cx.active_window().is_some_and(|it| Some(it) != asked_in)
            {
                self.leave_question(cx);
            }
        }
        set_active(&left, false, cx);
        set_active(pane, true, cx);
        self.area.pane = pane.clone();
        cx.notify();
    }

    /// Opens an empty pane on the given side of the active one, sharing its space, and goes
    /// to it.
    pub fn split_pane(
        &mut self,
        side: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Pane> {
        let pane = EditorArea::new_pane(window, cx);
        self.area
            .group
            .split(self.area.pane.entity_id(), side, pane.entity_id());
        self.area.panes.push(pane.clone());
        self.activate_pane(&pane, cx);
        self.focus_active_tab(window, cx);
        pane
    }

    /// The Split Right and Split Down actions: opens a pane on the given side of the active
    /// one, showing what the active tab shows, and goes to it. Both tabs are editors of the
    /// same document, each with its own cursor and scroll position; the new one starts
    /// where the other is. A tab of a custom editor gets a second view of that editor for
    /// the same file, and one that says why its file is not shown another that says it. If
    /// the active tab is none of those, or there is none, the new pane is empty.
    pub fn split_active_tab(
        &mut self,
        side: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Pane> {
        let view = self.area.pane.read(cx).active_id();
        let pane = self.split_pane(side, window, cx);
        if let Some(view) = view {
            self.copy_tab_here(view, window, cx);
        }
        pane
    }

    /// Opens in the active pane one more tab of what the tab showing `view` shows, in
    /// whichever pane that is: as [`Self::split_active_tab`] says. Nothing if it is neither
    /// an editor, nor a custom editor, nor what is said of a file in place of showing it.
    /// Of a comparison it is the file in a tab of its own.
    pub(crate) fn copy_tab_here(
        &mut self,
        view: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.pane_of(view, cx) else {
            return;
        };
        let source = source.read(cx);
        let index = source.index_of(view);
        let Some(mut title) = index.and_then(|index| source.title(index).cloned()) else {
            return;
        };
        let shown = index.and_then(|index| source.view(index));
        let editor = index.and_then(|index| source.editor(index).cloned());
        let message = shown.and_then(|view| view.clone().downcast::<FileMessage>().ok());
        let is_diff = self.is_diff(view, cx);
        if let Some((custom, path)) = self.custom_editor_of(view, cx) {
            if is_diff {
                title = crate::file_tab::tab_title(&path).into();
            }
            let file = self.open_files.iter().find(|file| file.path == path);
            let document = file.and_then(|file| file.document.clone());
            let copy = self.open_custom_tab(&custom, &path, document.as_ref(), title, window, cx);
            if let Some(file) = self.open_files.iter_mut().find(|file| file.path == path) {
                file.views.push(copy);
            }
            return;
        }
        if let Some(message) = message {
            return self.copy_message_here(title.to_string(), &message, window, cx);
        }
        if is_diff && let Some(file) = self.open_files.iter().find(|it| it.views.contains(&view)) {
            // Its own tabs are of text, if it has any: this is one more.
            if self.own_tabs(&file.views, cx).is_empty() {
                return self.open_compared_file(view, OpenWith::Default, window, cx);
            }
            title = crate::file_tab::tab_title(&file.path).into();
        }
        let Some(editor) = editor else {
            return;
        };
        let title = title.to_string();
        let document = editor.read(cx).document().clone();
        let copy = self.open_document_tab(title, document, window, cx);
        self.add_editor_of_file(&editor, &copy, cx);
        let position = editor.read(cx).view_position();
        copy.update(cx, |copy, cx| copy.set_view_position(position, cx));
    }

    /// `copy` is one more editor of the file that `editor` shows, in the same colours.
    pub(crate) fn add_editor_of_file(
        &mut self,
        editor: &Entity<Editor>,
        copy: &Entity<Editor>,
        cx: &mut Context<Self>,
    ) {
        let of_editor =
            |file: &&mut crate::file_tab::OpenFile| file.views.contains(&editor.entity_id());
        if let Some(file) = self.open_files.iter_mut().find(of_editor) {
            file.views.push(copy.entity_id());
        }
        let spans = editor.read(cx).highlights().to_vec();
        let blocks = editor.read(cx).fold_blocks();
        copy.update(cx, |copy, cx| {
            copy.set_highlights(spans, cx);
            copy.set_fold_blocks(blocks, cx);
        });
    }

    /// Takes `pane` out of the editor area if it has no tab left and is not the only pane.
    /// Its neighbour in the split gets its space. If it was the active pane, the one before
    /// it (after it, if it was the first) becomes active and gets the focus.
    pub(crate) fn remove_empty_pane(
        &mut self,
        pane: &Entity<Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.take_out_empty_pane(pane, window, cx) {
            self.focus_active_tab(window, cx);
        }
    }

    /// [`Self::remove_empty_pane`] without the focus, which goes where the caller says.
    /// Returns whether the user was in the pane, and so is in another now.
    fn take_out_empty_pane(
        &mut self,
        pane: &Entity<Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if pane.read(cx).tab_count() > 0 {
            return false;
        }
        // The only pane of a detached window: the window goes with its last tab.
        if self.close_detached_window_of(pane, window, cx) {
            return true;
        }
        let id = pane.entity_id();
        let order = self.area.group.panes();
        let Some(position) = order.iter().position(|other| *other == id) else {
            return false;
        };
        // False for the only pane, which stays.
        if !self.area.group.remove(id) {
            return false;
        }
        self.area.panes.retain(|other| other != pane);
        // Dividers are numbered again when a split goes away.
        self.area.dragged_divider = None;
        cx.notify();
        if self.area.pane != *pane {
            return false;
        }
        let next = order[if position == 0 { 1 } else { position - 1 }];
        if let Some(next) = self.area.panes.iter().find(|pane| pane.entity_id() == next) {
            self.activate_pane(&next.clone(), cx);
        }
        true
    }

    /// The pane after the active one (or before it), in the order of
    /// [`PaneGroup::panes`](crate::PaneGroup::panes), going round at the ends. `None` when
    /// there is only one pane.
    fn adjacent_pane(&self, forward: bool) -> Option<Entity<Pane>> {
        let order = self.area.group.panes();
        if order.len() < 2 {
            return None;
        }
        let active = self.area.pane.entity_id();
        let position = order.iter().position(|pane| *pane == active)?;
        let step = if forward { 1 } else { order.len() - 1 };
        let id = order[(position + step) % order.len()];
        self.area
            .panes
            .iter()
            .find(|pane| pane.entity_id() == id)
            .cloned()
    }

    /// The Focus Next Pane and Focus Previous Pane actions.
    pub fn focus_adjacent_pane(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pane) = self.adjacent_pane(forward) {
            self.activate_pane(&pane, cx);
            self.focus_active_tab(window, cx);
        }
    }

    /// Moves the active tab to the end of the next pane and goes there with it. The pane it
    /// leaves goes away if that was its last tab. Does nothing with a single pane.
    pub fn move_tab_to_next_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.adjacent_pane(true) else {
            return;
        };
        let source = self.area.pane.clone();
        let tab = source.update(cx, |pane, cx| {
            cx.notify();
            pane.take_tab(pane.active_index()?)
        });
        let Some(tab) = tab else {
            return;
        };
        target.update(cx, |pane, cx| {
            pane.add_tab(tab);
            cx.notify();
        });
        self.activate_pane(&target, cx);
        self.remove_empty_pane(&source, window, cx);
        self.focus_active_tab(window, cx);
    }

    /// A dragged tab was dropped on `target`: before the tab that is at `at` there, or at
    /// the end; or, with a `side`, in a new pane split off on that side of it. It is the
    /// same tab, with its view. The pane it leaves goes away if that was its last tab, and
    /// the user is where the tab is now. Nothing happens if it would stay where it is.
    pub(crate) fn drop_tab(
        &mut self,
        tab: &DraggedTab,
        target: &Entity<Pane>,
        at: Option<usize>,
        side: Option<Direction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // It may come from another window.
        let panes = self.all_panes().into_iter();
        let Some(source) = panes.into_iter().find(|pane| pane.entity_id() == tab.pane) else {
            return;
        };
        let Some(from) = source.read(cx).index_of(tab.view) else {
            return;
        };
        let count = source.read(cx).tab_count();
        if source == *target && side.is_none() {
            let to = Pane::place_after_drop(from, at.unwrap_or(count));
            source.update(cx, |pane, cx| {
                pane.move_tab(from, to);
                pane.activate_tab(to);
                cx.notify();
            });
            self.activate_pane(target, cx);
            self.focus_active_tab(window, cx);
            return;
        }
        // Its only tab, to a pane of its own beside it: as it is.
        if source == *target && count == 1 {
            return;
        }
        let taken = source.update(cx, |pane, cx| {
            cx.notify();
            pane.take_tab(from)
        });
        let Some(taken) = taken else {
            return;
        };
        let left = self.window_of_pane(&source);
        // In its new pane first: with its tab in none, a file is taken for closed.
        self.activate_pane(target, cx);
        let target = match side {
            Some(side) => self.split_pane(side, window, cx),
            None => target.clone(),
        };
        target.update(cx, |pane, cx| {
            pane.add_tab(taken);
            let last = pane.tab_count() - 1;
            pane.move_tab(last, at.unwrap_or(last));
            cx.notify();
        });
        // The pane it leaves goes while its area is the one in use: it may be of another
        // window, which goes with its last pane.
        self.activate_pane(&source, cx);
        self.take_out_empty_pane(&source, window, cx);
        self.activate_pane(&target, cx);
        self.focus_active_tab(window, cx);
        self.keep_keyboard_in(left, window, cx);
    }

    /// Follows the mouse while a divider is held: the divider goes where the pointer is, as
    /// far as the minimum size of the two sides allows.
    pub(crate) fn drag_divider(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(index) = self.area.dragged_divider else {
            return;
        };
        // The button was released outside the window, so no mouse-up reached us.
        if event.pressed_button != Some(MouseButton::Left) {
            self.area.dragged_divider = None;
            cx.notify();
            return;
        }
        let Some(divider) = self.area.group.dividers().into_iter().nth(index) else {
            return;
        };
        // The split's start and length in pixels, along the direction the divider moves.
        let (area, split) = (self.area.bounds, divider.area);
        let (pointer, start, size) = match divider.axis {
            Axis::Horizontal => (
                event.position.x,
                area.origin.x + area.size.width * split.left,
                area.size.width * (split.right - split.left),
            ),
            Axis::Vertical => (
                event.position.y,
                area.origin.y + area.size.height * split.top,
                area.size.height * (split.bottom - split.top),
            ),
        };
        let ratio = ratio_within(
            f32::from(pointer - start),
            f32::from(size),
            f32::from(PANE_MIN_SIZE),
        );
        self.area.group.set_ratio(index, ratio);
        cx.notify();
    }

    /// Gives the run and debug controls to the pane at the top right, and to no other. Called
    /// before drawing.
    pub(crate) fn place_run_controls(&mut self, cx: &mut Context<Self>) {
        let area = self.main_area();
        let corner = area.group.top_right();
        for pane in &area.panes {
            let its = corner == Some(pane.entity_id());
            let controls = its.then(|| self.run_controls.clone().into());
            pane.update(cx, |pane, _| pane.set_controls(controls));
        }
    }

    /// The editor area of the window `its`, whichever the user is in: every pane where the
    /// group puts it, and the dividers over them.
    pub(crate) fn render_panes(&self, its: AnyWindowHandle, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let Some(shown) = self.areas().find(|area| area.window == its) else {
            return div();
        };
        self.mark_tabs(cx);
        self.mark_changed_tabs(cx);
        // Dragging a divider needs the area's place in the window, known only when painting.
        let workspace = cx.entity();
        let measure = canvas(
            move |bounds, _window, cx| {
                workspace.update(cx, |workspace, _| {
                    if let Some(area) = workspace.area_of_mut(its) {
                        area.bounds = bounds;
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let panes = shown
            .group
            .layout()
            .into_iter()
            .filter_map(|(id, area)| {
                let pane = shown.panes.iter().find(|pane| pane.entity_id() == id)?;
                let element = div()
                    .absolute()
                    .left(relative(area.left))
                    .top(relative(area.top))
                    .w(relative(area.right - area.left))
                    .h(relative(area.bottom - area.top))
                    .map(
                        |place| match !shown.detached && self.is_start_screen_shown(cx) {
                            true => place.child(self.render_start_screen(cx)),
                            false => place.child(pane.clone()),
                        },
                    );
                Some(self.pane_drop_target(element, id, shown.drop, cx))
            })
            .collect::<Vec<_>>();

        let dividers = shown.group.dividers().into_iter().map(|divider| {
            let index = divider.index;
            let area = divider.area;
            let dragged = shown.dragged_divider == Some(index);
            let handle = div()
                .absolute()
                // Presses on it are not for the panes underneath.
                .occlude()
                .bg(if dragged {
                    colors.accent
                } else {
                    colors.border
                })
                .hover(|style| style.bg(colors.accent))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        // A press on it is in no pane: the user is in this window all the same.
                        this.window_activated(window, cx);
                        this.area.dragged_divider = Some(index);
                        cx.notify();
                    }),
                );
            // Centred on the line where the first half ends.
            match divider.axis {
                Axis::Horizontal => handle
                    .left(relative(
                        area.left + (area.right - area.left) * divider.ratio,
                    ))
                    .ml(-RESIZE_HANDLE_SIZE / 2.0)
                    .top(relative(area.top))
                    .h(relative(area.bottom - area.top))
                    .w(RESIZE_HANDLE_SIZE)
                    .cursor_col_resize(),
                Axis::Vertical => handle
                    .top(relative(
                        area.top + (area.bottom - area.top) * divider.ratio,
                    ))
                    .mt(-RESIZE_HANDLE_SIZE / 2.0)
                    .left(relative(area.left))
                    .w(relative(area.right - area.left))
                    .h(RESIZE_HANDLE_SIZE)
                    .cursor_row_resize(),
            }
        });

        div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(measure)
            .children(panes)
            .children(dividers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_divider_leaves_each_side_its_minimum() {
        assert_eq!(ratio_within(300.0, 1000.0, 120.0), 0.3);
        assert_eq!(ratio_within(10.0, 1000.0, 120.0), 0.12);
        assert_eq!(ratio_within(-50.0, 1000.0, 120.0), 0.12);
        assert_eq!(ratio_within(990.0, 1000.0, 120.0), 0.88);
        // No room for two minimums: the middle.
        assert_eq!(ratio_within(10.0, 200.0, 120.0), 0.5);
    }
}
