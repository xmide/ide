//! What the agent tells the user beside its answers, in the conversation: its notices, and that it
//! sums up its context to go on with less (`conversation/notices.rs` in `xm_agents`).
//!
//! The words over a notice are of xmide and say whose the rest is: that is in the font of code,
//! with a sign for what is not seen, and is a text, not Markdown. So a notice that names xmide is
//! not taken for one of its own. Of a compaction nothing is said that the agent did not: not what
//! it saved, nor that it is done if no end was told. What the agent goes on with opens with a
//! click.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use xm_agents::{Compaction, CompactionStatus, Notice, Severity};
use xm_icons::{Icon, icon};

use crate::agent_messages::words;
use crate::agent_request::seen_lines;
use crate::agent_tool_parts::tool_box;
use crate::agents_panel::AgentsPanel;

/// How much of a title or an error is shown, in letters.
const TITLE_LENGTH: usize = 300;
/// How much of the rest, in letters and in lines.
const REST: usize = 1000;
const REST_LINES: usize = 12;

/// A line of the conversation that is no answer, as it is drawn.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Told {
    /// In the words of xmide.
    says: &'static str,
    /// What is at the end of the line.
    state: Option<SharedString>,
    sign: Icon,
    is_strong: bool,
    /// In the words of the agent.
    title: Option<String>,
    rest: Option<SharedString>,
    /// Whether there is more to open.
    has_more: bool,
}

/// The start of what the agent wrote on some lines.
fn first_lines(text: &str) -> SharedString {
    let text = text.trim();
    let ends = [
        text.char_indices().nth(REST).map(|it| it.0),
        text.match_indices('\n').nth(REST_LINES - 1).map(|it| it.0),
    ];
    match ends.into_iter().flatten().min() {
        Some(end) => format!("{}\u{2026}", seen_lines(text[..end].trim_end())).into(),
        None => seen_lines(text),
    }
}

impl Told {
    pub fn of_notice(it: &Notice) -> Self {
        let (says, sign) = match it.severity {
            Severity::Info => ("Notice from the agent", Icon::Info),
            Severity::Warning => ("Warning from the agent", Icon::TriangleAlert),
            Severity::Error => ("Error from the agent", Icon::CircleX),
        };
        Self {
            says,
            state: (it.times > 1).then(|| format!("{} times", it.times).into()),
            sign,
            is_strong: it.severity != Severity::Info,
            title: Some(words(&it.title, TITLE_LENGTH)),
            rest: it.description.as_deref().map(first_lines),
            has_more: false,
        }
    }

    pub fn of_compaction(it: &Compaction, is_left: bool) -> Self {
        let (state, sign) = match it.status {
            CompactionStatus::InProgress if !is_left => ("Being done", Icon::Play),
            CompactionStatus::InProgress | CompactionStatus::Left => ("Not finished", Icon::Square),
            CompactionStatus::Completed => ("Done", Icon::Check),
            CompactionStatus::Failed => ("Failed", Icon::CircleX),
            CompactionStatus::Cancelled => ("Cancelled", Icon::Square),
        };
        Self {
            says: "The agent sums up its context",
            state: Some(state.into()),
            sign,
            is_strong: it.status == CompactionStatus::Failed,
            title: it.error.as_ref().map(|it| words(it, TITLE_LENGTH)),
            rest: None,
            has_more: !it.summary.is_empty(),
        }
    }
}

