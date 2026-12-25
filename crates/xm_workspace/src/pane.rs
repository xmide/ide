//! A pane: a row of tabs with the content of the active one underneath.
//!
//! A tab is a title and a view: an editor, a plugin screen, anything that can render itself.
//! Whoever opens a tab provides it. The pane only knows whether there is a text editor in
//! it, and which: a tab goes by the id of that, or else by the id of its view, and that is
//! what is meant below by the id of a view.
//!
//! The keyboard focus is in the view of the active tab; the pane remembers each view's focus
//! handle so its owner can hand the focus over. With no tab the pane holds the focus itself,
//! so that key bindings still reach it. The tab actions (new, close, next, previous) and the
//! mouse clicks are handled here and reported with a [`PaneEvent`]. The pane cannot create content, so its `+` button
//! only asks for a new tab. For the same reason it cannot tell whether a view has unsaved
//! changes: the owner says so with [`Pane::set_modified`], and a tab's close button only asks
//! the owner to close it, who may first have to ask the user about those changes.

use gpui::{
    AnyView, App, Context, Div, DragMoveEvent, Entity, EntityId, EventEmitter, FocusHandle,
    Focusable, MouseButton, MouseDownEvent, Pixels, ScrollHandle, SharedString, Stateful, Window,
    div, prelude::*, px,
};
use xm_actions::{Keymap, display_keystrokes};
use xm_editor::Editor;
use xm_icons::{Icon, icon};
use xm_scm::FileState;

use crate::problem_marks::mark_color;
use crate::source_control_panel::state_mark;
use crate::tabs::{EDITOR_TABS_HEIGHT, TabState, tab, tab_row, tab_strip};
use crate::{ActivateNextTab, ActivatePreviousTab, CloseActiveTab, NewTab, Severity};

/// What the controls at the right leave to the tabs, if they can.
const TABS_WIDTH: Pixels = px(100.0);

struct Tab {
    /// What everyone else names it by: the id of `editor`, or else that of `view`.
    id: EntityId,
    title: SharedString,
    /// What the pane shows while this tab is active.
    view: AnyView,
    /// The text editor that the view is or, in a view with more than one, that of the file
    /// the tab is about.
    editor: Option<Entity<Editor>>,
    /// Focusing it gives the keyboard to the view.
    focus_handle: FocusHandle,
    /// The view has unsaved changes: the tab shows a dot.
    modified: bool,
    /// The file it shows was deleted: its title is struck through.
    deleted: bool,
    /// The worst that is wrong in the file it shows: its title has the colour of that.
    problem: Option<Severity>,
    /// What happened to that file in its repository: its letter comes after the title, which
    /// has the colour of it if nothing is wrong.
    state: Option<FileState>,
    /// It is there to have a look: the next one of its kind takes its place, unless the
    /// user keeps it, with a double click or by changing something. Its title is slanted.
    passing: bool,
}

/// What is carried while a tab is dragged, and drawn under the pointer: which tab it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedTab {
    /// The pane it was taken from.
    pub pane: EntityId,
    pub view: EntityId,
    title: SharedString,
}

#[cfg(test)]
impl DraggedTab {
    pub(crate) fn new(pane: EntityId, view: EntityId, title: SharedString) -> Self {
        Self { pane, view, title }
    }
}

impl Render for DraggedTab {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        div()
            .px_2()
            .py_0p5()
            .rounded_sm()
            .bg(colors.list_selection_background)
            .text_color(colors.text)
            .child(self.title.clone())
    }
}

/// A tab taken out of a pane with [`Pane::take_tab`], on its way into another pane.
pub struct DetachedTab(Tab);

pub enum PaneEvent {
    /// The user clicked `+`. The owner of the pane decides what the new tab contains.
    NewTabRequested,
    /// The user clicked the close button of the tab showing this view
    /// (its id). The owner closes it, with [`Pane::close_tab`], or not.
    CloseRequested(EntityId),
    /// Close Tab was asked for and the pane has no tab: the owner may close the pane itself.
    ClosePaneRequested,
    /// A tab, of this pane or of another, was dropped on the tabs of this one, to go before
    /// the tab that is at `at` now, or at the end. The owner moves it.
    TabDropped { tab: DraggedTab, at: usize },
    /// The mouse was pressed somewhere in the pane: the user is working here now.
    Activated,
    /// Another tab was activated, by a click or a tab action, so another view is showing. The owner
    /// decides where the keyboard focus goes.
    ActiveTabChanged,
}

