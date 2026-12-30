//! Running what can be run: the programs of run configurations, started by the workspace.
//!
//! A run configuration (see `run_configurations.rs`) names a program; the workspace starts
//! it (`xm_run`) in the configuration's folder, shows what it prints in an output channel
//! of its own, `Run: <label>`, and knows how it stands: running, or how it ended. Several
//! can run at once, each configuration once. They are the window's: all are stopped when
//! another folder is opened or the window closes. One that an agent had started ends with its
//! chat too (`agent_runs.rs`).

use std::path::{Path, PathBuf};

use async_channel::{Receiver, Sender};
use gpui::{App, AppContext as _, Context, SharedString, Task};
use xm_run::{RunEvent, RunSpec, Running};

use crate::agent_runs::ForAgent;
use crate::agents::shown_name;
use crate::problem_patterns::OutputReader;
use crate::run_before::ThenDo;
use crate::{
    Notification, NotificationLevel, OutputChannels, RunConfiguration, RunConfigurations,
    Workspace, notify,
};

/// How many pieces of what a program prints (`xm_run`) wait to be read at most.
const MOST_NEWS: usize = 64;

/// How a run stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    /// The user stopped it, and its end is not known yet.
    Stopping,
    /// It ended by itself: with this exit code, or without one (a signal).
    Exited(Option<i32>),
    /// The user stopped it.
    Stopped,
    /// It could not be started, for this reason.
    Failed(String),
}

impl RunStatus {
    /// Whether the program is there, also if it is being stopped.
    pub(crate) fn is_going(&self) -> bool {
        matches!(self, Self::Running | Self::Stopping)
    }
}

/// A run of a configuration, the last of it: going on, or over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunState {
    /// Who found the configuration, the root it is of, and its id there.
    pub owner: String,
    pub root: PathBuf,
    pub id: String,
    pub label: String,
    pub status: RunStatus,
}

/// Who had a run started.
pub(crate) enum Whose {
    User,
    /// It builds what is to be debugged, and is of no configuration (see `debug_builds.rs`).
    Build,
    Agent(ForAgent),
}

pub(crate) struct Run {
    state: RunState,
    channel: SharedString,
    whose: Whose,
    /// Which start of the workspace it is: what a program reports is for its own.
    serial: u64,
    /// It is started again when it has ended.
    again: bool,
    /// The program, while it runs. Dropped, it is killed.
    process: Option<Running>,
    /// The end of what it printed that is not a whole character yet.
    pending: Vec<u8>,
    /// Whether what it printed last did not end its line.
    midline: bool,
    /// Finds the problems in what it prints, and the folder it runs in, from which it may
    /// name their files.
    reader: OutputReader,
    folder: PathBuf,
    /// The names and the values of its variables.
    env: Vec<(String, String)>,
    _news: Option<Task<()>>,
    /// Is closed when it has ended, by dropping the other.
    over: Receiver<()>,
    goes: Option<Sender<()>>,
    /// Ends it with the chat of the agent it is for.
    _until: Option<Task<()>>,
}

impl Run {
    pub(crate) fn channel(&self) -> &str {
        &self.channel
    }

    pub(crate) fn env(&self) -> &[(String, String)] {
        &self.env
    }

    /// The agent that had it started.
    pub(crate) fn agent(&self) -> Option<&ForAgent> {
        match &self.whose {
            Whose::Agent(agent) => Some(agent),
            Whose::User | Whose::Build => None,
        }
    }

    fn is(&self, owner: &str, root: &Path, id: &str) -> bool {
        self.state.owner == owner && self.state.root == root && self.state.id == id
    }

    /// Whether it is the start `serial`.
    pub(crate) fn is_start(&self, serial: u64) -> bool {
        self.serial == serial
    }

    /// Has its program ended, if it goes. Whether it does.
    fn stop(&mut self) -> bool {
        let Some(process) = &self.process else {
            return false;
        };
        (self.state.status, self.again) = (RunStatus::Stopping, false);
        process.kill();
        true
    }

