//! The plan of an agent, or its to-do list: drawn where it was first said, and how far it is in a
//! line that stays in view, beside how many files were edited (`agents_panel/edited.rs`).
//!
//! - The agent says all of it each time, and it stays one entry through a turn. In the next turn it
//!   is another: the one before stays as it was, and the line is of the last turn only.
//! - Each step has a sign for how it goes, whose word is beside the pointer. Nothing is said of it
//!   that the agent did not say: no percent, and what it left when its work ended is neither done
//!   nor being done.
//! - How far it is, is on the cards of the tree and in the list of subagents too ([`Progress`]).
//! - A long one is the steps around the first that is not done, until it is opened. Then it is in
//!   several rows of the list, which draws only those near what is in view.

use std::ops::Range;

use gpui::{
    AnyElement, App, Context, Div, Pixels, SharedString, Stateful, Window, div, prelude::*, px,
};
use xm_agents::{PlanItem, PlanPriority, PlanStatus, Session};
use xm_icons::{Icon, icon};
use xm_theme::{OneLine, ThemeColors};

use crate::agent_messages::{Row, SMALL_SIZE, said_words};
use crate::agent_tool_parts::tool_box;
use crate::agents_panel::AgentsPanel;
use crate::icon_button::Tooltip;

/// How many steps are shown until it is opened, and how many of them are before the first that is
/// not done.
const FEW: usize = 12;
const BEFORE: usize = 2;
/// How many are in one row of the list.
const ROW_STEPS: usize = 40;
/// How wide the line is at least, for its numbers beside the edited files.
const LINE_WIDTH: Pixels = px(92.0);
/// How much of a step is shown, in letters.
const STEP_LENGTH: usize = 300;

/// How many rows a plan is in: one with all that is shown, or one for its heading and some more.
pub(crate) fn rows_of(count: usize, is_open: bool) -> usize {
    match is_open && count > FEW {
        true => 1 + count.div_ceil(ROW_STEPS),
        false => 1,
    }
}

/// The steps that are in a row of it.
fn steps_in(items: &[PlanItem], row: usize, is_open: bool) -> Range<usize> {
    let count = items.len();
    match (is_open && count > FEW, row) {
        (true, 0) => 0..0,
        (true, row) => (row - 1) * ROW_STEPS..(row * ROW_STEPS).min(count),
        (false, _) => {
            let now = now(items).or_else(|| {
                let mut all = items.iter();
                all.position(|it| it.status == PlanStatus::Pending)
            });
            let first = now.map_or(0, |it| it.saturating_sub(BEFORE));
            let first = first.min(count.saturating_sub(FEW));
            first..(first + FEW).min(count)
        }
    }
}

/// The first that is being done.
fn now(items: &[PlanItem]) -> Option<usize> {
    let mut all = items.iter();
    all.position(|it| it.status == PlanStatus::InProgress)
}

/// How many steps of a plan are done, of how many. It is kept where the plan itself is not drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Progress {
    done: usize,
    all: usize,
}

impl Progress {
    /// Of the plan of the last turn. `None` without one, or if the agent emptied it.
    pub fn of(session: &Session) -> Option<Self> {
        let (_, items) = session.conversation().plan_of_turn()?;
        (!items.is_empty()).then(|| Self::of_steps(items))
    }

    fn of_steps(items: &[PlanItem]) -> Self {
        let done = items.iter().filter(|it| it.status == PlanStatus::Completed);
        Self {
            done: done.count(),
            all: items.len(),
        }
    }

    /// How far it is, or that the agent left it so.
    pub fn in_words(self, is_left: bool) -> String {
        let Self { done, all } = self;
        let left = if is_left && done < all {
            ", not finished"
        } else {
            ""
        };
        format!("{done} of {all} done{left}")
    }
}

