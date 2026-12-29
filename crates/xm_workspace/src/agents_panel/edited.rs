//! How many files the chat edited, or the subagent that is read, in the Agents panel: on the right of
//! the line over the conversation, beside how far the plan is (`agent_plan.rs`).

use gpui::{Context, Div, div, prelude::*, px};
use xm_theme::OneLine;

use super::AgentsPanel;

impl AgentsPanel {
    /// The part of the line over the conversation that says how many there are. `None` if there are
    /// none.
    pub(crate) fn render_edited(&self, cx: &Context<Self>) -> Option<Div> {
        let said = self.chat.read(cx).chat()?.edited_in_words()?;
        // Without room it is the last words that are cut, and then the first, but never the number.
        let number_at = said.find(|it: char| it.is_ascii_digit());
        let number_at = number_at.filter(|_| said.starts_with("May")).unwrap_or(0);
        let (first, rest) = said.split_at(number_at);
        let end = [", ", " or more"].iter().find_map(|it| rest.find(it));
        let (number, last) = rest.split_at(end.unwrap_or(rest.len()));
        let mut last = div().min_w_0().one_line(last.to_owned());
        last.style().flex_shrink = Some(1000.0);
        let line = div().min_w_0().pl_1().pr_3().py_1().flex();
        let line =
            line.debug_selector(|| "agent-edited".into())
                .children((!first.is_empty()).then(|| {
                    let first = div().min_w_0().one_line(first.trim_end().to_owned());
                    first.mr(px(3.0))
                }));
        let number = div().flex_none().child(number.to_owned());
        Some(line.child(number).child(last))
    }
}