pub struct Pane {
    /// Drawn at the right of the tabs. A press on it does not make this the active pane.
    controls: Option<AnyView>,
    /// What is drawn between the tabs and the view of the active one, if anything.
    under_tabs: Option<AnyView>,
    /// Holds the keyboard focus while there is no tab to hold it.
    focus_handle: FocusHandle,
    /// Around the view of the active tab, to know whether the keyboard is in it.
    content_focus: FocusHandle,
    tabs: Vec<Tab>,
    /// Index of the tab whose content is shown. `None` only when there are no tabs.
    active: Option<usize>,
    /// This is the pane the user is working in: its active tab is marked. The owner says so.
    is_active: bool,
    /// While a tab is dragged over the tabs: before which of them it would land, or their
    /// number for the end.
    tab_drop: Option<usize>,
    /// Where the tabs are scrolled to, and the view of the tab that was active when they
    /// were last drawn: one that becomes active is scrolled into view.
    tab_scroll: ScrollHandle,
    shown_active: Option<EntityId>,
}

impl EventEmitter<PaneEvent> for Pane {}

impl Focusable for Pane {
    /// The pane's own handle. To give the pane the keyboard, focus [`Pane::focus_target`].
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Pane {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content_focus: cx.focus_handle(),
            tabs: Vec::new(),
            active: None,
            controls: None,
            under_tabs: None,
            is_active: false,
            tab_drop: None,
            tab_scroll: ScrollHandle::new(),
            shown_active: None,
        }
    }

    /// What to focus so that the keyboard goes to this pane: the view of the active tab, or
    /// the pane itself when it has no tab.
    pub fn focus_target(&self) -> FocusHandle {
        self.active_focus_handle()
            .unwrap_or(&self.focus_handle)
            .clone()
    }

    /// Whether the view of the active tab, or something in it, has the keyboard.
    pub(crate) fn has_focus_in_view(&self, window: &Window, cx: &App) -> bool {
        self.content_focus.contains_focused(window, cx)
    }

    /// Whether something in the view of the active tab has the keyboard: what takes it when
    /// the tab is gone to, or another, such as one of its text fields that was clicked.
    pub(crate) fn has_focus_inside(&self, window: &Window, cx: &App) -> bool {
        let inside = &self.content_focus;
        inside.contains_focused(window, cx) && !inside.is_focused(window)
    }

    /// The New Tab action, and the `+` button: the owner decides what the tab contains.
    pub fn request_new_tab(&mut self, cx: &mut Context<Self>) {
        cx.emit(PaneEvent::NewTabRequested);
    }

    /// The Close Tab action: the owner closes the active tab, or not. With no tab left it is
    /// the pane that is asked to go.
    pub fn request_close_active_tab(&mut self, cx: &mut Context<Self>) {
        match self.active_id() {
            Some(view) => cx.emit(PaneEvent::CloseRequested(view)),
            None => cx.emit(PaneEvent::ClosePaneRequested),
        }
    }

    /// The Next Tab and Previous Tab actions.
    pub fn cycle_tabs(&mut self, forward: bool, cx: &mut Context<Self>) {
        match forward {
            true => self.activate_next_tab(),
            false => self.activate_previous_tab(),
        }
        cx.emit(PaneEvent::ActiveTabChanged);
        cx.notify();
    }

    /// Says whether this is the pane the user is working in, of the several an editor area
    /// can have. Only that one marks its active tab.
    pub fn set_active(&mut self, is_active: bool) {
        self.is_active = is_active;
    }

    pub fn is_active(&self) -> bool {
        self.is_active
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn active_title(&self) -> Option<&SharedString> {
        self.active.map(|index| &self.tabs[index].title)
    }

    /// Focus handle of the active tab's view. `None` when there are no tabs.
    pub fn active_focus_handle(&self) -> Option<&FocusHandle> {
        self.active.map(|index| &self.tabs[index].focus_handle)
    }

    /// Opens a tab showing `view` at the end and makes it active. The view must be able to
    /// take the keyboard focus (GPUI's `Focusable`).
    pub fn open_tab<V: Render + Focusable>(
        &mut self,
        title: impl Into<SharedString>,
        view: Entity<V>,
        cx: &App,
    ) {
        let focus_handle = view.focus_handle(cx);
        self.open_view_tab(title, view.into(), focus_handle);
    }

    /// [`Pane::open_tab`] for a view whose type is not known here: `focus_handle` is what
    /// gives it the keyboard.
    pub fn open_view_tab(
        &mut self,
        title: impl Into<SharedString>,
        view: AnyView,
        focus_handle: FocusHandle,
    ) {
        let editor = view.clone().downcast::<Editor>().ok();
        self.push_tab(title.into(), view, editor, focus_handle);
    }

    /// [`Self::open_view_tab`] for a view that has `editor`, a text editor of the file the
    /// tab is about, among other things. The tab goes by the id of that editor, and is
    /// saved, asked about and used by commands as one of the editor alone.
    pub(crate) fn open_tab_around(
        &mut self,
        title: impl Into<SharedString>,
        view: AnyView,
        editor: Entity<Editor>,
        focus_handle: FocusHandle,
    ) {
        self.push_tab(title.into(), view, Some(editor), focus_handle);
    }

    fn push_tab(
        &mut self,
        title: SharedString,
        view: AnyView,
        editor: Option<Entity<Editor>>,
        focus_handle: FocusHandle,
    ) {
        self.tabs.push(Tab {
            id: (editor.as_ref()).map_or(view.entity_id(), Entity::entity_id),
            title,
            focus_handle,
            view,
            editor,
            modified: false,
            deleted: false,
            problem: None,
            state: None,
            passing: false,
        });
        self.active = Some(self.tabs.len() - 1);
    }

    /// Where the tab showing this view (its id) is. Indexes shift when tabs
    /// close, so an index is only good until then.
    pub fn index_of(&self, view: EntityId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == view)
    }

    /// The title of the tab at `index`.
    pub fn title(&self, index: usize) -> Option<&SharedString> {
        self.tabs.get(index).map(|tab| &tab.title)
    }

    /// Says whether the view of a tab has unsaved changes. The tab is found by its view
    /// (its id), because indexes shift when tabs close. Does nothing if no tab
    /// shows that view.
    pub fn set_modified(&mut self, view: EntityId, modified: bool) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == view) {
            tab.modified = modified;
            tab.passing &= !modified;
        }
    }

    /// Says whether the tab showing `view` is only there until the next of its kind. One with
    /// unsaved changes never is.
    pub(crate) fn set_passing(&mut self, view: EntityId, passing: bool) {
        if let Some(index) = self.index_of(view) {
            self.tabs[index].passing = passing && !self.tabs[index].modified;
        }
    }

    /// Whether there is a tab showing `view`, and it is only there until the next.
    pub(crate) fn is_passing(&self, view: EntityId) -> bool {
        self.index_of(view).is_some_and(|it| self.tabs[it].passing)
    }

    /// Renames the tab showing `view`. Does nothing if no tab shows it.
    pub fn set_title(&mut self, view: EntityId, title: impl Into<SharedString>) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == view) {
            tab.title = title.into();
        }
    }

    /// Marks the tab showing `view` as showing a deleted file, or no longer. Does nothing if
    /// no tab shows it.
    pub fn set_deleted(&mut self, view: EntityId, deleted: bool) {
        if let Some(index) = self.index_of(view) {
            self.tabs[index].deleted = deleted;
        }
    }

    /// Marks the tab showing `view` with the worst that is wrong in its file, or with
    /// nothing. Does nothing if no tab shows it.
    pub(crate) fn set_problem(&mut self, view: EntityId, problem: Option<Severity>) {
        if let Some(index) = self.index_of(view) {
            self.tabs[index].problem = problem;
        }
    }

    /// Marks the tab showing `view` with what happened to its file in its repository.
    pub(crate) fn set_state(&mut self, view: EntityId, state: Option<FileState>) {
        if let Some(index) = self.index_of(view) {
            self.tabs[index].state = state;
        }
    }

    #[cfg(test)]
    pub(crate) fn tab_state(&self, index: usize) -> Option<FileState> {
        self.tabs[index].state
    }

    /// What the tab at `index` is marked with.
    #[cfg(test)]
    pub(crate) fn tab_problem(&self, index: usize) -> Option<Severity> {
        self.tabs[index].problem
    }

    /// Whether the tab at `index` is marked as showing a deleted file.
    pub fn is_tab_deleted(&self, index: usize) -> bool {
        self.tabs.get(index).is_some_and(|tab| tab.deleted)
    }

    /// Whether the tab at `index` is marked as modified. False if there is no such tab.
    pub fn is_tab_modified(&self, index: usize) -> bool {
        self.tabs.get(index).is_some_and(|tab| tab.modified)
    }

    /// The views (its id) of the tabs marked as modified, left to right.
    pub fn modified_views(&self) -> Vec<EntityId> {
        self.tabs
            .iter()
            .filter(|tab| tab.modified)
            .map(|tab| tab.id)
            .collect()
    }

    /// The view of the tab at `index`.
    pub fn view(&self, index: usize) -> Option<&AnyView> {
        self.tabs.get(index).map(|tab| &tab.view)
    }

    /// The view of the active tab. `None` when there are no tabs.
    pub fn active_view(&self) -> Option<&AnyView> {
        self.active.map(|index| &self.tabs[index].view)
    }

    /// What the active tab is known by: the id of its text editor, or else of its view.
    pub fn active_id(&self) -> Option<EntityId> {
        self.id(self.active?)
    }

    /// The same of the tab at `index`.
    pub fn id(&self, index: usize) -> Option<EntityId> {
        self.tabs.get(index).map(|tab| tab.id)
    }

    /// What every tab is known by, left to right.
    pub fn ids(&self) -> impl Iterator<Item = EntityId> {
        self.tabs.iter().map(|tab| tab.id)
    }

    /// The text editor of the tab at `index`: its view or, in a tab with two versions of a
    /// file, the one of the file.
    pub fn editor(&self, index: usize) -> Option<&Entity<Editor>> {
        self.tabs.get(index)?.editor.as_ref()
    }

    /// The same of the active tab.
    pub fn active_editor(&self) -> Option<&Entity<Editor>> {
        self.editor(self.active?)
    }

    /// Whether a tab shows this view (its id).
    pub fn has_view(&self, view: EntityId) -> bool {
        self.tabs.iter().any(|tab| tab.id == view)
    }

    /// Makes the tab showing this view active. Does nothing if no tab shows it.
    pub fn activate_view(&mut self, view: EntityId) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == view) {
            self.active = Some(index);
        }
    }

    /// Makes the tab at `index` active. Does nothing if there is no such tab.
    pub fn activate_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = Some(index);
        }
    }

    /// Activates the tab to the right of the active one, wrapping around to the first.
    pub fn activate_next_tab(&mut self) {
        if let Some(active) = self.active {
            self.active = Some((active + 1) % self.tabs.len());
        }
    }

    /// Activates the tab to the left of the active one, wrapping around to the last.
    pub fn activate_previous_tab(&mut self) {
        if let Some(active) = self.active {
            self.active = Some((active + self.tabs.len() - 1) % self.tabs.len());
        }
    }

    /// Closes the tab at `index`. Does nothing if there is no such tab.
    ///
    /// The same tab stays active when another one is closed. When the active tab is closed,
    /// the one that takes its place (its right neighbour) becomes active, or the new last tab
    /// if it was the last.
    pub fn close_tab(&mut self, index: usize) {
        self.take_tab(index);
    }

    /// Takes the tab at `index` out, to put it in another pane with [`Pane::add_tab`]. What
    /// becomes active is as in [`Pane::close_tab`]. `None` if there is no such tab.
    pub fn take_tab(&mut self, index: usize) -> Option<DetachedTab> {
        if index >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(index);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            // A tab to the left of the active one went away: the active tab moved left.
            Some(active) if index < active => Some(active - 1),
            Some(active) => Some(active.min(self.tabs.len() - 1)),
            None => None,
        };
        Some(DetachedTab(tab))
    }

    /// Puts a tab taken from another pane at the end and makes it active. It keeps its
    /// title and its modified mark.
    pub fn add_tab(&mut self, tab: DetachedTab) {
        self.tabs.push(tab.0);
        self.active = Some(self.tabs.len() - 1);
    }

    /// Moves the tab at `from` to `to`, or to the end if there is no such place. The
    /// active tab stays the active one, wherever it ends up.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(from);
        let to = to.min(self.tabs.len());
        self.tabs.insert(to, tab);
        self.active = self.active.map(|active| match active {
            _ if active == from => to,
            _ if from < active && active <= to => active - 1,
            _ if to <= active && active < from => active + 1,
            _ => active,
        });
    }

    /// What is drawn at the right of the tabs, if anything.
    pub(crate) fn set_controls(&mut self, controls: Option<AnyView>) {
        self.controls = controls;
    }

    /// What is drawn in a line of its own between the tabs and the view, if anything.
    pub(crate) fn set_under_tabs(&mut self, view: Option<AnyView>) {
        self.under_tabs = view;
    }

    /// What [`Self::set_under_tabs`] set.
    #[cfg(test)]
    pub(crate) fn under_tabs(&self) -> Option<&AnyView> {
        self.under_tabs.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn has_controls(&self) -> bool {
        self.controls.is_some()
    }

    pub fn close_active_tab(&mut self) {
        if let Some(active) = self.active {
            self.close_tab(active);
        }
    }

    /// Where the tab at `from` ends up when it is dropped before the one at `at`.
    pub(crate) fn place_after_drop(from: usize, at: usize) -> usize {
        if at > from { at - 1 } else { at }
    }

    /// A tab is dragged, here or anywhere: the tabs it has gone past are counted, see
    /// [`Self::pass_tab`].
    fn start_tab_drop(&mut self, event: &DragMoveEvent<DraggedTab>, cx: &mut Context<Self>) {
        let over = event.bounds.contains(&event.event.position);
        if self.tab_drop.is_some() || over {
            cx.notify();
        }
        self.tab_drop = over.then_some(0);
    }

    /// Heard after [`Self::start_tab_drop`], for each tab: the pointer is past its middle.
    fn pass_tab(&mut self, event: &DragMoveEvent<DraggedTab>) {
        if let Some(passed) = &mut self.tab_drop
            && event.event.position.x > event.bounds.center().x
        {
            *passed += 1;
        }
    }

    fn render_tab(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = xm_theme::colors(cx);
        let Tab {
            id,
            title,
            modified,
            deleted,
            problem,
            state: file_state,
            passing,
            ..
        } = &self.tabs[index];
        let state = match self.active == Some(index) {
            true if self.is_active => TabState::Active,
            true => TabState::ActiveElsewhere,
            false => TabState::Inactive,
        };
        let view = *id;
        let changed = file_state.map(|it| state_mark(it, &colors));
        let color = problem.map(|worst| mark_color(worst, &colors));
        let color = color.or(changed.map(|(_, color)| color));

        // The active tab has a cross, the others while the pointer is over them. An unsaved
        // one has a dot, which is a cross with the pointer on it, as in VS Code.
        const TAB: &str = "tab";
        const CLOSE: &str = "tab-close";
        let place = || {
            div()
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
        };
        let cross = place().child(icon(Icon::X, px(13.0), colors.text_muted));
        let cross = match (modified, state) {
            (true, _) => cross
                .invisible()
                .group_hover(CLOSE, |style| style.visible()),
            (false, TabState::Inactive) => {
                cross.invisible().group_hover(TAB, |style| style.visible())
            }
            (false, _) => cross,
        };
        let dot = modified.then(|| {
            let selector = format!("tab-dot-{title}");
            let dot = div().size(px(8.0)).rounded_full().bg(colors.text);
            place()
                .group_hover(CLOSE, |style| style.invisible())
                .child(dot.debug_selector(|| selector))
        });
        let selector = format!("tab-close-{title}");
        let close_button = div()
            .debug_selector(|| selector)
            .group(CLOSE)
            .relative()
            .size(px(18.0))
            .flex_none()
            .rounded_sm()
            .hover(|style| style.bg(colors.border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _: &MouseDownEvent, _window, cx| {
                    // Do not let the tab underneath treat this as a click to activate it.
                    cx.stop_propagation();
                    cx.emit(PaneEvent::CloseRequested(view));
                }),
            )
            .children(dot)
            .child(cross);

        // Where a dragged tab would land: a line before this one, or after the last.
        let drop = self.tab_drop.filter(|_| cx.has_active_drag());
        let line = |selector: String| {
            let line = div().absolute().top(px(8.0)).bottom(px(8.0)).w(px(2.0));
            line.bg(colors.accent).debug_selector(|| selector)
        };
        let before =
            (drop == Some(index)).then(|| line(format!("tab-drop-{index}")).left(px(-4.0)));
        let last = index + 1 == self.tabs.len() && drop == Some(self.tabs.len());
        let after = last.then(|| line(format!("tab-drop-{}", index + 1)).right(px(-4.0)));
        let dragged = DraggedTab {
            pane: cx.entity_id(),
            view,
            title: title.clone(),
        };

        tab(format!("tab-{title}"), state, &colors)
            .id(("tab", index))
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, _| this.pass_tab(event)),
            )
            .children(before)
            .children(after)
            .group(TAB)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                    this.activate_tab(index);
                    if event.click_count == 2 {
                        this.set_passing(view, false);
                    }
                    cx.emit(PaneEvent::ActiveTabChanged);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .when(*deleted, |title| title.line_through())
                    .when(*passing, |title| title.italic())
                    .when_some(color, |title, color| title.text_color(color))
                    .child(title.clone()),
            )
            .children(changed.map(|(letter, color)| {
                let selector = format!("tab-state-{index}-{letter}");
                div()
                    .debug_selector(|| selector)
                    .flex_none()
                    .text_color(color)
                    .child(letter)
            }))
            .child(close_button)
    }
}