/// Those words in a line that may have no room for all of them. The numbers are never cut: 1 of 12
/// would be read as 1 of 1.
pub(crate) fn progress_line(words: &str) -> Div {
    let (numbers, rest) = words.split_at(words.find(" done").unwrap_or(words.len()));
    let line = div().min_w_0().flex().gap(px(3.0));
    line.child(div().flex_none().child(numbers.to_owned()))
        .child(div().min_w_0().one_line(rest.trim_start().to_owned()))
}

/// How a step goes, in a word, and its sign.
fn state_of(status: PlanStatus, is_left: bool) -> (&'static str, Icon) {
    match (status, is_left) {
        (PlanStatus::Completed, _) => ("Done", Icon::Check),
        (PlanStatus::InProgress, false) => ("Being done", Icon::Play),
        (PlanStatus::InProgress, true) => ("Begun, not finished", Icon::Square),
        (PlanStatus::Pending, false) => ("Waiting", Icon::Ellipsis),
        (PlanStatus::Pending, true) => ("Not done", Icon::Minus),
    }
}

/// A row of a plan, as it is drawn.
pub(crate) struct PlanRow {
    /// How far it is, in the first row. `None` if the agent emptied it.
    progress: Option<String>,
    steps: Vec<Step>,
    /// How many are before those that are shown.
    before: usize,
    /// What a click on its last line does, if it is long.
    fold: Option<String>,
    is_last: bool,
}

