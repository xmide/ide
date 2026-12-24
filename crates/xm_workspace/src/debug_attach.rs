//! Debug: Attach to Process. The processes that run on the machine of the folder are
//! listed, for the user to choose one, narrowed by what is typed of its name, and a
//! debugger is attached to it: one that says how its adapter is told the process
//! (decision-85), chosen by the user if several do.
//!
//! The session is an attach: stopping it lets go of the program, which goes on running
//! (see `xm_dap`). It is named after the program and the id of its process, so the same
//! process is not attached to twice with the same debugger.
//!
//! The processes are those `ps` lists, on this machine and on the one the window is
//! connected to; where there is no `ps` there is no list (see `platform.rs`).

use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{AppContext, Context, SharedString, Window};
use xm_process::Programs;
use xm_project::DebugSessionId;

use crate::debug_sessions::{DebugCandidate, DebugStart};
use crate::{
    CommandPalette, DebuggerRegistry, DeclaredDebugConfiguration, DeclaredDebugger, PaletteEvent,
    Workspace,
};

/// Lists the processes: each on a line with its id and the program it is of, then a line
/// of dashes, then each with its id and its whole command line.
const LIST: &str = "ps -axo pid=,comm= && echo ---- && ps -axo pid=,args=";

/// The most that is read of what the list prints.
const MOST_BYTES: u64 = 4 * 1024 * 1024;

/// A process that runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningProcess {
    pub id: u32,
    /// The name of its program, without its folder.
    pub name: String,
    /// What it was started with: its arguments, or its whole command line where the
    /// system does not say where they begin.
    pub started_with: String,
}

/// How much of what a process was started with is listed.
const MOST_SHOWN: usize = 80;

impl RunningProcess {
    /// As it is listed: its name and its id, in which what is typed is looked for, and the
    /// start of what it was started with.
    fn listed(&self) -> (String, String) {
        let mut shown: String = self.started_with.chars().take(MOST_SHOWN).collect();
        if shown.len() < self.started_with.len() {
            shown.push('\u{2026}');
        }
        (format!("{}  {}", self.name, self.id), shown)
    }
}

/// Reads what [`LIST`] printed: the processes, the last started first, as near as their
/// ids say.
pub(crate) fn read_processes(printed: &str) -> Vec<RunningProcess> {
    let numbered = |line: &str| {
        let (id, rest) = line.trim_start().split_once(char::is_whitespace)?;
        Some((id.parse::<u32>().ok()?, rest.trim().to_owned()))
    };
    let (programs, commands) = printed.split_once("----").unwrap_or((printed, ""));
    let commands: Vec<(u32, String)> = commands.lines().filter_map(numbered).collect();
    let process = |(id, program): (u32, String)| {
        // A program is named by its path where the system knows it.
        let name = program.rsplit('/').next().unwrap_or(&program).to_owned();
        let command = commands.iter().find(|(its, _)| *its == id);
        let command = command.map_or("", |(_, command)| command.as_str());
        // After the program, if the line begins with it as it is named here.
        let arguments = command.strip_prefix(program.as_str());
        let started_with = arguments.unwrap_or(command).trim().to_owned();
        let process = RunningProcess {
            id,
            name,
            started_with,
        };
        (!process.name.is_empty()).then_some(process)
    };
    let mut all: Vec<_> = programs
        .lines()
        .filter_map(numbered)
        .filter_map(process)
        .collect();
    all.sort_by_key(|it| std::cmp::Reverse(it.id));
    all
}