impl Render for Pane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);

        let new_tab_button = div()
            .debug_selector(|| "pane-new-tab".into())
            .size(px(26.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .cursor_pointer()
            .hover(|style| style.bg(colors.border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _window, cx| this.request_new_tab(cx)),
            )
            .child(icon(Icon::Plus, px(16.0), colors.text_muted));

        // Heard before whatever is under the mouse handles the press.
        let activate = cx.listener(|_, _: &MouseDownEvent, _, cx| cx.emit(PaneEvent::Activated));
        let activate = std::rc::Rc::new(activate);
        // The tab that became active since they were last drawn is brought into view.
        let active = self.active.map(|active| self.tabs[active].id);
        if active != self.shown_active {
            self.shown_active = active;
            if let Some(active) = self.active {
                self.tab_scroll.scroll_to_item(active);
            }
        }
        // Each has room for its cross at the right.
        let row = tab_row("pane-tabs", px(6.0), &self.tab_scroll)
            .children((0..self.tabs.len()).map(|index| self.render_tab(index, cx)));
        let tabs = div()
            .flex_grow()
            .flex_shrink()
            .flex_basis(TABS_WIDTH)
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(6.0))
            .capture_any_mouse_down({
                let activate = activate.clone();
                move |event, window, cx| activate(event, window, cx)
            })
            // Heard before those of the tabs, which are drawn after it.
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    this.start_tab_drop(event, cx)
                }),
            )
            .on_drop(cx.listener(|this, tab: &DraggedTab, _, cx| {
                if let Some(at) = this.tab_drop.take() {
                    let tab = tab.clone();
                    cx.emit(PaneEvent::TabDropped { tab, at });
                }
                cx.notify();
            }))
            // The tabs scroll; the button after them is always there.
            .child(row)
            .child(new_tab_button);
        let tab_bar = tab_strip(EDITOR_TABS_HEIGHT, &colors)
            .pr_0()
            .bg(colors.tab_bar_background)
            .child(tabs)
            .children(self.controls.clone());

        let content = div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(colors.editor_background)
            .track_focus(&self.content_focus)
            .capture_any_mouse_down(move |event, window, cx| activate(event, window, cx));
        let content = match self.active {
            // The view gets the whole area and lays itself out.
            Some(active) => content.child(self.tabs[active].view.clone()),
            None => {
                // Tell the user how to get out of the empty state, with the real key binding.
                let new_tab_keys = cx
                    .try_global::<Keymap>()
                    .and_then(|keymap| keymap.keystrokes_for("workspace.new_tab"))
                    .map(|keystrokes| display_keystrokes(keystrokes));
                let hint = match new_tab_keys {
                    Some(keys) => format!("Press {keys} to open a new tab"),
                    None => "Click + to open a new tab".to_string(),
                };
                content
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .text_color(colors.text_muted)
                    .child("No open tabs")
                    .child(hint)
            }
        };

        // The views of the tabs are drawn inside this element, so an action dispatched while
        // one of them has the focus comes up to these handlers.
        div()
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NewTab, _window, cx| this.request_new_tab(cx)))
            // Without a tab, or another to go to, these are for the workspace.
            .when(self.active.is_some(), |pane| {
                pane.on_action(cx.listener(|this, _: &CloseActiveTab, _window, cx| {
                    this.request_close_active_tab(cx)
                }))
            })
            .when(self.tabs.len() > 1, |pane| {
                pane.on_action(
                    cx.listener(|this, _: &ActivateNextTab, _window, cx| this.cycle_tabs(true, cx)),
                )
                .on_action(cx.listener(
                    |this, _: &ActivatePreviousTab, _window, cx| this.cycle_tabs(false, cx),
                ))
            })
            .size_full()
            .flex()
            .flex_col()
            .child(tab_bar)
            .children(self.under_tabs.clone())
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    /// The least a tab needs: something that renders and can take the focus.
    struct TestView(FocusHandle);

    impl Render for TestView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    impl Focusable for TestView {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.0.clone()
        }
    }

    /// Opens a tab with an empty view. Views can only be created inside an application,
    /// which is why these tests take a `TestAppContext`.
    fn open_tab(pane: &mut Pane, title: &str, cx: &mut TestAppContext) {
        let view = cx.new(|cx| TestView(cx.focus_handle()));
        cx.update(|cx| pane.open_tab(title.to_string(), view, cx));
    }

    /// A pane with `count` tabs: Untitled-1 ... Untitled-count, the last one active.
    fn pane_with_tabs(count: usize, cx: &mut TestAppContext) -> Pane {
        let mut pane = cx.update(Pane::new);
        for number in 1..=count {
            open_tab(&mut pane, &format!("Untitled-{number}"), cx);
        }
        pane
    }

    fn active_title(pane: &Pane) -> Option<&str> {
        pane.active_title().map(|title| title.as_ref())
    }

    #[gpui::test]
    fn new_pane_is_empty(cx: &mut TestAppContext) {
        let pane = cx.update(Pane::new);
        assert_eq!(pane.tab_count(), 0);
        assert_eq!(pane.active_index(), None);
        // With no tab, the pane itself is what takes the keyboard.
        assert_eq!(pane.focus_target(), cx.read(|cx| pane.focus_handle(cx)));
    }

    #[gpui::test]
    fn opening_a_tab_activates_it(cx: &mut TestAppContext) {
        let mut pane = pane_with_tabs(1, cx);
        assert_eq!(active_title(&pane), Some("Untitled-1"));

        open_tab(&mut pane, "Untitled-2", cx);
        assert_eq!(pane.tab_count(), 2);
        assert_eq!(active_title(&pane), Some("Untitled-2"));
    }

    #[gpui::test]
    fn the_pane_knows_the_focus_handle_of_the_active_tab(cx: &mut TestAppContext) {
        let mut pane = cx.update(Pane::new);
        assert!(pane.active_focus_handle().is_none());

        let first = cx.new(|cx| TestView(cx.focus_handle()));
        let second = cx.new(|cx| TestView(cx.focus_handle()));
        cx.update(|cx| {
            pane.open_tab("first", first.clone(), cx);
            pane.open_tab("second", second.clone(), cx);
        });
        let (first, second) = cx.read(|cx| (first.read(cx).0.clone(), second.read(cx).0.clone()));
        assert_eq!(pane.active_focus_handle(), Some(&second));
        pane.activate_tab(0);
        assert_eq!(pane.active_focus_handle(), Some(&first));
        pane.close_tab(0);
        assert_eq!(pane.active_focus_handle(), Some(&second));
    }

    #[gpui::test]
    fn the_modified_mark_stays_with_its_view(cx: &mut TestAppContext) {
        let mut pane = cx.update(Pane::new);
        let views = [(); 3].map(|()| cx.new(|cx| TestView(cx.focus_handle())));
        cx.update(|cx| {
            for view in &views {
                pane.open_tab("tab", view.clone(), cx);
            }
        });
        let marks = |pane: &Pane| -> Vec<bool> {
            (0..pane.tab_count())
                .map(|index| pane.is_tab_modified(index))
                .collect()
        };
        assert_eq!(marks(&pane), [false, false, false]);

        pane.set_modified(views[1].entity_id(), true);
        assert_eq!(marks(&pane), [false, true, false]);

        // Closing and opening other tabs moves the tab, not the mark.
        pane.close_tab(0);
        assert_eq!(marks(&pane), [true, false]);
        open_tab(&mut pane, "new", cx);
        assert_eq!(marks(&pane), [true, false, false]);

        pane.set_modified(views[1].entity_id(), false);
        assert_eq!(marks(&pane), [false, false, false]);

        // A view that is not in the pane (its tab was closed): nothing happens.
        pane.set_modified(views[0].entity_id(), true);
        assert_eq!(marks(&pane), [false, false, false]);
        assert!(!pane.is_tab_modified(9));
    }

    #[gpui::test]
    fn activating_a_tab_by_index(cx: &mut TestAppContext) {
        let mut pane = pane_with_tabs(3, cx);
        pane.activate_tab(0);
        assert_eq!(active_title(&pane), Some("Untitled-1"));

        // No such tab: nothing changes.
        pane.activate_tab(7);
        assert_eq!(active_title(&pane), Some("Untitled-1"));
    }

    #[gpui::test]
    fn next_and_previous_wrap_around(cx: &mut TestAppContext) {
        let mut pane = pane_with_tabs(3, cx);
        pane.activate_next_tab();
        assert_eq!(pane.active_index(), Some(0));
        pane.activate_previous_tab();
        assert_eq!(pane.active_index(), Some(2));
        pane.activate_previous_tab();
        assert_eq!(pane.active_index(), Some(1));
    }

    #[gpui::test]
    fn closing_the_active_tab_activates_its_neighbour(cx: &mut TestAppContext) {
        let mut pane = pane_with_tabs(3, cx);
        pane.activate_tab(1);

        pane.close_active_tab(); // the right neighbour takes its place
        assert_eq!(active_title(&pane), Some("Untitled-3"));

        pane.close_active_tab(); // it was the last one: fall back to the left
        assert_eq!(active_title(&pane), Some("Untitled-1"));
    }

    #[gpui::test]
    fn closing_another_tab_keeps_the_active_one(cx: &mut TestAppContext) {
        let mut pane = pane_with_tabs(3, cx);
        pane.activate_tab(1);

        pane.close_tab(0);
        assert_eq!(active_title(&pane), Some("Untitled-2"));
        pane.close_tab(1);
        assert_eq!(active_title(&pane), Some("Untitled-2"));
        assert_eq!(pane.tab_count(), 1);
    }

    #[gpui::test]
    fn closing_the_last_tab_leaves_the_pane_empty(cx: &mut TestAppContext) {
        let mut pane = pane_with_tabs(1, cx);
        pane.close_active_tab();
        assert_eq!(pane.tab_count(), 0);
        assert_eq!(pane.active_index(), None);

        // Nothing to close or cycle through any more, and nothing breaks.
        pane.close_active_tab();
        pane.activate_next_tab();
        pane.activate_previous_tab();
        assert_eq!(pane.active_index(), None);
    }
}