struct Step {
    number: usize,
    text: String,
    state: (&'static str, Icon),
    priority: Option<&'static str>,
}

impl PlanRow {
    /// `is_left` if the agent does not work on it any more.
    pub fn new(items: &[PlanItem], row: usize, is_open: bool, is_left: bool) -> Self {
        let range = steps_in(items, row, is_open);
        // Most agents say the same of all.
        let has_priorities = items.iter().any(|it| it.priority != items[0].priority);
        let step = |(number, it): (usize, &PlanItem)| Step {
            number,
            text: said_words(&it.content, STEP_LENGTH),
            state: state_of(it.status, is_left),
            priority: match it.priority {
                PlanPriority::High if has_priorities => Some("High priority"),
                PlanPriority::Low if has_priorities => Some("Low priority"),
                _ => None,
            },
        };
        let is_last = row + 1 == rows_of(items.len(), is_open);
        let fold = (is_last && items.len() > FEW).then(|| match is_open {
            true => "Show less".into(),
            false => format!("Show all {}", items.len()),
        });
        Self {
            progress: (!items.is_empty()).then(|| Progress::of_steps(items).in_words(is_left)),
            steps: (range.clone().zip(&items[range.clone()]))
                .map(step)
                .collect(),
            before: if is_open { 0 } else { range.start },
            fold,
            is_last,
        }
    }
}

impl AgentsPanel {
    pub(crate) fn render_plan(&self, row: Row, plan: PlanRow, cx: &Context<Self>) -> AnyElement {
        let (entry, colors) = (row.0, xm_theme::colors(cx));
        let muted = |text: String| div().text_color(colors.text_muted).child(text);
        let heading = (row.1 == 0).then(|| match plan.progress {
            Some(progress) => div()
                .debug_selector(|| format!("agent-plan-{entry}"))
                .flex()
                .flex_wrap()
                .gap_x_2()
                .child(div().flex_1().child("Plan"))
                .child(muted(progress)),
            None => muted("The agent emptied its plan".into()),
        });
        let before = (plan.before > 0).then(|| muted(format!("{} before these", plan.before)));
        let steps = plan.steps.into_iter().map(|it| {
            let (word, sign) = it.state;
            let color = match sign {
                Icon::Check => colors.test_passed,
                Icon::Play => colors.accent,
                _ => colors.text_muted,
            };
            let id = format!("agent-step-{entry}-{}", it.number);
            let sign = div()
                .id(SharedString::from(id.clone()))
                .debug_selector(|| id)
                .pt(px(3.0))
                .child(icon(sign, px(12.0), color))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(word.into())).into());
            let text = div()
                .flex_1()
                .min_w_0()
                .when(word == "Done", |it| it.text_color(colors.text_muted))
                .child(it.text)
                .children(it.priority.map(|it| muted(it.into())));
            div().flex().gap_2().child(sign).child(text)
        });
        let fold = plan.fold.map(|said| {
            let id = format!("agent-plan-fold-{entry}");
            self.fold(id, muted(said).hover(|it| it.underline()), entry, cx)
        });
        tool_box(row.1 == 0, plan.is_last, &colors)
            .debug_selector(|| format!("agent-message-{}-{}", row.0, row.1))
            .flex()
            .flex_col()
            .gap_1()
            .when(row.1 == 0, |it| it.pt_1())
            .pb_1()
            .children(heading)
            .children(before)
            .children(steps)
            .children(fold)
            .into_any_element()
    }

    /// How far the plan of the last turn is, in the conversation that is seen, with the entry of
    /// the plan and what is being done. `None` if there is no such plan, or it is done, or if what
    /// comes is not kept any more.
    pub(crate) fn plan_in_line(&self, cx: &App) -> Option<(usize, String, Option<String>)> {
        let chat = self.chat.read(cx).chat()?;
        let (entry, items) = chat.seen()?.conversation().plan_of_turn()?;
        if chat.is_full_in(chat.open_subagent())
            || items.iter().all(|it| it.status == PlanStatus::Completed)
        {
            return None;
        }
        let is_left = chat.is_seen_left();
        let step = now(items).filter(|_| !is_left);
        let step = step.map(|at| said_words(&items[at].content, STEP_LENGTH));
        let progress = Progress::of_steps(items).in_words(is_left);
        Some((entry, progress, step))
    }

    /// The line that says so, over the conversation: the plan itself goes out of view. A click
    /// goes to it.
    pub(crate) fn render_plan_line(
        &self,
        colors: &ThemeColors,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        // What is asked needs the room.
        if self.is_tight(window) {
            return None;
        }
        let plan = self
            .plan_in_line(cx)
            .map(|it| self.render_progress(it, colors, cx));
        let edited = self.render_edited(colors, cx);
        if plan.is_none() && edited.is_none() {
            return None;
        }
        let line = div().relative().flex_none().flex().justify_end();
        let line = line
            .border_b_1()
            .border_color(colors.border)
            .text_size(SMALL_SIZE)
            .text_color(colors.text_muted);
        let list = self.render_edited_list(colors, window, cx);
        Some(line.children(plan).children(edited).children(list))
    }

    fn render_progress(
        &self,
        (entry, progress, step): (usize, String, Option<String>),
        colors: &ThemeColors,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hovered = colors.list_selection_background;
        let line: Div = div().flex().items_center().gap_2();
        let line = line
            .child(progress_line(&progress))
            .children(step.map(|it| {
                // The words of the agent are apart from those of xmide.
                let step = div().flex_1().min_w_0().text_color(colors.text);
                step.font_family(self.code_font.clone()).one_line(it)
            }));
        let line = line
            .flex_1()
            .min_w(LINE_WIDTH)
            .px_3()
            .py_1()
            .hover(move |it| it.bg(hovered));
        self.thing("agent-plan-line".into(), line, cx, move |this, _, _, cx| {
            this.messages.go_to_entry(entry);
            cx.notify();
        })
        .tooltip(move |_, cx| cx.new(|_| Tooltip("Go to the plan".into())).into())
        // The keyboard stays where it is.
        .on_any_mouse_down(|_, window, _| window.prevent_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(states: &str) -> Vec<PlanItem> {
        let item = |(index, state): (usize, char)| PlanItem {
            content: format!("step {index}"),
            priority: PlanPriority::Medium,
            status: match state {
                'x' => PlanStatus::Completed,
                '>' => PlanStatus::InProgress,
                _ => PlanStatus::Pending,
            },
        };
        states.chars().enumerate().map(item).collect()
    }

    fn words_of(row: &PlanRow) -> Vec<&'static str> {
        row.steps.iter().map(|it| it.state.0).collect()
    }

    #[test]
    fn what_the_agent_left_is_not_done_nor_being_done() {
        let items = items("x>.");
        let row = |is_left| PlanRow::new(&items, 0, false, is_left);
        assert_eq!(words_of(&row(false)), ["Done", "Being done", "Waiting"]);
        assert_eq!(row(false).progress.unwrap(), "1 of 3 done");
        let left = ["Done", "Begun, not finished", "Not done"];
        assert_eq!(words_of(&row(true)), left);
        assert_eq!(row(true).progress.unwrap(), "1 of 3 done, not finished");
        assert_eq!(
            Progress::of_steps(&items[..1]).in_words(true),
            "1 of 1 done"
        );
        // Each has a sign of its own.
        let mut signs = Vec::new();
        for it in row(false).steps.iter().chain(&row(true).steps[1..]) {
            assert!(!signs.contains(&it.state.1));
            signs.push(it.state.1);
        }
        let none = PlanRow::new(&[], 0, false, false);
        assert!(none.progress.is_none() && none.steps.is_empty() && none.is_last);
    }

    #[test]
    fn a_priority_is_said_if_it_is_not_that_of_all() {
        let mut items = items("...");
        let of = |items: &[PlanItem]| -> Vec<_> {
            let row = PlanRow::new(items, 0, false, false);
            row.steps.iter().map(|it| it.priority).collect()
        };
        items
            .iter_mut()
            .for_each(|it| it.priority = PlanPriority::High);
        assert_eq!(of(&items), [None; 3]);
        items[1].priority = PlanPriority::Medium;
        items[2].priority = PlanPriority::Low;
        let some = [Some("High priority"), None, Some("Low priority")];
        assert_eq!(of(&items), some);
    }

    #[test]
    fn a_long_one_is_shown_around_what_is_being_done() {
        let shown = |states: &str| {
            let items = items(states);
            let row = PlanRow::new(&items, 0, false, false);
            let numbers: Vec<_> = row.steps.iter().map(|it| it.number).collect();
            (numbers[0], numbers.len(), row.before, row.fold)
        };
        let all = |count: usize| Some(format!("Show all {count}"));
        assert_eq!(shown(&".".repeat(12)), (0, 12, 0, None));
        assert_eq!(shown(&".".repeat(13)), (0, 12, 0, all(13)));
        let some = "x".repeat(20) + ">" + &".".repeat(20);
        assert_eq!(shown(&some), (18, 12, 18, all(41)));
        // Without one that is, around the next, and up to the end.
        assert_eq!(shown(&some.replace('>', ".")), (18, 12, 18, all(41)));
        assert_eq!(shown(&("x".repeat(40) + ".")), (29, 12, 29, all(41)));
        assert_eq!(shown(&"x".repeat(41)), (0, 12, 0, all(41)));

        // Opened, each is in one row.
        let items = items(&".".repeat(10_000));
        let rows = rows_of(items.len(), true);
        assert_eq!(
            (rows, rows_of(12, true), rows_of(10_000, false)),
            (251, 1, 1)
        );
        let mut numbers = Vec::new();
        for row in 0..rows {
            let row = PlanRow::new(&items, row, true, false);
            assert!(row.steps.len() <= ROW_STEPS && row.before == 0);
            assert_eq!(row.fold.is_some(), row.is_last);
            numbers.extend(row.steps.iter().map(|it| it.number));
        }
        assert!(numbers.into_iter().eq(0..10_000));
    }

    #[test]
    fn a_step_is_cut_and_what_is_not_seen_has_its_sign() {
        let mut items = items(".");
        items[0].content = "\u{2764}\u{fe0f} a\u{202e}b".into();
        assert_eq!(
            PlanRow::new(&items, 0, false, false).steps[0].text,
            "\u{2764}\u{fe0f} a\u{fffd}b"
        );
        items[0].content = "x".repeat(1_000_000);
        let text = &PlanRow::new(&items, 0, false, false).steps[0].text;
        assert!(text.chars().count() <= STEP_LENGTH + 1);
    }
}
