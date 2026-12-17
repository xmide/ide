//! Notifications: short messages for the user, shown as toasts stacked over the bottom-right
//! corner of every workspace window.
//!
//! Any code with an [`App`] posts one with [`notify`]. They are kept in one
//! [`NotificationCenter`] for the whole application, so a message posted before a window
//! exists, or by code that knows no window, is still shown.
//!
//! A toast shows the start of a long message, and all of it after a click on the text; only
//! the newest few are on screen, the others counted in a line above them until there is room.
//! A toast goes away with its close button, or with one of its own buttons
//! ([`notify_with_actions`]), whose poster is told which was clicked. A notification with a
//! [`Progress`] shows a bar instead of a close button and goes away when its poster says so,
//! or with its Cancel button if it has one.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, App, Context, Div, Entity, FontWeight, Global, SharedString, Stateful,
    div, prelude::*, px, relative,
};

use xm_icons::{Icon, icon};

use crate::Workspace;

/// How long an [`Info`](NotificationLevel::Info) notification stays before it goes away by
/// itself. Warnings and errors stay until the user dismisses them.
pub const INFO_LIFETIME: Duration = Duration::from_secs(6);

const TOAST_WIDTH: f32 = 380.0;
/// How many toasts are on screen at most: the newest ones.
const MAX_TOASTS: usize = 4;
/// How long the bar of a progress whose percentage is not known takes to cross its toast.
const PROGRESS_SWEEP: Duration = Duration::from_millis(1500);
/// How much of a message a toast shows before it is asked for all of it.
const MAX_LINES: usize = 4;
const MAX_CHARS: usize = 240;
/// How tall the text of a toast showing all of a message gets before it scrolls.
const MAX_TEXT_HEIGHT: f32 = 320.0;

/// The start of a message that is too long for a toast, ending in an ellipsis: its first
/// lines, and of those no more than a few lines' worth of characters. `None` if all of the
/// message fits.
fn shortened(text: &str) -> Option<String> {
    let lines = text.split_inclusive('\n').take(MAX_LINES);
    let fits: String = lines.flat_map(str::chars).take(MAX_CHARS).collect();
    (fits.len() < text.len()).then(|| format!("{}…", fits.trim_end()))
}

/// Told how a notification with buttons went away: the index of the button the user clicked,
/// or `None` if it was closed without one.
type OnClose = Box<dyn FnOnce(Option<usize>, &mut App)>;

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
    /// The labels of the toast's buttons, left to right. A notification with buttons never
    /// goes away by itself.
    pub actions: Vec<SharedString>,
    /// Work going on: the toast shows how far it got, has no close button and never goes
    /// away by itself.
    pub progress: Option<Progress>,
}

/// How far some work got, shown under a notification's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    /// How far it got, in words.
    pub message: Option<SharedString>,
    /// How far it got, from 0 to 100; `None` when that is not known, shown as a bar going
    /// back and forth.
    pub percentage: Option<u8>,
    /// Whether the toast has a Cancel button, which dismisses it.
    pub cancellable: bool,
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
            actions: Vec::new(),
            progress: None,
        }
    }

    /// The same notification showing how far some work got.
    #[must_use]
    pub fn with_progress(mut self, progress: Progress) -> Self {
        self.progress = Some(progress);
        self
    }

    /// The same notification with a button for each of `actions`.
    #[must_use]
    pub fn with_actions(mut self, actions: impl IntoIterator<Item = SharedString>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }
}

/// The notifications the user has not dismissed, oldest first. One for the application:
/// [`Self::global`].
#[derive(Default)]
pub struct NotificationCenter {
    shown: Vec<(u64, Notification)>,
    /// The ones whose toast shows all of a long message.
    expanded: HashSet<u64>,
    /// Who is told how each notification posted with [`Self::post_with`] went away.
    on_close: HashMap<u64, OnClose>,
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

    /// The notifications not dismissed yet, oldest first, each with the id to
    /// [`dismiss`](Self::dismiss) it. Only the newest few have a toast on screen.
    pub fn shown(&self) -> impl Iterator<Item = (u64, &Notification)> {
        self.shown
            .iter()
            .map(|(id, notification)| (*id, notification))
    }

