//! How much of what the account of the user allows is used, where the usage of the chat is
//! (`agent_usage.rs`), and what is said when a prompt is refused because nothing is left.
//!
//! - At a glance there is only a limit that is near its end, as `5 h: 92% used`, on a line under
//!   what is there of the context. All of them are in what a click opens, with when each is new
//!   again and when the agent said so. It is asked again then.
//! - The names of the limits are of the agent, and in the font of code. The rest is of xmide: a
//!   time is as the user reads it, and one that is past is said to be, with no share: that was of
//!   before.
//! - Each chat has what its own agent said, also if two are of one account, and nothing once that
//!   agent is gone or the account may be another.

use gpui::{App, Context, Div, SharedString, div, prelude::*, px};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use xm_agents::{Limit, LimitStatus, Quota};
use xm_theme::ThemeColors;

use crate::agent_messages::words;
use crate::agents_panel::AgentsPanel;

/// From how many hundredths on a limit is near its end.
const NEAR: f64 = 90.0;
/// How much of the names of a limit is shown, in letters.
const NAME_LENGTH: usize = 60;

/// Now, where the user is.
pub(crate) type Now = (Timestamp, TimeZone);

pub(crate) fn now() -> Now {
    (Timestamp::now(), TimeZone::system())
}

/// `at` as it is said today: with its day if that is another.
pub(crate) fn moment(at: Timestamp, now: &Now) -> String {
    let [at, now] = [at, now.0].map(|it| it.to_zoned_datetime(now.1.clone()));
    let days = (at.date() - now.date()).get_days();
    let day = match days {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        2..=6 => at.strftime("%a").to_string(),
        _ if at.year() == now.year() => at.strftime("%-d %b").to_string(),
        _ => at.strftime("%-d %b %Y").to_string(),
    };
    format!("{day} {}", at.strftime("%H:%M"))
}

/// The window of a limit in a few letters.
fn window(limit: &Limit) -> String {
    match limit.window {
        None => "Quota".into(),
        Some(it) if it % (24 * 60) == 0 => format!("{} d", it / (24 * 60)),
        Some(it) if it % 60 == 0 => format!("{} h", it / 60),
        Some(it) => format!("{it} min"),
    }
}

/// How much of it is used, not more than it is.
fn share(limit: &Limit) -> Option<String> {
    limit.used.map(|used| match used {
        it if it > 0.0 && it < 1.0 => "<1%".into(),
        it => format!("{}%", it.floor()),
    })
}

fn is_near(limit: &Limit) -> bool {
    limit.used.is_some_and(|it| it >= NEAR)
        || matches!(limit.status, Some(LimitStatus::Near | LimitStatus::Reached))
}

/// Whether what was said of it is of before it was new again. If the agent does not say when that
/// is, it is once its window has passed since.
fn is_past(limit: &Limit, said_at: Timestamp, now: Timestamp) -> bool {
    match (limit.resets, limit.window) {
        (Some(resets), _) => resets <= now,
        (None, Some(minutes)) => now.as_second() - said_at.as_second() >= minutes * 60,
        (None, None) => false,
    }
}

/// The one that ends first, of those that are near their end.
fn at_a_glance(quota: &Quota, now: Timestamp) -> Option<String> {
    let limits = quota.limits.iter();
    let near = limits.filter(|it| is_near(it) && !is_past(it, quota.said_at, now));
    let rank = |it: &&Limit| {
        let used = it.used.unwrap_or(0.0);
        (it.status == Some(LimitStatus::Reached), used as u64)
    };
    // Of two alike the first, as the agent has them in order.
    let limit = near.rev().max_by_key(rank)?;
    let used = match (share(limit), limit.status) {
        // Whatever the number.
        (_, Some(LimitStatus::Reached)) => "used up".into(),
        (Some(share), _) => format!("{share} used"),
        _ => "nearly used up".into(),
    };
    Some(format!("{}: {used}", window(limit)))
}