/// Runs [`LIST`] where `programs` are, and waits for what it prints.
fn list_processes(programs: &dyn Programs, folder: &std::path::Path) -> Result<String, String> {
    let args = ["-c".to_owned(), LIST.to_owned()];
    let started = programs.start("sh", &args, &[], folder);
    let (program, pipes) = started.map_err(|error| error.to_string())?;
    drop(pipes.stdin);
    let (errors, stderr) = (program.clone(), pipes.stderr);
    std::thread::spawn(move || errors.read_stderr(stderr, |_| {}));
    let mut printed = Vec::new();
    let read = pipes.stdout.take(MOST_BYTES).read_to_end(&mut printed);
    let exit = program.wait_for_exit();
    match (read, exit.code) {
        (Ok(_), Some(0)) => Ok(String::from_utf8_lossy(&printed).into_owned()),
        (Err(error), _) => Err(error.to_string()),
        (Ok(_), _) => Err(format!("ps {exit}")),
    }
}

impl Workspace {
    /// The debuggers that say how they are attached to a process.
    fn attaching_debuggers(cx: &gpui::App) -> Vec<DeclaredDebugger> {
        let registry = cx.try_global::<DebuggerRegistry>();
        let all = registry.map_or(&[][..], DebuggerRegistry::debuggers);
        all.iter()
            .filter(|it| it.attach.is_some())
            .cloned()
            .collect()
    }

    /// Debug: Attach to Process. Where it cannot be, the user is told why.
    pub fn attach_to_process(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.list_processes_to_attach(window, cx);
        self.say_debug_refusal(listed, cx);
    }

    fn list_processes_to_attach(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if Self::attaching_debuggers(cx).is_empty() {
            return Err("No installed debugger can be attached to a running program.".into());
        }
        if let Some(why) = self.not_connected() {
            return Err(why);
        }
        let elsewhere = self.machine().is_some();
        if !elsewhere && !crate::platform::LISTS_PROCESSES {
            return Err("The running programs cannot be listed on this system yet.".into());
        }
        let (programs, folder) = (self.programs(), self.attach_folder());
        let own = (!elsewhere).then(std::process::id);
        let list = cx.background_spawn(async move { list_processes(&*programs, &folder) });
        cx.spawn_in(window, async move |workspace, cx| {
            let listed = list.await;
            let _ = workspace.update_in(cx, |workspace, window, cx| match listed {
                Ok(printed) => {
                    let mut processes = read_processes(&printed);
                    processes.retain(|process| Some(process.id) != own);
                    workspace.pick_process(processes, window, cx);
                }
                Err(why) => {
                    let why = format!("The running programs could not be listed: {why}.");
                    workspace.say_debug_refusal(Err(why), cx);
                }
            });
        })
        .detach();
        Ok(())
    }

