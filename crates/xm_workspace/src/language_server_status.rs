//! The language servers item of the status bar: who is working on the active file, and how
//! that goes.

use std::sync::Arc;

use gpui::{App, Div, Hsla, SharedString, div, prelude::*, px};

use crate::language_servers::Running;
use crate::owner_icons::render_owner_icon;
use crate::{LanguageServerState, Workspace};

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
        let view = self
            .pane
            .read(cx)
            .active_view()
            .map(|view| view.entity_id());
        let mut files = self.open_files.iter();
        let file = view.and_then(|view| files.find(|file| file.views.contains(&view)));
        let file = file.and_then(|file| self.routed_file(file, cx));
        let roots = self.project_roots();
        let marks: Vec<_> = self
            .language_servers
            .iter()
            .filter(|running| {
                file.as_ref()
                    .is_some_and(|file| running.is_for(file, &roots))
            })
            .map(|running| mark(running, Some(running.state)))
            .collect();
        match marks.is_empty() {
            true => vec![mark(&self.language_servers[0], None)],
            false => marks,
        }
    }

    /// The item: the icon of who declared each of those servers, with a dot for its state.
    pub(crate) fn render_language_servers_item(&self, cx: &App) -> Option<Div> {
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
                .border_color(colors.status_bar_background)
                .bg(color)
        };
        let marks = marks.into_iter().map(|mark| {
            let color = mark.state.map(|state| match state {
                LanguageServerState::Starting => colors.notification_warning,
                LanguageServerState::Ready => colors.test_passed,
                LanguageServerState::Failed => colors.notification_error,
            });
            let text = colors.status_bar_text;
            let icon = render_owner_icon(&mark.owner, &mark.owner_name, px(14.0), text, cx);
            div()
                .relative()
                .child(icon.when(color.is_none(), |icon| icon.opacity(0.5)))
                .children(color.map(dot))
        });
        let item = div().debug_selector(|| "language-servers".into());
        Some(item.flex().items_center().gap_2().children(marks))
    }
}
