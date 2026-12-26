//! The process interface of the plugin API, with the fixture plugin (see `common`) and real
//! processes (`echo`, `cat`).

// Tests make the folders they work on, on this disk (see clippy.toml).
#![allow(clippy::disallowed_methods)]
#![cfg(unix)]

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

use common::{WASM, fixture_folder, folder_with_manifest};

use xm_plugin_api::MANIFEST_FILE;
use xm_plugin_host::{
    HostHandler, LogLevel, MessageLevel, OpenFolder, Plugin, PluginError, PluginHost, SidecarEvent,
    questions::{Answer, QuestionChange},
    view,
};

/// Hands over the plugin's messages and what its sidecars do.
struct Handler {
    messages: Sender<String>,
    sidecars: Sender<SidecarEvent>,
}

impl HostHandler for Handler {
    fn log(&mut self, _: &str, _: LogLevel, _: &str) {}

    fn show_message(&mut self, _: &str, _: MessageLevel, message: &str) {
        let _ = self.messages.send(message.into());
    }

    fn question(&mut self, _: &str, id: u64, _: QuestionChange) {
        let _ = self.messages.send(format!("question {id}"));
    }

    fn update_view(&mut self, _: &str, _: &str, _: Vec<view::Patch>) {}

    fn sidecar_events(&mut self, _: &str) -> Box<dyn Fn(SidecarEvent) + Send + Sync> {
        let sidecars = self.sidecars.clone();
        Box::new(move |event| drop(sidecars.send(event)))
    }
}

/// The fixture with the `process` capability, written once for all the tests.
fn capable_folder() -> &'static Path {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let manifest = fs::read_to_string(fixture_folder().join(MANIFEST_FILE)).unwrap();
        let manifest = manifest.replacen("entry =", "capabilities = [\"process\"]\nentry =", 1);
        let folder = folder_with_manifest("process-capability", &manifest);
        fs::copy(fixture_folder().join(WASM), folder.join(WASM)).unwrap();
        folder
    })
}

/// The fixture, with the `process` capability or as it is, without any.
fn load(with_capability: bool) -> (Plugin, Receiver<String>, Receiver<SidecarEvent>) {
    let folder = if with_capability {
        capable_folder()
    } else {
        fixture_folder()
    };
    let (messages, shown) = mpsc::channel();
    let (sidecars, events) = mpsc::channel();
    let handler = Handler { messages, sidecars };
    let plugin = PluginHost::new().load(folder, Box::new(handler)).unwrap();
    (plugin, shown, events)
}

/// Gives the plugin what its sidecar does until it ends, as the IDE will.
fn deliver_until_exit(plugin: &mut Plugin, events: &Receiver<SidecarEvent>) {
    loop {
        let event = events.recv_timeout(Duration::from_secs(20));
        match event.expect("the sidecar ends") {
            SidecarEvent::Output { id, stream, bytes } => {
                plugin.process_output(id, stream, &bytes).unwrap();
            }
            SidecarEvent::Exited { id, code } => {
                plugin.process_exited(id, code).unwrap();
                return;
            }
        }
    }
}

#[test]
fn a_plugin_without_the_process_capability_is_refused() {
    let (mut plugin, _shown, events) = load(false);
    for command in ["run-echo", "run-background-echo"] {
        let error = plugin.run_command(command).unwrap_err();
        let PluginError::Command { message, .. } = &error else {
            panic!("{error:?}");
        };
        assert_eq!(
            message,
            "cannot start echo: the plugin's manifest does not declare the process capability"
        );
    }
    assert!(!plugin.is_failed());
    // Nothing was started.
    assert!(events.recv_timeout(Duration::from_millis(200)).is_err());
}

