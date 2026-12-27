//! How full the context of a chat is and what it cost, over the row of Send of the Agents panel,
//! beside what can be chosen.
//!
//! - Only what the agent said last is shown, and nothing if it said nothing or is not there any
//!   more. What it says of a subagent is not of the chat (`xm_agents`).
//! - There are a few letters, as `62%`, or the cost if that is all there is. The rest is in a
//!   sentence, by the pointer, and in a line of the panel after a click or the command, until the
//!   next.
//! - A share is said only of numbers that have one: with more tokens than there is room for, or no
//!   room, there is none, and the numbers are said as they are.
//! - It says `full` once it nearly is, in words and not only by its colour: many agents sum up or
//!   leave out what was said first when no more fits.

use gpui::{App, ClickEvent, Context, Div, MouseButton, Stateful, Window, div, prelude::*, px};
use xm_agents::{Cost, Usage};
use xm_theme::ThemeColors;

use crate::Workspace;
use crate::agent_chat::Chat;
use crate::agent_question::LOW;
use crate::agents_panel::AgentsPanel;
use crate::icon_button::Tooltip;

/// From how many hundredths on the context is nearly full.
const NEARLY_FULL: u64 = 90;

/// What is said of the use.
#[derive(Debug, PartialEq)]
struct Said {
    at_a_glance: String,
    whole: String,
    is_nearly_full: bool,
}

/// `count` as it is read, as 124,000.
fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut read = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            read.push(',');
        }
        read.push(digit);
    }
    read
}

/// `count` in a few letters, never more than it is.
fn short(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{}K", count / 1_000),
        1_000_000..1_000_000_000 => format!("{}M", count / 1_000_000),
        _ => format!("{}B", count / 1_000_000_000),
    }
}

fn price(cost: &Cost) -> String {
    let hundredths = (cost.amount * 100.0).round() as u64;
    // Not nothing, if it was something.
    let (less, hundredths) = match hundredths == 0 && cost.amount > 0.0 {
        true => ("less than ", 1),
        false => ("", hundredths),
    };
    let amount = format!("{}.{:02}", grouped(hundredths / 100), hundredths % 100);
    match &*cost.currency {
        "USD" => format!("{less}${amount}"),
        other => format!("{less}{amount} {other}"),
    }
}

impl Said {
    fn of(usage: &Usage) -> Option<Self> {
        let price = usage.cost.as_ref().map(price);
        let share =
            |(used, size): (u64, u64)| (used <= size).then(|| (used * 100).checked_div(size))?;
        let share = usage.context.and_then(share);
        // Also with more than there is room for.
        let is_nearly_full = match usage.context {
            Some((_, 0)) | None => false,
            Some(_) => share.is_none_or(|it| it >= NEARLY_FULL),
        };
        let at_a_glance = match (usage.context, share) {
            (Some((used, _)), Some(0)) if used > 0 => "<1%".into(),
            (_, Some(share)) if is_nearly_full => format!("{share}% full"),
            (_, Some(share)) => format!("{share}%"),
            (Some((used, 0)), None) => short(used),
            (Some((_, size)), None) => format!("full, over {}", short(size)),
            (None, _) => price.clone()?,
        };
        let context = usage.context.map(|(used, size)| match size {
            0 => format!("{} tokens in the context", grouped(used)),
            _ => format!(
                "{} of {} tokens in the context",
                grouped(used),
                grouped(size)
            ),
        });
        let price = price.map(|it| format!("{it} for the session so far"));
        let said: Vec<_> = context.into_iter().chain(price).collect();
        let mut whole = format!("{}, as the agent says.", said.join(", "));
        if is_nearly_full {
            whole.push_str(if share.is_some() {
                " Nearly full"
            } else {
                " Full"
            });
            whole.push_str(": the agent may sum up or leave out what was said first.");
        }
        Some(Self {
            at_a_glance,
            whole,
            is_nearly_full,
        })
    }
}

impl AgentsPanel {
    fn usage_said(&self, cx: &App) -> Option<Said> {
        Said::of(self.chat.read(cx).chat().and_then(Chat::usage)?)
    }