    fn print(&mut self, text: &str, cx: &mut Context<Workspace>) {
        if let Some(last) = text.chars().last() {
            self.midline = last != '\n';
            cx.default_global::<OutputChannels>()
                .append(&self.channel, text);
        }
    }

    /// A line of the IDE's own, after what the program printed.
    fn say(&mut self, line: &str, cx: &mut Context<Workspace>) {
        let start = if self.midline { "\n" } else { "" };
        self.print(&format!("{start}{line}\n"), cx);
    }
}

impl Workspace {
    /// The runs of this window: one for each configuration that was started, the last.
    pub fn runs(&self) -> impl Iterator<Item = &RunState> {
        self.runs.iter().map(|run| &run.state)
    }

    /// How the last run of a configuration stands, if it was started.
    pub fn run_status(&self, owner: &str, root: &Path, id: &str) -> Option<&RunStatus> {
        // One that waits for what runs before it is on its way.
        static WAITING: RunStatus = RunStatus::Running;
        if self.waits_to_run(owner, root, id) {
            return Some(&WAITING);
        }
        self.run_status_alone(owner, root, id)
    }

    /// How the last run of the program of a configuration stands, whatever runs before it.
    pub(crate) fn run_status_alone(
        &self,
        owner: &str,
        root: &Path,
        id: &str,
    ) -> Option<&RunStatus> {
        let mut runs = self.runs.iter();
        let run = runs.find(|run| run.is(owner, root, id))?;
        Some(&run.state.status)
    }

    /// How each run goes, and the agent that it is for.
    pub(crate) fn all_runs(&self) -> impl Iterator<Item = (&RunStatus, Option<&ForAgent>)> {
        self.runs.iter().map(|it| (&it.state.status, it.agent()))
    }

    /// The last run of a configuration, if it was started.
    pub(crate) fn run_of(&self, owner: &str, root: &Path, id: &str) -> Option<&Run> {
        self.runs.iter().find(|run| run.is(owner, root, id))
    }

    /// Is closed when the run of a configuration that goes has ended, or the one that it waits for.
    pub(crate) fn end_of_run(&self, owner: &str, root: &Path, id: &str) -> Option<Receiver<()>> {
        let id = match self.waits_to_run(owner, root, id) {
            true => {
                self.waits_for_agent()
                    .find(|it| (it.1, it.2) == (root, id))?
                    .3
            }
            false => id,
        };
        Some(self.run_of(owner, root, id)?.over.clone())
    }

    /// The chat of the agent that this start was for is stopped or over: it ends too, and the user
    /// is told.
    fn end_with_chat(&mut self, serial: u64, cx: &mut Context<Self>) {
        let run = self.runs.iter_mut().find(|run| run.serial == serial);
        let Some(run) = run.filter(|run| run.state.status == RunStatus::Running) else {
            return;
        };
        run.stop();
        let agent = run.agent().map(|it| shown_name(&it.name));
        let text = format!(
            "{} was stopped: {} had it started, and was stopped or its chat is over.",
            run.state.label,
            agent.unwrap_or_default()
        );
        notify(Notification::new(NotificationLevel::Info, "Run", text), cx);
        cx.notify();
    }

    /// Starts the configuration `id` that `owner` found in `root`: its program, in its
    /// folder, printing to its output channel, which is emptied first. Whether it was:
    /// not if there is no such configuration, or it is already running. What it says runs
    /// before it is started first, and it follows (see `run_before.rs`).
    pub fn start_run(
        &mut self,
        owner: &str,
        root: &Path,
        id: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let status = self.run_status_alone(owner, root, id);
        if status.is_some_and(RunStatus::is_going) {
            return false;
        }
        let waits = self.start_before(owner, root, id, ThenDo::Run, cx);
        waits.unwrap_or_else(|| self.start_run_alone(owner, root, id, cx))
    }

