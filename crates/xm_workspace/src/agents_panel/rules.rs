//! That files of the project have rules by which the agent does not ask the user, over the prompt of the
//! first chat there (`agent_chat/project_rules.rs`).

use gpui::{Context, Div, Stateful, canvas, div, prelude::*, px};
use xm_theme::ThemeColors;

use super::choice::link;
use super::{AgentsPanel, PROBLEM_HEIGHT, READABLE};
use crate::agent_chat::ToldRules;

impl AgentsPanel {
    /// Until the first message that the user sends. Not where they sign in, which needs the room.
    pub(super) fn render_rules(
        &self,
        colors: &ThemeColors,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let told = self.chat.read(cx).chat()?.rules_to_tell();
        let ToldRules { text, files } = told.filter(|_| !self.account.is_shown())?.clone();
        let chat = self.chat.clone();
        // In a low panel little or nothing is left of it, which is known only here.
        let look = canvas(
            move |_, window, cx| {
                if window.content_mask().bounds.size.height >= READABLE {
                    chat.update(cx, |it, _| it.shows_rules());
                }
            },
            |_, (), _, _| {},
        );
        let label = match files.len() {
            1 => "Open File",
            _ => "Open Files",
        };
        let open = link(false, colors)
            .id("agent-rules-open")
            .debug_selector(|| "agent-rules-open".into())
            .cursor_pointer()
            .text_color(colors.accent)
            .hover(|it| it.underline())
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                let files = files.clone();
                this.in_main_window(cx, move |it, window, cx| {
                    for file in files {
                        it.open_file(file, window, cx);
                    }
                });
            }));
        let note = div()
            .id("agent-rules")
            .debug_selector(|| "agent-rules".into())
            .max_h(PROBLEM_HEIGHT)
            .min_h_0()
            .overflow_y_scroll();
        let note = note.px_3().pt_2().text_color(colors.text);
        let note = note.child(look.absolute().size_0()).child(text);
        Some(note.child(div().flex().pt(px(2.0)).child(open)))
    }
}
