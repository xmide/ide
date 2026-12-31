//! Agents that start the servers of a project's `.mcp.json` by themselves (decision-148), as Claude Code
//! does through its adapter: without a question, though somebody else may have written the file. What
//! xmide does about it is by what the plugin of the agent says of it (`mcp-json` in its manifest):
//!
//! - One that can be told not to start some is told so of all that the file names, and those in the
//!   folders above that it reads too. Then they are given as to an agent that does not read the file,
//!   each after a yes (`project_servers.rs`). Only if the program that runs is known to do it.
//! - One that waits for a yes of its own, and does not ask for it in a chat: the chat says it, as the
//!   servers would be missing without a word.
//! - Any other starts them all. Nobody is asked about them yet.
//!
//! The files are read again right before the session is asked for. What is written after that, and what
//! else a project can have an agent start, as its hooks, is not seen here.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, AppContext, AsyncApp};
use serde_json::Value;
use xm_agents::LeaveOut;
use xm_project::RealFolder;

use super::connectors::{Look, NotGiven, WhyNotGiven};
use super::project_servers::AskedServers;
use crate::agents::quoted;
use crate::connector_import::{PROJECT_FILE, names_for_agent};

/// What an agent does with the servers of the file.
pub(super) enum Reads<'a> {
    Nothing,
    Unknown,
    /// All but those that it is told not to start.
    ButNamed(&'a LeaveOut),
    AfterOwnYes,
    All,
}

impl Look {
    pub(super) fn reads(&self) -> Reads<'_> {
        match (self.reads_mcp_json, &self.mcp_json) {
            (None, _) => Reads::Unknown,
            (Some(false), _) => Reads::Nothing,
            (Some(true), Some(its)) if its.own_yes => Reads::AfterOwnYes,
            (Some(true), Some(its)) => match &its.leave_out {
                Some(it) if self.is_leaving_out => Reads::ButNamed(it),
                _ => Reads::All,
            },
            (Some(true), None) => Reads::All,
        }
    }

    /// The folders in which it looks for the file, that of the chat first. Also by the way that leads
    /// there without a link, which is what a program is told of the folder that it works in.
    fn read_folders(&self) -> Vec<PathBuf> {
        let real = RealFolder::of(&self.folder).ok();
        let real = real.map(|it| it.path().to_path_buf());
        let mut all: Vec<PathBuf> = Vec::new();
        for folder in real.iter().chain([&self.folder]) {
            let is_above = self.mcp_json.as_ref().is_some_and(|it| it.above);
            let most = if is_above { usize::MAX } else { 1 };
            for one in folder.ancestors().take(most) {
                if !all.iter().any(|it| it == one) {
                    all.push(one.to_path_buf());
                }
            }
        }
        all
    }

    /// The names of all that the files have, and of those that are only in a folder above.
    ///
    /// # Errors
    /// Why there can be no chat.
    fn all_names(&self) -> Result<(Vec<String>, Vec<String>), String> {
        let own = RealFolder::of(&self.folder).ok();
        let is_own = |it: &Path| it == self.folder || own.as_ref().is_some_and(|o| o.path() == it);
        let (mut here, mut above) = (Vec::new(), Vec::new());
        for folder in self.read_folders() {
            let its = names_for_agent(&folder).map_err(|why| self.not_read(&folder, &why))?;
            let of = if is_own(&folder) {
                &mut here
            } else {
                &mut above
            };
            for name in its {
                if !of.contains(&name) {
                    of.push(name);
                }
            }
        }
        above.retain(|it| !here.contains(it));
        Ok(([here, above.clone()].concat(), above))
    }

    /// What the request for the session says of those that are not to be started, and what the chat says
    /// of them. It waits for the disk.
    ///
    /// # Errors
    /// Why there can be no chat.
    pub(super) fn left_to_us(&self) -> Result<(Value, Option<NotGiven>), String> {
        let Reads::ButNamed(rule) = self.reads() else {
            return Ok((Value::Null, None));
        };
        let (all, above) = self.all_names()?;
        if all.is_empty() {
            return Ok((Value::Null, None));
        }
        let why = WhyNotGiven::Above(above);
        let is_any = !matches!(&why, WhyNotGiven::Above(it) if it.is_empty());
        let said = is_any.then_some(NotGiven { name: None, why });
        Ok((rule.write(&all), said))
    }

    /// Whether the user is to know that the agent waits for a yes of its own.
    fn waits_for_own_yes(&self) -> bool {
        let names = matches!(self.reads(), Reads::AfterOwnYes).then(|| self.all_names());
        names.is_some_and(|it| it.is_ok_and(|it| !it.0.is_empty()))
    }

    /// The file in `folder`, for the user.
    fn file_in(&self, folder: &Path) -> String {
        format!("{PROJECT_FILE} in {}", quoted(&self.name_of(folder)))
    }

    fn not_read(&self, folder: &Path, why: &str) -> String {
        let file = self.file_in(folder);
        let why = format!(
            "{file} cannot be read: {why}. The agent may start programs from it that xmide cannot show \
             you"
        );
        self.no_chat(&why)
    }

    /// That there is no chat, and what else the user can do.
    fn no_chat(&self, why: &str) -> String {
        let name = &self.agent_name;
        let rule = self.mcp_json.as_ref().and_then(|it| it.leave_out.as_ref());
        let update = rule.filter(|_| !self.is_leaving_out).map(|it| {
            let (by, from) = (quoted(&it.by), &it.from);
            format!(" With {by} {from} or later xmide can leave out single servers.")
        });
        format!(
            "{name} was not started here, as {why}. Change that file, or use another agent.{}",
            update.unwrap_or_default()
        )
    }
}

/// That the agent of this chat waits for a yes of its own, if the chat is to say it: once for a folder
/// until xmide starts again.
pub(super) async fn own_yes(look: &Arc<Look>, cx: &mut AsyncApp) -> Option<NotGiven> {
    let its = look.clone();
    let waits = cx.background_spawn(async move { its.waits_for_own_yes() });
    let about = (look.agent.clone(), look.folder.clone());
    let is_new = |cx: &mut App| cx.default_global::<AskedServers>().told.insert(about);
    let is_new = waits.await && cx.update(is_new).unwrap_or_default();
    is_new.then(|| NotGiven {
        name: None,
        why: WhyNotGiven::OwnYes(look.agent_name.clone()),
    })
}