    /// [`Self::start_run`], without what runs before it.
    pub(crate) fn start_run_alone(
        &mut self,
        owner: &str,
        root: &Path,
        id: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let all = cx.try_global::<RunConfigurations>();
        let found = all.and_then(|all| all.of(owner, root));
        let found = found.and_then(|all| all.iter().find(|it| it.id == id));
        let Some(configuration) = found.cloned() else {
            return false;
        };
        self.start_this(owner, root, configuration, Whose::User, cx)
    }

    /// Starts `configuration` as it is, whatever is said of it now. Whether it was: not if it is
    /// already running.
    pub(crate) fn start_this(
        &mut self,
        owner: &str,
        root: &Path,
        configuration: RunConfiguration,
        whose: Whose,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = &configuration.id;
        let last = self.runs.iter().position(|run| run.is(owner, root, id));
        if let Some(last) = last {
            if self.runs[last].state.status.is_going() {
                return false;
            }
            self.runs.remove(last);
        }
        self.start(owner, root, configuration, whose, cx);
        true
    }

    /// Stops the run of a configuration, with the processes its program started. Its
    /// status follows when it has ended. Whether it was running.
    pub fn stop_run(&mut self, owner: &str, root: &Path, id: &str) -> bool {
        if self.stop_before(owner, root, id) {
            return true;
        }
        let mut runs = self.runs.iter_mut();
        runs.find(|run| run.is(owner, root, id))
            .is_some_and(Run::stop)
    }

    /// Starts a configuration again, stopping its run first if it is going: one of another
    /// machine is started again when it has ended there. Whether it was, or will be: not if there
    /// is no such configuration.
    pub fn restart_run(
        &mut self,
        owner: &str,
        root: &Path,
        id: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut runs = self.runs.iter_mut();
        let run = runs.find(|run| run.is(owner, root, id));
        let takes_time = |run: &Run| {
            let process = run.process.as_ref();
            process.is_some_and(Running::takes_time_to_kill)
        };
        if let Some(run) = run.filter(|run| takes_time(run)) {
            run.stop();
            run.again = true;
            cx.notify();
            return true;
        }
        // Dropped, the program is killed; what it still reports is for no run.
        self.forget_run(owner, root, id, cx);
        let started = self.start_run(owner, root, id, cx);
        cx.notify();
        started
    }

    /// Takes the run of a configuration off the list. If it goes, its program is killed.
    pub(crate) fn forget_run(
        &mut self,
        owner: &str,
        root: &Path,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        self.stop_before(owner, root, id);
        self.runs.retain(|run| !run.is(owner, root, id));
        self.end_agents_after(owner, root, id, cx);
    }

    /// Run Last: what was started last in this window is started again, its run ended
    /// first if it still goes. Whether it was: not if nothing was started since the
    /// folder was opened, or it can no longer be run.
    pub fn run_last(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(last) = self.last_run(cx) else {
            return false;
        };
        self.restart_run(&last.owner, &last.root, &last.id, cx)
    }

    /// What Run Last would start, if there is something.
    pub(crate) fn last_run(&self, cx: &App) -> Option<RunState> {
        // The runs are in the order they were started.
        let runs = self.runs.iter().rev();
        let mut runs = runs.filter(|run| matches!(run.whose, Whose::User));
        let last = runs.next()?.state.clone();
        let all = cx.try_global::<RunConfigurations>()?;
        let said = all.of(&last.owner, &last.root)?;
        said.iter().any(|it| it.id == last.id).then_some(last)
    }

    /// Whether Run: Stop has something to stop.
    pub(crate) fn is_anything_running(&self) -> bool {
        self.runs.iter().any(|run| run.process.is_some())
    }

    /// Run: Stop: of what is running, what was started last is stopped. Whether
    /// something was running. One that is being stopped is, and is not started again: a second
    /// press never ends the one before it.
    pub fn stop_last_run(&mut self) -> bool {
        let mut runs = self.runs.iter_mut().rev();
        runs.find(|run| run.process.is_some())
            .is_some_and(Run::stop)
    }

