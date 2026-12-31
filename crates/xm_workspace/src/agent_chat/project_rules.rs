//! Rules in the files of a project by which an agent does things without asking the user, as the allow rules
//! in the settings of Claude Code (decision-161). They can have come with the project, but the agent also
//! writes there what the user told it not to ask again, and nothing says which is which. So nothing is
//! asked: they are said once, over the prompt of the first chat with that agent in the folder, with a way to
//! the file.
//!
//! What has an agent ask less and is only written by hand is in the question of `project_commands.rs`.
//!
//! - Where they are is said by the plugin of the agent (`project-rules` in its manifest).
//! - It is known once the user writes to the agent in a chat where they could read it, or where there were
//!   no rules: those that come later are most likely their own answers. It is kept beside what the user said
//!   yes to in the folder, and goes with the trust of that.

use std::path::PathBuf;

use gpui::{App, AppContext};
use serde_json::Value;
use xm_project::{AcceptedServers, RealFolder};

use super::Chat;
use super::connectors::Look;
use super::project_commands::{Folders, Kind, found_at};
use crate::agent_import::read_text;
use crate::agents::quoted;
use crate::settings_file::settings_in;
use crate::shown_folder::{seen, shortened};

/// A file of a project, JSON or TOML, that can have such rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRules {
    /// From the folder of the chat.
    pub file: String,
    /// Where in it the rules are, as [`super::ProjectCommands::commands`].
    pub rules: Vec<String>,
    /// It is read from the root of the repository too.
    pub repository: bool,
}

/// What the user can be told of them, until that is known.
pub(super) struct Untold {
    folder: RealFolder,
    kept: AcceptedServers,
    name: String,
    /// Nothing if there are none.
    told: Option<Told>,
    is_shown: bool,
}

/// What is said of them.
#[derive(Clone)]
pub(crate) struct Told {
    pub text: String,
    pub files: Vec<PathBuf>,
}

/// What is written of a folder where the user knows.
const KNOWN: &[&str] = &["told"];

impl Look {
    /// What to tell the user, unless they know it. It waits for the disk.
    pub(super) fn rules_to_tell(&self) -> Option<Untold> {
        if self.project_rules.is_empty() {
            return None;
        }
        let folders = Folders::of(&self.folder).ok()?;
        let name = format!("rules told of {}/{}", self.agent.owner, self.agent.id);
        if self.accepted.accepts(&folders.own, &name, KNOWN) {
            return None;
        }
        let (mut count, mut of, mut files) = (0, Vec::new(), Vec::new());
        let mut unread = None;
        for its in &self.project_rules {
            for (folder, file) in folders.files(&its.file, its.repository) {
                let text = read_text(&file, "a file of settings");
                let found = text.and_then(|it| settings_in(&it, &file));
                let named = || {
                    let folder = shortened(&seen(&self.name_of(folder)), 80);
                    format!("{} of {}", quoted(&its.file), quoted(&folder))
                };
                match found {
                    Ok(found) => {
                        let found = found_at(&found, &its.rules, Kind::Command);
                        // With no it takes nothing away.
                        let found = found.iter().filter(|it| it.value != Value::Bool(false));
                        let found = found.count();
                        if found == 0 {
                            continue;
                        }
                        count += found;
                        let its = named();
                        if !of.contains(&its) {
                            of.push(its);
                        }
                    }
                    Err(why) => unread = Some(format!("{} cannot be read: {why}.", named())),
                }
                if !files.contains(&file) {
                    files.push(file);
                }
            }
        }
        let agent = &self.agent_name;
        let rules = (count > 0).then(|| {
            let (rules, yours) = match count {
                1 => ("1 rule".to_owned(), "It is"),
                _ => (format!("{count} rules"), "They are"),
            };
            format!(
                "{rules} in {} can let {agent} do things here without asking you. {yours} yours, from \
                 when you told it not to ask again, or came with the project: look into the file if you \
                 are not sure.",
                of.join(" and ")
            )
        });
        let unread = unread.map(|it| {
            format!("{it} It can have rules that let {agent} do things here without asking you.")
        });
        let text: Vec<_> = rules.into_iter().chain(unread).collect();
        let told = (!text.is_empty()).then(|| Told {
            text: text.join(" "),
            files,
        });
        Some(Untold {
            folder: folders.own,
            kept: self.accepted.clone(),
            name,
            told,
            is_shown: false,
        })
    }
}

impl Chat {
    /// What to tell the user of the rules of the project: in a chat that is new, until they write.
    pub(crate) fn rules_to_tell(&self) -> Option<&Told> {
        let untold = self.untold_rules.as_ref()?;
        untold.told.as_ref().filter(|_| self.is_to_tell_unasked())
    }

    /// The user can read it.
    pub(super) fn shows_rules(&mut self) {
        if let Some(untold) = &mut self.untold_rules {
            untold.is_shown = true;
        }
    }

    /// The user wrote to the agent. What they could read they know now.
    pub(super) fn has_told_rules(&mut self, cx: &App) {
        let is_known = |it: &mut Untold| it.told.is_none() || it.is_shown;
        if let Some(its) = self.untold_rules.take_if(is_known) {
            // If it cannot be written it is said again, which does no harm.
            cx.background_spawn(async move {
                let _ = its.kept.accept(&its.folder, &its.name, KNOWN);
            })
            .detach();
        }
    }
}