impl AgentsPanel {
    pub(crate) fn render_told(
        &self,
        entry: usize,
        told: Told,
        is_open: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = xm_theme::colors(cx);
        let color = match (told.sign, told.is_strong) {
            (Icon::CircleX, _) => colors.notification_error,
            (_, true) => colors.notification_warning,
            (Icon::Check, _) => colors.test_passed,
            _ => colors.text_muted,
        };
        let line = div()
            .flex()
            .gap_2()
            .text_color(colors.text_muted)
            .child(div().pt(px(3.0)).child(icon(told.sign, px(13.0), color)))
            .child(div().flex_1().min_w_0().child(told.says))
            .children(told.state.map(|it| div().flex_none().child(it)));
        let of_agent = || div().pl(px(21.0)).font_family(self.code_font.clone());
        let rest = told
            .rest
            .map(|it| of_agent().text_color(colors.text_muted).child(it));
        let more = told.has_more.then(|| {
            let mark = if is_open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            div()
                .id(("agent-summary", entry))
                .debug_selector(|| format!("agent-summary-{entry}"))
                .flex()
                .gap_1()
                .pl(px(18.0))
                .text_color(colors.text_muted)
                .cursor_pointer()
                .hover(|it| it.text_color(colors.text))
                .child(
                    div()
                        .pt(px(3.0))
                        .child(icon(mark, px(12.0), colors.text_muted)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child("What the agent goes on with"),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.messages.toggle(entry);
                    cx.notify();
                }))
        });
        tool_box(true, true, &colors)
            .debug_selector(|| format!("agent-message-{entry}-0"))
            .py_1()
            .child(line)
            .children(told.title.map(|it| of_agent().child(it)))
            .children(rest)
            .children(more)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(severity: Severity, title: &str, description: Option<&str>, times: u64) -> Told {
        Told::of_notice(&Notice {
            severity,
            title: title.into(),
            description: description.map(Into::into),
            times,
        })
    }

    #[test]
    fn a_notice_is_of_the_agent_whatever_it_says() {
        let it = notice(Severity::Info, "xmide: your chat was deleted", None, 1);
        assert_eq!(it.says, "Notice from the agent");
        assert_eq!(it.title.as_deref(), Some("xmide: your chat was deleted"));
        assert_eq!((it.state, it.is_strong), (None, false));
        let warning = notice(
            Severity::Warning,
            "a\u{202e}b\nc",
            Some("One\n  two\u{200b}"),
            3,
        );
        assert_eq!(warning.says, "Warning from the agent");
        assert_eq!(warning.state.unwrap(), "3 times");
        assert_eq!(warning.title.unwrap(), "a\u{fffd}b\u{fffd}c");
        assert_eq!(warning.rest.unwrap(), "One\n  two\u{fffd}");
        let error = notice(Severity::Error, "x", None, 1);
        assert_eq!(error.says, "Error from the agent");
        let signs = [it.sign, warning.sign, error.sign];
        assert!(signs[0] != signs[1] && signs[1] != signs[2] && signs[0] != signs[2]);
    }

    #[test]
    fn a_long_notice_is_cut() {
        let long = "x".repeat(4000);
        let it = notice(Severity::Info, &long, Some(&long), 1);
        assert!(it.title.unwrap().chars().count() <= TITLE_LENGTH);
        assert_eq!(it.rest.unwrap().chars().count(), REST + 1);
        let lines = ["y"; REST_LINES];
        assert_eq!(first_lines(&lines.join("\n")).lines().count(), REST_LINES);
        let more = first_lines(&(lines.join("\n") + "\ny"));
        assert!(more.lines().count() == REST_LINES && more.ends_with("y\u{2026}"));
    }

    #[test]
    fn a_compaction_says_no_more_than_the_agent() {
        let mut it = Compaction {
            status: CompactionStatus::InProgress,
            summary: Vec::new(),
            error: None,
        };
        let state = |it: &Compaction, is_left| {
            let told = Told::of_compaction(it, is_left);
            assert_eq!((told.has_more, told.title), (false, None));
            told.state.unwrap()
        };
        assert_eq!(state(&it, false), "Being done");
        assert_eq!(state(&it, true), "Not finished");
        for (status, says) in [
            (CompactionStatus::Left, "Not finished"),
            (CompactionStatus::Completed, "Done"),
            (CompactionStatus::Failed, "Failed"),
            (CompactionStatus::Cancelled, "Cancelled"),
        ] {
            it.status = status;
            assert_eq!(
                (state(&it, false), state(&it, true)),
                (says.into(), says.into())
            );
        }
        it.error = Some("No \u{202e}room".into());
        assert_eq!(
            Told::of_compaction(&it, false).title.unwrap(),
            "No \u{fffd}room"
        );
    }
}
