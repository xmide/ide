//! The popup of the language servers item of the status bar: the servers of the window, to
//! stop them, start them again and read what they print.

use gpui::{
    App, Context, Div, FocusHandle, KeyDownEvent, MouseButton, SharedString, Subscription, Window,
    div, prelude::*, px,
};

use crate::language_server_status::state_color;
use crate::language_servers::Running;
use crate::{LanguageServerState, OutputPanel, Workspace};

/// The popup while it is open.
pub(crate) struct ServersPopup {
    focus_handle: FocusHandle,
    /// What had the keyboard, to give it back.
    before: Option<FocusHandle>,
    _blur: Subscription,
}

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
    pub(crate) fn toggle_servers_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.servers_popup.is_some() {
            self.close_servers_popup(window, cx);
            return;
        }
        let before = window.focused(cx);
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window);
        // The keyboard went elsewhere, and stays there.
        let blur = cx.on_blur(&focus_handle, window, |this, _, cx| {
            this.servers_popup = None;
            cx.notify();
        });
        self.servers_popup = Some(ServersPopup {
            focus_handle,
            before,
            _blur: blur,
        });
        cx.notify();
    }

    fn close_servers_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.servers_popup.take() else {
            return;
        };
        match popup.before {
            Some(before) => before.focus(window),
            None => self.focus_active_tab(window, cx),
        }
        cx.notify();
    }

    /// Shows what a server printed, in the Output panel.
    fn show_server_output(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(channel) = self.server_channel(serial) else {
            return;
        };
        self.close_servers_popup(window, cx);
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
                .rounded_sm()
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
            text.overflow_hidden().text_ellipsis()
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

    /// The popup over the item, and behind it what takes a click anywhere else.
    pub(crate) fn render_servers_popup(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let popup = self.servers_popup.as_ref()?;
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
        let list = div()
            .id("language-servers-popup")
            .debug_selector(|| "language-servers-popup".into())
            .track_focus(&popup.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close_servers_popup(window, cx);
                    cx.stop_propagation();
                }
            }))
            // A press inside is not one on what is behind.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .occlude()
            .absolute()
            .right(px(8.0))
            .bottom(xm_theme::sizes(cx).status_bar_height + px(4.0))
            .w(px(400.0))
            .max_h(window.viewport_size().height - xm_theme::sizes(cx).status_bar_height - px(60.0))
            .overflow_y_scroll()
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(colors.elevated_border)
            .bg(colors.elevated_background)
            .text_xs()
            .shadow_md()
            .children(lines);
        let behind = div().absolute().inset_0().occlude();
        let close = cx.listener(|this, _, window, cx| this.close_servers_popup(window, cx));
        Some(behind.on_any_mouse_down(close).child(list))
    }
}
