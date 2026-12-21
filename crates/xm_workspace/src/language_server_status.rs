//! The language servers item of the status bar: who is working on the active file, and how
//! that goes.

use std::sync::Arc;

use gpui::{App, Context, Div, Hsla, SharedString, Stateful, div, prelude::*, px};
use xm_theme::ThemeColors;

use crate::language_servers::Running;
use crate::owner_icons::render_owner_icon;
use crate::status_popup::StatusPopupKind;
use crate::{LanguageServerState, Workspace};

/// The colour of the dot that tells the state of a server.
pub(crate) fn state_color(state: LanguageServerState, colors: &ThemeColors) -> Hsla {
    match state {
        LanguageServerState::Starting => colors.notification_warning,
        LanguageServerState::Ready => colors.test_passed,
        LanguageServerState::Stopped => colors.breakpoint_disabled,
        LanguageServerState::Failed => colors.notification_error,
    }
}

/// A language server as the status bar shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServerMark {
    owner: Arc<str>,
    owner_name: SharedString,
    /// `None` for one that does not work on the active file.
    pub(crate) state: Option<LanguageServerState>,
}

impl Workspace {
    /// The servers the status bar shows: those for the file of the active tab. If it has
    /// none but the window has some, the first of them, to tell that there are.
    pub(crate) fn server_marks(&self, cx: &App) -> Vec<ServerMark> {
        if self.language_servers.is_empty() {
            return Vec::new();
        }
        let mark = |running: &Running, state| ServerMark {
            owner: running.declared.owner.clone(),
            owner_name: running.declared.owner_name.clone(),
            state,
        };
        let active = self.servers_of_active_file(cx);
        let marks: Vec<_> = self
            .language_servers
            .iter()
            .filter(|running| active.contains(&running.serial))
            .map(|running| mark(running, Some(running.state)))
            .collect();
        match marks.is_empty() {
            true => vec![mark(&self.language_servers[0], None)],
            false => marks,
        }
    }

    /// The servers that work on the file of the active tab, or would if they ran, by their
    /// serial numbers.
    pub(crate) fn servers_of_active_file(&self, cx: &App) -> Vec<u64> {
        let pane = self.area.pane.read(cx);
        let view = pane.active_view().map(|view| view.entity_id());
        let mut files = self.open_files.iter();
        let file = view.and_then(|view| files.find(|file| file.views.contains(&view)));
        let Some(file) = file.and_then(|file| self.routed_file(file, cx)) else {
            return Vec::new();
        };
        let roots = self.project_roots();
        let servers = self.language_servers.iter();
        servers
            .filter(|running| running.is_for(&file, &roots))
            .map(|running| running.serial)
            .collect()
    }

    /// The item: the icon of who declared each of those servers, with a dot for its state.
    pub(crate) fn render_language_servers_item(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let marks = self.server_marks(cx);
        if marks.is_empty() {
            return None;
        }
        let colors = xm_theme::colors(cx);
        let dot = |color: Hsla| {
            div()
                .debug_selector(|| "language-server-dot".into())
                .absolute()
                .right(px(-3.0))
                .bottom(px(-2.0))
                .size(px(8.0))
                .rounded_full()
                .border_1()
                // The end of the frame, where the status bar is.
                .border_color(colors.frame_end)
                .bg(color)
        };
        let marks = marks.into_iter().map(|mark| {
            let color = mark.state.map(|state| state_color(state, &colors));
            let text = colors.frame_text;
            let icon = render_owner_icon(&mark.owner, &mark.owner_name, px(14.0), text, cx);
            div()
                .relative()
                .child(icon.when(color.is_none(), |icon| icon.opacity(0.5)))
                .children(color.map(dot))
        });
        let marks: Vec<_> = marks.collect();
        let item = div()
            .id("language-servers")
            .debug_selector(|| "language-servers".into())
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_status_popup(StatusPopupKind::LanguageServers, window, cx)
            }));
        Some(item.flex().items_center().gap_2().children(marks))
    }
}
