//! That a newer version of the agent is there, over the box of the prompt (`agent_updates.rs`). The
//! chat goes on meanwhile. It is not in the way of anything, so it does not take the keyboard: what is
//! offered are commands too.

use gpui::{App, Context, Div, Stateful, div, prelude::*};
use xm_theme::ThemeColors;

use super::AgentsPanel;
use super::choice::link;
use crate::agent_chat::Chat;
use crate::agent_updates::NewVersion;
use crate::agents::shown_name;
use crate::{AgentKey, Agents, Workspace};

impl NewVersion {
    /// For the user, of the agent called `name`.
    fn in_words(&self, name: &str) -> String {
        format!(
            "{name} {} is available. You have {}. Update it in the way you installed it.",
            self.newest, self.installed
        )
    }
}

impl AgentsPanel {
    /// The agent of the chat, if a newer version of it is said here. Not before the user could read what
    /// it does without asking: that needs the room, and is over the box until their first message.
    pub(crate) fn new_version<R>(
        &self,
        read: impl FnOnce(&Chat, &NewVersion) -> R,
        cx: &App,
    ) -> Option<R> {
        let agents = Agents::try_global(cx)?;
        let chat = self.chat.read(cx).chat()?;
        let agents = agents.read(cx);
        if chat.is_to_tell_unasked() && agents.unasked_to_tell(&chat.agent).is_some() {
            return None;
        }
        let new = agents.new_version(&chat.agent, self.chat.entity_id(), chat.number)?;
        Some(read(chat, new))
    }

    pub(super) fn render_new_version(&self, colors: &ThemeColors, cx: &App) -> Option<Div> {
        let words = |chat: &Chat, new: &NewVersion| {
            (new.in_words(&shown_name(&chat.name)), chat.agent.clone())
        };
        let (said, key) = self.new_version(words, cx)?;
        let act = |id: &'static str, label: &'static str| {
            link(false, colors)
                .id(id)
                .debug_selector(|| id.into())
                .text_color(colors.text)
                .cursor_pointer()
                .hover(|it| it.underline())
                .child(label)
                // The keyboard stays where the user writes.
                .on_any_mouse_down(|_, window, _| window.prevent_default())
        };
        let dismiss: Stateful<Div> =
            act("agent-new-version-dismiss", "Dismiss").on_click(move |_, _, cx| {
                Agents::global(cx).update(cx, |it, cx| it.dismiss_new_version(&key, true, cx));
            });
        let note = div().debug_selector(|| "agent-new-version".into());
        let note = note.flex_none().px_3().pt_2().text_color(colors.text_muted);
        let acts = div().flex().gap_3().child(dismiss);
        Some(note.flex().flex_col().items_start().child(said).child(acts))
    }
}

impl Workspace {
    /// The agent of the chat that is shown, if that says that a newer version of it is there.
    pub(crate) fn new_agent_version(&self, cx: &App) -> Option<AgentKey> {
        let panel = self.agent_chats.as_ref()?.read(cx).panel().read(cx);
        panel.new_version(|chat, _| chat.agent.clone(), cx)
    }

    /// Dismisses it.
    pub(crate) fn dismiss_new_agent_version(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.new_agent_version(cx) {
            Agents::global(cx).update(cx, |it, cx| it.dismiss_new_version(&key, false, cx));
        }
    }
}
