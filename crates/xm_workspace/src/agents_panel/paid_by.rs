//! Who is paid for a chat, under the name of its agent (`agent_chat/paid_by.rs`).

use gpui::{Context, Div, div, prelude::*, px};
use xm_theme::{OneLine, ThemeColors};

use super::AgentsPanel;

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
}
