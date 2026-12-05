//! Loads and calls the fixture plugin of `xm_plugin_api`, built for `wasm32-wasip2`
//! (`rustup target add wasm32-wasip2`).

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use xm_plugin_api::MANIFEST_FILE;
use xm_plugin_host::{
    HostHandler, Limits, LogLevel, MessageLevel, Plugin, PluginError, PluginHost, view,
};

const TARGET: &str = "wasm32-wasip2";

/// A plugin folder holding the fixture's manifest and its component, built once per test run.
fn fixture_folder() -> &'static Path {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../xm_plugin_api/tests/fixtures/hello-plugin");
        let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("hello-plugin-build");
        let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let output = Command::new(cargo)
            .args(["build", "--locked", "--target", TARGET, "--target-dir"])
            .arg(&target_dir)
            .current_dir(&source)
            .output()
            .expect("cargo runs");
        assert!(
            output.status.success(),
            "building the fixture plugin for {TARGET} failed (is the target installed? \
             `rustup target add {TARGET}`):\n{}",
            String::from_utf8_lossy(&output.stderr)
        );

        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("hello-plugin");
        fs::create_dir_all(&folder).unwrap();
        fs::copy(source.join(MANIFEST_FILE), folder.join(MANIFEST_FILE)).unwrap();
        let wasm = "hello_plugin.wasm";
        fs::copy(
            target_dir.join(TARGET).join("debug").join(wasm),
            folder.join(wasm),
        )
        .unwrap();
        folder
    })
}

/// A plugin folder with only the given manifest in it.
fn folder_with_manifest(name: &str, manifest: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();
    folder
}

/// Records what the plugin asked of the host, one line per call.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<String>>>);