    /// Shows a notification below the ones already there and returns its id.
    pub fn post(&mut self, notification: Notification, cx: &mut Context<Self>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let stays = !notification.actions.is_empty() || notification.progress.is_some();
        if notification.level == NotificationLevel::Info && !stays {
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

    /// [`Self::post`], and `on_close` is called once when the notification goes away: with
    /// the index of the button clicked, or `None` if it was dismissed.
    pub fn post_with(
        &mut self,
        notification: Notification,
        on_close: impl FnOnce(Option<usize>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.post(notification, cx);
        self.on_close.insert(id, Box::new(on_close));
        id
    }

    /// The user clicked the button at `action` of a notification: it goes away, and whoever
    /// posted it is told which. Does nothing if it is already gone.
    pub fn answer(&mut self, id: u64, action: usize, cx: &mut Context<Self>) {
        self.close(id, Some(action), cx);
    }

    /// Changes how far the work of a notification with a [`Progress`] got. Does nothing if
    /// it is gone or has no progress.
    pub fn update_progress(
        &mut self,
        id: u64,
        message: Option<SharedString>,
        percentage: Option<u8>,
        cx: &mut Context<Self>,
    ) {
        let shown = self.shown.iter_mut().find(|(shown, _)| *shown == id);
        if let Some(progress) = shown.and_then(|(_, shown)| shown.progress.as_mut()) {
            progress.message = message;
            progress.percentage = percentage.map(|percentage| percentage.min(100));
            cx.notify();
        }
    }

    /// Takes a notification off the screen. Does nothing if it is already gone.
    pub fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
        self.close(id, None, cx);
    }

    fn close(&mut self, id: u64, action: Option<usize>, cx: &mut Context<Self>) {
        if let Some(on_close) = self.on_close.remove(&id) {
            // Later: it may post or dismiss notifications itself.
            cx.defer(move |cx| on_close(action, cx));
        }
        let before = self.shown.len();
        self.shown.retain(|(shown, _)| *shown != id);
        self.expanded.remove(&id);
        if self.shown.len() != before {
            cx.notify();
        }
    }

    /// Whether the toast of a notification shows all of its message.
    #[must_use]
    pub fn is_expanded(&self, id: u64) -> bool {
        self.expanded.contains(&id)
    }

    /// Shows all of a notification's message in its toast, or only its start again.
    pub fn toggle_expanded(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
        cx.notify();
    }
}

/// Shows a notification to the user, in every workspace window.
pub fn notify(notification: Notification, cx: &mut App) {
    NotificationCenter::global(cx).update(cx, |center, cx| {
        center.post(notification, cx);
    });
}

/// Shows a notification with buttons (its [`actions`](Notification::actions)) and returns
/// its id; `on_close` is told once how it went away, as with
/// [`NotificationCenter::post_with`].
pub fn notify_with_actions(
    notification: Notification,
    on_close: impl FnOnce(Option<usize>, &mut App) + 'static,
    cx: &mut App,
) -> u64 {
    NotificationCenter::global(cx).update(cx, |center, cx| {
        center.post_with(notification, on_close, cx)
    })
}

impl Workspace {
    /// Redraws this window whenever a notification appears or goes away.
    pub(crate) fn observe_notifications(cx: &mut Context<Self>) {
        let center = NotificationCenter::global(cx);
        cx.observe(&center, |_, _, cx| cx.notify()).detach();
    }

    /// The toasts of the newest notifications, newest at the bottom, floating over the
    /// bottom-right corner above the status bar, under a line counting the older ones.
    pub(crate) fn render_notifications(&self, cx: &mut Context<Self>) -> Option<Div> {
        let center = NotificationCenter::global(cx);
        let colors = xm_theme::colors(cx);
        let notifications = center.read(cx);
        let hidden = notifications.shown.len().saturating_sub(MAX_TOASTS);
        let toasts: Vec<_> = notifications
            .shown()
            .skip(hidden)
            .map(|(id, notification)| {
                let (sign, color) = match notification.level {
                    NotificationLevel::Info => (Icon::Info, colors.notification_info),
                    NotificationLevel::Warning => {
                        (Icon::TriangleAlert, colors.notification_warning)
                    }
                    NotificationLevel::Error => (Icon::CircleX, colors.notification_error),
                };
                let element_id =
                    |name: &'static str| (name, usize::try_from(id).unwrap_or(usize::MAX));
                let progress = notification.progress.as_ref();
                // Work in progress goes away when it is over, or with Cancel.
                let close = progress.is_none().then(|| {
                    div()
                        .id(element_id("notification-close"))
                        .debug_selector(|| format!("notification-close-{id}"))
                        .flex_none()
                        .size(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(xm_theme::POPUP_ROW_RADIUS)
                        .cursor_pointer()
                        .hover(|this| this.bg(colors.list_selection_background))
                        .on_click({
                            let center = center.clone();
                            move |_, _window, cx| {
                                center.update(cx, |center, cx| center.dismiss(id, cx))
                            }
                        })
                        .child(icon(Icon::X, px(15.0), colors.text_muted))
                });
                // A message that does not fit shows its start; a click on it shows it
                // all, scrolling if it is very long, and another click its start again.
                let short = shortened(&notification.text);
                let expanded = notifications.is_expanded(id);
                let text = div()
                    .id(element_id("notification-text"))
                    .debug_selector(|| format!("notification-text-{id}"))
                    .when(expanded, |this| {
                        this.max_h(px(MAX_TEXT_HEIGHT)).overflow_y_scroll()
                    })
                    .when(short.is_some(), |this| {
                        let center = center.clone();
                        this.cursor_pointer().on_click(move |_, _window, cx| {
                            center.update(cx, |center, cx| center.toggle_expanded(id, cx));
                        })
                    })
                    .child(match short {
                        Some(short) if !expanded => short.into(),
                        _ => notification.text.clone(),
                    });
                let mut actions: Vec<_> = notification
                    .actions
                    .iter()
                    .enumerate()
                    .map(|(index, label)| {
                        let center = center.clone();
                        let name = format!("notification-action-{id}-{index}");
                        // The first answer is the main one.
                        answer_button(name, label.clone(), index == 0, &colors).on_click(
                            move |_, _window, cx| {
                                center.update(cx, |center, cx| center.answer(id, index, cx));
                            },
                        )
                    })
                    .collect();
                if progress.is_some_and(|progress| progress.cancellable) {
                    let center = center.clone();
                    let name = format!("notification-cancel-{id}");
                    let cancel = answer_button(name, "Cancel".into(), false, &colors).on_click(
                        move |_, _window, cx| {
                            center.update(cx, |center, cx| center.dismiss(id, cx));
                        },
                    );
                    actions.push(cancel);
                }
                let progress = progress.map(|progress| {
                    let fill = div()
                        .debug_selector(move || format!("notification-progress-fill-{id}"))
                        .absolute()
                        .top_0()
                        .h_full()
                        .bg(color);
                    let fill = match progress.percentage {
                        Some(percentage) => fill
                            .left_0()
                            .w(relative(f32::from(percentage) / 100.0))
                            .into_any_element(),
                        // A third of the bar, sweeping across it from left to right.
                        None => fill
                            .w(relative(0.3))
                            .with_animation(
                                element_id("notification-sweep"),
                                Animation::new(PROGRESS_SWEEP).repeat(),
                                |fill, delta| fill.left(relative(delta * 1.3 - 0.3)),
                            )
                            .into_any_element(),
                    };
                    let bar = div()
                        .debug_selector(move || format!("notification-progress-{id}"))
                        .relative()
                        .mt(px(4.0))
                        .h(px(4.0))
                        .w_full()
                        .overflow_hidden()
                        .rounded(px(2.0))
                        .bg(colors.elevated_border)
                        .child(fill);
                    let message = progress.message.clone().map(|message| {
                        div().text_sm().text_color(colors.text_muted).child(message)
                    });
                    div().flex().flex_col().children(message).child(bar)
                });
                let buttons = (!actions.is_empty()).then(|| {
                    div()
                        .pt(px(8.0))
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(7.0))
                        .children(actions)
                });
                let source = div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(colors.text_muted)
                    .child(notification.source.clone());
                xm_theme::popup(cx)
                    .w(px(TOAST_WIDTH))
                    .p(px(12.0))
                    .flex()
                    .flex_row()
                    .gap(px(11.0))
                    // Clicks stop here instead of reaching the editor behind.
                    .occlude()
                    .child(icon(sign, px(18.0), color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(source)
                            .child(text)
                            .children(progress)
                            .children(buttons),
                    )
                    .children(close)
            })
            .collect();
        if toasts.is_empty() {
            return None;
        }
        let more = (hidden > 0).then(|| {
            div()
                .debug_selector(|| "notifications-more".into())
                .w(px(TOAST_WIDTH))
                .flex()
                .justify_end()
                .text_xs()
                .text_color(colors.text_muted)
                .child(format!("+{hidden} more"))
        });
        Some(
            div()
                .absolute()
                .right(px(10.0))
                .bottom(xm_theme::sizes(cx).status_bar_height + px(10.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .children(more)
                .children(toasts),
        )
    }
}

/// A button of a notification: the main one in the accent colour, any other quiet.
fn answer_button(
    name: String,
    label: SharedString,
    main: bool,
    colors: &xm_theme::ThemeColors,
) -> Stateful<Div> {
    let (background, text) = match main {
        true => (colors.button_background, colors.button_foreground),
        false => (colors.list_selection_background, colors.text),
    };
    div()
        .id(SharedString::from(name.clone()))
        .debug_selector(move || name)
        .h(px(28.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .rounded(xm_theme::POPUP_ROW_RADIUS)
        .cursor_pointer()
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(background)
        .text_color(text)
        .hover(|this| this.opacity(0.85))
        .child(label)
}

#[cfg(test)]
mod tests {
    use gpui::Styled;

    use super::{answer_button, shortened};

    #[test]
    fn only_the_main_button_is_in_the_accent_colour() {
        let colors = xm_theme::Theme::dark().colors;
        let background = |main| {
            let mut button = answer_button("yes".into(), "Yes".into(), main, &colors);
            button.style().background.clone()
        };
        assert_eq!(background(true), Some(colors.button_background.into()));
        assert_eq!(
            background(false),
            Some(colors.list_selection_background.into())
        );
    }

    #[test]
    fn a_long_message_is_shortened_to_its_first_lines() {
        assert_eq!(shortened("short"), None);
        assert_eq!(shortened("1\n2\n3\n4"), None);
        assert_eq!(
            shortened("1\n2\n3\n4\n5\n6").as_deref(),
            Some("1\n2\n3\n4…")
        );
        // One long line, in characters that take several bytes.
        let long = "é".repeat(300);
        let short = shortened(&long).unwrap();
        assert_eq!(short.chars().count(), 241);
        assert!(short.ends_with('…'));
    }
}
