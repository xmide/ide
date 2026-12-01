//! A pane: a row of tabs with the content of the active one underneath.
//!
//! Tabs are placeholders for now: a title and nothing else. Real items (editors, plugin
//! screens) come later, and so do several panes side by side.
//!
//! The pane does not hold the keyboard focus. The workspace handles the tab actions and
//! calls the methods below; mouse clicks are handled here.

use gpui::{
    Context, Div, MouseButton, MouseDownEvent, Pixels, SharedString, Window, div, prelude::*, px,
};
use xm_actions::{Keymap, display_keystrokes};

const TAB_BAR_HEIGHT: Pixels = px(34.0);

struct Tab {
    title: SharedString,
}

#[derive(Default)]
pub struct Pane {
    tabs: Vec<Tab>,
    /// Index of the tab whose content is shown. `None` only when there are no tabs.
    active: Option<usize>,
    /// Number given to the next untitled tab, so titles are never reused.
    untitled_count: usize,
}

impl Pane {
    pub fn new() -> Self {
        Self::default()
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

    /// Opens a new placeholder tab at the end and makes it active.
    pub fn open_untitled_tab(&mut self) {
        self.untitled_count += 1;
        self.tabs.push(Tab {
            title: format!("Untitled-{}", self.untitled_count).into(),
        });
        self.active = Some(self.tabs.len() - 1);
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
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            // A tab to the left of the active one went away: the active tab moved left.
            Some(active) if index < active => Some(active - 1),
            Some(active) => Some(active.min(self.tabs.len() - 1)),
            None => None,
        };
    }

    pub fn close_active_tab(&mut self) {
        if let Some(active) = self.active {
            self.close_tab(active);
        }
    }

    fn render_tab(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let is_active = self.active == Some(index);
        let close_button = div()
            .px_1()
            .rounded_sm()
            .text_color(colors.text_muted)
            .hover(|style| style.bg(colors.border).text_color(colors.text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                    this.close_tab(index);
                    // Do not let the tab underneath treat this as a click to activate it.
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child("×");

        div()
            .h_full()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .pl_3()
            .pr_1()
            .border_r_1()
            .border_color(colors.border)
            .cursor_pointer()
            .when(is_active, |this| this.bg(colors.tab_active_background))
            .when(!is_active, |this| this.text_color(colors.text_muted))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                    this.activate_tab(index);
                    cx.notify();
                }),
            )
            .child(self.tabs[index].title.clone())
            .child(close_button)
    }
}

impl Render for Pane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);

        let new_tab_button = div()
            .h_full()
            .px_3()
            .flex()
            .items_center()
            .cursor_pointer()
            .text_color(colors.text_muted)
            .hover(|style| style.text_color(colors.text))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                    this.open_untitled_tab();
                    cx.notify();
                }),
            )
            .child("+");

        // Tabs that do not fit are clipped for now; scrolling the tab bar comes later.
        let tab_bar = div()
            .h(TAB_BAR_HEIGHT)
            .flex_none()
            .flex()
            .overflow_hidden()
            .bg(colors.tab_bar_background)
            .children((0..self.tabs.len()).map(|index| self.render_tab(index, cx)))
            .child(new_tab_button);

        let content = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .overflow_hidden()
            .bg(colors.editor_background);
        let content = match self.active_title() {
            Some(title) => content.child(title.clone()),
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
                    .text_color(colors.text_muted)
                    .child("No open tabs")
                    .child(hint)
            }
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(tab_bar)
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pane with `count` tabs: Untitled-1 ... Untitled-count, the last one active.
    fn pane_with_tabs(count: usize) -> Pane {
        let mut pane = Pane::new();
        for _ in 0..count {
            pane.open_untitled_tab();
        }
        pane
    }

    fn active_title(pane: &Pane) -> Option<&str> {
        pane.active_title().map(|title| title.as_ref())
    }

    #[test]
    fn new_pane_is_empty() {
        let pane = Pane::new();
        assert_eq!(pane.tab_count(), 0);
        assert_eq!(pane.active_index(), None);
    }

    #[test]
    fn opening_a_tab_activates_it() {
        let mut pane = pane_with_tabs(1);
        assert_eq!(active_title(&pane), Some("Untitled-1"));

        pane.open_untitled_tab();
        assert_eq!(pane.tab_count(), 2);
        assert_eq!(active_title(&pane), Some("Untitled-2"));
    }

    #[test]
    fn activating_a_tab_by_index() {
        let mut pane = pane_with_tabs(3);
        pane.activate_tab(0);
        assert_eq!(active_title(&pane), Some("Untitled-1"));

        // No such tab: nothing changes.
        pane.activate_tab(7);
        assert_eq!(active_title(&pane), Some("Untitled-1"));
    }

    #[test]
    fn next_and_previous_wrap_around() {
        let mut pane = pane_with_tabs(3);
        pane.activate_next_tab();
        assert_eq!(pane.active_index(), Some(0));
        pane.activate_previous_tab();
        assert_eq!(pane.active_index(), Some(2));
        pane.activate_previous_tab();
        assert_eq!(pane.active_index(), Some(1));
    }

    #[test]
    fn closing_the_active_tab_activates_its_neighbour() {
        let mut pane = pane_with_tabs(3);
        pane.activate_tab(1);

        pane.close_active_tab(); // the right neighbour takes its place
        assert_eq!(active_title(&pane), Some("Untitled-3"));

        pane.close_active_tab(); // it was the last one: fall back to the left
        assert_eq!(active_title(&pane), Some("Untitled-1"));
    }

    #[test]
    fn closing_another_tab_keeps_the_active_one() {
        let mut pane = pane_with_tabs(3);
        pane.activate_tab(1);

        pane.close_tab(0);
        assert_eq!(active_title(&pane), Some("Untitled-2"));
        pane.close_tab(1);
        assert_eq!(active_title(&pane), Some("Untitled-2"));
        assert_eq!(pane.tab_count(), 1);
    }

    #[test]
    fn closing_the_last_tab_leaves_the_pane_empty() {
        let mut pane = pane_with_tabs(1);
        pane.close_active_tab();
        assert_eq!(pane.tab_count(), 0);
        assert_eq!(pane.active_index(), None);

        // Nothing to close or cycle through any more, and nothing breaks.
        pane.close_active_tab();
        pane.activate_next_tab();
        pane.activate_previous_tab();
        assert_eq!(pane.active_index(), None);

        // Titles are not reused after closing.
        pane.open_untitled_tab();
        assert_eq!(active_title(&pane), Some("Untitled-2"));
    }
}