    fn start(
        &mut self,
        owner: &str,
        root: &Path,
        configuration: RunConfiguration,
        whose: Whose,
        cx: &mut Context<Self>,
    ) {
        let until = match &whose {
            Whose::Agent(agent) => Some(agent.until.clone()),
            Whose::User | Whose::Build => None,
        };
        let Some((serial, news)) = self.launch(owner, root, configuration, whose, cx) else {
            return;
        };
        let until = until.map(|until| {
            cx.spawn(async move |this, cx| {
                // Nothing comes: it is closed.
                let _ = until.recv().await;
                let _ = this.update(cx, |this, cx| this.end_with_chat(serial, cx));
            })
        });
        if let Some(run) = self.runs.iter_mut().find(|run| run.serial == serial) {
            run._until = until;
        }
        let news = cx.spawn(async move |workspace, cx| {
            while let Ok(event) = news.recv().await {
                let told = workspace.update(cx, |workspace, cx| {
                    workspace.run_event(serial, event, cx);
                });
                if told.is_err() {
                    break;
                }
                // Behind what waits for this thread, as a frame or a click on Stop: a program can
                // print without end.
                cx.background_spawn(async {}).await;
            }
        });
        self.follow_run(serial, news);
    }

    /// Keeps the task that hands the start `serial` what its program reports.
    pub(crate) fn follow_run(&mut self, serial: u64, news: Task<()>) {
        if let Some(run) = self.runs.iter_mut().find(|run| run.serial == serial) {
            run._news = Some(news);
        }
    }

    /// Starts the program of a configuration and lists its run. Which start it is and what
    /// the program reports, for [`Self::run_event`]; `None` if it could not be started,
    /// which its run says.
    pub(crate) fn launch(
        &mut self,
        owner: &str,
        root: &Path,
        configuration: RunConfiguration,
        whose: Whose,
        cx: &mut Context<Self>,
    ) -> Option<(u64, Receiver<RunEvent>)> {
        // On another machine it runs there, which needs a connection.
        let elsewhere = self.machine.is_some();
        let unreachable = elsewhere && !self.runs_there();
        if unreachable && self.tell_not_here("Running a program", cx) {
            return None;
        }
        let RunConfiguration {
            id,
            label,
            program,
            args,
            cwd,
            env,
            debug: _,
        } = configuration;
        let channel = format!("run:{}:{owner}:{}:{id}", cx.entity_id(), root.display());
        let channel = SharedString::from(channel);
        let channels = cx.default_global::<OutputChannels>();
        let title = match &whose {
            Whose::Build => label.clone(),
            Whose::User => format!("Run: {label}"),
            Whose::Agent(agent) => format!("Run: {label} (for {})", shown_name(&agent.name)),
        };
        channels.open(channel.clone(), title);
        channels.clear(&channel);
        // The user sees that something happens, and what a short program printed. What an agent
        // starts takes the place of nothing that they look at.
        if !matches!(whose, Whose::Agent(_)) {
            self.show_output(channel.clone(), cx);
        }

        let cwd = cwd.unwrap_or_else(|| root.to_path_buf());
        self.runs_started += 1;
        let (goes, over) = async_channel::bounded(1);
        let serial = self.runs_started;
        let mut run = Run {
            state: RunState {
                owner: owner.into(),
                root: root.into(),
                id,
                label,
                status: RunStatus::Running,
            },
            channel,
            whose,
            serial,
            again: false,
            process: None,
            pending: Vec::new(),
            midline: false,
            reader: self.output_reader(&cwd, cx),
            folder: cwd.clone(),
            env: env.clone(),
            over,
            goes: Some(goes),
            _news: None,
            _until: None,
        };
        // What is run, as the user would type it.
        let mut command = vec![program.clone()];
        command.extend(args.iter().cloned());
        run.say(&format!("> {}", command.join(" ")), cx);

        let spec = RunSpec {
            program,
            args,
            cwd,
            env,
        };
        // The program reports on threads of its own, which cannot touch the workspace. One that
        // prints faster than it is read waits, and does not fill the memory.
        let (sender, news) = async_channel::bounded(MOST_NEWS);
        let report = move |event| {
            let _ = sender.send_blocking(event);
        };
        let started = match elsewhere {
            true => Running::start_through(&*self.programs(), &spec, report),
            false => Running::start(&spec, report),
        };
        let launched = match started {
            Ok(process) => {
                run.process = Some(process);
                Some((serial, news))
            }
            Err(error) => {
                run.say(&format!("Could not start it: {}.", error.reason), cx);
                run.state.status = RunStatus::Failed(error.reason);
                run.goes = None;
                None
            }
        };
        self.runs.push(run);
        // Those of its last run are gone.
        self.sync_run_problems(cx);
        cx.notify();
        launched
    }