/// A folder of another machine: not reached, or reached through `programs`, which
/// counts what it is asked to start.
#[derive(Default)]
struct Elsewhere {
    programs: Option<std::sync::Arc<dyn xm_process::Programs>>,
    started: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl xm_plugin_host::FolderElsewhere for Elsewhere {
    fn files(&self) -> Option<std::sync::Arc<dyn xm_project::Files>> {
        None
    }

    fn list(&self, _: &Path) -> Result<Vec<String>, String> {
        Err("not reached".into())
    }

    fn programs(&self) -> Option<std::sync::Arc<dyn xm_process::Programs>> {
        let programs = self.programs.clone()?;
        self.started
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(programs)
    }
}

#[test]
fn no_process_is_started_here_in_a_project_of_a_machine_that_is_not_reached() {
    let (mut plugin, _shown, events) = load(true);
    let root = std::env::temp_dir();
    plugin.set_root_elsewhere(&root, Some(std::sync::Arc::new(Elsewhere::default())));
    plugin.discover_tests(&root, "cards").unwrap();
    let error = plugin.run_command("run-in-project").unwrap_err();
    let refused = "cannot start echo: the machine of its folder is not connected";
    assert!(error.to_string().ends_with(refused), "{error}");
    assert!(events.recv_timeout(Duration::from_millis(200)).is_err());

    // The same folder, as one of this machine.
    plugin.project_closed(&root, "cards").unwrap();
    plugin.discover_tests(&root, "cards").unwrap();
    plugin.run_command("run-in-project").unwrap();
    let exited = |event| matches!(event, SidecarEvent::Exited { code: Some(0), .. });
    let mut events = events.iter();
    assert!(events.any(exited));
}

#[test]
fn of_two_projects_one_inside_the_other_the_inner_one_says_the_machine() {
    let (mut plugin, _shown, events) = load(true);
    let outer = std::env::temp_dir();
    let names = ["a", "b", "c", "d"].map(|it| format!("xmide-inner-{}-{it}", std::process::id()));
    let not_reached = || Some(std::sync::Arc::new(Elsewhere::default()) as _);
    // In one of another machine that is not reached, one of this machine; and the opposite.
    // Several, since those that are kept are in no order.
    let inner = names.map(|name| outer.join(name));
    inner.iter().for_each(|it| fs::create_dir_all(it).unwrap());
    for (around, within, starts) in [(true, false, true), (false, true, false)] {
        plugin.set_root_elsewhere(&outer, around.then(not_reached).flatten());
        plugin.discover_tests(&outer, "cards").unwrap();
        for folder in &inner {
            plugin.set_root_elsewhere(folder, within.then(not_reached).flatten());
            plugin.discover_tests(folder, "cards").unwrap();
            let ran = plugin.run_command("run-in-project");
            assert_eq!(ran.is_ok(), starts, "{ran:?}");
        }
        for folder in inner.iter().chain([&outer]) {
            plugin.project_closed(folder, "cards").unwrap();
        }
    }
    drop(events);
    inner.iter().for_each(|it| fs::remove_dir_all(it).unwrap());
}

#[test]
fn a_repository_keeps_its_folder_on_the_other_machine_when_the_project_there_is_closed() {
    let (mut plugin, _shown, events) = load(true);
    let root = std::env::temp_dir();
    plugin.set_root_elsewhere(&root, Some(std::sync::Arc::new(Elsewhere::default())));
    plugin.discover_tests(&root, "cards").unwrap();
    plugin.open_repository(1, &root, ".deck").unwrap();

    // The project goes and the repository stays: its tool is still not started here.
    plugin.project_closed(&root, "cards").unwrap();
    let error = plugin.run_command("run-in-project").unwrap_err();
    let refused = "cannot start echo: the machine of its folder is not connected";
    assert!(error.to_string().ends_with(refused), "{error}");
    assert!(events.recv_timeout(Duration::from_millis(200)).is_err());

    // Closed too, the folder is one of this machine again.
    plugin.close_repository(1).unwrap();
    plugin.run_command("run-in-project").unwrap();
    let exited = |event| matches!(event, SidecarEvent::Exited { code: Some(0), .. });
    let mut events = events.iter();
    assert!(events.any(exited));
}

#[test]
fn a_process_in_a_project_of_another_machine_runs_there() {
    let Some(server) = xm_ssh::test_server::Server::start("plugin-process") else {
        return;
    };
    let connection = server.open("test").unwrap();
    let programs: std::sync::Arc<dyn xm_process::Programs> =
        std::sync::Arc::new(xm_ssh::SshPrograms::new(&connection));
    let there = Elsewhere {
        programs: Some(programs.clone()),
        ..Elsewhere::default()
    };
    let started = there.started.clone();
    let (mut plugin, shown, events) = load(true);
    let root = server.folder.join("project");
    fs::create_dir_all(&root).unwrap();
    plugin.set_root_elsewhere(&root, Some(std::sync::Arc::new(there)));
    plugin.discover_tests(&root, "cards").unwrap();

    // Through the connection, with its output and its end.
    plugin.run_command("run-in-project").unwrap();
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 1);
    let mut printed = Vec::new();
    let code = loop {
        match events.recv_timeout(Duration::from_secs(20)).unwrap() {
            SidecarEvent::Output { bytes, .. } => printed.extend(bytes),
            SidecarEvent::Exited { code, .. } => break code,
        }
    };
    assert_eq!(
        String::from_utf8_lossy(&printed),
        "hello from the project\n"
    );
    assert_eq!(code, Some(0));

