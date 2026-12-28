//! What a chat follows of its agent in the list of agents ([`Agents`]), which can change while it
//! goes on: the user renames one of their own or removes it, or its plugin goes or comes back.
//!
//! The chat goes on with the agent that was started, and says that it cannot be started again. It
//! is the same agent only by its key: one with another key, though it has the same command, may be
//! another account or have other options, so nothing is guessed (decision-140).

use std::time::Duration;

use gpui::{Context, Task};

use super::{AgentChat, Chat, ChatState};
use crate::agents::shown_name;
use crate::{Agents, OwnerIcon};

/// For how long an agent is not there before that is said: a plugin that is updated goes, and comes
/// back in a moment.
const MOMENT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Listed {
    /// The last that it had.
    icon: Option<OwnerIcon>,
    is_gone: bool,
    /// Waits for [`MOMENT`], while it is not there and that is not said.
    going: Option<Task<()>>,
}

impl Chat {
    /// The icon of its agent, also when that is gone.
    pub fn icon(&self) -> Option<&OwnerIcon> {
        self.listed.icon.as_ref()
    }

    /// Whether its agent is not in the list any more, and that is said.
    pub fn is_agent_gone(&self) -> bool {
        self.listed.is_gone
    }

    /// The same in words.
    pub fn gone(&self) -> Option<String> {
        let what = match self.state() {
            _ if !self.listed.is_gone => return None,
            // It says why when it was tried.
            ChatState::Asking => return None,
            ChatState::Over => "It cannot be started again.",
            _ => "This chat goes on, but it cannot be started again when it ends.",
        };
        let name = shown_name(&self.name);
        Some(format!(
            "{name} is not in the list of agents any more. {what}"
        ))
    }
}

impl AgentChat {
    /// Takes what the list says of the agent of the chat now.
    pub(super) fn follow_agent(&mut self, cx: &mut Context<Self>) {
        let agents = Agents::global(cx);
        let Some(chat) = &mut self.chat else {
            return;
        };
        let agents = agents.read(cx);
        let listed = &mut chat.listed;
        let mut is_changed = false;
        if let Some(icon) = agents.icon(&chat.agent)
            && listed.icon.as_ref() != Some(icon)
        {
            (listed.icon, is_changed) = (Some(icon.clone()), true);
        }
        let is_loading = agents.are_plugins_loading();
        if let Some(its) = agents.agent(&chat.agent) {
            is_changed |= listed.is_gone || chat.name != its.name;
            chat.name = its.name.clone();
            (listed.is_gone, listed.going) = (false, None);
        } else if is_loading {
            listed.going = None;
        } else if !listed.is_gone && listed.going.is_none() {
            listed.going = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(MOMENT).await;
                let _ = this.update(cx, Self::say_gone);
            }));
        }
        if is_changed {
            cx.notify();
        }
    }

    pub(super) fn say_gone(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = &mut self.chat {
            chat.listed.is_gone = true;
            cx.notify();
        }
    }
}
