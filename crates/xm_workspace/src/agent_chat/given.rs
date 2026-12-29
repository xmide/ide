//! What went with the prompts of a chat, for the list of `agents_panel/edited/given.rs`: files, which
//! are links in the messages of the user, and pictures. Of what is given to a subagent the agent says
//! nothing.
//!
//! In a chat of before, the messages of the user are as the agent says them again, which may be
//! without the files.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use xm_agents::{Change, Content, EntryKind, MessageKind, SessionKey};

use super::Chat;

#[derive(Default)]
pub(super) struct Given {
    all: Vec<Sent>,
    /// How much of each message was read: one that the agent says again comes in pieces.
    read: HashMap<usize, usize>,
}

/// Something that went with a prompt.
#[derive(Clone, PartialEq)]
pub(crate) enum Sent {
    /// Once, however often it was sent.
    File(PathBuf),
    /// The prompt that it went with. Where it came from is not kept.
    Picture(SessionKey, usize),
}

impl Chat {
    /// What went with the prompts, in the order in which it did. Nothing while a subagent is read.
    pub fn sent_files(&self) -> &[Sent] {
        match self.open_subagent() {
            None => &self.given.all,
            Some(_) => &[],
        }
    }

    /// How much that is, if there is any.
    pub fn sent_in_words(&self) -> Option<String> {
        let all = self.sent_files();
        let files = all.iter().filter(|it| matches!(it, Sent::File(_))).count();
        let counts = [(files, "file"), (all.len() - files, "picture")];
        let counts = counts.into_iter().filter(|it| it.0 > 0);
        let words: Vec<_> = counts
            .map(|(count, one)| format!("{count} {one}{}", if count == 1 { "" } else { "s" }))
            .collect();
        (!words.is_empty()).then(|| format!("Given {}", words.join(", ")))
    }

    /// Takes in what went with the prompts that came.
    pub(super) fn follow_given(&mut self, changes: &BTreeSet<Change>) {
        let Some(running) = &self.running else { return };
        let is_of_before = self.is_of_before();
        let given = &mut self.given;
        for change in changes {
            if let Change::Entry(key, at) = change
                && running.key == Some(*key)
                && let Some(session) = running.sessions.get(*key)
                && let Some(entry) = session.conversation().entries().get(*at)
                && let EntryKind::Message(message) = entry.kind()
                && message.kind == MessageKind::User
                // Else the agent could say of any file that the user gave it.
                && (message.sent || is_of_before)
            {
                let read = given.read.insert(*at, message.content.len());
                for content in message.content.iter().skip(read.unwrap_or(0)) {
                    let sent = match content {
                        Content::Link { uri, .. } => {
                            let path = uri.parse().ok().and_then(|it| xm_lsp::file_path(&it));
                            path.map(Sent::File).filter(|it| !given.all.contains(it))
                        }
                        Content::Picture(_) => Some(Sent::Picture(*key, *at)),
                        Content::Text(_) | Content::Unsupported(_) => None,
                    };
                    given.all.extend(sent);
                }
            }
        }
    }
}