impl Recorder {
    fn calls(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

impl HostHandler for Recorder {
    fn log(&mut self, plugin_id: &str, level: LogLevel, message: &str) {
        let line = format!("{plugin_id} log {level:?}: {message}");
        self.0.lock().unwrap().push(line);
    }

    fn show_message(&mut self, plugin_id: &str, level: MessageLevel, message: &str) {
        let line = format!("{plugin_id} message {level:?}: {message}");
        self.0.lock().unwrap().push(line);
    }

    fn update_view(&mut self, plugin_id: &str, view_id: &str, patches: Vec<view::Patch>) {
        let line = format!("{plugin_id} update {view_id}: {} patches", patches.len());
        self.0.lock().unwrap().push(line);
    }
}

fn load_fixture() -> (Plugin, Recorder) {
    let recorder = Recorder::default();
    let plugin = PluginHost::new()
        .load(fixture_folder(), Box::new(recorder.clone()))
        .expect("the fixture plugin loads");
    (plugin, recorder)
}

/// The fixture under limits small enough to hit in a test.
fn load_fixture_with_tight_limits() -> Plugin {
    let limits = Limits {
        call_timeout: Duration::from_millis(200),
        max_memory: 32 * 1024 * 1024,
    };
    PluginHost::with_limits(limits)
        .load(fixture_folder(), Box::new(Recorder::default()))
        .expect("the fixture plugin loads")
}

/// A failed plugin refuses every call without running.
fn assert_stopped(plugin: &mut Plugin) {
    assert!(plugin.is_failed());
    for result in [plugin.run_command("say-hello"), plugin.activate()] {
        assert!(
            matches!(result, Err(PluginError::Failed { .. })),
            "{result:?}"
        );
    }
}

fn load_error(folder: &Path) -> PluginError {
    match PluginHost::new().load(folder, Box::new(Recorder::default())) {
        Err(error) => error,
        Ok(_) => panic!("{} should not load", folder.display()),
    }
}

#[test]
fn a_plugin_is_loaded_and_activated() {
    let (mut plugin, recorder) = load_fixture();
    assert_eq!(plugin.manifest().id, "xmide.hello");
    assert!(
        recorder.calls().is_empty(),
        "loading does not run the plugin"
    );

    plugin.activate().unwrap();
    assert_eq!(
        recorder.calls(),
        ["xmide.hello log LogLevel::Info: hello plugin activated"]
    );
}

#[test]
fn a_command_runs_and_reaches_the_handler() {
    let (mut plugin, recorder) = load_fixture();
    plugin.run_command("say-hello").unwrap();
    assert_eq!(
        recorder.calls(),
        ["xmide.hello message MessageLevel::Info: Hello from a plugin"]
    );
}

#[test]
fn a_command_error_and_a_crash_are_different_errors() {
    let (mut plugin, _) = load_fixture();
    match plugin.run_command("no-such-command") {
        Err(PluginError::Command { plugin_id, message }) => {
            assert_eq!(plugin_id, "xmide.hello");
            assert_eq!(message, "unknown command: no-such-command");
        }
        other => panic!("expected a command error, got {other:?}"),
    }

    assert!(
        !plugin.is_failed(),
        "a command error leaves the plugin usable"
    );

    match plugin.run_command("crash") {
        Err(PluginError::Trap { plugin_id, .. }) => assert_eq!(plugin_id, "xmide.hello"),
        other => panic!("expected a trap, got {other:?}"),
    }
    assert_stopped(&mut plugin);
}

#[test]
fn a_call_past_its_time_budget_is_interrupted() {
    let mut plugin = load_fixture_with_tight_limits();
    plugin.run_command("say-hello").unwrap();

    let started = Instant::now();
    let result = plugin.run_command("spin");
    let elapsed = started.elapsed();
    match result {
        Err(PluginError::Timeout { plugin_id, budget }) => {
            assert_eq!(plugin_id, "xmide.hello");
            assert_eq!(budget, Duration::from_millis(200));
        }
        other => panic!("expected a timeout, got {other:?}"),
    }
    assert!(elapsed >= Duration::from_millis(200), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    assert_stopped(&mut plugin);
}

#[test]
fn a_plugin_cannot_take_more_memory_than_its_cap() {
    let mut plugin = load_fixture_with_tight_limits();
    let result = plugin.run_command("hog-memory");
    assert!(
        matches!(result, Err(PluginError::Trap { .. })),
        "{result:?}"
    );
    assert_stopped(&mut plugin);
}

#[test]
fn declaring_capabilities_does_not_open_the_sandbox() {
    let manifest = fs::read_to_string(fixture_folder().join(MANIFEST_FILE)).unwrap();
    let manifest = manifest.replacen(
        "entry =",
        "capabilities = [\"fs\", \"process\", \"network\"]\nentry =",
        1,
    );
    let folder = folder_with_manifest("all-capabilities", &manifest);
    let wasm = "hello_plugin.wasm";
    fs::copy(fixture_folder().join(wasm), folder.join(wasm)).unwrap();

    let mut plugin = PluginHost::new()
        .load(&folder, Box::new(Recorder::default()))
        .unwrap();
    assert_eq!(plugin.manifest().capabilities.len(), 3);
    plugin.run_command("probe-sandbox").unwrap();
}

#[test]
fn a_plugin_sees_nothing_of_the_machine() {
    let (mut plugin, _) = load_fixture();
    plugin.run_command("probe-sandbox").unwrap();
}

#[test]
fn load_errors_name_the_file_and_the_reason() {
    let missing = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-such-plugin");
    match load_error(&missing) {
        PluginError::ManifestUnreadable { path, .. } => {
            assert_eq!(path, missing.join(MANIFEST_FILE));
        }
        other => panic!("expected an unreadable manifest, got {other:?}"),
    }

    let invalid = folder_with_manifest("invalid-manifest", "id = \"no-dot\"");
    assert!(matches!(load_error(&invalid), PluginError::Manifest { .. }));

    let manifest = fs::read_to_string(fixture_folder().join(MANIFEST_FILE)).unwrap();
    let no_entry = folder_with_manifest("no-entry", &manifest);
    match load_error(&no_entry) {
        PluginError::Component { path, .. } => assert_eq!(path, no_entry.join("hello_plugin.wasm")),
        other => panic!("expected a component error, got {other:?}"),
    }

    let not_wasm = folder_with_manifest("not-wasm", &manifest);
    fs::write(not_wasm.join("hello_plugin.wasm"), "not a component").unwrap();
    let error = load_error(&not_wasm);
    assert!(matches!(error, PluginError::Component { .. }), "{error:?}");
    assert!(error.to_string().contains("hello_plugin.wasm"), "{error}");
}
