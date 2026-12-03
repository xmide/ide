//! The workspace side of the popups that open over the window, the command palette and Go
//! to File: opening and closing them, drawing them, and doing what the user picked.

use gpui::{
    AnyView, Context, Div, Entity, MouseButton, MouseDownEvent, Window, div, prelude::*, px,
};
use xm_actions::ActionRegistry;

use crate::{CommandPalette, FileFinder, FinderEvent, PaletteEvent, Workspace};

impl Workspace {
    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        self.file_finder = None;
        let palette = cx.new(|cx| CommandPalette::new(window, cx));
        let subscription = cx.subscribe_in(&palette, window, Self::on_palette_event);
        self.command_palette = Some((palette, subscription));
        cx.notify();
    }

    /// Closes whichever popup is open.
    pub(crate) fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command_palette = None;
        self.file_finder = None;
        // The popup had the keyboard focus; give it back to the editor the user was in.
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

    /// Opens Go to File, or closes it if it is open.
    pub fn toggle_go_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_finder.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        self.command_palette = None;
        let files = self.file_index.as_ref();
        let files = files.map(|index| (index.files(), index.version()));
        let finder = cx.new(|cx| FileFinder::new(files, window, cx));
        let subscription = cx.subscribe_in(&finder, window, Self::on_finder_event);
        self.file_finder = Some((finder, subscription));
        cx.notify();
    }

    fn on_finder_event(
        &mut self,
        _finder: &Entity<FileFinder>,
        event: &FinderEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_command_palette(window, cx);
        if let FinderEvent::Confirmed(file) = event
            && let Some(project) = &self.project
        {
            // From the folder as the Explorer names it, so a file is the same file whichever
            // of the two opened it.
            let path = project.entry(project.root()).path().join(file.as_ref());
            self.open_file(path, window, cx);
        }
    }

    /// Gives an open Go to File the index's list, when the index has a newer one.
    pub(crate) fn refresh_file_finder(&mut self, cx: &mut Context<Self>) {
        if let (Some((finder, _)), Some(index)) = (&self.file_finder, &self.file_index)
            && finder.read(cx).version() != index.version()
        {
            let (files, version) = (index.files(), index.version());
            finder.update(cx, |finder, cx| finder.set_files(files, version, cx));
        }
    }

    /// The popup that is open, if any, on a layer over the whole window.
    pub(crate) fn render_palette_overlay(&self, cx: &mut Context<Self>) -> Option<Div> {
        let palette = self.command_palette.as_ref();
        let palette = palette.map(|(palette, _)| AnyView::from(palette.clone()));
        let finder = self.file_finder.as_ref();
        let finder = finder.map(|(finder, _)| AnyView::from(finder.clone()));
        let popup = palette.or(finder)?;
        Some(
            // A layer over the whole window: it keeps clicks away from what is behind,
            // and a click outside the popup closes it.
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
                        .child(popup),
                ),
        )
    }
}
