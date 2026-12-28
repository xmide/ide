//! Leaving a chat that is at work or needs the user, which asks first (decision-140).
//!
//! It is so for as long as Stop is there or something waits for the user. Before the agent has made
//! its session nothing was said that could be lost, also while the user signs in; nor is there
//! anything to lose once it is idle, was told to stop or is over.

use std::path::Path;

use super::children::NAME_LENGTH;
use super::{Chat, ChatState};
use crate::agents::shown_name;
use crate::shown_folder::ShownFolder;
use crate::ssh_question::Words;

impl Chat {
    /// Whether something would be lost with it, so that the user is asked before it is ended.
    pub fn asks_before_it_ends(&self, needs: usize, has_message: bool) -> bool {
        let is_going = matches!(self.state(), ChatState::Working | ChatState::Ready);
        // One that is sent now is at work in a moment.
        let is_at_work = self.can_stop() || self.is_sending;
        is_going && (is_at_work || needs > 0 || has_message)
    }

    /// Whether its agent says so.
    pub fn can_be_opened_again(&self) -> bool {
        let keeps = self.past_abilities();
        keeps.is_some_and(|it| it.list && (it.load || it.resume))
    }

    /// What the user is asked before it is left, if they are. `needs` is how many answers it needs
    /// of them, and `has_message` whether something waits to be sent.
    pub fn leave_in_words(&self, needs: usize, has_message: bool) -> Option<Words> {
        if !self.asks_before_it_ends(needs, has_message) {
            return None;
        }
        let agent = shown_name(&self.name);
        let mut said = Vec::new();
        if needs > 0 {
            said.push("This chat waits for your answer.".into());
        } else if self.state() == ChatState::Working || self.is_sending {
            said.push(format!("{agent} is at work."));
        } else if self.may_go_on() {
            said.push(format!("{agent} may be at work."));
        }
        let under = self.subagents().iter().filter(|it| it.may_go_on()).count();
        match under {
            _ if self.leaves_out_subagents() => {
                said.push("Some subagents may be at work under it.".into());
            }
            0 => {}
            1 => said.push("1 subagent may be at work under it.".into()),
            _ => said.push(format!("{under} subagents may be at work under it.")),
        }
        said.push(match under > 0 || self.leaves_out_subagents() {
            true => format!("Leaving ends {agent} and all under it."),
            false => format!("Leaving ends {agent}."),
        });
        said.push("Work that is not finished can be lost. Files stay as they are now.".into());
        if has_message {
            said.push("Your message that waits is not sent: it goes back to the box.".into());
        }
        if self.can_be_opened_again() {
            said.push(format!(
                "\n\n{agent} says that it keeps its chats: this one can be opened again from its \
                 past chats."
            ));
        }
        let name = self.own_name(NAME_LENGTH);
        Some(Words {
            title: "Leave this chat?".into(),
            // Not in the words of xmide.
            folder: name
                .is_its
                .then(|| ShownFolder::new(Path::new::<str>(name.text.as_ref()))),
            is_for_good: true,
            text: said.join(" ").replace(" \n", "\n").into(),
        })
    }
}
