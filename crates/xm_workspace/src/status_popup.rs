//! The popups that items of the status bar open above it: one at a time, closed with escape
//! or a click outside. What each shows is in a file of its own.

use gpui::{
    AnyElement, Context, Div, FocusHandle, KeyDownEvent, MouseButton, Subscription, Window, div,
    prelude::*, px,
};

use crate::Workspace;

/// Which of them it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusPopupKind {
    /// See `language_servers_popup.rs`.
    LanguageServers,
    /// See `indentation_popup.rs`.
    Indentation,
}

/// The popup while it is open.
pub(crate) struct StatusPopup {
    pub(crate) kind: StatusPopupKind,
    focus_handle: FocusHandle,
    /// What had the keyboard, to give it back.
    pub(crate) before: Option<FocusHandle>,
    _blur: Subscription,
}

impl Workspace {
    pub(crate) fn toggle_status_popup(
        &mut self,
        kind: StatusPopupKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.status_popup.is_some() {
            self.close_status_popup(window, cx);
            return;
        }
        let before = window.focused(cx);
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window);
        // The keyboard went elsewhere, and stays there.
        let blur = cx.on_blur(&focus_handle, window, |this, _, cx| {
            this.status_popup = None;
            cx.notify();
        });
        self.status_popup = Some(StatusPopup {
            kind,
            focus_handle,
            before,
            _blur: blur,
        });
        cx.notify();
    }

    pub(crate) fn close_status_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.status_popup.take() else {
            return;
        };
        match popup.before {
            Some(before) => before.focus(window),
            None => self.focus_active_tab(window, cx),
        }
        cx.notify();
    }

    /// The popup over its item, and behind it what takes a click anywhere else.
    pub(crate) fn render_status_popup(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let popup = self.status_popup.as_ref()?;
        let (name, width, lines): (_, _, Vec<AnyElement>) = match popup.kind {
            StatusPopupKind::LanguageServers => {
                ("language-servers-popup", 400.0, self.server_lines(cx))
            }
            StatusPopupKind::Indentation => {
                ("indentation-popup", 220.0, self.indentation_lines(cx))
            }
        };
        let list = xm_theme::popup(cx)
            .id(name)
            .debug_selector(|| name.into())
            .track_focus(&popup.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close_status_popup(window, cx);
                    cx.stop_propagation();
                }
            }))
            // A press inside is not one on what is behind.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .occlude()
            .absolute()
            .right(px(8.0))
            .bottom(xm_theme::sizes(cx).status_bar_height + px(4.0))
            .w(px(width))
            .max_h(window.viewport_size().height - xm_theme::sizes(cx).status_bar_height - px(60.0))
            .overflow_y_scroll()
            .p(xm_theme::POPUP_PADDING)
            .text_xs()
            .children(lines);
        let behind = div().absolute().inset_0().occlude();
        let close = cx.listener(|this, _, window, cx| this.close_status_popup(window, cx));
        Some(behind.on_any_mouse_down(close).child(list))
    }
}