    // In the folder of the window a command is run in too, which it was not asked about.
    let there = Elsewhere {
        programs: Some(programs.clone()),
        ..Elsewhere::default()
    };
    let in_window = there.started.clone();
    let other = server.folder.join("other");
    fs::create_dir_all(&other).unwrap();
    plugin.set_open_folders(vec![OpenFolder {
        path: other,
        there: Some(std::sync::Arc::new(there)),
    }]);
    plugin.run_command("run-in-project").unwrap();
    assert_eq!(in_window.load(std::sync::atomic::Ordering::Relaxed), 1);
    let over = |event| matches!(event, SidecarEvent::Exited { code: Some(0), .. });
    while !over(events.recv_timeout(Duration::from_secs(20)).unwrap()) {}
    plugin.set_open_folders(Vec::new());

    // A folder that the user chooses with the dialog is of this machine, also if a project of
    // the other one has its path around it. If it has the very same it cannot be told.
    let mut choose = |folder: &Path| {
        plugin.run_command("ask-folder").unwrap();
        let said = shown.try_iter().last().unwrap();
        let id = said.strip_prefix("question ").unwrap().parse().unwrap();
        let answer = Answer::Text(folder.to_string_lossy().into_owned());
        plugin.question_answered(id, &answer).unwrap();
        plugin.discover_tests(folder, "cards").unwrap();
        plugin.run_command("run-in-project").unwrap();
        while !over(events.recv_timeout(Duration::from_secs(20)).unwrap()) {}
        shown.try_iter().collect::<Vec<_>>()
    };
    let inside = root.join("inside");
    fs::create_dir_all(&inside).unwrap();
    let said = choose(&inside);
    assert!(said[0].starts_with("Answered: Answer::Text("), "{said:?}");
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 1);
    let said = choose(&root);
    assert!(
        said[0].contains("is open on another machine too"),
        "{said:?}"
    );
    assert_eq!(said[1], "Answered: Answer::None");
    assert_eq!(started.load(std::sync::atomic::Ordering::Relaxed), 2);

    // A program that comes with the plugin is of this machine: not started there, nor
    // here. The folder of the plugin stands for a project of the other machine.
    let own = capable_folder();
    let there = Elsewhere {
        programs: Some(programs.clone()),
        ..Elsewhere::default()
    };
    plugin.set_root_elsewhere(own, Some(std::sync::Arc::new(there)));
    plugin.discover_tests(own, "cards").unwrap();
    let error = plugin.run_command("run-tool-of-project").unwrap_err();
    assert!(
        error.to_string().contains("it comes with the plugin"),
        "{error}"
    );
    assert!(events.recv_timeout(Duration::from_millis(200)).is_err());

    // Input, and a kill, of processes that run there.
    let (sender, events) = mpsc::channel();
    let mut sidecars = xm_plugin_host::Sidecars::new(move |event| drop(sender.send(event)));
    let spec = |program: &str, args: &[&str]| xm_plugin_host::SidecarSpec {
        program: program.into(),
        args: args.iter().map(ToString::to_string).collect(),
        cwd: Some(root.clone()),
        env: vec![("XM_SAID".into(), "from here".into())],
    };
    let cat = sidecars
        .start_through(&*programs, &spec("cat", &[]))
        .unwrap();
    sidecars.write(cat, b"ping\n").unwrap();
    sidecars.close_stdin(cat);
    let until_exit = |id| {
        let mut printed = Vec::new();
        loop {
            match events.recv_timeout(Duration::from_secs(20)).unwrap() {
                SidecarEvent::Output { id: of, bytes, .. } if of == id => printed.extend(bytes),
                SidecarEvent::Exited { id: of, code } if of == id => {
                    break (String::from_utf8_lossy(&printed).into_owned(), code);
                }
                _ => {}
            }
        }
    };
    assert_eq!(until_exit(cat), ("ping\n".to_owned(), Some(0)));
    // In its folder, with its variables, and ended there when it is killed.
    let script = "pwd; echo $XM_SAID; echo $$ > pid; exec sleep 300";
    let sleep = sidecars
        .start_through(&*programs, &spec("sh", &["-c", script]))
        .unwrap();
    let pid = root.join("pid");
    let waited = std::time::Instant::now();
    while fs::read_to_string(&pid).map_or(true, |it| !it.ends_with('\n')) {
        assert!(
            waited.elapsed() < Duration::from_secs(20),
            "it did not start"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let pid = fs::read_to_string(&pid).unwrap().trim().to_owned();
    sidecars.kill(sleep);
    let (printed, code) = until_exit(sleep);
    assert_eq!(printed, format!("{}\nfrom here\n", root.display()));
    assert_ne!(code, Some(0));
    let alive = || {
        let seen = std::process::Command::new("kill")
            .args(["-0", &pid])
            .output();
        seen.is_ok_and(|it| it.status.success())
    };
    let waited = std::time::Instant::now();
    while alive() && waited.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive(), "the process went on there");
}