    /// Where the adapter of an attach runs: the open folder, else where the IDE does.
    fn attach_folder(&self) -> PathBuf {
        let project = self.project.as_ref();
        let folder = project.map(|project| project.entry(project.root()).path().to_path_buf());
        folder.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| "/".into()))
    }

    /// Shows `choices` for the user to choose one, which `then` is given.
    fn pick_to_attach<T: Clone + 'static>(
        &mut self,
        choices: Vec<(T, (String, String))>,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let item = |(index, (_, (title, detail))): (usize, &(T, (String, String)))| {
            let (title, detail) = (title.clone().into(), detail.clone().into());
            (SharedString::from(index.to_string()), title, detail)
        };
        let items: Vec<_> = choices.iter().enumerate().map(item).collect();
        self.file_finder = None;
        let picker = cx.new(|cx| CommandPalette::pick_with_details(items, placeholder, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &PaletteEvent, window, cx| {
                this.close_command_palette(window, cx);
                let chosen = match event {
                    PaletteEvent::Confirmed(id) => {
                        id.parse().ok().and_then(|it: usize| choices.get(it))
                    }
                    PaletteEvent::Dismissed => None,
                };
                if let Some((chosen, _)) = chosen {
                    then(this, chosen.clone(), window, cx);
                }
            },
        );
        self.command_palette = Some((picker, subscription));
        cx.notify();
    }

    fn pick_process(
        &mut self,
        processes: Vec<RunningProcess>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let titled = |process: RunningProcess| {
            let listed = process.listed();
            (process, listed)
        };
        let choices = processes.into_iter().map(titled).collect();
        let placeholder = "Attach to which running program";
        self.pick_to_attach(
            choices,
            placeholder,
            window,
            cx,
            |this, process, window, cx| {
                let mut debuggers = Self::attaching_debuggers(cx);
                if debuggers.len() == 1 {
                    this.attach_and_say(debuggers.remove(0), &process, window, cx);
                    return;
                }
                // After this list is closed.
                let this = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.pick_debugger_to_attach(debuggers, process, window, cx);
                    });
                });
            },
        );
    }

    /// Several debuggers can be attached: the user chooses which, named as Start
    /// Debugging With names them.
    fn pick_debugger_to_attach(
        &mut self,
        debuggers: Vec<DeclaredDebugger>,
        process: RunningProcess,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let named = |debugger: DeclaredDebugger| {
            let name = format!("{}: {}", debugger.owner_name, debugger.id);
            (debugger, (name, String::new()))
        };
        let choices = debuggers.into_iter().map(named).collect();
        self.pick_to_attach(
            choices,
            "Attach with what",
            window,
            cx,
            move |this, debugger: DeclaredDebugger, window: &mut Window, cx: &mut Context<Self>| {
                this.attach_and_say(debugger, &process, window, cx);
            },
        );
    }

    fn attach_and_say(
        &mut self,
        debugger: DeclaredDebugger,
        process: &RunningProcess,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attached = self.attach_debugger(debugger, process, window, cx);
        self.say_debug_refusal(attached.map(|_| ()), cx);
    }

    /// Attaches `debugger` to `process`: a session of it, in the open folder.
    ///
    /// # Errors
    /// Why not, for the user: the debugger does not say how, the adapter cannot be
    /// started, or the process is being debugged with it already.
    pub fn attach_debugger(
        &mut self,
        debugger: DeclaredDebugger,
        process: &RunningProcess,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<DebugSessionId, String> {
        let Some(told) = debugger.attach.clone() else {
            return Err(format!(
                "{} cannot be attached to a running program.",
                debugger.id
            ));
        };
        let id = process.id;
        let configuration = DeclaredDebugConfiguration {
            name: format!("{} ({id})", process.name).into(),
            start: DebugStart::Attach,
            arguments: Rc::new(move |value_of| told(id, value_of)),
        };
        let candidate: DebugCandidate = (debugger, configuration);
        let root = self.attach_folder();
        self.start_debug_session_in(PathBuf::new(), root, candidate, window, cx)?;
        self.selected_debug_session()
            .ok_or_else(|| "The session did not start.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_read_with_names_and_command_lines() {
        let printed = "    1 /sbin/launchd\n  812 /Applications/Some App.app/Contents/MacOS/Some App\n\
                       \x20 97 sleep\nnot a line\n 5000 \n----\n    1 /sbin/launchd\n\
                       \x20 812 /Applications/Some App.app/Contents/MacOS/Some App --type=gpu\n";
        let short = |it: &RunningProcess| (it.id, it.name.clone(), it.started_with.clone());
        let all: Vec<_> = read_processes(printed).iter().map(short).collect();
        let expected = [
            (812, "Some App".to_owned(), "--type=gpu".to_owned()),
            (97, "sleep".to_owned(), String::new()),
            (1, "launchd".to_owned(), String::new()),
        ];
        assert_eq!(all, expected);
        assert_eq!(read_processes(""), []);
        // Where the program is named otherwise than it was started, the whole line; a long
        // one is cut.
        let listed = read_processes("7 cat\n----\n7 /bin/cat a.txt\n")[0].listed();
        assert_eq!(listed, ("cat  7".to_owned(), "/bin/cat a.txt".to_owned()));
        let long = format!("7 /bin/cat\n----\n7 /bin/cat {}\n", "a".repeat(200));
        let (_, shown) = read_processes(&long)[0].listed();
        assert_eq!(shown, format!("{}\u{2026}", "a".repeat(80)));
    }
}
