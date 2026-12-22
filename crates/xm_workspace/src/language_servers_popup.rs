//! The popup of the language servers item of the status bar: the servers of the window, to
//! stop them, start them again and read what they print.

use gpui::{AnyElement, App, Context, Div, SharedString, Window, div, prelude::*, px};
use xm_theme::OneLine;

use crate::language_server_status::state_color;
use crate::language_servers::Running;
use crate::{LanguageServerState, OutputPanel, Workspace};

/// A server as a row of the popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServerRow {
    /// Which server of the workspace it is.
    pub(crate) serial: u64,
    pub(crate) name: SharedString,
    pub(crate) state: LanguageServerState,
    /// The languages it serves and the root it runs in.
    pub(crate) about: SharedString,
    pub(crate) for_active_file: bool,
}

fn state_name(state: LanguageServerState) -> &'static str {
    match state {
        LanguageServerState::Starting => "Starting",
        LanguageServerState::Ready => "Running",
        LanguageServerState::Stopped => "Stopped",
        LanguageServerState::Failed => "Failed",
    }
}

impl Workspace {
    /// Shows what a server printed, in the Output panel.
    fn show_server_output(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(channel) = self.server_channel(serial) else {
            return;
        };
        self.close_status_popup(window, cx);
        let id = SharedString::from(OutputPanel::ID);
        self.show_bottom_panel(&id, window, cx);
        let view = self.bottom_panel_views.get(&id);
        let panel = view.and_then(|(_, view)| view.clone().downcast::<OutputPanel>().ok());
        if let Some(panel) = panel {
            panel.update(cx, |panel, cx| panel.choose(channel, cx));
        }
    }

    /// The rows: the servers for the active file first.
    pub(crate) fn server_rows(&self, cx: &App) -> Vec<ServerRow> {
        let active = self.servers_of_active_file(cx);
        let row = |running: &Running| {
            let root = match (running.root.is_empty(), &self.project) {
                (true, Some(project)) => project.entry(project.root()).name().to_string(),
                _ => running.root.clone(),
            };
            let languages = running.declared.languages.join(", ");
            ServerRow {
                serial: running.serial,
                name: running.declared.id.to_string().into(),
                state: running.state,
                about: format!("{languages} · {root}").into(),
                for_active_file: active.contains(&running.serial),
            }
        };
        let mut rows: Vec<_> = self.language_servers.iter().map(row).collect();
        rows.sort_by_key(|row| !row.for_active_file);
        rows
    }

    fn render_server_row(&self, row: ServerRow, cx: &mut Context<Self>) -> Div {
        let colors = xm_theme::colors(cx);
        let serial = row.serial;
        let button = |name: &'static str, label: &'static str| {
            div()
                .id((name, usize::try_from(serial).unwrap_or(usize::MAX)))
                .debug_selector(move || format!("{name}-{serial}"))
                .flex_none()
                .px_2()
                .rounded(xm_theme::CONTROL_RADIUS)
                .cursor_pointer()
                .hover(|button| button.bg(colors.list_selection_background))
                .child(label)
        };
        let runs = matches!(
            row.state,
            LanguageServerState::Starting | LanguageServerState::Ready
        );
        let stop = button("server-stop", "Stop")
            .on_click(cx.listener(move |this, _, _, cx| this.stop_language_server(serial, cx)));
        let restart = button("server-restart", "Restart")
            .on_click(cx.listener(move |this, _, _, cx| this.restart_language_server(serial, cx)));
        let output = button("server-output", "Output").on_click(
            cx.listener(move |this, _, window, cx| this.show_server_output(serial, window, cx)),
        );
        let dot = div().flex_none().size(px(8.0)).rounded_full();
        let muted = |text: SharedString| {
            let text = div().text_color(colors.text_muted).child(text);
            text.one_line()
        };
        let name = div().flex().gap_2().child(row.name);
        let name = name.child(muted(state_name(row.state).into()));
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .whitespace_nowrap()
            .child(dot.bg(state_color(row.state, &colors)))
            .child(div().flex_1().min_w_0().child(name).child(muted(row.about)))
            .children(runs.then_some(stop))
            .child(restart)
            .child(output)
    }

    /// What the popup shows.
    pub(crate) fn server_lines(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = xm_theme::colors(cx);
        let (active, others): (Vec<_>, Vec<_>) = {
            let rows = self.server_rows(cx).into_iter();
            rows.partition(|row| row.for_active_file)
        };
        let mut lines = Vec::new();
        for (title, rows) in [("Current File", active), ("Other Files", others)] {
            if rows.is_empty() {
                continue;
            }
            let heading = div().px_2().pt_1().text_color(colors.text_muted);
            lines.push(heading.child(title));
            lines.extend(rows.into_iter().map(|row| self.render_server_row(row, cx)));
        }
        if lines.is_empty() {
            lines.push(div().px_2().py_1().child("No language servers."));
        }
        lines.into_iter().map(Div::into_any_element).collect()
    }
}
