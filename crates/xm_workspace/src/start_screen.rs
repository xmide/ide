//! What a window with no folder and no tab has in place of the editor area: what can be
//! done from there, each with its shortcut.

use gpui::{Action, App, Div, FontWeight, SharedString, div, prelude::*, px};
use xm_actions::{Keymap, display_keystrokes};
use xm_icons::{Icon, icon};
use xm_theme::OneLine;

use crate::{
    NewTab, NewTerminal, OpenContainerFolder, OpenFolder, OpenFtpFolder, OpenRemoteFolder,
    ToggleCommandPalette, Workspace,
};

/// What is offered: its icon, its name, and the action with the id its shortcut is under.
fn entries() -> [(Icon, &'static str, &'static str, Box<dyn Action>); 7] {
    [
        (
            Icon::FolderOpen,
            "Open Folder...",
            "workspace.open_folder",
            Box::new(OpenFolder),
        ),
        (
            Icon::Plug,
            "Open Remote Folder...",
            "workspace.open_remote_folder",
            Box::new(OpenRemoteFolder),
        ),
        // The same icon: both are a folder that is somewhere else.
        (
            Icon::Plug,
            "Open Folder in Container...",
            "workspace.open_container_folder",
            Box::new(OpenContainerFolder),
        ),
        (
            Icon::Plug,
            "Open FTP Folder...",
            "workspace.open_ftp_folder",
            Box::new(OpenFtpFolder),
        ),
        (
            Icon::FilePlus,
            "New File",
            "workspace.new_tab",
            Box::new(NewTab),
        ),
        (
            Icon::Search,
            "Search commands",
            "workspace.toggle_command_palette",
            Box::new(ToggleCommandPalette),
        ),
        (
            Icon::Terminal,
            "New Terminal",
            "workspace.new_terminal",
            Box::new(NewTerminal),
        ),
    ]
}

impl Workspace {
    /// Whether the start screen is there: no folder, and only one pane, without a tab.
    pub(crate) fn is_start_screen_shown(&self, cx: &App) -> bool {
        self.project.is_none()
            && self.main_area().panes.len() == 1
            && self.main_area().pane.read(cx).tab_count() == 0
    }

    /// Drawn in place of the only pane, and has the keyboard for it: so the shortcuts work.
    pub(crate) fn render_start_screen(&self, cx: &App) -> impl IntoElement + use<> {
        let colors = xm_theme::colors(cx);
        let entries = entries().map(|(drawing, name, id, action)| {
            let keys = cx
                .try_global::<Keymap>()
                .and_then(|keymap| keymap.keystrokes_for(id))
                .map(|keys| SharedString::from(display_keystrokes(keys)));
            div()
                .id(id)
                .debug_selector(|| format!("start-{id}"))
                .h(px(46.0))
                .px(px(14.0))
                .flex()
                .items_center()
                .gap(px(13.0))
                .rounded(px(10.0))
                .cursor_pointer()
                .hover(|style| style.bg(colors.list_selection_background))
                .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
                .child(icon(drawing, px(19.0), colors.accent))
                .child(div().flex_1().min_w_0().one_line().child(name))
                .children(keys.map(|keys| {
                    div()
                        .debug_selector(|| format!("start-keys-{id}"))
                        .flex_none()
                        .text_size(px(13.0))
                        .text_color(colors.text_muted)
                        .child(keys)
                }))
        });
        let text = |size: f32, line: f32| -> Div {
            let text = div().mx(px(14.0)).text_size(px(size));
            text.line_height(px(line))
        };
        div()
            .id("start-screen")
            .debug_selector(|| "start-screen".into())
            .track_focus(&self.area.pane.read(cx).focus_target())
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .px(px(16.0))
            .py(px(8.0))
            .overflow_y_scroll()
            .bg(colors.side_dock_background)
            .child(
                div()
                    // In the middle, and from the top when it has to scroll.
                    .my_auto()
                    .flex_none()
                    .w(px(400.0))
                    .max_w_full()
                    .text_size(px(14.0))
                    .child(
                        text(34.0, 40.0)
                            .font_weight(FontWeight::BOLD)
                            .child("xmide"),
                    )
                    .child(
                        text(14.0, 21.0)
                            .mt(px(6.0))
                            .mb(px(24.0))
                            .text_color(colors.text_muted)
                            .child("Open a folder to start, or drop one here."),
                    )
                    .children(entries),
            )
    }
}