/// What xmide says of a limit, after its names.
fn in_words(limit: &Limit, said_at: Timestamp, now: &Now) -> String {
    if is_past(limit, said_at, now.0) {
        return match limit.resets {
            Some(at) => format!("{}: new again since {}", window(limit), moment(at, now)),
            None => format!("{}: not known any more", window(limit)),
        };
    }
    let used = match (share(limit), limit.status) {
        (Some(share), Some(LimitStatus::Reached)) => format!("{share} used, nothing is left"),
        (Some(share), _) => format!("{share} used"),
        (None, Some(LimitStatus::Reached)) => "nothing is left".into(),
        (None, Some(LimitStatus::Near)) => "nearly used up".into(),
        (None, _) => "not used up".into(),
    };
    let again = limit
        .resets
        .map(|it| format!(", new again {}", moment(it, now)));
    format!("{}: {used}{}", window(limit), again.unwrap_or_default())
}

/// When a prompt that the quota refused can be sent again. `is_written` if it is in the box.
pub(crate) fn refused(at: Option<Timestamp>, is_written: bool, now: &Now) -> String {
    let mut text = match at {
        Some(at) if at > now.0 => format!("It says that it can go on {}.", moment(at, now)),
        Some(at) => format!("It said that it could go on {}.", moment(at, now)),
        None => "It does not say when it can go on.".into(),
    };
    text.push_str(match is_written {
        true => " Your prompt is in the box again, and is not sent by itself.",
        false => " Nothing is sent again by itself.",
    });
    text
}