#[test]
fn a_plugin_with_the_capability_runs_processes_and_gets_their_output_and_exit() {
    let (mut plugin, shown, events) = load(true);

    plugin.run_command("run-echo").unwrap();
    deliver_until_exit(&mut plugin, &events);
    assert_eq!(
        shown.try_recv().as_deref(),
        Ok("The process printed \"hello from a sidecar\" and ended with Some(0)")
    );

    // Written to and closed: `cat` gives the input back and ends.
    plugin.run_command("run-cat").unwrap();
    deliver_until_exit(&mut plugin, &events);
    assert_eq!(
        shown.try_recv().as_deref(),
        Ok("The process printed \"ping\" and ended with Some(0)")
    );
}

#[test]
fn a_process_that_is_interrupted_writes_what_it_has() {
    let (mut plugin, shown, events) = load(true);
    plugin.run_command("run-writer").unwrap();
    // Once it is ready for it.
    match events.recv_timeout(Duration::from_secs(20)).unwrap() {
        SidecarEvent::Output { id, stream, bytes } => {
            plugin.process_output(id, stream, &bytes).unwrap();
        }
        exited => panic!("{exited:?}"),
    }
    plugin.run_command("interrupt-writer").unwrap();
    deliver_until_exit(&mut plugin, &events);
    assert_eq!(
        shown.try_recv().as_deref(),
        Ok("The process printed \"ready\\nwritten\" and ended with Some(0)")
    );
}

#[test]
fn a_failed_plugin_is_not_given_process_events_and_its_processes_stop_with_it() {
    let (mut plugin, _shown, events) = load(true);
    plugin.run_command("run-sleep").unwrap();
    plugin.run_command("crash").unwrap_err();
    for result in [
        plugin.process_output(1, xm_plugin_host::OutputStream::Stdout, b"late"),
        plugin.process_exited(1, Some(0)),
    ] {
        assert!(
            matches!(result, Err(PluginError::Failed { .. })),
            "{result:?}"
        );
    }

    // The crash already stopped the process: the plugin does not have to be dropped.
    let ended = SidecarEvent::Exited { id: 1, code: None };
    loop {
        let event = events.recv_timeout(Duration::from_secs(20));
        match event.expect("the sidecar is killed") {
            SidecarEvent::Output { .. } => {}
            exited => break assert_eq!(exited, ended),
        }
    }
}
