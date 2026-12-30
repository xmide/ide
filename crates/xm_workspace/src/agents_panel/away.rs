//! A chat that goes on in a terminal (`agent_chat/there_and_back.rs`): the button for it in the head
//! of the chat, and what is in the place of the box meanwhile. What was written in that stays there.

use gpui::{App, Context, Div, Focusable, Stateful, Window, div, prelude::*, px};
use xm_icons::Icon;
use xm_process::STOP_TIMEOUT;
use xm_theme::ThemeColors;

use super::AgentsPanel;
use crate::Workspace;
use crate::agent_chat::{Away, Chat};
use crate::agent_messages::SMALL_SIZE;
use crate::agent_options::{Before, Said, not_as_before};
use crate::agent_terminal::tell;
use crate::agents::{Agents, shown_name};
use crate::icon_button::row_button;

type Act = fn(&mut AgentsPanel, &mut Window, &mut Context<AgentsPanel>);

impl AgentsPanel {
    /// Goes on with this chat in a terminal. If it cannot now, why is beside the pointer and said by a
    /// click. Nothing for an agent without an interface.
    pub(super) fn render_go_there(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chat = self.chat.read(cx).chat().filter(|it| it.away().is_none())?;
        let agent = chat.agent.clone();
        let agents = Agents::global(cx);
        agents.read(cx).own_interface(&agent).ok()?;
        let why = self.chat.update(cx, |it, cx| it.stays_here(cx));
        let can = why.is_none();
        let title = why.unwrap_or_else(|| "Go On in a Terminal".into());
        let button = row_button("agent-go-there".into(), title, Icon::Terminal, cx);
        let button = button.when(!can, |it| it.opacity(0.5));
        Some(button.on_click(cx.listener(|this, _, _, cx| {
            this.chat.update(cx, |it, cx| it.ask_to_go_there(cx));
        })))
    }

    /// What is in the place of the box while the chat is not here.
    pub(super) fn render_away(&self, colors: &ThemeColors, cx: &Context<Self>) -> Option<Div> {
        let chat = self.chat.read(cx).chat()?;
        let agent = shown_name(&chat.name);
        let go: (_, _, Act) = ("agent-show-there", "Go There", |this, _, cx| {
            this.chat.update(cx, |it, cx| it.show_there(cx));
        });
        let take: (_, _, Act) = ("agent-take-back", "Take It Back", |this, _, cx| {
            this.chat.update(cx, |it, cx| it.ask_to_take_back(cx));
        });
        let again: (_, _, Act) = ("agent-open-again", "Try Again", |this, window, cx| {
            this.chat.update(cx, |it, cx| it.open_again(cx));
            window.focus(&this.focus_handle(cx));
        });
        let (said, buttons) = match chat.away()? {
            Away::Ending(_) => (
                format!("{agent} ends here first, and then goes on in a terminal\u{2026}"),
                vec![],
            ),
            Away::There if chat.is_leaving_there() => (
                format!(
                    "{agent} was told to end in the terminal, and has {} seconds for it\u{2026}",
                    STOP_TIMEOUT.as_secs()
                ),
                vec![],
            ),
            Away::There => ("This chat goes on in a terminal.".into(), vec![go, take]),
            Away::Opening => ("Opening it here again\u{2026}".into(), vec![]),
            Away::Failed(_) => (
                "It was not opened here again. What was said until it went to the terminal is above."
                    .into(),
                vec![again],
            ),
        };
        let has_buttons = !buttons.is_empty();
        let buttons = buttons.into_iter().map(|(id, title, act)| {
            let button = xm_theme::button(false, cx).id(id).child(title);
            let button = button.debug_selector(|| id.into());
            button.on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
        });
        let buttons = div().flex().flex_wrap().gap_2().children(buttons);
        let kept = "What you wrote is kept for when the chat is back.";
        let kept = self.is_written(cx).then(|| div().child(kept));
        let root = div().debug_selector(|| "agent-away".into());
        let root = root.flex_none().w_full().min_w_0().p_3();
        let root = root.flex().flex_col().gap_2();
        let root = root.border_t(px(1.0)).border_color(colors.border);
        let root = root
            .text_color(colors.text_muted)
            .child(said)
            .children(kept);
        Some(root.when(has_buttons, |it| it.child(buttons)))
    }

    /// What is to be known of a chat that is back: how it ended there, what is missing and what is not
    /// as it was.
    pub(super) fn render_came_back(&self, colors: &ThemeColors, cx: &App) -> Option<Stateful<Div>> {
        let chat = self.chat.read(cx).chat().filter(|it| it.is_back())?;
        let said = chat.came_back_in_words();
        let others = not_as_before(&chat.not_as_before(), Before::Terminal);
        if said.is_empty() && others.is_empty() {
            return None;
        }
        let others = others.into_iter().map(|it: Vec<Said>| self.sentence(it));
        let others = div()
            .debug_selector(|| "agent-not-as-before".into())
            .text_color(colors.notification_warning)
            .children(others);
        let note = div().id("agent-came-back");
        let note = note.debug_selector(|| "agent-came-back".into());
        // As what is said of a chat that goes on from a message.
        let note = note.max_h(px(154.0)).min_h_0().overflow_y_scroll();
        let note = note.px_3().pt_2().text_color(colors.text_muted);
        let said = said.into_iter().map(|it| div().child(it));
        Some(note.child(others).children(said))
    }

    /// What is over the first message that came from the terminal.
    pub(crate) fn render_from_terminal(&self, colors: &ThemeColors) -> Div {
        let line = || div().flex_1().h(px(1.0)).bg(colors.border);
        div()
            .debug_selector(|| "agent-from-terminal".into())
            .px_3()
            .pt_2()
            .flex()
            .items_center()
            .gap_2()
            .text_size(SMALL_SIZE)
            .text_color(colors.text_muted)
            .child(line())
            .child("From the terminal")
            .child(line())
    }
}

impl Workspace {
    /// Goes on with the chat that is shown in a terminal, or goes to that. It is said if it cannot be.
    pub fn go_on_in_terminal(&mut self, cx: &mut Context<Self>) {
        let chat = self.agent_chat(cx).cloned();
        let Some(chat) = chat.filter(|it| it.read(cx).chat().is_some()) else {
            let text = "There is no chat to go on with: start one in the Agents panel.";
            return tell(crate::NotificationLevel::Info, text.into(), cx);
        };
        // It looks at this window.
        cx.defer(move |cx| {
            chat.update(cx, |it, cx| match it.chat().and_then(Chat::away) {
                Some(Away::There) => it.show_there(cx),
                _ => it.ask_to_go_there(cx),
            });
        });
    }
}
