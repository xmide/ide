//! What an agent can have run (decision-127): the run configurations of the folder it works in, with
//! a tool of xmide in a set of its own, which is off until the user switches it on.
//!
//! Only what is started in the folder of the agent, on this machine, is listed.

use std::path::{Path, PathBuf};

use gpui::App;
use serde_json::{Value, json};
use xm_agents::{Tool, ToolSet};

use crate::agent_deed::command_of;
use crate::agent_problems::{room_of, that_fit, written};
use crate::agent_tools::{LentSet, is_in};
use crate::{RunConfiguration, RunConfigurations, RunStatus, Workspace};

pub(crate) const RUNS: &str = "xmide-runs";
const LIST: &str = "run_configurations";

/// How many letters an answer has at most: a model reads each.
const MOST_LETTERS: usize = 12_000;

const ELSEWHERE: &str = "The folder that is open in xmide is on another machine than you, so nothing \
    can be run for you.";

pub(crate) fn runs_set() -> LentSet {
    let list = "Lists what the user can run in the folder you work in, as JSON: {\"configurations\": \
        [{\"id\", \"name\", \"command\", \"folder\", \"before\", \"state\"}], \
        \"left_out\"}. Those in `before` are run first. `state` is there once it was started. \
        `left_out` is how many more there are.";
    LentSet {
        set: ToolSet {
            name: RUNS.into(),
            tools: vec![Tool {
                name: LIST.into(),
                title: "What can be run".into(),
                description: list.into(),
                input: json!({"type": "object", "additionalProperties": false}),
                only_reads: true,
            }],
        },
        title: "Runs",
        what: "The agent can see what can be run in its folder, with what command, and how it stands.",
        starts_on: false,
        acts: None,
    }
}

/// Which run configuration: who found it, its root and its id there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub owner: String,
    pub root: PathBuf,
    pub id: String,
}

/// One that an agent can have run.
struct Offered {
    owner: String,
    root: PathBuf,
    /// Those that run before it, in order, and last itself.
    all: Vec<RunConfiguration>,
}

impl Offered {
    fn place(&self) -> Place {
        self.place_of(&self.all[self.all.len() - 1])
    }

    fn place_of(&self, it: &RunConfiguration) -> Place {
        Place {
            owner: self.owner.clone(),
            root: self.root.clone(),
            id: it.id.clone(),
        }
    }

    fn folder_of<'a>(&'a self, it: &'a RunConfiguration) -> &'a Path {
        it.cwd.as_deref().unwrap_or(&self.root)
    }
}

impl Workspace {
    /// How a configuration is called to an agent.
    fn id_of(&self, Place { owner, root, id }: &Place) -> String {
        let folder = self.project().map(|it| it.entry(it.root()).path());
        let root = folder.and_then(|it| root.strip_prefix(it).ok());
        let root = root.unwrap_or(Path::new("")).display();
        format!("{owner}:{root}:{id}")
    }

    /// What an agent that works in `folder` can have run: what is started there and nowhere else.
    fn offered_in(&self, folder: &Path, cx: &App) -> Result<Vec<Offered>, String> {
        if self.machine().is_some() {
            return Err(ELSEWHERE.into());
        }
        let Some(known) = cx.try_global::<RunConfigurations>() else {
            return Ok(Vec::new());
        };
        let mut offered = Vec::new();
        for (owner, root) in self.run_roots() {
            let said = known.of(owner, root).unwrap_or_default();
            for it in said {
                let before = self.runs_before(owner, root, &it.id);
                let before = before.iter().map(|id| said.iter().find(|it| it.id == *id));
                let all: Option<Vec<_>> =
                    before.chain([Some(it)]).map(Option::<&_>::cloned).collect();
                let is_there = |it: &RunConfiguration| {
                    !it.program.is_empty() && is_in(folder, it.cwd.as_deref().unwrap_or(root))
                };
                let all = all.filter(|all| is_in(folder, root) && all.iter().all(is_there));
                offered.extend(all.map(|all| Offered {
                    owner: owner.into(),
                    root: root.into(),
                    all,
                }));
            }
        }
        Ok(offered)
    }

    /// How the last run of a configuration stands.
    fn state_of(&self, place: &Place) -> Value {
        let Place { owner, root, id } = place;
        let mut said = json!({"id": self.id_of(place)});
        if self.waits_to_run(owner, root, id) {
            said["state"] = "waits for another to end".into();
            return said;
        }
        said["state"] = match self.run_status_alone(owner, root, id) {
            None => return said,
            Some(RunStatus::Running) => "running",
            Some(RunStatus::Stopping) => "stopping",
            Some(RunStatus::Stopped) => "stopped",
            Some(RunStatus::Exited(code)) => {
                said["exit_code"] = json!(code);
                "ended"
            }
            Some(RunStatus::Failed(why)) => {
                said["why"] = json!(why);
                "could not be started"
            }
        }
        .into();
        said
    }

    pub(crate) fn list_runs(&self, folder: &Path, cx: &App) -> Result<String, String> {
        let offered = self.offered_in(folder, cx)?;
        let listed = offered.iter().map(|offered| {
            let place = offered.place();
            let mut said = self.state_of(&place);
            let [before @ .., it] = &offered.all[..] else {
                return said;
            };
            said["name"] = json!(it.label);
            said["command"] = json!(command_of(&it.program, &it.args));
            let at = offered.folder_of(it);
            let at = at.strip_prefix(folder).unwrap_or(at);
            said["folder"] = json!(at.to_string_lossy());
            let id = |it| self.id_of(&offered.place_of(it));
            said["before"] = before.iter().map(id).collect();
            said
        });
        let answer = |listed: Vec<Value>| {
            let left_out = offered.len() - listed.len();
            json!({"left_out": left_out, "configurations": listed})
        };
        let room = MOST_LETTERS.saturating_sub(room_of(&answer(Vec::new())));
        Ok(written(&answer(that_fit(listed, room))))
    }
}

#[cfg(all(test, unix))]
mod tests;
