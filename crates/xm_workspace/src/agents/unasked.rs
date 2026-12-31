//! What an agent does without asking the user first, as its plugin says it (decision-159): told before
//! it is installed, on its page, and in a chat with it until the user has sent it a first message.
//!
//! They are the words of a plugin, and shown as that. Where a plugin says nothing, that is told: it is
//! not known that such an agent asks.

use gpui::{App, Context};
use xm_project::KnownUnasked;

use super::{AgentKey, Agents, DeclaredAgent, shown_name};
use crate::SessionStore;
use crate::shown_folder::seen;

/// Where it is written what the user was told.
fn kept(cx: &App) -> Option<KnownUnasked> {
    let sessions = cx.try_global::<SessionStore>()?;
    Some(KnownUnasked::new(&sessions.0))
}

/// The `words` of a plugin, as they are quoted. Nothing of them ends the quotation, to go on as if it
/// were xmide.
pub(crate) fn quoted(words: &str) -> String {
    let words = seen(words).replace(['\u{201c}', '\u{201d}'], "\"");
    format!("\u{201c}{words}\u{201d}")
}

impl DeclaredAgent {
    /// What it does without asking, for the user.
    pub(crate) fn unasked_in_words(&self) -> String {
        let name = shown_name(&self.name);
        match &self.unasked {
            Some(words) => {
                let words = quoted(words);
                format!("What {name} does without asking you, as its plugin says: {words}")
            }
            None if self.key.is_custom() => {
                format!("xmide does not know what {name} does without asking you.")
            }
            None => format!(
                "The plugin of {name} does not say what it does without asking you. It may run \
                 commands and change files."
            ),
        }
    }
}

impl Agents {
    /// What the user is to be told of an agent before their first message to it. `None` once they were,
    /// and for a program that they added themselves.
    pub(crate) fn unasked_to_tell(&self, key: &AgentKey) -> Option<String> {
        let agent = self.agent(key).filter(|it| !it.key.is_custom())?;
        let words = agent.unasked.as_deref().unwrap_or_default();
        // It is not known before it was looked for.
        let told = self.told_unasked.get(&self.known_as(key))?;
        (told.as_deref() != Some(words)).then(|| agent.unasked_in_words())
    }

    /// One that the user made from another does what that does.
    fn known_as(&self, key: &AgentKey) -> AgentKey {
        self.made_from(key).unwrap_or_else(|| key.clone())
    }

    /// Looks for what the user was told of an agent, for a chat with it that starts.
    pub(crate) fn read_told_unasked(&mut self, key: &AgentKey, cx: &mut Context<Self>) {
        let key = self.known_as(key);
        if self.told_unasked.get(&key).is_none_or(Option::is_none) {
            let told = kept(cx).and_then(|it| it.read(&key.owner, &key.id));
            self.told_unasked.insert(key, told);
            cx.notify();
        }
    }

    /// The user sent an agent a message, with what it does over it. If that cannot be written, it is
    /// told once more after xmide was started again.
    pub(crate) fn has_told_unasked(&mut self, key: &AgentKey, cx: &mut Context<Self>) {
        if self.unasked_to_tell(key).is_none() {
            return;
        }
        let words = self.agent(key).and_then(|it| it.unasked.clone());
        let (key, words) = (self.known_as(key), words.unwrap_or_default());
        if let Some(kept) = kept(cx) {
            let _ = kept.write(&key.owner, &key.id, &words);
        }
        self.told_unasked.insert(key, Some(words));
        cx.notify();
    }
}