    /// What is seen at a glance, and all of it if that was asked for.
    pub(crate) fn render_usage(
        &self,
        colors: &ThemeColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> (Option<Stateful<Div>>, Option<Stateful<Div>>) {
        let Some(said) = self.usage_said(cx) else {
            return (None, None);
        };
        let color = match said.is_nearly_full {
            true => colors.notification_warning,
            false => colors.text_muted,
        };
        let (hovered, title) = (colors.border, said.whole.clone());
        let sign = div()
            .id("agent-usage")
            .debug_selector(|| "agent-usage".into())
            .flex_none()
            .px_1()
            .rounded(xm_theme::CONTROL_RADIUS)
            .text_size(px(11.0))
            .text_color(color)
            .cursor_pointer()
            .hover(move |it| it.bg(hovered))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(title.clone().into())).into())
            // The keyboard stays where the user writes.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_usage(cx)))
            .child(said.at_a_glance);
        let view = window.viewport_size().height;
        let line = self.is_usage_open.then(|| {
            div()
                .id("agent-usage-line")
                // Send is under it.
                .when(view < LOW, |it| it.max_h(view * 0.1).overflow_y_scroll())
                .debug_selector(|| "agent-usage-line".into())
                .text_size(px(11.0))
                .text_color(color)
                .child(said.whole)
        });
        (Some(sign), line)
    }

    /// Whether all of it takes a part of what a low window has.
    pub(crate) fn is_usage_in_the_way(&self, window: &Window, cx: &App) -> bool {
        self.is_usage_open && window.viewport_size().height < LOW && self.usage_said(cx).is_some()
    }

    fn toggle_usage(&mut self, cx: &mut Context<Self>) {
        self.is_usage_open = !self.is_usage_open;
        cx.notify();
    }

    /// What is shown of it.
    #[cfg(test)]
    pub(crate) fn usage_read(&self, cx: &App) -> (String, String) {
        let said = self.usage_said(cx);
        said.map(|it| (it.at_a_glance, it.whole))
            .unwrap_or_default()
    }
}

impl Workspace {
    /// Whether the agent of this window said how much it uses.
    pub(crate) fn has_agent_usage(&self, cx: &App) -> bool {
        let chat = self.agent_chat.as_ref().and_then(|it| it.read(cx).chat());
        chat.and_then(Chat::usage)
            .is_some_and(|it| Said::of(it).is_some())
    }

    /// Shows the Agents panel, with the use of the chat in a line, or without that if it is there.
    pub fn show_agent_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_seen = !self.is_subagent_read(cx)
            && self.is_secondary_dock_shown()
            && self.active_secondary_panel() == Some(&AgentsPanel::ID.into());
        self.in_agents_panel(
            match is_seen {
                true => |it, _, cx| it.toggle_usage(cx),
                false => |it, _, cx| {
                    it.is_usage_open = true;
                    cx.notify();
                },
            },
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(context: Option<(u64, u64)>, cost: Option<(f64, &str)>) -> Option<(String, String)> {
        let cost = cost.map(|(amount, currency)| Cost {
            amount,
            currency: currency.into(),
        });
        let said = Said::of(&Usage { context, cost })?;
        assert_eq!(said.is_nearly_full, said.at_a_glance.contains("full"));
        Some((said.at_a_glance, said.whole))
    }

    #[test]
    fn a_share_is_only_said_of_numbers_that_have_one() {
        assert_eq!(said(None, None), None);
        let glance = |used, size| said(Some((used, size)), None).unwrap().0;
        let all = [
            ((0, 200_000), "0%"),
            ((500, 200_000), "<1%"),
            ((124_000, 200_000), "62%"),
            ((179_999, 200_000), "89%"),
            ((180_000, 200_000), "90% full"),
            // Not all of it until it is.
            ((199_999, 200_000), "99% full"),
            ((200_000, 200_000), "100% full"),
            ((210_500, 200_000), "full, over 200K"),
            ((950, 0), "950"),
            ((0, 0), "0"),
            ((1_999_999, 1_000_000), "full, over 1M"),
            ((1_000_000_000_000, 1_000_000_000_000), "100% full"),
        ];
        for ((used, size), expected) in all {
            assert_eq!(glance(used, size), expected);
        }
    }

    #[test]
    fn all_of_it_is_in_a_sentence() {
        let whole = |context, cost| said(context, cost).unwrap().1;
        let all = "124,000 of 200,000 tokens in the context, $0.42 for the session so far, as the \
                   agent says.";
        assert_eq!(whole(Some((124_000, 200_000)), Some((0.4211, "USD"))), all);
        let none = "1,200 tokens in the context, as the agent says.";
        assert_eq!(whole(Some((1_200, 0)), None), none);
        assert!(whole(Some((95, 100)), None).contains("says. Nearly full: "));
        assert!(whole(Some((101, 100)), None).contains("says. Full: "));
        let glance = |amount, currency| said(None, Some((amount, currency))).unwrap().0;
        assert_eq!(glance(0.0, "USD"), "$0.00");
        assert_eq!(glance(0.0042, "USD"), "less than $0.01");
        assert_eq!(glance(1_234.5, "EUR"), "1,234.50 EUR");
        assert_eq!(glance(12.0, "credits"), "12.00 credits");
    }
}
