//! That a newer version of the agent is there, over the box of the prompt (`agent_updates.rs`). The
//! chat goes on meanwhile.

use gpui::{App, Div, div, prelude::*};
use xm_theme::ThemeColors;

use super::AgentsPanel;
use crate::Agents;
use crate::agent_chat::Chat;
use crate::agent_updates::NewVersion;
use crate::agents::shown_name;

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
        let words = |chat: &Chat, new: &NewVersion| new.in_words(&shown_name(&chat.name));
        let said = self.new_version(words, cx)?;
        let note = div().debug_selector(|| "agent-new-version".into());
        let note = note.flex_none().px_3().pt_2();
        Some(note.text_color(colors.text_muted).child(said))
    }
}
