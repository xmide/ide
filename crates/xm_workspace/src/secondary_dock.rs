//! The secondary side dock: on the right of the editor area, for panels that sit beside the
//! code rather than replace the Explorer (a chat, an outline). Its panels come from
//! [`SecondarySidePanelRegistry`](crate::SecondarySidePanelRegistry). Nothing built in adds
//! one, so the dock is not drawn until something does; then it shows the first panel.

use gpui::{
    Context, Div, MouseButton, MouseDownEvent, Pixels, SharedString, Window, div, prelude::*, px,
};

use crate::{SidePanel, Workspace, activity_bar::panel_registry};

const SWITCHER_HEIGHT: Pixels = px(28.0);

impl Workspace {
    /// The panel the secondary side dock shows. `None` while it has no panel.
    pub fn active_secondary_panel(&self) -> Option<&SharedString> {
        self.active_secondary_panel.as_ref()
    }

    /// Whether the secondary side dock is on screen: it has a panel and is not hidden.
    pub fn is_secondary_dock_shown(&self) -> bool {
        self.active_secondary_panel.is_some() && self.secondary_dock.is_visible()
    }

    /// Hides the secondary side dock, or shows it again at the size it had. Without a panel
    /// there is nothing to show either way.
    pub fn toggle_secondary_side_dock(&mut self, cx: &mut Context<Self>) {
        self.secondary_dock.toggle();
        cx.notify();
    }

    /// Shows a panel of the secondary side dock, and the dock if it was hidden.
    pub fn select_secondary_panel(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        self.active_secondary_panel = Some(id.clone());
        self.secondary_dock.show();
        cx.notify();
    }

    /// The dock, `width` wide: its active panel, under a row to switch panels when it has
    /// several. Call only while it has a panel.
    pub(crate) fn render_secondary_dock(
        &mut self,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = xm_theme::colors(cx);
        let view = self.dock_panel_view(true, window, cx);
        div()
            .w(width)
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.side_dock_background)
            .children(self.render_secondary_switcher(cx))
            .child(div().flex_1().min_h_0().children(view))
    }

    /// One entry per panel, by title, when there is more than one to choose from.
    fn render_secondary_switcher(&self, cx: &mut Context<Self>) -> Option<Div> {
        let colors = xm_theme::colors(cx);
        let registry = panel_registry(true, cx).filter(|registry| registry.len() > 1)?;
        let panels: Vec<SidePanel> = registry.iter().cloned().collect();
        let entries = panels.into_iter().map(|panel| {
            let is_active = self.active_secondary_panel.as_ref() == Some(&panel.id);
            div()
                .h_full()
                .px(px(10.0))
                .flex()
                .items_center()
                .cursor_pointer()
                .border_b_2()
                .border_color(if is_active {
                    colors.accent
                } else {
                    colors.side_dock_background
                })
                .when(!is_active, |this| {
                    this.text_color(colors.text_muted)
                        .hover(|style| style.text_color(colors.text))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.select_secondary_panel(&panel.id, cx);
                    }),
                )
                .child(panel.title)
        });
        let switcher = div()
            .h(SWITCHER_HEIGHT)
            .flex_none()
            .flex()
            .flex_row()
            .overflow_hidden()
            .border_b_1()
            .border_color(colors.border)
            .children(entries);
        Some(switcher)
    }
}