    /// The program of the start `serial` printed something, or ended.
    pub(crate) fn run_event(&mut self, serial: u64, event: RunEvent, cx: &mut Context<Self>) {
        let mut runs = self.runs.iter_mut();
        let Some(run) = runs.find(|run| run.serial == serial) else {
            return;
        };
        let (mut ended, mut again) = (None, false);
        let written = match event {
            RunEvent::Output(bytes) => {
                // A character cut in two is shown once it is whole.
                run.pending.extend(bytes);
                let whole = match std::str::from_utf8(&run.pending) {
                    Err(error) if error.error_len().is_none() => error.valid_up_to(),
                    _ => run.pending.len(),
                };
                let text = String::from_utf8_lossy(&run.pending[..whole]).into_owned();
                run.pending.drain(..whole);
                run.print(&text, cx);
                run.reader.read(&text)
            }
            RunEvent::Exited(code) => {
                let rest = std::mem::take(&mut run.pending);
                let rest = String::from_utf8_lossy(&rest);
                run.print(&rest, cx);
                let mut written = run.reader.read(&rest);
                written.extend(run.reader.end_line());
                run.process = None;
                let (status, line) = match code {
                    _ if run.state.status == RunStatus::Stopping => {
                        (RunStatus::Stopped, "Stopped.".to_string())
                    }
                    Some(code) => (
                        RunStatus::Exited(Some(code)),
                        format!("Exited with code {code}."),
                    ),
                    None => (
                        RunStatus::Exited(None),
                        "Ended without an exit code.".to_string(),
                    ),
                };
                (run.state.status, again) = (status, run.again);
                run.goes = None;
                run.say(&line, cx);
                cx.notify();
                ended = Some(run.state.clone());
                written
            }
        };
        let (folder, root) = (run.folder.clone(), run.state.root.clone());
        self.problems_written(serial, &folder, &root, written, cx);
        // What waited for it goes on.
        if let Some(run) = ended {
            // One that is started again has not ended for what waits for it.
            if !(again && self.start_run(&run.owner, &run.root, &run.id, cx)) {
                self.run_before_ended(&run.owner, &run.root, &run.id, &run.status, cx);
            }
        }
    }

    /// The application quits, which drops nothing: what runs is ended now, or it would outlive it.
    pub(crate) fn end_runs(&mut self) {
        self.runs.clear();
    }

    /// Another folder is opened, or the window closes: what runs is stopped, and what the
    /// runs printed goes with them.
    pub(crate) fn stop_runs(&mut self, cx: &mut Context<Self>) {
        self.run_chains.clear();
        let runs = std::mem::take(&mut self.runs);
        if runs.is_empty() {
            return;
        }
        let channels = cx.default_global::<OutputChannels>();
        for run in &runs {
            channels.remove(&run.channel);
        }
        self.sync_run_problems(cx);
    }
}
