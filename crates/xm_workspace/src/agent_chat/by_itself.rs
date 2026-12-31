//! Agents that start the servers of a project's `.mcp.json` by themselves (decision-148), as Claude Code
//! does through its adapter: without a question, though somebody else may have written the file. What
//! xmide does about it is by what the plugin of the agent says of it (`mcp-json` in its manifest):
//!
//! - One that can be told not to start some is told so of all that the file names, and those in the
//!   folders above that it reads too. Then they are given as to an agent that does not read the file,
//!   each after a yes (`project_servers.rs`). Only if the program that runs is known to do it.
//! - One that waits for a yes of its own, and does not ask for it in a chat: the chat says it, as the
//!   servers would be missing without a word.
//! - Of any other the user is asked about each server before there is a session. Without a yes to all of
//!   them, or if one cannot be shown, there is no chat: the agent would start them.
//!
//! The files are read again right before the session is asked for. What is written after that is
//! not seen. What else a project can have an agent start, as its hooks, is in `project_commands.rs`.

use std::collections::HashSet;
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, AppContext, AsyncApp, WeakEntity};
use serde_json::Value;
use xm_agents::{LeaveOut, Reached};
use xm_project::RealFolder;

use super::AgentChat;
use super::connectors::{Look, NotGiven, WhyNotGiven};
use super::project_servers::{AskedServers, OfProject, question};
use crate::agents::quoted;
use crate::connector_import::{FoundServer, PROJECT_FILE, names_for_agent, read_as_agent};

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

    /// The servers that the agent will start by itself, to be asked about. It waits for the disk.
    ///
    /// # Errors
    /// Why there can be no chat.
    fn started_by_it(&self) -> Result<Vec<OfProject>, String> {
        let mut all = Vec::new();
        for folder in self.read_folders() {
            let found = read_as_agent(&folder).map_err(|why| self.not_read(&folder, &why))?;
            for one in found {
                all.push(self.shown_whole(one, &folder)?);
            }
        }
        Ok(all)
    }

    fn shown_whole(&self, mut found: FoundServer, folder: &Path) -> Result<OfProject, String> {
        let name = quoted(&found.name);
        let cannot = |why: &str| {
            let file = self.file_in(folder);
            let why = format!("the server {name} in {file} cannot be shown to you whole: {why}");
            self.no_chat(&why)
        };
        let its = std::mem::replace(&mut found.server, Err(String::new()));
        let its = its.map_err(|why| cannot(&why))?;
        if let Some(why) = its.why_unseen() {
            return Err(cannot(&why));
        }
        let others = found.others(&its).map_err(|why| cannot(&why))?;
        // The agent looks for the program itself, and may find one where xmide does not.
        let server = self.find(String::new(), its.connector.clone()).ok();
        let server = server.map(|it| it.server);
        let program = match server.as_ref().map(|it| &it.reached) {
            Some(Reached::Program { command, .. }) => command.clone(),
            _ => String::new(),
        };
        let real = RealFolder::of(&self.folder).map_err(|it| cannot(&it.to_string()))?;
        let is_above = folder != self.folder && folder != real.path();
        let from = self.name_of(folder);
        let question = question(&its, &program, &from, Some((&self.agent_name, &others)))
            .ok_or_else(|| cannot("it is too long"))?;
        Ok(OfProject {
            folder: real,
            above: is_above.then(|| folder.to_path_buf()),
            name: its.connector.name,
            found,
            program,
            server,
            has_variables: !its.to_fill.is_empty() || !its.filled.is_empty(),
            is_by_itself: true,
            is_server: true,
            question: Some(question),
        })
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
        // Of one that takes none no version is told to leave out any.
        let is_too_old = !self.is_leaving_out && !self.takes_none;
        let update = rule.filter(|_| is_too_old).map(|it| {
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

impl AgentChat {
    /// Asks the user about each server that the agent will start by itself and that they did not say yes
    /// to, until the files have no other.
    ///
    /// # Errors
    /// Why there can be no chat.
    pub(super) async fn clear_started(
        chat: &WeakEntity<Self>,
        number: u64,
        look: &Arc<Look>,
        cx: &mut AsyncApp,
    ) -> Result<(), String> {
        if !matches!(look.reads(), Reads::All) {
            return Ok(());
        }
        let (hasher, mut passed) = (RandomState::new(), HashSet::new());
        loop {
            let its = look.clone();
            let mut all = cx
                .background_spawn(async move { its.started_by_it() })
                .await?;
            let key = |it: &OfProject| hasher.hash_one((it.kept_as(), it.whole()));
            all.retain(|it| !passed.contains(&key(it)));
            if all.is_empty() {
                return Ok(());
            }
            let (given, refused) = Self::ask_about(chat, number, &look.accepted, all, cx).await;
            if let Some(NotGiven { name, why }) = refused.into_iter().next() {
                let name = quoted(&name.unwrap_or_default());
                return Err(look.no_chat(&match why {
                    WhyNotGiven::Refused => format!(
                        "you said no to the server {name}, which it starts by itself from the \
                         {PROJECT_FILE} of this project"
                    ),
                    _ => format!(
                        "you were asked about the server {name}, which it starts by itself from the \
                         {PROJECT_FILE} of this project, and did not answer"
                    ),
                }));
            }
            passed.extend(given.iter().map(key));
        }
    }
}
