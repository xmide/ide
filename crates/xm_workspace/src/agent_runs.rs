//! What an agent can have run (decision-127): the run configurations of the folder it works in, with
//! tools of xmide in a set of its own, which is off until the user switches it on.
//!
//! The user is asked before one is started (`agent_deed.rs`), and what they were shown is what is
//! started, also after what runs before it, whatever the file says by then. Where a folder really is
//! is asked for with each call. It is a run as any other (`running.rs`): it is where they all are,
//! with the agent that it is for, and the user can stop it.
//!
//! It is for that chat. No other agent is told what it prints or can stop it, and the agent can do
//! neither with what the user started. It ends when the session that asked for it is stopped, and
//! with the chat ([`ForAgent::until`]), as what was asked for by then is wanted by nobody.
//!
//! Only what is started in the folder of the agent, on this machine, is listed.

use std::path::{Path, PathBuf};

use async_channel::Receiver;
use gpui::{App, Context, EntityId, SharedString, Task};
use serde_json::{Map, Value, json};
use xm_agents::{Tool, ToolRequest, ToolSet};

use crate::agent_deed::{Acts, Deed, Step, command_of};
use crate::agent_problems::{room_of, that_fit, written};
use crate::agent_tools::{LentSet, is_in};
use crate::agents::shown_name;
use crate::run_before::ThenDo;
use crate::running::Whose;
use crate::user_run_configurations::USER_RUN_OWNER;
use crate::{RunConfiguration, RunConfigurations, RunStatus, Workspace};

pub(crate) const RUNS: &str = "xmide-runs";
const LIST: &str = "run_configurations";
const START: &str = "start_run";
const STOP: &str = "stop_run";

/// How many letters an answer has at most: a model reads each.
const MOST_LETTERS: usize = 12_000;

const ELSEWHERE: &str = "The folder that is open in xmide is on another machine than you, so nothing \
    can be run for you.";
const GOES: &str = "It is running already. If `for_you` is false in run_configurations, the user started \
    it: do not start it in another way, and ask them.";
const ITS: &str = "Wait for its end. If `for_you` is false in run_configurations, the user started it: \
    ask them.";
const NO_FOLDER: &str = "A folder that it is started in is not there, or leads out of the one you work \
    in, so it is not started for you.";
const NOT_YOURS: &str = "Nothing with this id was started for you in this chat, so you cannot \
    stop it: ask the user.";

/// The chat of an agent: whose panel it is in, and its number there.
pub(crate) type ChatId = (EntityId, u64);

/// The agent that something is run for.
#[derive(Clone)]
pub(crate) struct ForAgent {
    pub name: SharedString,
    pub chat: ChatId,
    /// Is closed when what was started is to end. Nothing comes.
    pub until: Receiver<()>,
}

