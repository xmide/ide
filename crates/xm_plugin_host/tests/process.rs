//! The process interface of the plugin API, with the fixture plugin (see `common`) and real
//! processes (`echo`, `cat`).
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
    HostHandler, LogLevel, MessageLevel, Plugin, PluginError, PluginHost, SidecarEvent, view,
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

/// A folder of another machine that is not reached.
struct Elsewhere;

impl xm_plugin_host::FolderElsewhere for Elsewhere {
    fn files(&self) -> Option<std::sync::Arc<dyn xm_project::Files>> {
        None
    }

    fn list(&self, _: &Path) -> Result<Vec<String>, String> {
        Err("not reached".into())
    }
}

#[test]
fn no_process_is_started_here_in_a_project_of_another_machine() {
    let (mut plugin, _shown, events) = load(true);
    let root = std::env::temp_dir();
    plugin.set_root_elsewhere(&root, Some(std::sync::Arc::new(Elsewhere)));
    plugin.discover_tests(&root, "cards").unwrap();
    let error = plugin.run_command("run-in-project").unwrap_err();
    let refused = "its folder is on another machine, where plugins start no processes yet";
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
