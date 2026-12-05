//! Notifications: short messages for the user, shown as toasts stacked over the bottom-right
//! corner of every workspace window.
//!
//! Any code with an [`App`] posts one with [`notify`]. They are kept in one
//! [`NotificationCenter`] for the whole application, so a message posted before a window
//! exists, or by code that knows no window, is still shown.

use std::time::Duration;

use gpui::{App, Context, Div, Entity, Global, Hsla, SharedString, div, prelude::*, px};

use crate::{STATUS_BAR_HEIGHT, Workspace};

/// How long an [`Info`](NotificationLevel::Info) notification stays before it goes away by
/// itself. Warnings and errors stay until the user dismisses them.
pub const INFO_LIFETIME: Duration = Duration::from_secs(6);

const TOAST_WIDTH: f32 = 380.0;

/// How serious a notification is: decides its colour and whether it goes away by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationLevel {
    Info,
    Warning,
    Error,
}

/// A short message for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub level: NotificationLevel,
    /// Who says it, shown above the text: a feature ("Plugins") or a plugin's name.
    pub source: SharedString,
    pub text: SharedString,
}

impl Notification {
    pub fn new(
        level: NotificationLevel,
        source: impl Into<SharedString>,
        text: impl Into<SharedString>,
    ) -> Self {
        Self {
            level,
            source: source.into(),
            text: text.into(),
        }
    }
}

/// The notifications on screen, oldest first. One for the application: [`Self::global`].
#[derive(Default)]
pub struct NotificationCenter {
    shown: Vec<(u64, Notification)>,
    next_id: u64,
}

struct GlobalCenter(Entity<NotificationCenter>);

impl Global for GlobalCenter {}

impl NotificationCenter {
    /// The application's notification centre, created the first time it is asked for.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(center) = cx.try_global::<GlobalCenter>() {
            return center.0.clone();
        }
        let center = cx.new(|_| Self::default());
        cx.set_global(GlobalCenter(center.clone()));
        center
    }

    /// The notifications on screen, oldest first, each with the id to [`dismiss`](Self::dismiss)
    /// it.
    pub fn shown(&self) -> impl Iterator<Item = (u64, &Notification)> {
        self.shown
            .iter()
            .map(|(id, notification)| (*id, notification))
    }

    /// Shows a notification below the ones already there and returns its id.
    pub fn post(&mut self, notification: Notification, cx: &mut Context<Self>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        if notification.level == NotificationLevel::Info {
            cx.spawn(async move |center, cx| {
                cx.background_executor().timer(INFO_LIFETIME).await;
                center.update(cx, |center, cx| center.dismiss(id, cx)).ok();
            })
            .detach();
        }
        self.shown.push((id, notification));
        cx.notify();
        id
    }

    /// Takes a notification off the screen. Does nothing if it is already gone.
    pub fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
        let before = self.shown.len();
        self.shown.retain(|(shown, _)| *shown != id);
        if self.shown.len() != before {
            cx.notify();
        }
    }
}

/// Shows a notification to the user, in every workspace window.
pub fn notify(notification: Notification, cx: &mut App) {
    NotificationCenter::global(cx).update(cx, |center, cx| {
        center.post(notification, cx);
    });
}

impl Workspace {
    /// Redraws this window whenever a notification appears or goes away.
    pub(crate) fn observe_notifications(cx: &mut Context<Self>) {
        let center = NotificationCenter::global(cx);
        cx.observe(&center, |_, _, cx| cx.notify()).detach();
    }

    /// The toasts, newest at the bottom, floating over the bottom-right corner above the
    /// status bar. A click on one dismisses it.
    pub(crate) fn render_notifications(&self, cx: &mut Context<Self>) -> Option<Div> {
        let center = NotificationCenter::global(cx);
        let colors = xm_theme::colors(cx);
        let toasts: Vec<_> = center
            .read(cx)
            .shown()
            .map(|(id, notification)| {
                let stripe: Hsla = match notification.level {
                    NotificationLevel::Info => colors.notification_info,
                    NotificationLevel::Warning => colors.notification_warning,
                    NotificationLevel::Error => colors.notification_error,
                };
                let center = center.clone();
                div()
                    .id(("notification", usize::try_from(id).unwrap_or(usize::MAX)))
                    .w(px(TOAST_WIDTH))
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(colors.elevated_border)
                    .bg(colors.elevated_background)
                    .cursor_pointer()
                    // Clicks stop here instead of reaching the editor behind.
                    .occlude()
                    .on_click(move |_, _window, cx| {
                        center.update(cx, |center, cx| center.dismiss(id, cx));
                    })
                    .child(div().w(px(4.0)).flex_none().bg(stripe))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p(px(8.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(colors.text_muted)
                                    .child(notification.source.clone()),
                            )
                            .child(notification.text.clone()),
                    )
            })
            .collect();
        if toasts.is_empty() {
            return None;
        }
        Some(
            div()
                .absolute()
                .right(px(10.0))
                .bottom(STATUS_BAR_HEIGHT + px(10.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .children(toasts),
        )
    }
}