pub(crate) fn runs_set() -> LentSet {
    let id = json!({"type": "string", "description": "The `id` of one in run_configurations."});
    let tool = |name: &str, title: &str, description: &str, properties: Value, only_reads| {
        let needed: Vec<_> = properties.get("id").map(|_| "id").into_iter().collect();
        Tool {
            name: name.into(),
            title: title.into(),
            description: description.into(),
            input: json!({"type": "object", "additionalProperties": false,
                "properties": properties, "required": needed}),
            only_reads,
        }
    };
    let list = "Lists what the user can run in the folder you work in, as JSON: {\"configurations\": \
        [{\"id\", \"name\", \"command\", \"folder\", \"before\", \"state\", \"for_you\"}], \
        \"left_out\"}. Those in `before` are run first. `state` is there once it was started, and \
        `for_you` says whether you had it started. `left_out` is how many more there are.";
    let start = "Starts one of run_configurations, in the editor of the user, outside of any sandbox \
        of yours. The user is asked first, and can take a while. It gets no input. This answers as soon \
        as it is started. It ends with this chat, or when the \
        user stops you.";
    let stop = "Stops one that you had started, with what it started itself.";
    LentSet {
        set: ToolSet {
            name: RUNS.into(),
            tools: vec![
                tool(LIST, "What can be run", list, json!({}), true),
                tool(START, "Start a run", start, json!({"id": id}), false),
                tool(STOP, "Stop a run", stop, json!({"id": id}), false),
            ],
        },
        title: "Runs",
        what: "The agent can see what can be run in its folder and with what command, and ask to start \
            it, as a server or the tests. You are asked before, and it then runs as if you had started \
            it, with all that you can do. The agent can stop it.",
        starts_on: false,
        acts: Some(Acts {
            tools: &[START],
            folders: |this, asked, cx| this.folders_of_run(asked, cx),
            plan: |this, asked, cx| this.plan_run(asked, cx),
            act: |this, deed, agent, cx| Task::ready(this.start_for(deed, agent, cx)),
        }),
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

/// What was shown, to be run as it is.
fn configuration(step: &Step) -> RunConfiguration {
    RunConfiguration {
        id: step.place.id.clone(),
        label: step.name.clone(),
        program: step.program.clone(),
        args: step.args.clone(),
        cwd: Some(step.folder.clone()),
        env: step.variables.clone(),
        debug: None,
    }
}

fn id_in(arguments: &Map<String, Value>) -> Result<&str, String> {
    let id = arguments.get("id").and_then(Value::as_str);
    id.ok_or_else(|| "The argument \"id\" is missing or not a text.".into())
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

    fn offered(&self, folder: &Path, id: &str, cx: &App) -> Result<Offered, String> {
        let mut all = self.offered_in(folder, cx)?.into_iter();
        all.find(|it| self.id_of(&it.place()) == id)
            .ok_or_else(|| "There is nothing with this id to run in the folder you work in.".into())
    }

    fn is_going(&self, Place { owner, root, id }: &Place) -> bool {
        let status = self.run_status(owner, root, id);
        status.is_some_and(RunStatus::is_going)
    }

    /// The agent that the last run of a configuration is for, also while it waits for another.
    fn agent_of(&self, Place { owner, root, id }: &Place) -> Option<&ForAgent> {
        if self.waits_to_run(owner, root, id) {
            let mut waiting = self.waits_for_agent();
            return waiting.find(|it| (it.1, it.2) == (root, id)).map(|it| it.0);
        }
        self.run_of(owner, root, id)?.agent()
    }

    /// The same, by its name.
    pub(crate) fn run_agent(&self, owner: &str, root: &Path, id: &str) -> Option<SharedString> {
        let (owner, root, id) = (owner.to_owned(), root.to_owned(), id.to_owned());
        let agent = self.agent_of(&Place { owner, root, id })?;
        Some(shown_name(&agent.name).into())
    }

    fn is_for(&self, place: &Place, chat: ChatId) -> bool {
        self.agent_of(place).is_some_and(|it| it.chat == chat)
    }

    /// Where the disk is asked for before [`Self::plan_run`].
    fn folders_of_run(&self, asked: &ToolRequest, cx: &App) -> Vec<PathBuf> {
        let id = id_in(&asked.arguments);
        let offered = id.and_then(|id| self.offered(&asked.folder, id, cx));
        let folders = |it: Offered| {
            let all = it.all.iter().map(|its| it.folder_of(its).to_owned());
            all.collect()
        };
        offered.map(folders).unwrap_or_default()
    }

    fn plan_run(&self, asked: &ToolRequest, cx: &App) -> Result<Vec<Step>, String> {
        let offered = self.offered(&asked.folder, id_in(&asked.arguments)?, cx)?;
        if self.is_going(&offered.place()) {
            return Err(GOES.into());
        }
        // It would end there, after a question for nothing.
        let mut before = offered.all.iter().map(|it| offered.place_of(it));
        if let Some(goes) = before.find(|it| self.is_going(it)) {
            let id = self.id_of(&goes);
            return Err(format!(
                "{id}, which runs before it, is running already. {ITS}"
            ));
        }
        let step = |it: &RunConfiguration| {
            let real = self.real_folders.get(offered.folder_of(it));
            let real = real.and_then(Option::as_ref);
            let real = real.filter(|real| is_in(&asked.folder, real));
            Ok(Step {
                place: offered.place_of(it),
                kind: "The run configuration",
                name: it.label.clone(),
                program: it.program.clone(),
                args: it.args.clone(),
                folder: real.ok_or(NO_FOLDER)?.clone(),
                variables: it.env.clone(),
            })
        };
        offered.all.iter().map(step).collect()
    }

    /// Starts what the user said yes to, and nothing else: what is said of it now does not count.
    fn start_for(
        &mut self,
        deed: &Deed,
        agent: &ForAgent,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let step = deed.steps.last().ok_or(NOT_YOURS)?;
        let place = &step.place;
        if self.is_going(place) {
            // Two calls for one thing: the second has the same run.
            return match self.is_for(place, agent.chat) {
                true => Ok(written(&self.state_of(place))),
                false => Err(GOES.into()),
            };
        }
        let Place { owner, root, id } = place;
        // What it was before does not count for this start, which may not get to it.
        if self.is_for(place, agent.chat) {
            self.forget_run(owner, root, id, cx);
        }
        let all = deed.steps.iter().map(configuration).collect();
        let then = ThenDo::RunFor(agent.clone(), all);
        if self.start_before(owner, root, id, then, cx).is_none() {
            let whose = Whose::Agent(agent.clone());
            self.start_this(owner, root, configuration(step), whose, cx);
        }
        match self.is_going(place) {
            true => Ok(written(&self.state_of(place))),
            // The first of them is what could not be started, or it itself.
            false => {
                let first = self.state_of(&deed.steps[0].place);
                Err(format!("It was not started: {}", written(&first)))
            }
        }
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

    /// Answers one of the tools that ask nobody.
    pub(crate) fn answer_about_runs(
        &mut self,
        asked: &ToolRequest,
        chat: ChatId,
        cx: &App,
    ) -> Result<String, String> {
        if asked.tool == LIST {
            return self.list_runs(&asked.folder, chat, cx);
        }
        let id = id_in(&asked.arguments)?.to_owned();
        let place = self.own_run(&id, chat).ok_or(NOT_YOURS)?;
        match &*asked.tool {
            STOP => {
                self.stop_run(&place.owner, &place.root, &place.id);
                Ok(written(&self.state_of(&place)))
            }
            _ => Err("xmide does not have this tool any more.".into()),
        }
    }

    fn list_runs(&self, folder: &Path, chat: ChatId, cx: &App) -> Result<String, String> {
        let offered = self.offered_in(folder, cx)?;
        let listed = offered.iter().map(|offered| {
            let place = offered.place();
            let mut said = self.state_of(&place);
            if said.get("state").is_some() {
                said["for_you"] = self.is_for(&place, chat).into();
            }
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

    /// What an agent calls `id`, if it had it started in this chat: also when it is no longer
    /// something to run.
    fn own_run(&self, id: &str, chat: ChatId) -> Option<Place> {
        let place = |owner: &str, root: &Path, id: &str| Place {
            owner: owner.into(),
            root: root.into(),
            id: id.into(),
        };
        let runs = self.runs().map(|it| place(&it.owner, &it.root, &it.id));
        let waiting = self.waits_for_agent();
        let waiting = waiting.map(|it| place(USER_RUN_OWNER, it.1, it.2));
        let mut all = waiting.chain(runs);
        all.find(|it| self.id_of(it) == id && self.is_for(it, chat))
    }
}

#[cfg(all(test, unix))]
mod tests;
