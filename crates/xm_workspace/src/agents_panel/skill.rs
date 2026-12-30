//! Whose skills the commands of a chat are, for the list over the prompt
//! (`agent_skill_commands.rs`, decision-156). Nothing is asked: the trust of the folder covers its
//! skills, and the agent can use one by itself.
//!
//! The files are read anew when a `/` is written at the start, when the agent has other commands, and
//! when the name of one is whole, and while it is written on as one can change meanwhile. Until that is
//! done nothing is said.

use std::time::{Duration, Instant};

use gpui::{Context, Task};

use super::AgentsPanel;
use crate::Agents;
use crate::agent_chat::Chat;
use crate::agent_commands::first_word;
use crate::agent_roles::AgentFiles;
use crate::agent_skill_commands::{Whose, WhoseSkills, whose_all};
use crate::agent_skills::FoundSkills;

/// How old what was read is at most when a letter is written.
const OLD: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct SkillCommands {
    /// The chat and the revision of its commands that they were looked for with, and the one that is
    /// written.
    of: Option<(u64, u64, Option<String>)>,
    found: WhoseSkills,
    /// When the last look ended. `None` during one: a slow disk is not asked again meanwhile.
    at: Option<Instant>,
    looking: Option<Task<()>>,
}

impl SkillCommands {
    pub(crate) fn whose(&self, name: &str) -> Option<&Whose> {
        self.found.by_name.get(name)
    }

    /// Why nothing is known of other commands, if something in the project cannot be read.
    pub(crate) fn unread(&self) -> Option<String> {
        let why = self.found.unread.as_ref()?;
        Some(format!("Some may be skills of this project too: {why}"))
    }
}

impl AgentsPanel {
    /// Looks whose skills the commands are, if one is being written.
    pub(super) fn follow_skills(&mut self, cx: &mut Context<Self>) {
        let agents = Agents::global(cx);
        let text = self.prompt.read(cx).buffer().text();
        let word = first_word(&text).map(|it| it.0);
        let chat = self.chat.read(cx).chat();
        let Some((word, chat, commands)) = word
            .zip(chat)
            .and_then(|(word, chat)| Some((word, chat, Chat::commands(chat)?)))
        else {
            self.skills = SkillCommands::default();
            return;
        };
        let agent = agents.read(cx).agent(&chat.agent);
        if agent.is_none_or(|it| it.skills.is_none()) {
            self.skills = SkillCommands::default();
            return;
        }
        let list = commands.list();
        let written = list.iter().find(|it| it.name == word);
        let written = written.map(|it| it.name.clone());
        let of = Some((chat.number, commands.revision(), written));
        let now = cx.background_executor().now();
        let is_old = self.skills.at.is_some_and(|it| now - it >= OLD);
        if of == self.skills.of && !is_old {
            return;
        }
        let known = |it: &(u64, u64, _)| (it.0, it.1);
        if of.as_ref().map(known) != self.skills.of.as_ref().map(known) {
            self.skills.found = WhoseSkills::default();
        }
        (self.skills.of, self.skills.at) = (of, None);
        let commands = list.iter();
        let commands = commands.map(|it| (it.name.clone(), it.description.clone()));
        let commands: Vec<_> = commands.collect();
        let (key, folder) = (chat.agent.clone(), chat.folder.clone());
        let root = folder.clone();
        let looked = AgentFiles::<FoundSkills>::look_once(
            &key,
            &self.workspace,
            folder,
            move |found, its| Some(whose_all(found, its.skills.as_ref()?, &root, &commands)),
            cx,
        );
        self.skills.looking = Some(cx.spawn(async move |this, cx| {
            let found = looked.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.skills.at = Some(cx.background_executor().now());
                if this.skills.found != found {
                    this.skills.found = found;
                    cx.notify();
                }
            });
        }));
    }
}
