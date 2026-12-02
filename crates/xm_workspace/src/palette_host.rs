//! The workspace side of the command palette: opening and closing it, drawing it over the
//! window, and running the action the user picked.

use gpui::{Context, Div, Entity, MouseButton, MouseDownEvent, Window, div, prelude::*, px};
use xm_actions::ActionRegistry;

use crate::{CommandPalette, PaletteEvent, Workspace};

impl Workspace {
    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        let palette = cx.new(|cx| CommandPalette::new(window, cx));
        let subscription = cx.subscribe_in(&palette, window, Self::on_palette_event);
        self.command_palette = Some((palette, subscription));
        cx.notify();
    }

    pub(crate) fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_palette = None;
        // The palette had the keyboard focus; give it back to the editor the user was in.
        self.focus_active_tab(window, cx);
        cx.notify();
    }

    pub(crate) fn on_palette_event(
        &mut self,
        _palette: &Entity<CommandPalette>,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_command_palette(window, cx);
        if let PaletteEvent::Confirmed(action_id) = event
            && let Some(registry) = cx.try_global::<ActionRegistry>()
            && let Some(entry) = registry.get(action_id)
        {
            // Dispatched like a key binding would: to whatever has the focus now.
            window.dispatch_action(entry.build(), cx);
        }
    }

    /// The palette, when open, on a layer over the whole window.
    pub(crate) fn render_palette_overlay(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (palette, _) = self.command_palette.as_ref()?;
        Some(
            // A layer over the whole window: it keeps clicks away from what is behind,
            // and a click outside the palette closes it.
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(60.0))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.close_command_palette(window, cx)
                    }),
                )
                .child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _window, cx| cx.stop_propagation())
                        .child(palette.clone()),
                ),
        )
    }
}
