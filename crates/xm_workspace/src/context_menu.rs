//! A popup menu of actions, such as the one a right-click opens.
//!
//! The view that opens a [`ContextMenu`] keeps it and draws it with [`ContextMenu::overlay`],
//! over everything else, where the pointer was. The menu takes the keyboard: Up and Down move
//! through it, Enter chooses. Escape, a click outside it, or choosing an item emit
//! [`DismissEvent`], on which its owner drops it; a chosen item's action is then dispatched
//! from where the keyboard focus is, like a key binding.

use gpui::{
    Action, AnyElement, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, Pixels, Point, ScrollHandle, SharedString, Window, anchored,
    deferred, div, prelude::*, px,
};

use crate::PanelIcon;
use crate::rail::render_panel_icon;
use crate::rail_order::DraggedPanel;
use xm_theme::OneLine;

const ROW_HEIGHT: Pixels = px(30.0);
/// Of a row with an icon, which says more: see [`ContextMenuItem::with_icon`].
const ICON_ROW_HEIGHT: Pixels = px(40.0);
const ICON_ROW_WIDTH: Pixels = px(276.0);

/// One line of a [`ContextMenu`].
pub struct ContextMenuItem {
    label: SharedString,
    /// What is before the label, and the few dimmed words at the end of the row.
    icon: Option<(PanelIcon, SharedString)>,
    /// The panel the row can be dragged as, onto the rail.
    dragged: Option<DraggedPanel>,
    action: Box<dyn Action>,
}

impl ContextMenuItem {
    pub fn new(label: impl Into<SharedString>, action: impl Action) -> Self {
        Self {
            label: label.into(),
            icon: None,
            dragged: None,
            action: Box::new(action),
        }
    }

    /// As [`Self::new`], for an action that is already in a box.
    pub(crate) fn boxed(label: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            dragged: None,
            action,
        }
    }

    #[cfg(test)]
    pub(crate) fn label(&self) -> &SharedString {
        &self.label
    }

    #[cfg(test)]
    pub(crate) fn action(&self) -> &dyn Action {
        self.action.as_ref()
    }

    /// With an icon before the label and, at the end of the row, what it comes from, which
    /// may be empty.
    pub(crate) fn with_icon(mut self, icon: PanelIcon, from: SharedString) -> Self {
        self.icon = Some((icon, from));
        self
    }

    /// A row of the panel with this id, which can be dragged onto the rail: with its icon,
    /// as [`Self::with_icon`].
    pub(crate) fn of_panel(
        mut self,
        id: SharedString,
        icon: PanelIcon,
        from: SharedString,
    ) -> Self {
        let (title, dragged) = (self.label.clone(), icon.clone());
        self.dragged = Some(DraggedPanel {
            id,
            title,
            icon: dragged,
        });
        self.with_icon(icon, from)
    }
}

pub struct ContextMenu {
    items: Vec<ContextMenuItem>,
    /// Where the menu's top-left corner goes, in window coordinates.
    position: Point<Pixels>,
    /// The item Enter would choose: the one under the pointer or moved to with the keys.
    highlighted: Option<usize>,
    focus_handle: FocusHandle,
    /// A menu taller than the window scrolls.
    scroll: ScrollHandle,
}

impl EventEmitter<DismissEvent> for ContextMenu {}

impl Focusable for ContextMenu {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ContextMenu {
    /// A menu at `position` that takes the keyboard.
    pub fn new(
        items: Vec<ContextMenuItem>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window);
        Self {
            items,
            position,
            highlighted: None,
            focus_handle,
            scroll: ScrollHandle::new(),
        }
    }

    /// The labels of the items, for tests.
    #[cfg(test)]
    pub(crate) fn labels(&self) -> Vec<String> {
        let label = |item: &ContextMenuItem| item.label.to_string();
        self.items.iter().map(label).collect()
    }

    /// The end of each row with an icon, for tests.
    #[cfg(test)]
    pub(crate) fn origins(&self) -> Vec<String> {
        let icons = self.items.iter().filter_map(|item| item.icon.as_ref());
        icons.map(|(_, from)| from.to_string()).collect()
    }

    /// Closes the menu, then runs the item's action. The owner gives the keyboard back on
    /// the dismiss, so the action reaches what the menu was opened on.
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index) else {
            return;
        };
        let action = item.action.boxed_clone();
        cx.emit(DismissEvent);
        window.dispatch_action(action, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.items.len().saturating_sub(1);
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(DismissEvent),
            "down" => self.highlighted = Some(self.highlighted.map_or(0, |at| (at + 1).min(last))),
            "up" => {
                self.highlighted = Some(self.highlighted.map_or(last, |at| at.saturating_sub(1)))
            }
            "enter" => {
                if let Some(at) = self.highlighted {
                    self.choose(at, window, cx);
                }
            }
            _ => return,
        }
        if let Some(at) = self.highlighted {
            self.scroll.scroll_to_item(at);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The menu, to add to the owner's element tree. It is drawn last, over the whole
    /// window, and kept inside it.
    pub fn overlay(menu: &Entity<Self>, cx: &gpui::App) -> AnyElement {
        let position = menu.read(cx).position;
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(4.0))
                .child(menu.clone()),
        )
        .with_priority(1)
        .into_any_element()
    }
}

impl Render for ContextMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let items = self.items.iter().enumerate().map(|(index, item)| {
            xm_theme::popup_row(self.highlighted == Some(index), cx)
                .id(index)
                .h(ROW_HEIGHT)
                .flex_none()
                .on_hover(cx.listener(move |menu, hovered: &bool, _, cx| {
                    if *hovered {
                        menu.highlighted = Some(index);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |menu, _, window, cx| menu.choose(index, window, cx)))
                .when_some(item.dragged.clone(), |row, dragged| {
                    row.on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                })
                .map(|row| match &item.icon {
                    None => row.child(item.label.clone()),
                    Some((icon, from)) => row
                        .debug_selector(|| format!("menu-row-{index}"))
                        .h(ICON_ROW_HEIGHT)
                        .w(ICON_ROW_WIDTH)
                        .gap(px(10.0))
                        .child(render_panel_icon(icon, px(19.0), colors.text, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .one_line()
                                .child(item.label.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .max_w(px(120.0))
                                .one_line()
                                .text_xs()
                                .text_color(colors.text_muted)
                                .child(from.clone()),
                        ),
                })
        });
        let items: Vec<_> = items.collect();
        xm_theme::popup(cx)
            .id("context-menu")
            .max_h(window.viewport_size().height * 0.7)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            // A press inside the menu is the menu's: not a focus change of what is below.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .min_w(px(200.0))
            .p(xm_theme::POPUP_PADDING)
            .flex()
            .flex_col()
            .children(items)
    }
}
