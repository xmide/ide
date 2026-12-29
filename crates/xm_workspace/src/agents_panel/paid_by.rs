//! Who is paid for a chat, under the name of its agent; and what the user can do if the agent does
//! not get the key that it is to be paid by (`agent_chat/paid_by.rs`): try again, or have the agent's
//! own sign-in for this chat. Another is paid then, so only a click does that which was meant, as
//! with the account (`account.rs`), and no key of the keyboard.

use std::time::{Duration, Instant};

use gpui::{ClickEvent, Context, Div, Focusable, MouseDownEvent, Window, div, prelude::*, px};
use xm_theme::{OneLine, ThemeColors};

use super::AgentsPanel;
use crate::agent_chat::{AgentChat, Chat};

/// How long the buttons are there before a click counts.
const NOT_YET: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Choice {
    /// The chat that it is offered in, and since when.
    shown: Option<(u64, Instant)>,
    /// Whether the button of the mouse went down when a click counts.
    is_pressed: bool,
}

impl AgentsPanel {
    pub(super) fn render_paid_by(&self, colors: &ThemeColors, cx: &Context<Self>) -> Option<Div> {
        let said = self.chat.read(cx).chat()?.paid_by()?;
        let line = div().debug_selector(|| "agent-paid-by".into());
        let line = line.text_size(px(11.0)).text_color(colors.text_muted);
        // As wide as the panel, and not only as what the buttons beside the name leave.
        let line = line.one_line(said);
        // Under the name, after the icon.
        Some(div().pl(px(36.0)).pr_3().pb(px(6.0)).child(line))
    }

    pub(super) fn render_key_choice(
        &mut self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let chat = self.chat.read(cx).chat();
        // One that is gone cannot be started again either way: the chat says so.
        let is_offered = |it: &&Chat| it.is_stopped_by_key() && !it.is_agent_gone();
        let Some(number) = chat.filter(is_offered).map(|it| it.number) else {
            self.paid_by.shown = None;
            return None;
        };
        if self.paid_by.shown.is_none_or(|it| it.0 != number) {
            self.paid_by.shown = Some((number, cx.background_executor().now()));
        }
        type Act = fn(&mut AgentChat, &mut Context<AgentChat>);
        let buttons = [
            ("agent-key-again", "Try Again", AgentChat::try_again as Act),
            (
                "agent-key-own",
                "Use Its Own Sign-in",
                AgentChat::use_own_sign_in as Act,
            ),
        ];
        let buttons = buttons.map(|(id, label, act)| {
            let button = xm_theme::button(false, cx)
                .id(id)
                .debug_selector(|| id.into());
            button.child(label).on_click(cx.listener(
                move |this, click: &ClickEvent, window: &mut Window, cx| {
                    if this.paid_by.is_pressed && click.click_count() == 1 {
                        this.chat.update(cx, act);
                        window.focus(&this.focus_handle(cx));
                    }
                },
            ))
        });
        let block = div()
            .on_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                let now = cx.background_executor().now();
                let choice = &mut this.paid_by;
                let is_old = |it: (u64, Instant)| now.duration_since(it.1) >= NOT_YET;
                choice.is_pressed = choice.shown.is_some_and(is_old) && !event.first_mouse;
                // The keyboard stays where the user writes.
                window.prevent_default();
            }))
            .flex_none()
            .px_3()
            .pt_2()
            .child(div().flex().flex_wrap().gap_2().children(buttons));
        let note = "Its own sign-in would be for this chat only.";
        Some(block.child(div().pt_1().text_color(colors.text_muted).child(note)))
    }
}