impl AgentsPanel {
    fn quota<'a>(&self, cx: &'a App) -> Option<&'a Quota> {
        self.chat.read(cx).chat()?.quota()
    }

    pub(crate) fn has_quota(&self, cx: &App) -> bool {
        self.quota(cx).is_some()
    }

    pub(crate) fn quota_at_a_glance(&self, now: &Now, cx: &App) -> Option<String> {
        at_a_glance(self.quota(cx)?, now.0)
    }

    /// When it was said, and then the names of each limit and what is said of it.
    pub(crate) fn quota_lines(&self, now: &Now, cx: &App) -> Vec<(String, String)> {
        let Some(quota) = self.quota(cx) else {
            return Vec::new();
        };
        let line = |it: &Limit| {
            let names = words(&it.names.join(": "), NAME_LENGTH);
            (names, in_words(it, quota.said_at, now))
        };
        let more = if quota.has_more {
            " There is more."
        } else {
            ""
        };
        let said = moment(quota.said_at, now);
        let first = format!("The quota of your account, as the agent said it {said}.{more}");
        let first = [(String::new(), first)].into_iter();
        first.chain(quota.limits.iter().map(line)).collect()
    }

    pub(crate) fn render_quota(&self, colors: &ThemeColors, cx: &Context<Self>) -> Vec<Div> {
        let lines = self.quota_lines(&now(), cx).into_iter().enumerate();
        let lines = lines.map(|(at, (names, said))| {
            let names = (!names.is_empty()).then(|| {
                let names = SharedString::from(names);
                div().font_family(self.code_font.clone()).child(names)
            });
            div()
                .debug_selector(|| format!("agent-quota-{at}"))
                .pt(px(2.0))
                .text_color(colors.text_muted)
                .children(names)
                .child(said)
        });
        lines.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noon of a Thursday, two hours ahead of UTC.
    fn now() -> Now {
        let zone = TimeZone::fixed(jiff::tz::offset(2));
        (at("2026-10-08T10:00:00Z"), zone)
    }

    fn at(time: &str) -> Timestamp {
        time.parse().unwrap()
    }

    fn limit(used: Option<f64>, window: Option<i64>, resets: Option<&str>) -> Limit {
        Limit {
            names: vec!["Plan".into()],
            used,
            status: None,
            window,
            resets: resets.map(at),
        }
    }

    fn glance(limits: Vec<Limit>) -> Option<String> {
        let said_at = at("2026-10-08T09:00:00Z");
        let quota = Quota {
            limits,
            has_more: false,
            said_at,
        };
        at_a_glance(&quota, now().0)
    }

    #[test]
    fn a_time_is_said_as_the_user_reads_it() {
        for (time, says) in [
            ("2026-10-08T12:00:00Z", "today 14:00"),
            // It is tomorrow there.
            ("2026-10-08T22:30:00Z", "tomorrow 00:30"),
            ("2026-10-07T21:59:00Z", "yesterday 23:59"),
            ("2026-10-11T07:00:00Z", "Sun 09:00"),
            ("2026-10-15T07:00:00Z", "15 Oct 09:00"),
            ("2026-10-06T07:00:00Z", "6 Oct 09:00"),
            ("2027-01-01T07:00:00Z", "1 Jan 2027 09:00"),
        ] {
            assert_eq!(moment(at(time), &now()), says);
        }
    }

    #[test]
    fn only_what_is_near_its_end_is_seen_at_a_glance() {
        let later = Some("2026-10-08T12:00:00Z");
        let near = |used, window| limit(Some(used), window, later);
        assert_eq!(glance(vec![near(89.9, Some(300))]), None);
        assert_eq!(
            glance(vec![near(99.9, Some(300))]).unwrap(),
            "5 h: 99% used"
        );
        let some = vec![
            near(91.0, Some(300)),
            near(95.0, Some(10_080)),
            near(95.0, None),
        ];
        assert_eq!(glance(some).unwrap(), "7 d: 95% used");
        assert_eq!(
            glance(vec![near(120.0, Some(90))]).unwrap(),
            "90 min: 120% used"
        );
        assert_eq!(glance(vec![near(100.0, None)]).unwrap(), "Quota: 100% used");
        // As the agent says.
        let mut said = near(50.0, Some(300));
        said.status = Some(LimitStatus::Reached);
        let some = vec![near(99.0, None), said.clone()];
        assert_eq!(glance(some).unwrap(), "5 h: used up");
        said.used = None;
        assert_eq!(glance(vec![said.clone()]).unwrap(), "5 h: used up");
        said.status = Some(LimitStatus::Near);
        assert_eq!(glance(vec![said]).unwrap(), "5 h: nearly used up");
        // What is new again is not near its end any more.
        let past = Some("2026-10-08T10:00:00Z");
        assert_eq!(glance(vec![limit(Some(99.0), Some(300), past)]), None);
        assert_eq!(glance(vec![limit(Some(99.0), Some(60), None)]), None);
        assert!(glance(vec![limit(Some(99.0), Some(61), None)]).is_some());
    }

    #[test]
    fn all_of_a_limit_is_in_words() {
        let said_at = at("2026-10-08T09:00:00Z");
        let says = |it: &Limit| in_words(it, said_at, &now());
        let resets = Some("2026-10-08T12:00:00Z");
        let mut it = limit(Some(0.4), Some(300), resets);
        assert_eq!(says(&it), "5 h: <1% used, new again today 14:00");
        it.status = Some(LimitStatus::Reached);
        it.used = Some(100.0);
        let none = "5 h: 100% used, nothing is left, new again today 14:00";
        assert_eq!(says(&it), none);
        (it.used, it.resets) = (None, None);
        assert_eq!(says(&it), "5 h: nothing is left");
        it.status = Some(LimitStatus::Near);
        assert_eq!(says(&it), "5 h: nearly used up");
        it.status = Some(LimitStatus::Ok);
        assert_eq!(says(&it), "5 h: not used up");
        // Of one that is past there is no share.
        let past = limit(Some(92.0), Some(300), Some("2026-10-08T09:30:00Z"));
        assert_eq!(says(&past), "5 h: new again since today 11:30");
        let old = limit(Some(92.0), Some(30), None);
        assert_eq!(says(&old), "30 min: not known any more");
    }

    #[test]
    fn a_refusal_says_when_it_can_go_on_and_that_nothing_is_sent() {
        let says = |time: Option<&str>, is_written| refused(time.map(at), is_written, &now());
        let written = " Your prompt is in the box again, and is not sent by itself.";
        let soon = says(Some("2026-10-08T12:00:00Z"), true);
        assert_eq!(
            soon,
            format!("It says that it can go on today 14:00.{written}")
        );
        let past = says(Some("2026-10-08T09:30:00Z"), true);
        let began = "It said that it could go on today 11:30.";
        assert_eq!(past, format!("{began}{written}"));
        let none = "It does not say when it can go on. Nothing is sent again by itself.";
        assert_eq!(says(None, false), none);
    }
}
