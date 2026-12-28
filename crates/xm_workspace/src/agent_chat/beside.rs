//! What is said of two chats that work in one folder at the same time.
//!
//! Each agent knows nothing of the other, and xmide does not know which files one will change, or
//! whether it changes any. So it is said that both can, when a prompt is sent while the other is at
//! work: in the chat of that prompt, once for these two, and nothing waits for it. It is there
//! until the next prompt. The chats of all windows count, and the subagents of a chat are part of
//! it.

use std::path::Path;

use gpui::{Context, EntityId};

use super::{AgentChat, Chat, ChatState};

/// Another chat: its place and its number there.
pub(super) type Other = (EntityId, u64);

impl Chat {
    /// Whether it works in `folder`, for all that is known: an agent can go on without saying so.
    fn is_at_work_in(&self, folder: &Path) -> bool {
        let is_working = matches!(self.state(), ChatState::Working | ChatState::Stopping);
        self.folder == folder && (is_working || self.has_subagents_at_work())
    }

    /// That another one was at work in its folder, if that is to be said now.
    pub fn beside(&self) -> Option<&str> {
        self.beside.as_deref()
    }
}

impl AgentChat {
    /// A prompt of the chat was sent: looks which others are at work in its folder.
    pub(super) fn look_beside(&mut self, cx: &mut Context<Self>) {
        let (own, others) = (cx.entity_id(), self.others(cx));
        let Some(chat) = &mut self.chat else {
            return;
        };
        let mut said = Vec::new();
        for other in &others {
            let it = other.read(cx);
            let Some(its) = it.chat().filter(|it| it.is_at_work_in(&chat.folder)) else {
                continue;
            };
            let is_said = its.said_beside.contains(&(own, chat.number));
            if !is_said && chat.said_beside.insert((other.entity_id(), its.number)) {
                said.push(it.workspace == self.workspace);
            }
        }
        let who = match said[..] {
            [] => None,
            [true] => Some("Another chat was".into()),
            [false] => Some("A chat in another window was".into()),
            _ => Some(format!("{} other chats were", said.len())),
        };
        let all = if said.len() > 1 { "All" } else { "Both" };
        chat.beside = who.map(|who| {
            format!(
                "{who} at work in this folder when your last message was sent. {all} can change \
                 the same files."
            )
        });
    }
}
