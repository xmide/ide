//! Loads and calls the fixture plugin (see `common`).

// Tests make the folders they work on, on this disk (see clippy.toml).
#![allow(clippy::disallowed_methods)]

mod common;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use common::{WASM, fixture_folder, fixture_folder_of, folder_with_manifest, suggesting_folder};

use xm_plugin_api::{MANIFEST_FILE, SettingValue};
use xm_plugin_host::{
    EditorRequest, FIRST_TAB_INSTANCE, FolderWindow, HostHandler, Limits, LogLevel, MessageLevel,
    OpenFolder, OutputStream, Plugin, PluginError, PluginHost, ProfileResult, ProgressChange,
    TextEdit,
    decorations::DecorationSet,
    profiling::Measure,
    questions::{Answer, QuestionChange},
    run::RunConfiguration,
    run::RunDebug,
    scm::{self, ChangeGroup, Repository},
    suggestions::{Suggestion, SuggestionOutcome, SuggestionRequest},
    tests::{TestItem, TestResult},
    view,
};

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

    fn write_output(&mut self, plugin_id: &str, text: String) {
        let line = format!("{plugin_id} output {text:?}");
        self.0.lock().unwrap().push(line);
    }

    fn show_message(&mut self, plugin_id: &str, level: MessageLevel, message: &str) {
        let line = format!("{plugin_id} message {level:?}: {message}");
        self.0.lock().unwrap().push(line);
    }

    fn open_folder(
        &mut self,
        plugin_id: &str,
        folder: PathBuf,
        root: Option<PathBuf>,
        window: FolderWindow,
    ) {
        let line = format!("{plugin_id} opens {folder:?} of {root:?}: {window:?}");
        self.0.lock().unwrap().push(line);
    }

    fn show_notification(
        &mut self,
        plugin_id: &str,
        _id: u64,
        level: MessageLevel,
        message: &str,
        actions: Vec<String>,
    ) {
        let line = format!("{plugin_id} notification {level:?}: {message} {actions:?}");
        self.0.lock().unwrap().push(line);
    }

    fn question(&mut self, plugin_id: &str, id: u64, change: QuestionChange) {
        let what = match change {
            QuestionChange::AskChoice(asked) => {
                let last = asked.choices.last();
                let (count, several) = (asked.choices.len(), asked.several);
                format!("{}: {count} ({several}), {last:?}", asked.title)
            }
            QuestionChange::AskText(asked) => {
                format!("{}: {} {:?}", asked.title, asked.value, asked.placeholder)
            }
            QuestionChange::AskFolder(action) => format!("a folder: {action}"),
            QuestionChange::Message(message) => {
                format!("says {:?}", message.map(|it| (it.level, it.text)))
            }
            QuestionChange::Close => "closed".into(),
        };
        let line = format!("{plugin_id} question {what}");
        let mut lines = self.0.lock().unwrap();
        lines.push(line);
        lines.push(format!("{id}"));
    }

    fn set_repository_message(
        &mut self,
        _: &str,
        repository: u64,
        text: String,
        instead_of: Option<String>,
    ) {
        let line = format!("message in {repository}: {text:?} for {instead_of:?}");
        self.0.lock().unwrap().push(line);
    }

    fn repository_action_finished(&mut self, _: &str, run: u64, error: Option<String>) {
        let line = format!("action {run} ended: {error:?}");
        self.0.lock().unwrap().push(line);
    }

    fn file_version_read(
        &mut self,
        _: &str,
        request: u64,
        content: Result<Option<Vec<u8>>, String>,
    ) {
        let content = content.map(|it| it.map(|it| String::from_utf8(it).unwrap()));
        let line = format!("version {request}: {content:?}");
        self.0.lock().unwrap().push(line);
    }

    fn history_read(&mut self, _: &str, request: u64, page: Result<scm::HistoryPage, String>) {
        let page = page.map(|page| {
            let commits = page.commits.iter().map(|it| {
                let names: Vec<_> = it.names.iter().map(|it| it.title.as_str()).collect();
                format!("{} {:?} {names:?}", it.id, it.parents)
            });
            (commits.collect::<Vec<_>>().join("; "), page.next)
        });
        let line = format!("history {request}: {page:?}");
        self.0.lock().unwrap().push(line);
    }

    fn names_read(&mut self, _: &str, request: u64, names: Result<Vec<scm::CommitName>, String>) {
        let names = names.map(|names| names.into_iter().map(|it| it.id).collect::<Vec<_>>());
        let line = format!("names {request}: {names:?}");
        self.0.lock().unwrap().push(line);
    }

    fn progress(&mut self, plugin_id: &str, id: u64, change: ProgressChange) {
        let line = format!("{plugin_id} progress {id} {change:?}");
        self.0.lock().unwrap().push(line);
    }

    fn update_view(&mut self, plugin_id: &str, view_id: &str, patches: Vec<view::Patch>) {
        let line = format!("{plugin_id} update {view_id}: {patches:?}");
        self.0.lock().unwrap().push(line);
    }

    fn set_view_badge(&mut self, plugin_id: &str, view_id: &str, count: u32) {
        let line = format!("{plugin_id} badge {view_id}: {count}");
        self.0.lock().unwrap().push(line);
    }

    fn update_editor(&mut self, plugin_id: &str, instance: u64, patches: Vec<view::Patch>) {
        let line = format!("{plugin_id} update editor {instance}: {patches:?}");
        self.0.lock().unwrap().push(line);
    }

    fn edit_editor_text(
        &mut self,
        plugin_id: &str,
        instance: u64,
        version: u64,
        edits: Vec<TextEdit>,
    ) {
        let edits: Vec<_> = edits.iter().map(|e| (e.start, e.end, &e.text)).collect();
        let line = format!("{plugin_id} edit text {instance} v{version}: {edits:?}");
        self.0.lock().unwrap().push(line);
    }

    fn set_decorations(
        &mut self,
        plugin_id: &str,
        document: u64,
        version: u64,
        name: &str,
        set: DecorationSet,
    ) {
        let ranges = set.ranges.iter();
        let ranges: Vec<_> = ranges.map(|r| (r.start, r.end, &r.hover)).collect();
        let texts = set.line_texts.iter();
        let mark = |only_at_cursor| if only_at_cursor { " at the cursor" } else { "" };
        let texts = texts.map(|t| {
            (
                t.line,
                format!("{}{}", t.text, mark(t.only_at_cursor)),
                &t.action,
            )
        });
        let texts: Vec<_> = texts.collect();
        let (inline, markers) = (set.inline_texts.len(), set.gutter_markers.len());
        let line = format!(
            "{plugin_id} set {name} on {document} v{version}: {ranges:?} {texts:?} \
             {inline} inline, {markers} markers"
        );
        self.0.lock().unwrap().push(line);
    }

    fn clear_decorations(&mut self, plugin_id: &str, document: u64, name: &str) {
        let line = format!("{plugin_id} clear {name} on {document}");
        self.0.lock().unwrap().push(line);
    }

    fn give_suggestion(&mut self, plugin_id: &str, request: u64, suggestion: Option<Suggestion>) {
        let said = suggestion.map(|it| (it.start, it.end, it.text));
        let line = format!("{plugin_id} suggests for {request}: {said:?}");
        self.0.lock().unwrap().push(line);
    }

    fn set_test_items(&mut self, plugin_id: &str, root: &str, items: Vec<TestItem>) {
        let items = items.iter();
        let items: Vec<_> = items
            .map(|it| (&it.id, &it.parent, &it.label, it.line))
            .collect();
        let line = format!("{plugin_id} tests of {root}: {items:?}");
        self.0.lock().unwrap().push(line);
    }

    fn report_test(&mut self, plugin_id: &str, run: u64, test: &str, result: TestResult) {
        let (state, message, took) = (result.state, result.message, result.duration_ms);
        let line = format!("{plugin_id} run {run} {test}: {state:?} {message:?} {took:?}");
        self.0.lock().unwrap().push(line);
    }

    fn test_coverage(
        &mut self,
        plugin_id: &str,
        run: u64,
        files: Vec<xm_plugin_host::tests::FileCoverage>,
    ) {
        for file in files {
            let lines: Vec<_> = file.lines.iter().map(|it| (it.line, it.hits)).collect();
            let line = format!("{plugin_id} run {run} covered {}: {lines:?}", file.file);
            self.0.lock().unwrap().push(line);
        }
    }

    fn test_output(&mut self, plugin_id: &str, run: u64, text: &str) {
        let line = format!("{plugin_id} run {run} printed {text:?}");
        self.0.lock().unwrap().push(line);
    }

    fn set_language_server_settings(
        &mut self,
        plugin_id: &str,
        server: &str,
        root: &str,
        settings: Option<serde_json::Value>,
    ) {
        let settings = settings.map(|settings| settings.to_string());
        let line = format!("{plugin_id} settings of {server} in {root}: {settings:?}");
        self.0.lock().unwrap().push(line);
    }

    fn set_setting(&mut self, plugin_id: &str, key: &str, value: SettingValue) {
        let line = format!("{plugin_id} sets {key}: {value:?}");
        self.0.lock().unwrap().push(line);
    }

    fn set_run_configurations(&mut self, plugin_id: &str, root: &str, all: Vec<RunConfiguration>) {
        let mut lines = vec![format!("{plugin_id} runs in {root}:")];
        for it in all {
            let (id, label, program, args) = (it.id, it.label, it.program, it.args);
            let line = format!(
                "{id} ({label}): {program} {args:?} in {:?} with {:?}",
                it.cwd, it.env
            );
            lines.push(line);
        }
        self.0.lock().unwrap().push(lines.join(" | "));
    }

    fn set_repository(&mut self, plugin_id: &str, repository: u64, info: Repository) {
        let head = info.head.map(|head| {
            let (ahead, behind) = (head.ahead, head.behind);
            format!(
                "{} (detached: {}) after {:?} +{ahead} -{behind}, {:?}",
                head.name, head.detached, head.upstream, head.operation
            )
        });
        let line = format!(
            "{plugin_id} repository {repository}: {} {:?} of {:?} at {head:?}, in {:?}",
            info.name, info.kind, info.parent, info.watch
        );
        self.0.lock().unwrap().push(line);
    }

    fn set_change_set(&mut self, _: &str, repository: u64, set: scm::ChangeSet, shows: bool) {
        let files = set.files.iter().map(|it| {
            let generated = if it.is_generated { " generated" } else { "" };
            format!("{}{generated}", it.file.path)
        });
        let files: Vec<_> = files.collect();
        let switches = set.switches.iter().map(|it| (it.id.as_str(), it.is_on));
        let line = format!(
            "{} {} in {repository}: {files:?} {:?}",
            if shows { "show" } else { "update" },
            set.id,
            switches.collect::<Vec<_>>()
        );
        self.0.lock().unwrap().push(line);
    }

    fn set_repository_changes(&mut self, plugin_id: &str, repository: u64, all: Vec<ChangeGroup>) {
        let mut lines = vec![format!("{plugin_id} changes of {repository}:")];
        for group in all {
            let file = |file: &xm_plugin_host::scm::ChangedFile| match &file.original_path {
                Some(from) => format!("{} {:?} from {from}", file.path, file.state),
                None => format!("{} {:?}", file.path, file.state),
            };
            let files: Vec<_> = group.files.iter().map(file).collect();
            lines.push(format!(
                "{} ({}): {}",
                group.id,
                group.label,
                files.join(", ")
            ));
        }
        self.0.lock().unwrap().push(lines.join(" | "));
    }

    fn debug_test(&mut self, plugin_id: &str, run: u64, how: RunDebug) {
        let line = format!(
            "{plugin_id} run {run} debugs with {} {}",
            how.debugger, how.arguments
        );
        self.0.lock().unwrap().push(line);
    }

    fn finish_test_run(&mut self, plugin_id: &str, run: u64) {
        self.0
            .lock()
            .unwrap()
            .push(format!("{plugin_id} run {run} finished"));
    }

    fn finish_profile(&mut self, plugin_id: &str, profile: u64, result: ProfileResult) {
        let result = result.map(|profile| {
            let functions = profile.functions().iter();
            let functions = functions.map(|it| {
                let (name, line) = (&it.frame.name, it.frame.line);
                format!("{name}:{line:?} {}/{}", it.own, it.total)
            });
            let functions: Vec<_> = functions.collect();
            let (total, unit) = (profile.total(), profile.unit());
            format!("{total} {unit:?}: {}", functions.join(", "))
        });
        let line = format!("{plugin_id} profile {profile}: {result:?}");
        self.0.lock().unwrap().push(line);
    }

    fn open_tab(&mut self, plugin_id: &str, instance: u64, title: &str, tree: view::Tree) {
        let nodes = tree.nodes.len();
        let tab = instance - FIRST_TAB_INSTANCE;
        let line = format!("{plugin_id} open tab {tab} {title:?} with {nodes} nodes");
        self.0.lock().unwrap().push(line);
    }

    fn set_tab_title(&mut self, plugin_id: &str, instance: u64, title: &str) {
        let tab = instance - FIRST_TAB_INSTANCE;
        let line = format!("{plugin_id} tab {tab} title: {title}");
        self.0.lock().unwrap().push(line);
    }

    fn focus_tab(&mut self, plugin_id: &str, instance: u64) {
        let line = format!("{plugin_id} focus tab {}", instance - FIRST_TAB_INSTANCE);
        self.0.lock().unwrap().push(line);
    }

    fn set_tab_state(&mut self, plugin_id: &str, instance: u64, state: Option<&str>) {
        let tab = instance - FIRST_TAB_INSTANCE;
        let line = format!("{plugin_id} tab {tab} state: {state:?}");
        self.0.lock().unwrap().push(line);
    }

    fn close_tab(&mut self, plugin_id: &str, instance: u64) {
        let line = format!("{plugin_id} close tab {}", instance - FIRST_TAB_INSTANCE);
        self.0.lock().unwrap().push(line);
    }

    fn set_editor_modified(&mut self, plugin_id: &str, instance: u64, modified: bool) {
        let line = format!("{plugin_id} editor {instance} modified: {modified}");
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
        files_timeout: Duration::from_secs(60),
        max_memory: 32 * 1024 * 1024,
    };
    PluginHost::with_limits(limits)
        .load(fixture_folder(), Box::new(Recorder::default()))
        .expect("the fixture plugin loads")
}

/// A failed plugin refuses every call without running.
fn assert_stopped(plugin: &mut Plugin) {
    assert!(plugin.is_failed());
    let click = view::Event::Click(3);
    for result in [
        plugin.run_command("say-hello"),
        plugin.activate(),
        plugin.render_view("greeter").map(|_| ()),
        plugin.handle_event("greeter", &click),
    ] {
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
fn a_plugin_that_implements_nothing_answers_everything() {
    let recorder = Recorder::default();
    let mut plugin = PluginHost::new()
        .load(
            &fixture_folder_of("quiet-plugin", "quiet_plugin.wasm"),
            Box::new(recorder.clone()),
        )
        .expect("the quiet plugin loads");
    let (root, file) = (Path::new("/p"), Path::new("/p/a.quiet"));
    let click = view::Event::Click(1);
    let is_empty = |tree: &view::Tree| {
        let [node] = &tree.nodes[..] else {
            return false;
        };
        let is_blank = matches!(&node.kind, view::NodeKind::Text(text) if text.is_empty());
        is_blank && node.id == tree.root && node.children.is_empty()
    };

    // What has to be answered: an empty tree, or an error where there can be one.
    plugin.activate().unwrap();
    let unknown = plugin.run_command("do").unwrap_err();
    assert!(
        matches!(&unknown, PluginError::Command { message, .. } if message == "unknown command: do"),
        "{unknown:?}"
    );
    let unknown = plugin.run_server_command("ls", "/p", "ls.run", "[]");
    let unknown = unknown.unwrap_err();
    assert!(
        matches!(&unknown, PluginError::Command { message, .. } if message == "unknown command of ls: ls.run"),
        "{unknown:?}"
    );
    assert!(is_empty(&plugin.render_view("view").unwrap()));
    assert!(is_empty(&plugin.open_editor("editor", 1, file).unwrap()));
    for request in [EditorRequest::Save, EditorRequest::Reload] {
        assert_eq!(plugin.editor_request(1, request).unwrap(), Ok(()));
    }
    let tab = plugin.restore_tab("state").unwrap();
    assert_eq!(tab.unwrap_err(), "the plugin has no tabs to restore");

    // The rest does nothing.
    plugin.handle_event("view", &click).unwrap();
    plugin.editor_event(1, &click).unwrap();
    plugin.editor_text(1, 1, "text").unwrap();
    plugin.editor_moved(1, Path::new("/p/b.quiet")).unwrap();
    plugin.close_editor(1).unwrap();
    plugin.document_opened(1, file, Some("quiet")).unwrap();
    plugin.document_text(1, 1, "text").unwrap();
    plugin.document_visible(1, 0, 9).unwrap();
    plugin.document_action(1, "action").unwrap();
    plugin.document_closed(1).unwrap();
    plugin.discover_run_configurations(root, "quiet").unwrap();
    plugin.notification_closed(1, None).unwrap();
    plugin.question_text(1, "text").unwrap();
    plugin.question_answered(1, &Answer::None).unwrap();
    plugin
        .process_output(1, OutputStream::Stdout, b"x")
        .unwrap();
    plugin.process_exited(1, Some(0)).unwrap();
    plugin.discover_tests(root, "quiet").unwrap();
    plugin.project_closed(root, "quiet").unwrap();
    let level = BTreeMap::from([("level".to_string(), SettingValue::Integer(2))]);
    plugin.set_settings(vec![(None, level)]).unwrap();
    plugin.discover_tests(root, "quiet").unwrap();
    plugin.cancel_test_run(7).unwrap();
    assert!(recorder.calls().is_empty(), "{:?}", recorder.calls());

    // Except that a test run is finished, or it would never end, and a request for a
    // suggestion answered.
    plugin.run_tests(7, root, &["a".into()]).unwrap();
    plugin.debug_test(8, root, "a").unwrap();
    plugin.suggest(&suggestion_request(1, "x", None)).unwrap();
    plugin.suggestion_file_closed(2).unwrap();
    assert_eq!(
        recorder.calls(),
        [
            "xmide.quiet run 7 finished",
            "xmide.quiet run 8 finished",
            "xmide.quiet suggests for 1: None"
        ]
    );
}

#[test]
fn a_plugin_without_a_component_is_loaded_and_never_called() {
    let manifest = r#"
id = "acme.toml"
name = "TOML"
version = "0.1.0"
api_version = "0.1"

[[contributes.languages]]
id = "toml"
patterns = ["*.toml"]
grammar = "toml.wasm"
highlights = "highlights.scm"
"#;
    let folder = folder_with_manifest("no-component", manifest);
    let recorder = Recorder::default();
    let mut plugin = PluginHost::new()
        .load(&folder, Box::new(recorder.clone()))
        .unwrap();
    assert_eq!(plugin.manifest().languages[0].id, "toml");
    // Nothing to activate, and nothing that answers: it is not a failure of the plugin.
    plugin.activate().unwrap();
    let asked = plugin.run_command("anything").unwrap_err();
    assert!(matches!(asked, PluginError::NoComponent { .. }), "{asked}");
    assert_eq!(
        asked.to_string(),
        "plugin acme.toml has no component to call"
    );
    assert!(!plugin.is_failed());
    assert!(recorder.calls().is_empty());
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
fn what_a_plugin_asks_is_answered_once() {
    let (mut plugin, recorder) = load_fixture();
    // What was said since the last time, and the id of the question it was said of.
    let mut seen = 0;
    let mut news = || {
        let mut lines = recorder.calls().split_off(seen);
        seen += lines.len();
        let id = lines.iter().rev().find_map(|line| line.parse::<u64>().ok());
        lines.retain(|line| line.parse::<u64>().is_err());
        (lines, id.unwrap_or_default())
    };
    let answered = |what: &str| vec![format!("xmide.hello message MessageLevel::Info: {what}")];

    plugin.run_command("ask-card").unwrap();
    let (asked, card) = news();
    let last = "Choice { id: \"spades-2500\", label: \"2500 of spades\", note: Some(\"black\"), \
                detail: None, icon: None, chosen: false }";
    let expected = format!("xmide.hello question Which card: 5000 (false), Some({last})");
    assert_eq!(asked, [expected]);
    // Another question at the same time has another id.
    plugin.run_command("ask-name").unwrap();
    let (asked, name) = news();
    let expected = "xmide.hello question The name of the deck: red Some(\"Without spaces\")";
    assert_eq!(asked, [expected]);
    assert_ne!(card, name);

    // Of the text it is told what is typed, and says what is wrong.
    plugin.question_text(name, "my deck").unwrap();
    let wrong =
        "xmide.hello question says Some((MessageLevel::Error, \"\\\"my deck\\\" has a space\"))";
    assert_eq!(news().0, [wrong]);
    plugin.question_text(name, "my-deck").unwrap();
    assert_eq!(news().0, ["xmide.hello question says None"]);
    // Nothing can be said under a list.
    plugin.question_text(card, "a b").unwrap();
    assert_eq!(news().0, [""; 0]);

    let text = Answer::Text("my-deck".into());
    plugin.question_answered(name, &text).unwrap();
    assert_eq!(news().0, answered("Answered: Answer::Text(\"my-deck\")"));
    let chosen = Answer::Chosen(vec!["hearts-7".into()]);
    plugin.question_answered(card, &chosen).unwrap();
    assert_eq!(
        news().0,
        answered("Answered: Answer::Chosen([\"hearts-7\"])")
    );
    // Both are over.
    plugin.question_answered(card, &chosen).unwrap();
    plugin.question_text(name, "a b").unwrap();
    assert_eq!(news().0, [""; 0]);

    // One that the plugin takes away is not answered.
    plugin.run_command("ask-and-close").unwrap();
    let (asked, id) = news();
    let none = "xmide.hello question Never seen: 0 (false), None";
    assert_eq!(asked, [none, "xmide.hello question closed"]);
    plugin.question_answered(id, &Answer::None).unwrap();
    assert_eq!(news().0, [""; 0]);
}

#[test]
fn a_folder_is_opened_on_the_machine_of_a_root_the_plugin_was_asked_about() {
    let (mut plugin, recorder) = load_fixture();
    let error = plugin.run_command("open-deck").unwrap_err();
    assert!(error.to_string().contains("There is no deck"), "{error}");
    plugin
        .open_repository(7, Path::new("/cards"), ".deck")
        .unwrap();
    recorder.0.lock().unwrap().clear();
    plugin.run_command("open-deck").unwrap();
    plugin.run_command("open-deck-here").unwrap();
    plugin.run_command("refused-folders").unwrap();
    assert_eq!(
        *recorder.0.lock().unwrap(),
        [
            "xmide.hello opens \"/cards\" of Some(\"/cards\"): FolderWindow::New",
            "xmide.hello opens \"/cards\" of Some(\"/cards\"): FolderWindow::This",
            "xmide.hello message MessageLevel::Info: \
             Err(\"cards is not an absolute path\")",
            "xmide.hello message MessageLevel::Info: \
             Err(\"/elsewhere is not a project the plugin was asked about\")",
        ]
    );
}

#[test]
fn a_command_knows_the_folders_of_the_window_and_asks_for_another() {
    let (mut plugin, recorder) = load_fixture();
    let open = |path: &str| OpenFolder {
        path: path.into(),
        there: None,
    };
    let mut said = |folders: Vec<OpenFolder>| {
        recorder.0.lock().unwrap().clear();
        plugin.set_open_folders(folders);
        plugin.run_command("ask-folder").unwrap();
        let mut lines = recorder.calls();
        let id: u64 = lines.pop().unwrap().parse().unwrap();
        let answer = Answer::Text("/cards/new".into());
        plugin.question_answered(id, &answer).unwrap();
        (lines, recorder.calls().pop().unwrap())
    };
    let info = "xmide.hello message MessageLevel::Info:";
    let asked = "xmide.hello question a folder: Deal Here".to_owned();
    let (lines, answered) = said(vec![open("/cards"), open("/more")]);
    let all = format!("{info} [\"/cards\", \"/more\"]");
    assert_eq!(lines, [all, asked.clone()]);
    assert_eq!(
        answered,
        format!("{info} Answered: Answer::Text(\"/cards/new\")")
    );
    // Those of the last command, and no others.
    assert_eq!(said(Vec::new()).0, [format!("{info} []"), asked]);
}

#[test]
fn a_provider_moves_only_what_is_in_its_repository_to_the_bin() {
    // Nothing is moved: all of these are refused before, on a system with a bin or without.
    let manifest = fs::read_to_string(fixture_folder().join(MANIFEST_FILE)).unwrap();
    let manifest = manifest.replacen("entry =", "capabilities = [\"process\"]\nentry =", 1);
    let folder = folder_with_manifest("bin", &manifest);
    fs::copy(fixture_folder().join(WASM), folder.join(WASM)).unwrap();
    let recorder = Recorder::default();
    let host = PluginHost::new();
    let may = host.load(&folder, Box::new(recorder.clone())).unwrap();
    let (may_not, other) = load_fixture();
    let has_bin = cfg!(target_os = "macos");
    let inside = match has_bin {
        true => "../cards is not a file inside the repository",
        false => "there is no bin on that system",
    };
    let capability = "the plugin's manifest does not declare the process capability";
    for (mut plugin, recorder, [first, second]) in [
        (may, recorder, [inside, "the repository is not open"]),
        (may_not, other, [capability; 2]),
    ] {
        let cards = Path::new("/cards");
        plugin.open_repository(7, cards, ".deck").unwrap();
        recorder.0.lock().unwrap().clear();
        plugin.run_command("refused-bin").unwrap();
        assert_eq!(
            recorder.calls(),
            [
                format!("xmide.hello message MessageLevel::Info: {has_bin} Err(\"{first}\")"),
                format!("xmide.hello message MessageLevel::Info: false Err(\"{second}\")"),
            ]
        );
    }
}

#[test]
fn a_notification_with_buttons_is_answered_with_the_button_clicked() {
    let (mut plugin, recorder) = load_fixture();
    plugin.run_command("ask").unwrap();
    assert_eq!(
        recorder.calls(),
        ["xmide.hello notification MessageLevel::Info: Do you like cards? [\"Yes\", \"No\"]"]
    );

    // The ids come from one counter for the whole run: the fixture says which it got back.
    plugin.notification_closed(7, Some(1)).unwrap();
    plugin.notification_closed(8, None).unwrap();
    assert_eq!(
        recorder.calls()[1..],
        [
            "xmide.hello message MessageLevel::Info: Notification 7: answer No",
            "xmide.hello message MessageLevel::Info: Notification 8: no answer",
        ]
    );
}

#[test]
fn progress_is_shown_changed_closed_and_cancelled() {
    let (mut plugin, recorder) = load_fixture();
    plugin.run_command("start-work").unwrap();
    let calls = recorder.calls();
    // "xmide.hello progress <id> Show { .. }": the id the plugin was given.
    let id: u64 = calls[0].split(' ').nth(2).unwrap().parse().unwrap();
    let progress = |change: &str| format!("xmide.hello progress {id} {change}");
    assert_eq!(
        calls,
        [progress(
            "Show { title: \"Counting cards\", message: None, percentage: None, cancellable: true }"
        )]
    );

    for _ in 0..4 {
        plugin.run_command("step-work").unwrap();
    }
    let update = |done: u8, percentage: u8| {
        progress(&format!(
            "Update {{ message: Some(\"{done} of 4\"), percentage: Some({percentage}) }}"
        ))
    };
    assert_eq!(
        recorder.calls()[1..],
        [
            update(1, 25),
            update(2, 50),
            update(3, 75),
            progress("Close"),
            "xmide.hello message MessageLevel::Info: Counted the cards".into(),
        ]
    );

    // Started again and cancelled by the user: the plugin is told and stops.
    plugin.run_command("start-work").unwrap();
    let calls = recorder.calls();
    let id: u64 = calls[6].split(' ').nth(2).unwrap().parse().unwrap();
    plugin.notification_closed(id, None).unwrap();
    assert_eq!(
        recorder.calls()[7..],
        ["xmide.hello message MessageLevel::Info: Stopped counting the cards"]
    );
    assert!(plugin.run_command("step-work").is_err());
}

#[test]
fn a_view_is_rendered_and_answers_events_with_patches() {
    let (mut plugin, recorder) = load_fixture();
    let tree = plugin.render_view("greeter").unwrap();
    assert_eq!(tree.root, 1);
    assert_eq!(tree.nodes.len(), 4);
    assert!(matches!(&tree.nodes[0].kind, view::NodeKind::Column));
    assert_eq!(tree.nodes[0].children, [2, 3, 4]);
    assert!(matches!(&tree.nodes[2].kind, view::NodeKind::Button(label) if label == "Greet"));

    // Typing only changes the plugin's state; the click sends a patch back.
    let typed = view::Event::InputChanged(view::InputChange {
        node: 2,
        value: "Ada".into(),
    });
    plugin.handle_event("greeter", &typed).unwrap();
    assert!(recorder.calls().is_empty());
    plugin
        .handle_event("greeter", &view::Event::Click(3))
        .unwrap();
    let calls = recorder.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].starts_with("xmide.hello update greeter: [Patch::SetNode(")
            && calls[0].contains("\"Hello, Ada\""),
        "{}",
        calls[0]
    );

    // Shown again: the tree has what was typed.
    let tree = plugin.render_view("greeter").unwrap();
    assert!(matches!(
        &tree.nodes[1].kind,
        view::NodeKind::TextInput(input) if input.value == "Ada"
    ));

    // Its other view, declared for the secondary side dock, is asked and answered by its own
    // id.
    assert_eq!(plugin.render_view("companion").unwrap().nodes.len(), 4);
    plugin
        .handle_event("companion", &view::Event::Click(3))
        .unwrap();
    let calls = recorder.calls();
    assert!(
        calls[1].starts_with("xmide.hello update companion: "),
        "{}",
        calls[1]
    );

    // A view the manifest does not declare is refused without calling the plugin.
    for result in [
        plugin.render_view("nope").map(|_| ()),
        plugin.handle_event("nope", &view::Event::Click(3)),
    ] {
        match result {
            Err(PluginError::UnknownView { plugin_id, view_id }) => {
                assert_eq!(
                    (plugin_id.as_str(), view_id.as_str()),
                    ("xmide.hello", "nope")
                );
            }
            other => panic!("expected an unknown view, got {other:?}"),
        }
    }
    assert!(!plugin.is_failed());
}

/// A folder of another machine, reached through these files or not at all.
struct There(Option<std::sync::Arc<dyn xm_project::Files>>);

impl xm_plugin_host::FolderElsewhere for There {
    fn files(&self) -> Option<std::sync::Arc<dyn xm_project::Files>> {
        self.0.clone()
    }

    fn list(&self, _: &Path) -> Result<Vec<String>, String> {
        Err("not listed".into())
    }
}

#[test]
fn an_editor_of_a_file_of_another_machine_reads_and_writes_it_there() {
    let (mut plugin, _recorder) = load_fixture();
    let sign = view::Event::Click(2);

    // A machine that is not reached: nothing is read or written at that path here, where
    // there is a file too.
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("card-there");
    fs::create_dir_all(&folder).unwrap();
    let here = &folder.join("birthday.greeting");
    fs::write(here, "of this machine").unwrap();
    let nowhere = std::sync::Arc::new(There(None));
    plugin
        .open_editor_there("greeting-card", 7, here, Some(nowhere))
        .unwrap();
    plugin.editor_event(7, &sign).unwrap();
    for request in [EditorRequest::Save, EditorRequest::Reload] {
        let refused = plugin.editor_request(7, request).unwrap().unwrap_err();
        assert!(refused.starts_with("cannot "), "{refused}");
        assert!(
            refused.ends_with("the machine of the file is not connected"),
            "{refused}"
        );
    }
    assert_eq!(fs::read_to_string(here).unwrap(), "of this machine");
    plugin.close_editor(7).unwrap();

    // Through the files of the other machine: saved there, and read back from there.
    let Some(server) = xm_ssh::test_server::Server::start("plugin-editor") else {
        return;
    };
    let connection = server.open("test").unwrap();
    let files = xm_ssh::SftpFiles::open(&connection).unwrap();
    let there = std::sync::Arc::new(There(Some(std::sync::Arc::new(files))));
    let file = &server.folder.join("birthday.greeting");
    fs::write(file, "Happy birthday").unwrap();
    plugin
        .open_editor_there("greeting-card", 8, file, Some(there))
        .unwrap();
    plugin.editor_event(8, &sign).unwrap();
    assert_eq!(
        plugin.editor_request(8, EditorRequest::Save).unwrap(),
        Ok(())
    );
    assert_eq!(fs::read_to_string(file).unwrap(), "Signed 1 times\n");
    fs::write(file, "Signed 2 times\n").unwrap();
    assert_eq!(
        plugin.editor_request(8, EditorRequest::Reload).unwrap(),
        Ok(())
    );
    // After it was moved, it is still a file of that machine: what was read is saved.
    let moved = &server.folder.join("wishes.greeting");
    fs::rename(file, moved).unwrap();
    plugin.editor_moved(8, moved).unwrap();
    assert_eq!(
        plugin.editor_request(8, EditorRequest::Save).unwrap(),
        Ok(())
    );
    assert_eq!(fs::read_to_string(moved).unwrap(), "Signed 2 times\n");
    assert!(!file.exists());
}

#[test]
fn a_file_too_large_for_the_plugin_is_refused_and_the_plugin_goes_on() {
    let mut plugin = load_fixture_with_tight_limits();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("card-too-large");
    fs::create_dir_all(&folder).unwrap();
    let there = std::sync::Arc::new(There(Some(std::sync::Arc::new(xm_project::LocalFiles))));
    // A file of this machine, and one reached as those of another are.
    for (instance, name, there) in [(7, "here", None), (8, "there", Some(there as _))] {
        let path = &folder.join(name).with_extension("greeting");
        // Larger than the 32 MiB the plugin has.
        fs::File::create(path).unwrap().set_len(40 << 20).unwrap();
        plugin
            .open_editor_there("greeting-card", instance, path, there)
            .unwrap();
        let mut reload = || plugin.editor_request(instance, EditorRequest::Reload);
        let expected = format!(
            "cannot read {}: This file is too large to open (40 MB; the limit is 16 MB).",
            path.display()
        );
        assert_eq!(reload().unwrap(), Err(expected));
        fs::write(path, "Signed 2 times\n").unwrap();
        assert_eq!(reload().unwrap(), Ok(()));
    }
    assert!(!plugin.is_failed());
}

/// Files that take longer to read and write than a call of a plugin under tight limits may.
struct SlowFiles;

impl SlowFiles {
    const TIME: Duration = Duration::from_millis(400);
}

impl xm_project::Files for SlowFiles {
    fn read(
        &self,
        path: &Path,
        limit: u64,
    ) -> xm_project::FileTask<Result<Vec<u8>, xm_project::OpenError>> {
        std::thread::sleep(Self::TIME);
        xm_project::LocalFiles.read(path, limit)
    }

    fn write(&self, path: &Path, bytes: Vec<u8>) -> xm_project::FileTask<std::io::Result<()>> {
        std::thread::sleep(Self::TIME);
        xm_project::LocalFiles.write(path, bytes)
    }

    fn list(&self, _: &Path) -> xm_project::FileTask<std::io::Result<Vec<xm_project::Listed>>> {
        unimplemented!()
    }

    fn real_path(&self, _: &Path) -> xm_project::FileTask<std::io::Result<PathBuf>> {
        unimplemented!()
    }

    fn stamp(&self, _: &Path) -> xm_project::FileTask<Option<xm_project::FileStamp>> {
        unimplemented!()
    }

    fn create(&self, _: &Path, _: bool) -> xm_project::FileTask<std::io::Result<()>> {
        unimplemented!()
    }

    fn create_private(&self, _: &Path) -> xm_project::FileTask<std::io::Result<()>> {
        unimplemented!()
    }

    fn rename(&self, _: &Path, _: &Path) -> xm_project::FileTask<std::io::Result<()>> {
        unimplemented!()
    }

    fn delete(&self, _: &Path, _: xm_project::Delete) -> xm_project::FileTask<std::io::Result<()>> {
        unimplemented!()
    }

    fn delete_empty(&self, _: &Path) -> xm_project::FileTask<std::io::Result<()>> {
        unimplemented!()
    }

    fn holding_folder(&self) -> PathBuf {
        unimplemented!()
    }
}

#[test]
fn the_time_to_read_and_write_the_file_of_an_editor_is_not_the_plugins() {
    let mut plugin = load_fixture_with_tight_limits();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("card-slow");
    fs::create_dir_all(&folder).unwrap();
    let path = &folder.join("birthday.greeting");
    fs::write(path, "Signed 2 times\n").unwrap();
    let there = std::sync::Arc::new(There(Some(std::sync::Arc::new(SlowFiles))));
    plugin
        .open_editor_there("greeting-card", 7, path, Some(there))
        .unwrap();
    for request in [EditorRequest::Reload, EditorRequest::Save] {
        let start = Instant::now();
        assert_eq!(plugin.editor_request(7, request).unwrap(), Ok(()));
        assert!(start.elapsed() >= SlowFiles::TIME);
    }
    // Its own time is still limited.
    let result = plugin.run_command("spin");
    assert!(matches!(result, Err(PluginError::Timeout { .. })));
}

#[test]
fn an_editor_is_opened_per_instance_answers_events_and_is_closed() {
    let (mut plugin, recorder) = load_fixture();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("card-host");
    fs::create_dir_all(&folder).unwrap();
    let path = &folder.join("birthday.greeting");
    fs::write(path, "Happy birthday").unwrap();
    let tree = plugin.open_editor("greeting-card", 7, path).unwrap();
    assert_eq!((tree.root, tree.nodes.len()), (1, 4));
    assert!(matches!(
        &tree.nodes[2].kind,
        view::NodeKind::Text(text) if *text == format!("greeting-card: {}", path.display())
    ));
    // The same file again is another editor, with its own state.
    plugin.open_editor("greeting-card", 8, path).unwrap();

    let sign = view::Event::Click(2);
    plugin.editor_event(7, &sign).unwrap();
    plugin.editor_event(7, &sign).unwrap();
    plugin.editor_event(8, &sign).unwrap();
    // Each signature changes the card and is an unsaved change.
    let calls = recorder.calls();
    let updates = [
        (7, "Signed 1 times"),
        (7, "Signed 2 times"),
        (8, "Signed 1 times"),
    ];
    assert_eq!(calls.len(), 2 * updates.len(), "{calls:?}");
    for (pair, (instance, text)) in calls.chunks(2).zip(updates) {
        let start = format!("xmide.hello update editor {instance}: [Patch::SetNode(");
        assert!(
            pair[0].starts_with(&start) && pair[0].contains(text),
            "{pair:?}"
        );
        assert_eq!(
            pair[1],
            format!("xmide.hello editor {instance} modified: true")
        );
    }

    // The editor is asked to save, undo, redo and reload, and answers each.
    let mut ask = |instance, request| {
        let before = recorder.calls().len();
        let answer = plugin.editor_request(instance, request).unwrap();
        (answer, recorder.calls()[before..].join("; "))
    };
    // Saving writes the card's file, through the host: the plugin has no other way.
    assert_eq!(ask(7, EditorRequest::Save), (Ok(()), String::new()));
    assert_eq!(fs::read_to_string(path).unwrap(), "Signed 2 times\n");
    let (answer, calls) = ask(8, EditorRequest::Undo);
    assert!(
        answer.is_ok() && calls.contains("Signed 0 times"),
        "{calls}"
    );
    assert!(
        calls.ends_with("xmide.hello editor 8 modified: false"),
        "{calls}"
    );
    assert_eq!(ask(8, EditorRequest::Undo), (Ok(()), String::new()));
    let (answer, calls) = ask(7, EditorRequest::Redo);
    assert!(
        answer.is_ok() && calls.contains("Signed 3 times"),
        "{calls}"
    );
    let refused = Err("a card takes two signatures at most".to_string());
    assert_eq!(ask(7, EditorRequest::Save), (refused, String::new()));
    // Reloading reads it back; a file that cannot be read is the plugin's answer.
    let (answer, calls) = ask(7, EditorRequest::Reload);
    assert!(
        answer.is_ok() && calls.contains("Signed 2 times"),
        "{calls}"
    );
    assert!(!calls.contains("modified"), "{calls}");
    fs::remove_file(path).unwrap();
    let (answer, calls) = ask(7, EditorRequest::Reload);
    let error = answer.unwrap_err();
    assert!(
        error.starts_with("cannot read ") && calls.is_empty(),
        "{error}; {calls}"
    );
    fs::write(path, "Happy birthday").unwrap();
    let none = Err("no card 99 is open".to_string());
    assert_eq!(ask(99, EditorRequest::Save), (none, String::new()));

    // The file was renamed: the plugin is told, and saves it where it is now.
    let renamed = &folder.join("wishes.greeting");
    fs::rename(path, renamed).unwrap();
    let before = recorder.calls().len();
    plugin.editor_moved(7, renamed).unwrap();
    let told = format!("card 7 moved to {}", renamed.display());
    assert!(
        recorder.calls()[before].ends_with(&told),
        "{:?}",
        recorder.calls()
    );
    plugin
        .editor_request(7, EditorRequest::Undo)
        .unwrap()
        .unwrap();
    plugin
        .editor_request(7, EditorRequest::Save)
        .unwrap()
        .unwrap();
    assert_eq!(fs::read_to_string(renamed).unwrap(), "Signed 1 times\n");
    assert!(!path.exists());

    // Closed: the plugin is told, and has forgotten the instance.
    let before = recorder.calls().len();
    plugin.close_editor(7).unwrap();
    plugin.editor_event(7, &sign).unwrap();
    assert_eq!(
        recorder.calls()[before..],
        ["xmide.hello log LogLevel::Debug: card 7 closed"]
    );
    let before = recorder.calls().len();

    // An editor of the file's text: given the text and its version, it shows it, and edits
    // it through the host for the version it saw last.
    plugin.open_editor("greeting-text", 9, path).unwrap();
    plugin.editor_text(9, 1, "Happy birthday").unwrap();
    plugin.editor_text(9, 4, "Félicitations").unwrap();
    plugin.editor_event(9, &sign).unwrap();
    let calls = &recorder.calls()[before..];
    assert!(calls[0].contains("update editor 9") && calls[0].contains("v1: Happy birthday"));
    assert!(calls[1].contains("v4: Félicitations"), "{}", calls[1]);
    assert_eq!(
        calls[2..],
        ["xmide.hello edit text 9 v4: [(14, 14, \" -- signed\")]"]
    );
    plugin.close_editor(9).unwrap();

    // An editor the manifest does not declare: refused without calling the plugin.
    let refused = plugin.open_editor("nope", 10, path).unwrap_err();
    assert!(
        matches!(&refused, PluginError::UnknownEditor { editor_id, .. } if editor_id == "nope"),
        "{refused}"
    );
    assert_eq!(
        refused.to_string(),
        "plugin xmide.hello declares no editor nope"
    );
    assert!(!plugin.is_failed());
}

#[test]
fn a_plugin_is_told_about_the_documents_it_decorates_and_decorates_them_while_open() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let path = Path::new("/cards/wishes.greeting");
    let since = |before: usize| recorder.calls()[before..].to_vec();
    let start = recorder.calls().len();

    // Nothing is said about a document that was not opened, and nothing set for it lands.
    plugin.document_text(3, 1, "Hello there").unwrap();
    plugin.document_closed(3).unwrap();
    assert!(since(start).is_empty());

    plugin.document_opened(3, path, Some("greeting")).unwrap();
    plugin.document_text(3, 5, "Hello there\nfriend").unwrap();
    plugin.document_visible(3, 0, 1).unwrap();
    plugin.document_action(3, "count").unwrap();
    let expected = [
        "xmide.hello log LogLevel::Debug: document 3 opened: /cards/wishes.greeting (greeting)",
        "xmide.hello set card on 3 v5: [(0, 5, Some(\"The greeting\"))] \
         [(0, \"18 bytes\", Some(\"count\"))] 0 inline, 1 markers",
        "xmide.hello set authors on 3 v5: [] [(0, \"Alice at the cursor\", None), \
         (1, \"Bob at the cursor\", None)] 0 inline, 0 markers",
        "xmide.hello log LogLevel::Debug: document 3 shows lines 0 to 1",
        "xmide.hello message MessageLevel::Info: Clicked count in document 3",
    ];
    assert_eq!(since(start), expected);

    // An empty text: the plugin takes its set away. A file without a known language.
    let before = recorder.calls().len();
    plugin
        .document_opened(4, Path::new("/cards/other"), None)
        .unwrap();
    plugin.document_text(4, 1, "").unwrap();
    assert!(since(before)[0].ends_with("document 4 opened: /cards/other (no language)"));
    let cleared = ["card", "authors"].map(|set| format!("xmide.hello clear {set} on 4"));
    assert_eq!(since(before)[1..], cleared);

    // Closed: the plugin is told once, and what it sets for it, even then, is dropped.
    let before = recorder.calls().len();
    plugin.document_closed(3).unwrap();
    plugin.document_closed(3).unwrap();
    plugin.document_text(3, 6, "Hello").unwrap();
    let closed = ["xmide.hello log LogLevel::Debug: document 3 closed"];
    assert_eq!(since(before), closed);

    // A plugin that decorates nothing is not given documents.
    let manifest = fs::read_to_string(fixture_folder().join(MANIFEST_FILE)).unwrap();
    let at = manifest.find("[contributes.decorations]").unwrap();
    let folder = folder_with_manifest("no-decorations", &manifest[..at]);
    fs::copy(fixture_folder().join(WASM), folder.join(WASM)).unwrap();
    let recorder = Recorder::default();
    let mut plain = PluginHost::new()
        .load(&folder, Box::new(recorder.clone()))
        .unwrap();
    let refused = plain
        .document_opened(1, path, Some("greeting"))
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "plugin xmide.hello declares no decorations"
    );
    plain.document_text(1, 1, "Hello").unwrap();
    assert!(recorder.calls().is_empty() && !plain.is_failed());
}

/// A request at the end of `text`, in the file 2.
fn suggestion_request(id: u64, text: &str, language: Option<&str>) -> SuggestionRequest {
    SuggestionRequest {
        id,
        file: 2,
        path: "/cards/wishes.greeting".into(),
        language: language.map(Into::into),
        root: Some("/cards".into()),
        version: id + 10,
        text: text.into(),
        cursor: text.len() as u32,
        tab_size: 4,
        insert_spaces: true,
    }
}

#[test]
fn a_plugin_suggests_what_to_write_and_is_told_what_became_of_it() {
    let folder = suggesting_folder("suggesting");
    let recorder = Recorder::default();
    let host = PluginHost::new();
    let mut plugin = host.load(&folder, Box::new(recorder.clone())).unwrap();
    plugin.activate().unwrap();
    let start = recorder.calls().len();
    let mut heard = start;
    let mut since = || {
        let calls = recorder.calls();
        let new = calls[heard..].iter();
        let new: Vec<String> = new.map(|it| it.replace("xmide.hello ", "")).collect();
        heard = calls.len();
        new
    };
    let log = |text: &str| format!("log LogLevel::Debug: {text}");

    // It gets the text, the version, the cursor and the language, and answers once.
    let card = Some("greeting");
    let request = |id, text| suggestion_request(id, text, card);
    plugin.suggest(&request(1, "Hi\nDear")).unwrap();
    let asked = log("suggest 1 in 2 v11 (Some(\"greeting\")) after \"Dear\"");
    let said = "suggests for 1: Some((3, 7, \"Dear friend,\\nhow are you?\"))";
    assert_eq!(since(), [asked, said.into()]);
    plugin.suggest(&request(2, "x")).unwrap();
    assert_eq!(since()[1..], ["suggests for 2: None"]);

    // What became of the one it gave, until it ends; there was none for the other.
    let parts = [
        SuggestionOutcome::Shown,
        SuggestionOutcome::AcceptedPart(9),
        SuggestionOutcome::Accepted,
        SuggestionOutcome::Gone,
    ];
    for outcome in parts {
        plugin.suggestion_outcome(1, outcome).unwrap();
        plugin.suggestion_outcome(2, outcome).unwrap();
    }
    let outcomes = ["Shown", "AcceptedPart(9)", "Accepted"];
    let outcomes = outcomes.map(|it| log(&format!("suggestion 1: SuggestionOutcome::{it}")));
    assert_eq!(since(), outcomes);

    // One it has not answered is taken back once, and what it says then is dropped; so is
    // what it says of one that another took the place of.
    plugin.cancel_suggestion(1).unwrap();
    plugin.suggest(&request(3, "Later")).unwrap();
    plugin.cancel_suggestion(3).unwrap();
    plugin.cancel_suggestion(3).unwrap();
    assert_eq!(since()[1..], [log("suggestion 3 is not wanted")]);
    plugin.suggest(&request(4, "Later")).unwrap();
    plugin.suggest(&request(5, "Later")).unwrap();
    since();
    plugin.cancel_suggestion(4).unwrap();
    assert_eq!(since(), Vec::<String>::new());

    // Taken back when it had given one, which was on its way: that one ends too, once.
    plugin.suggest(&request(6, "Dear")).unwrap();
    since();
    plugin.cancel_suggestion(6).unwrap();
    plugin.cancel_suggestion(6).unwrap();
    plugin
        .suggestion_outcome(6, SuggestionOutcome::Gone)
        .unwrap();
    assert_eq!(since(), [log("suggestion 6: SuggestionOutcome::Gone")]);

    // The file is closed once, for a plugin that was asked about it.
    plugin.suggestion_file_closed(1).unwrap();
    plugin.suggestion_file_closed(2).unwrap();
    plugin.suggestion_file_closed(2).unwrap();
    assert_eq!(since(), [log("no more suggestions in 2")]);

    // It is given no text of another language, nor is a plugin that does not say it suggests.
    let other = suggestion_request(7, "Dear", Some("rust"));
    let refused = plugin.suggest(&other).unwrap_err().to_string();
    assert_eq!(refused, "plugin xmide.hello declares no suggestions there");
    let (mut plain, heard) = load_fixture();
    plain.suggest(&request(1, "Dear")).unwrap_err();
    assert!(since().is_empty() && heard.calls().is_empty() && !plain.is_failed());
}

#[test]
fn a_plugin_is_asked_for_the_tests_of_a_project_and_to_run_and_cancel_them() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let root = Path::new("/cards");
    let since = |before: usize| recorder.calls()[before..].to_vec();
    let start = recorder.calls().len();

    // Only for a kind of project its manifest names, and to run only what it was asked
    // the tests of: the plugin is not called.
    let refused = plugin.discover_tests(root, "cargo").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "plugin xmide.hello finds no tests in cargo"
    );
    let refused = plugin.run_tests(1, root, &[]).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "plugin xmide.hello finds no tests in /cards"
    );
    plugin.cancel_test_run(1).unwrap();
    assert!(since(start).is_empty());

    // Asked, it says what the tests are; what it says of another root is dropped.
    plugin.discover_tests(root, "cards").unwrap();
    let expected = [
        "xmide.hello log LogLevel::Debug: tests of cards in /cards",
        "xmide.hello tests of /cards: [(\"deck\", None, \"Deck\", None), \
         (\"deck::ace\", Some(\"deck\"), \"Ace\", Some(1)), \
         (\"deck::king\", Some(\"deck\"), \"King\", Some(2))]",
    ];
    assert_eq!(since(start), expected);

    // A run: how each test goes, what it prints, and its end, after which nothing is taken.
    let before = recorder.calls().len();
    plugin
        .run_tests(7, root, &["deck::king".to_string()])
        .unwrap();
    let expected = [
        "xmide.hello run 7 printed \"dealing\\n\"",
        "xmide.hello run 7 deck::king: TestState::Running None None",
        "xmide.hello run 7 deck::king: TestState::Failed Some(\"The king is missing\") None",
        "xmide.hello run 7 finished",
    ];
    assert_eq!(since(before), expected);
    plugin.cancel_test_run(7).unwrap();
    assert_eq!(since(before).len(), 4);

    // Every test with no ids; a run that goes on is told when it is no longer wanted.
    let before = recorder.calls().len();
    plugin.run_tests(8, root, &[]).unwrap();
    assert_eq!(since(before).len(), 6);
    assert_eq!(
        since(before)[3],
        "xmide.hello run 8 deck::ace: TestState::Passed None Some(3)"
    );
    let before = recorder.calls().len();
    plugin
        .run_tests(9, root, &["deck::slow".to_string()])
        .unwrap();
    assert_eq!(
        since(before),
        ["xmide.hello run 9 printed \"shuffling\\n\""]
    );
    plugin.cancel_test_run(9).unwrap();
    plugin.cancel_test_run(9).unwrap();
    let cancelled = [
        "xmide.hello run 9 printed \"cancelled\\n\"",
        "xmide.hello run 9 finished",
    ];
    assert_eq!(since(before)[1..], cancelled);

    // A test is debugged as a run too: what the plugin says to debug is taken once, and
    // one it cannot debug is only finished.
    let before = recorder.calls().len();
    plugin.debug_test(10, root, "deck::ace").unwrap();
    let debugged = [
        "xmide.hello run 10 printed \"printing deck::ace\\n\"",
        "xmide.hello run 10 debugs with cards-debug {\"card\": \"/cards/deck::ace\"}",
        "xmide.hello run 10 finished",
    ];
    assert_eq!(since(before), debugged);
    let before = recorder.calls().len();
    plugin.debug_test(11, root, "deck::king").unwrap();
    assert_eq!(since(before).len(), 2);
    let refused = plugin.debug_test(12, Path::new("/elsewhere"), "deck::ace");
    assert_eq!(
        refused.unwrap_err().to_string(),
        "plugin xmide.hello finds no tests in /elsewhere"
    );

    // A run with coverage is a run that the plugin is told is one, when it asks: it
    // says which lines were run, as often as it likes, until it finishes the run. A run
    // without it is told so, as the runs above were.
    let before = recorder.calls().len();
    plugin
        .cover_tests(13, root, &["deck::ace".to_string()])
        .unwrap();
    let covered = [
        "xmide.hello run 13 covered /cards/deck.card: [(0, 9)]",
        "xmide.hello run 13 covered /cards/deck.card: [(0, 2), (2, 0)]",
        "xmide.hello run 13 covered /elsewhere/other.card: [(0, 1)]",
        "xmide.hello run 13 printed \"dealing\\n\"",
    ];
    assert_eq!(since(before)[..4], covered);
    assert_eq!(since(before).len(), 7);
    let refused = plugin.cover_tests(14, Path::new("/elsewhere"), &[]);
    assert_eq!(
        refused.unwrap_err().to_string(),
        "plugin xmide.hello finds no tests in /elsewhere"
    );
}

#[test]
fn a_plugin_is_asked_what_can_be_run_in_a_project() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let start = recorder.calls().len();

    // Only for a kind of project its manifest names: the plugin is not called.
    let refused = plugin.discover_run_configurations(Path::new("/cards"), "cargo");
    let refused = refused.unwrap_err().to_string();
    assert_eq!(refused, "plugin xmide.hello finds nothing to run in cargo");
    assert_eq!(recorder.calls().len(), start);

    // Asked, it says what can be run; what it says of another root is dropped.
    plugin
        .discover_run_configurations(Path::new("/cards"), "cards")
        .unwrap();
    let expected = [
        "xmide.hello log LogLevel::Debug: what runs of cards in /cards",
        "xmide.hello runs in /cards: | \
         deal (Deal the cards): deal [\"--from\", \"/cards/cards.toml\"] in None \
         with [(\"DECK\", \"full\")] | \
         shuffle (Shuffle): bin/shuffle [] in Some(\"/cards/tools\") with []",
    ];
    assert_eq!(recorder.calls()[start..], expected);
}

#[test]
fn a_plugin_records_what_a_run_configuration_does() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let cards = Path::new("/cards");
    let runs = |id: &str| RunConfiguration {
        id: id.into(),
        label: id.into(),
        program: "deal".into(),
        args: Vec::new(),
        cwd: None,
        env: Vec::new(),
        debug: None,
    };
    let start = |plugin: &mut Plugin, id, what| {
        plugin.start_profile(id, "counter", Measure::Cpu, cards, runs(what));
    };
    let last = || recorder.calls().last().unwrap().clone();

    // Only what its manifest says, and where it was asked what can be run: the plugin is not
    // called.
    start(&mut plugin, 1, "deal");
    let refused = "xmide.hello profile 1: Err(\"Card counter records nothing in /cards\")";
    assert_eq!(last(), refused);
    plugin.discover_run_configurations(cards, "cards").unwrap();
    plugin.start_profile(2, "counter", Measure::Memory, cards, runs("deal"));
    let refused = "xmide.hello profile 2: Err(\"Card counter does not measure that\")";
    assert_eq!(last(), refused);
    plugin.start_profile(3, "timer", Measure::Cpu, cards, runs("deal"));
    let refused = "xmide.hello profile 3: Err(\"plugin xmide.hello has no profiler timer\")";
    assert_eq!(last(), refused);

    // What it says is one profile; what is wrong in it is refused, and so is what comes late.
    let before = recorder.calls().len();
    start(&mut plugin, 4, "deal");
    let expected = [
        "xmide.hello log LogLevel::Debug: Ok(()) Err(\"there is no frame 7\")",
        "xmide.hello profile 4: Ok(\"8 Microseconds: main:None 0/8, deal:Some(4) 3/8, \
         shuffle:None 5/5\")",
        "xmide.hello log LogLevel::Debug: Err(\"there is no such profile, or it is over\")",
    ];
    assert_eq!(recorder.calls()[before + 1..], expected);

    // One that goes on until it is stopped has a folder for its files, which it can read, also
    // one larger than those of a project, and which goes with it.
    let folder_of = |line: &str| PathBuf::from(line.rsplit_once(" into ").unwrap().1);
    start(&mut plugin, 5, "shuffle");
    let folder = folder_of(&last());
    assert!(folder.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "only its user can look into it");
    }
    let comment = "x".repeat(9 * 1024 * 1024);
    let stacks = format!("#{comment}\nmain;shuffle 1000");
    fs::write(folder.join("stacks.txt"), stacks).unwrap();
    start(&mut plugin, 6, "shuffle");
    let other = folder_of(&last());
    plugin.stop_profile(5);
    let stopped = "xmide.hello profile 5: Ok(\"1000 Microseconds: main:None 0/1000, \
                   shuffle:None 1000/1000\")";
    assert_eq!(last(), stopped);
    assert!(!folder.exists() && other.exists());
    // It is over: stopped again, nothing happens.
    let before = recorder.calls().len();
    plugin.stop_profile(5);
    assert_eq!(recorder.calls().len(), before);

    // It says why it cannot; and if it fails, or is unloaded, nothing is left without an end.
    start(&mut plugin, 7, "score");
    let refused = "xmide.hello profile 7: Err(\"only cards are counted\")";
    assert_eq!(last(), refused);
    start(&mut plugin, 8, "crash");
    let calls = recorder.calls();
    let mut ended = calls[calls.len() - 2..].to_vec();
    ended.sort_unstable();
    assert!(
        ended[0].starts_with("xmide.hello profile 6: Err("),
        "{ended:?}"
    );
    assert!(
        ended[1].starts_with("xmide.hello profile 8: Err("),
        "{ended:?}"
    );
    assert!(!other.exists());
    start(&mut plugin, 9, "deal");
    assert!(
        last().starts_with("xmide.hello profile 9: Err("),
        "{}",
        last()
    );

    let (mut plugin, recorder) = load_fixture();
    plugin.discover_run_configurations(cards, "cards").unwrap();
    start(&mut plugin, 1, "shuffle");
    let before = recorder.calls().len();
    drop(plugin);
    let expected = "xmide.hello profile 1: Err(\"the plugin that recorded it was stopped\")";
    assert_eq!(recorder.calls()[before..], [expected]);
}

#[test]
fn a_provider_of_source_control_says_what_its_repositories_are_until_they_are_closed() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let since = |start: usize| recorder.calls()[start..].to_vec();
    let start = recorder.calls().len();
    let (red, spare) = (Path::new("/decks/red"), Path::new("/decks/red/spare"));

    // Only for what its manifest says marks a repository: the plugin is not called.
    let refused = plugin.open_repository(1, red, ".git").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "plugin xmide.hello has no repositories marked by .git"
    );
    assert!(since(start).is_empty());

    // Two repositories, each on its own: what they are and what changed in them.
    plugin.open_repository(1, red, ".deck").unwrap();
    plugin.open_repository(2, spare, "spare.pile").unwrap();
    let hand = "hand (In Hand): hearts/queen.greeting FileState::Modified, \
                spades/ace.greeting FileState::Renamed from ace.greeting";
    let table = "table (On the Table): joker.greeting FileState::TypeChanged";
    let changes = |repository: u64, drawn: &str| {
        format!("xmide.hello changes of {repository}: | {hand}{drawn} | {table}")
    };
    let expected = [
        "xmide.hello repository 1: red RepositoryKind::Main of None at \
         Some(\"main (detached: false) after Some(\\\"table/main\\\") +2 -1, None\"), in []"
            .to_string(),
        changes(1, ""),
        "xmide.hello repository 2: spare RepositoryKind::Worktree of Some(\"/decks/red\") at \
         Some(\"spare (detached: false) after None +0 -0, Some(\\\"Shuffling 1/3\\\")\"), \
         in [\"/decks/red/box\"]"
            .to_string(),
        changes(2, ""),
    ];
    assert_eq!(since(start), expected);

    // An id that is open is not given to another repository.
    assert!(matches!(
        plugin.open_repository(2, red, ".deck"),
        Err(PluginError::RepositoryOpen { repository: 2, .. })
    ));

    // It reports again when it likes; what it says of one it was never given is dropped.
    let start = recorder.calls().len();
    plugin.run_command("draw-a-card").unwrap();
    let drawn = ", drawn-0.greeting FileState::Added";
    assert_eq!(since(start), [changes(1, drawn), changes(2, drawn)]);

    // Something changed in one, and the plugin is told which part of it.
    let told = |files: bool, state: bool| scm::RepositoryChanges { files, state };
    let start = recorder.calls().len();
    plugin.repository_changed(1, told(true, false)).unwrap();
    plugin.repository_changed(2, told(false, true)).unwrap();
    plugin.repository_changed(7, told(true, true)).unwrap();
    let two = format!("{drawn}, drawn-1.greeting FileState::Added");
    assert_eq!(since(start), [changes(1, drawn), changes(2, &two)]);

    // Closed, it is told once, and what it says of that one from then on is dropped.
    let start = recorder.calls().len();
    plugin.close_repository(1).unwrap();
    plugin.close_repository(1).unwrap();
    plugin.close_repository(7).unwrap();
    let told = "xmide.hello message MessageLevel::Info: Closed the deck in /decks/red";
    assert_eq!(since(start), [told]);
    let start = recorder.calls().len();
    plugin.run_command("draw-a-card").unwrap();
    assert_eq!(since(start), [changes(2, drawn)]);

    // It comes back with another id, and is a repository as any other.
    let start = recorder.calls().len();
    plugin.open_repository(3, red, ".deck").unwrap();
    assert_eq!(since(start).len(), 2);
    assert_eq!(since(start)[1], changes(3, ""));
}

#[test]
fn an_action_with_a_message_is_given_it_and_its_provider_sets_it() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let root = Path::new("/decks/red");
    plugin.open_repository(1, root, ".deck").unwrap();
    let seen = recorder.calls().len();
    plugin.run_repository_action(1, 1, "bid", &[], Some("two\nspades"));
    plugin.run_repository_action(2, 1, "bid", &[], Some(""));
    let expected = [
        r#"xmide.hello log LogLevel::Debug: bid in 1: "two\nspades""#,
        r#"message in 1: "" for Some("two\nspades")"#,
        "action 1 ended: None",
        r#"xmide.hello log LogLevel::Debug: bid in 1: """#,
        r#"message in 1: "" for Some("")"#,
        "action 2 ended: None",
    ];
    assert_eq!(recorder.calls()[seen..], expected);
    // Where there is no repository nothing is done, nor written.
    plugin.run_repository_action(3, 7, "bid", &[], Some("one"));
    assert_eq!(recorder.calls()[seen + 6..], ["action 3 ended: None"]);
}

#[test]
fn an_action_in_a_repository_ends_once_when_its_provider_says_so() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    plugin
        .open_repository(1, Path::new("/decks/red"), ".deck")
        .unwrap();
    let mut seen = recorder.calls().len();
    let mut run = |run: u64, repository: u64, action: &str, targets: &[scm::ActionTarget]| {
        plugin.run_repository_action(run, repository, action, targets, None);
        let lines = recorder.calls().split_off(seen);
        seen += lines.len();
        lines
    };
    let hand = |files: &[&str]| scm::ActionTarget {
        group: "hand".into(),
        files: files.iter().map(ToString::to_string).collect(),
        lines: None,
        items: Vec::new(),
    };
    let log = |what: &str| format!("xmide.hello log LogLevel::Debug: {what}");

    // Of files, told together, and it ends before the call returns.
    let played = run(1, 1, "play", &[hand(&["a", "b/c"])]);
    let told = log("play in 1: [\"hand [\\\"a\\\", \\\"b/c\\\"]\"]");
    assert_eq!(played, [told, "action 1 ended: None".into()]);
    let failed = run(2, 1, "tear", &[hand(&["a"])]);
    assert_eq!(
        failed[1],
        "action 2 ended: Some(\"the cards are too thick\")"
    );
    // One goes on until another ends it; what is said of one that has ended is dropped.
    assert_eq!(run(3, 1, "shuffle", &[]), [log("shuffle in 1: []")]);
    assert_eq!(
        run(4, 1, "stop-shuffling", &[])[1..],
        [
            "action 3 ended: Some(\"it was stopped\")",
            "action 4 ended: None"
        ]
    );
    // Of lines of a file, with the versions they are of.
    let range = |start, end| scm::LineRange { start, end };
    let version = |id: &str| scm::FileVersion {
        id: id.into(),
        title: id.into(),
        stamp: Some("1".into()),
    };
    let lines = scm::ChosenLines {
        compare: scm::Comparison {
            old: version("dealt"),
            new: None,
        },
        blocks: vec![
            scm::LineBlock {
                old: range(2, 4),
                new: range(2, 2),
            },
            scm::LineBlock {
                old: range(7, 8),
                new: range(5, 9),
            },
        ],
    };
    let target = scm::ActionTarget {
        lines: Some(lines),
        ..hand(&["a"])
    };
    let told = "turn in 1: [\"hand [\\\"a\\\"] 2..4 as 2..2, 7..8 as 5..9 since dealt 1\"]";
    assert_eq!(
        run(8, 1, "turn", &[target]),
        [log(told), "action 8 ended: None".into()]
    );
    // Of items of a list.
    let piles = scm::ActionTarget {
        group: "piles".into(),
        items: vec!["pile-1".into(), "pile-2".into()],
        ..hand(&[])
    };
    let told = log("play in 1: [\"piles [] and pile-1 and pile-2\"]");
    assert_eq!(run(9, 1, "play", &[piles])[0], told);
    // Where there is no repository nothing is done.
    assert_eq!(run(5, 7, "play", &[]), ["action 5 ended: None"]);

    // A plugin that crashes in something else ends what it was doing, and does no more.
    run(6, 1, "shuffle", &[]);
    let crashed = plugin.run_command("crash").unwrap_err().to_string();
    let lines = recorder.calls();
    let ended = lines.iter().filter(|line| line.starts_with("action 6 "));
    let expected = format!("action 6 ended: {:?}", Some(&crashed));
    assert_eq!(ended.collect::<Vec<_>>(), [&expected]);
    plugin.run_repository_action(7, 1, "play", &[], None);
    let last = recorder.calls().pop().unwrap();
    assert!(last.starts_with("action 7 ended: Some("), "{last}");
}

#[test]
fn a_plugin_that_crashes_on_a_version_of_a_file_answers_all_of_them_once() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let red = Path::new("/decks/red");
    plugin.open_repository(1, red, ".deck").unwrap();
    plugin.read_file_version(1, 1, "printed", "a");
    plugin.read_file_version(2, 1, "dealt", "crash");
    let lines = recorder.calls().into_iter();
    let mut lines: Vec<_> = lines.filter(|it| it.starts_with("version ")).collect();
    lines.sort();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].starts_with("version 1: Err("), "{lines:?}");
    assert!(lines[1].starts_with("version 2: Err("), "{lines:?}");
}

#[test]
fn a_set_of_changes_is_shown_and_followed_until_its_page_is_closed() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let red = Path::new("/decks/red");
    plugin.open_repository(1, red, ".deck").unwrap();
    let before = recorder.calls().len();
    plugin.run_repository_action(1, 1, "compare", &[], None);
    let shown = "show hands in 1: [\"hearts/queen.greeting\", \"score.greeting generated\", \
                 \"spades/ace.greeting\"] [(\"joker\", false)]";
    assert_eq!(recorder.calls()[before + 1], shown);
    // The user turns its switch, and closes it.
    let mut tell = |repository, event| {
        let before = recorder.calls().len();
        plugin
            .change_set_event(repository, "hands", &event)
            .unwrap();
        recorder.calls().split_off(before)
    };
    let joker = scm::SetSwitch {
        id: "joker".into(),
        label: "With the Joker".into(),
        is_on: true,
    };
    let updated = "update hands in 1: [\"hearts/queen.greeting\", \"score.greeting generated\", \
                   \"spades/ace.greeting\", \"joker.greeting\"] [(\"joker\", true)]";
    assert_eq!(tell(1, scm::SetEvent::Switched(joker)), [updated]);
    let closed = "xmide.hello log LogLevel::Debug: hands of 1 was closed";
    assert_eq!(tell(1, scm::SetEvent::Closed), [closed]);
    // Nothing of a repository that is not open.
    assert_eq!(tell(7, scm::SetEvent::Closed), [""; 0]);
}

#[test]
fn an_action_on_a_commit_or_a_name_ends_once_as_the_others_do() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let red = Path::new("/decks/red");
    plugin.open_repository(1, red, ".deck").unwrap();
    let mut run = |run, repository, action: &str, target: scm::HistoryTarget| {
        let before = recorder.calls().len();
        let file = (action == "take").then_some("score.greeting");
        plugin.run_history_action(run, repository, action, &target, file);
        recorder.calls().split_off(before)
    };
    let two = || scm::HistoryTarget::Commits(vec!["game-1".into(), "game-3".into()]);
    let hands = r#"["hearts/queen.greeting", "score.greeting generated", "spades/ace.greeting"]"#;
    let shown = [
        r#"xmide.hello log LogLevel::Debug: compare in 1: HistoryTarget::Commits(["game-1", "game-3"])"#.to_owned(),
        format!(r#"show game-1 to game-3 in 1: {hands} [("joker", false)]"#),
        "action 1 ended: None".to_owned(),
    ];
    assert_eq!(run(1, 1, "compare", two()), shown);
    let name = scm::HistoryTarget::Name("decks/half".into());
    let taken = [
        r#"xmide.hello log LogLevel::Debug: take in 1: HistoryTarget::Name("decks/half") for score.greeting"#,
        r#"action 2 ended: Some("the cards are too thick")"#,
    ];
    assert_eq!(run(2, 1, "take", name), taken);
    // Where there is no repository nothing is done.
    assert_eq!(run(3, 7, "compare", two()), ["action 3 ended: None"]);
    let ended = run(4, 1, "crash", two());
    let ended: Vec<_> = ended.iter().filter(|it| it.starts_with("action")).collect();
    assert!(
        ended.len() == 1 && ended[0].starts_with("action 4 ended: Some("),
        "{ended:?}"
    );
}

#[test]
fn the_history_of_a_repository_is_read_in_pages() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let red = Path::new("/decks/red");
    plugin.open_repository(1, red, ".deck").unwrap();
    let mut read = |request, repository, query: &scm::HistoryQuery, after, count| {
        let before = recorder.calls().len();
        plugin.read_history(request, repository, query, after, count);
        let lines = recorder.calls().split_off(before).into_iter();
        let answers = lines.filter(|it| it.starts_with("history "));
        answers.collect::<Vec<_>>()
    };
    let all = scm::HistoryQuery {
        names: Vec::new(),
        file: None,
        lines: None,
        author: None,
        text: None,
    };
    // A merge and its two sides, and where the next page goes on.
    let first = r#"game-5 ["game-4", "game-3"] ["main"]; game-4 ["game-2"] []; game-3 ["game-2"] ["half", "table/main"]"#;
    let answer = |request: u64, commits: &str, next: Option<&str>| {
        let next = next.map(str::to_owned);
        [format!(
            "history {request}: {:?}",
            Ok::<_, ()>((commits, next))
        )]
    };
    assert_eq!(read(1, 1, &all, None, 3), answer(1, first, Some("game-3")));
    let rest = r#"game-2 ["game-1"] []; game-1 [] ["new"]"#;
    assert_eq!(read(2, 1, &all, Some("game-3"), 3), answer(2, rest, None));
    // What is asked for reaches the plugin.
    let half = scm::HistoryQuery {
        names: vec!["decks/half".into()],
        ..all.clone()
    };
    let line = first.split("; ").last().unwrap();
    assert_eq!(read(3, 1, &half, None, 1), answer(3, line, Some("game-3")));
    let bob = scm::HistoryQuery {
        author: Some("bob".into()),
        ..all.clone()
    };
    assert_eq!(read(4, 1, &bob, None, 9), answer(4, line, None));
    let hand = |file: Option<&str>, text: &str| scm::HistoryQuery {
        file: file.map(Into::into),
        text: Some(text.into()),
        ..all.clone()
    };
    let hearts = r#"game-4 ["game-2"] []"#;
    let query = hand(Some("hearts/queen.greeting"), "BY HAND");
    assert_eq!(read(5, 1, &query, None, 9), answer(5, hearts, None));

    // Why it cannot be read, also where there is no repository.
    let lost = "history 6: Err(\"no such game\")";
    assert_eq!(read(6, 1, &all, Some("game-9"), 3), [lost]);
    let closed = "history 7: Err(\"the repository is not open any more\")";
    assert_eq!(read(7, 7, &all, None, 3), [closed]);
    let crashed = read(8, 1, &hand(None, "crash"), None, 3);
    assert_eq!(crashed.len(), 1);
    assert!(crashed[0].starts_with("history 8: Err("), "{crashed:?}");
}

#[test]
fn text_for_the_output_panel_arrives_as_it_is_written() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let before = recorder.calls().len();
    plugin.run_command("write-output").unwrap();
    let written = [
        r#"xmide.hello output "The deck has ""#,
        r#"xmide.hello output "52 cards\n""#,
    ];
    assert_eq!(recorder.calls()[before..], written);
}

#[test]
fn the_names_of_a_repository_are_given_once() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let red = Path::new("/decks/red");
    plugin.open_repository(1, red, ".deck").unwrap();
    plugin.read_names(1, 1);
    plugin.read_names(2, 7);
    let calls = recorder.calls().into_iter();
    let names: Vec<_> = calls.filter(|it| it.starts_with("names ")).collect();
    let all = r#"names 1: Ok(["decks/main", "decks/half", "table/main", "marks/new"])"#;
    let closed = r#"names 2: Err("the repository is not open any more")"#;
    assert_eq!(names, [all, closed]);
}

#[test]
fn a_version_of_a_file_is_always_answered_once() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    for (id, root) in [(1, "/decks/red"), (2, "/decks/blue")] {
        plugin
            .open_repository(id, Path::new(root), ".deck")
            .unwrap();
    }
    let seen = std::cell::Cell::new(recorder.calls().len());
    let answers = || {
        let lines = recorder.calls().split_off(seen.get());
        seen.set(seen.get() + lines.len());
        let answers = lines.into_iter().filter(|it| it.starts_with("version "));
        answers.collect::<Vec<_>>()
    };
    let closed =
        |request: u64| format!("version {request}: Err(\"the repository is not open any more\")");

    plugin.read_file_version(1, 1, "dealt", "a/b.greeting");
    let text = "version 1: Ok(Some(\"a/b.greeting of 1, dealt\\n\"))";
    assert_eq!(answers(), [text]);
    plugin.read_file_version(2, 1, "dealt", "joker.greeting");
    assert_eq!(answers(), ["version 2: Ok(None)"]);
    // One is answered later, and why it cannot be.
    plugin.read_file_version(3, 1, "printed", "a");
    assert_eq!(answers(), [""; 0]);
    plugin.read_file_version(4, 1, "dealt", "joker.greeting");
    let later = "version 3: Err(\"nobody remembers\")";
    assert_eq!(answers(), [later, "version 4: Ok(None)"]);

    // Of a repository that is not open, or is closed before the answer: not the others.
    plugin.read_file_version(5, 7, "dealt", "a");
    assert_eq!(answers(), [closed(5)]);
    plugin.read_file_version(6, 1, "printed", "a");
    plugin.read_file_version(7, 2, "printed", "a");
    plugin.close_repository(1).unwrap();
    assert_eq!(answers(), [closed(6)]);
    // The plugin crashes in something else, and is asked again.
    let crashed = plugin.run_command("crash").unwrap_err().to_string();
    assert_eq!(
        answers(),
        [format!("version 7: {:?}", Err::<(), _>(&crashed))]
    );
    plugin.read_file_version(8, 2, "dealt", "a");
    let after = answers();
    assert!(
        after.len() == 1 && after[0].starts_with("version 8: Err("),
        "{after:?}"
    );
}

#[test]
fn a_plugin_reads_its_own_settings_and_is_told_which_changed() {
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let text = |it: &str| SettingValue::Text(it.into());
    let values = |greeting: &str, loud: bool| {
        BTreeMap::from([
            ("greeting".to_string(), text(greeting)),
            ("loud".to_string(), SettingValue::Bool(loud)),
            // Not of the manifest: dropped.
            ("other".to_string(), text("x")),
        ])
    };
    let told = |text: &str| {
        format!("xmide.hello message MessageLevel::Info: Settings changed: {text}; another's: none")
    };
    let since = |start: usize| recorder.calls()[start..].to_vec();

    // From the defaults: only what differs. The project's value is for its files.
    let start = recorder.calls().len();
    let project = (Some(PathBuf::from("/work/a")), values("Hi", false));
    plugin
        .set_settings(vec![(None, values("Hello", true)), project.clone()])
        .unwrap();
    assert_eq!(
        since(start),
        [told("greeting = Hello / Hi, loud = true / false")]
    );

    // The same again: not told. The project gone: its value is the user's again.
    let start = recorder.calls().len();
    plugin
        .set_settings(vec![(None, values("Hello", true)), project])
        .unwrap();
    assert!(since(start).is_empty());
    plugin
        .set_settings(vec![(None, values("Hello", true))])
        .unwrap();
    let back = "greeting = Hello / Hello, loud = true / true";
    assert_eq!(since(start), [told(back)]);
}

#[test]
fn a_plugin_writes_only_its_own_settings_and_what_they_can_be() {
    let (mut plugin, recorder) = load_fixture();
    plugin.run_command("shout").unwrap();
    let said = |text: &str| format!("xmide.hello message MessageLevel::Info: {text}");
    assert_eq!(
        recorder.calls(),
        [
            said("other: Err(\"other is not a setting in the manifest\")"),
            "xmide.hello sets loud: Bool(true)".to_owned(),
            said("loud: Ok(())"),
            said("loud: Err(\"loud must be true or false\")"),
            said("greeting: Err(\"greeting may have 65536 bytes at most, not 65537\")"),
            "xmide.hello sets greeting: Text(\"One\")".to_owned(),
            said("greeting: Ok(())"),
            "xmide.hello sets greeting: Text(\"Two\")".to_owned(),
            said("greeting: Ok(())"),
        ]
    );
}

#[test]
fn a_plugin_gives_its_language_servers_settings_in_the_projects_it_was_asked_about() {
    // The fixture with a server that takes settings, and one that does not.
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("server-settings");
    fs::create_dir_all(&folder).unwrap();
    fs::copy(
        fixture_folder().join(common::WASM),
        folder.join(common::WASM),
    )
    .unwrap();
    let server = |id: &str, settings: &str| {
        format!(
            "\n[[contributes.language-servers]]\nid = \"{id}\"\nlanguages = [\"greeting\"]\n\
             projects = [\"cards\"]\nprogram = \"ls\"\n{settings}\n"
        )
    };
    let manifest = fs::read_to_string(fixture_folder().join(MANIFEST_FILE)).unwrap();
    let manifest = manifest.replace("entry = ", "capabilities = [\"process\"]\nentry = ")
        + &server("cards-ls", "settings = {}")
        + &server("plain-ls", "");
    fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();
    let recorder = Recorder::default();
    let mut plugin = PluginHost::new()
        .load(&folder, Box::new(recorder.clone()))
        .unwrap();
    plugin.activate().unwrap();
    let about_servers = || -> Vec<String> {
        let mut calls = recorder.calls();
        calls.retain(|line| line.contains("settings of"));
        calls
    };

    let cards = Path::new("/cards");
    plugin.discover_run_configurations(cards, "cards").unwrap();
    let given = |settings: &str| format!("xmide.hello settings of cards-ls in /cards: {settings}");
    let first = given(r#"Some("{\"cards\":{\"greeting\":\"Hello\"}}")"#);
    assert_eq!(about_servers(), std::slice::from_ref(&first));

    // Refused, and nobody hears of it: a root it was not asked about, servers it cannot set,
    // and what is not a JSON object.
    let start = recorder.calls().len();
    plugin.run_command("refused-settings").unwrap();
    let refused = [
        "/elsewhere is not a project the plugin was asked about",
        "nobody is not a language server with settings in the manifest",
        "plain-ls is not a language server with settings in the manifest",
        "the settings are not a JSON object",
        "the settings are not JSON: EOF while parsing an object at line 1 column 1",
    ];
    let refused = refused.map(|it| format!("xmide.hello message MessageLevel::Info: Err({it:?})"));
    assert_eq!(recorder.calls()[start..], refused);

    // The project closed, they are forgotten, once.
    plugin.project_closed(cards, "cards").unwrap();
    plugin.project_closed(cards, "cards").unwrap();
    assert_eq!(about_servers(), [first, given("None")]);
}

#[test]
fn a_plugin_is_told_once_that_a_project_it_was_asked_about_is_closed() {
    let root = cards_folder("closed-project");
    let (mut plugin, recorder) = load_fixture();
    plugin.activate().unwrap();
    let since = |start: usize| recorder.calls()[start..].to_vec();
    let start = recorder.calls().len();

    // Not of a project it was not asked about.
    plugin.project_closed(&root, "cards").unwrap();
    assert!(since(start).is_empty());

    // Asked in both ways, it is told once; the files are out of its reach by then.
    plugin.discover_tests(&root, "cards").unwrap();
    plugin.discover_run_configurations(&root, "cards").unwrap();
    plugin.run_tests(1, &root, &[]).unwrap();
    plugin.project_closed(&root, "other").unwrap();
    let start = recorder.calls().len();
    plugin.project_closed(&root, "cards").unwrap();
    plugin.project_closed(&root, "cards").unwrap();
    let told = format!(
        "xmide.hello message MessageLevel::Info: \
         Closed the cards in {}: its files are out of reach",
        root.display()
    );
    assert_eq!(since(start), std::slice::from_ref(&told));
    // Its tests cannot be run until it is asked about them again.
    assert!(matches!(
        plugin.run_tests(2, &root, &[]),
        Err(PluginError::NoTests { .. })
    ));

    // It comes back: the plugin is asked again, and told again.
    plugin.discover_run_configurations(&root, "cards").unwrap();
    let start = recorder.calls().len();
    plugin.project_closed(&root, "cards").unwrap();
    assert_eq!(since(start), [told]);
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
        Err(PluginError::Trap { plugin_id, reason }) => {
            assert_eq!(plugin_id, "xmide.hello");
            // Short enough to show to the user: the cause, without the backtrace.
            assert!(
                !reason.contains('\n') && reason.contains("unreachable"),
                "{reason}"
            );
        }
        other => panic!("expected a trap, got {other:?}"),
    }
    assert_stopped(&mut plugin);
}

/// A project with a hundred files, beside one that is not of it.
fn cards_folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let root = folder.join("root");
    fs::create_dir_all(root.join("more")).unwrap();
    fs::write(folder.join("secret"), "secret").unwrap();
    fs::write(root.join("cards.toml"), "ace").unwrap();
    fs::write(root.join("more/jokers.toml"), "").unwrap();
    for index in 0..100 {
        fs::write(root.join(format!("more/{index}.txt")), "").unwrap();
    }
    root
}

#[test]
fn a_plugin_reads_the_files_of_the_projects_it_is_asked_about_and_no_others() {
    let root = cards_folder("files-of-a-project");
    let (mut plugin, recorder) = load_fixture();
    let read = |plugin: &mut Plugin| plugin.run_command("read-cards").unwrap_err().to_string();

    // Not yet asked about any.
    let refused = " is not a project the plugin was asked about";
    assert!(read(&mut plugin).ends_with(refused));

    plugin.discover_tests(&root, "cards").unwrap();
    let outside = "../secret is not inside the project";
    assert!(read(&mut plugin).ends_with(outside));
    let shown = recorder.calls().pop().unwrap();
    assert!(
        shown.ends_with("cards.toml, more/jokers.toml: ace"),
        "{shown}"
    );
    assert!(!plugin.is_failed());
}

/// A folder of another machine: the files of this one stand in for its files, and its own
/// list of them has less than the disk.
struct Elsewhere(bool);

impl xm_plugin_host::FolderElsewhere for Elsewhere {
    fn files(&self) -> Option<Arc<dyn xm_project::Files>> {
        self.0.then(|| Arc::new(xm_project::LocalFiles) as _)
    }

    fn list(&self, _: &Path) -> Result<Vec<String>, String> {
        Ok(vec!["cards.toml".into()])
    }
}

#[test]
fn the_files_of_a_project_on_another_machine_are_not_those_of_this_one() {
    let root = cards_folder("files-of-another-machine");
    let (mut plugin, recorder) = load_fixture();
    let run = |plugin: &mut Plugin, command: &str| plugin.run_command(command);

    plugin.set_root_elsewhere(&root, Some(Arc::new(Elsewhere(true))));
    plugin.discover_tests(&root, "cards").unwrap();
    // Read through what reaches that machine, under the same limits.
    let outside = run(&mut plugin, "read-cards").unwrap_err().to_string();
    assert!(outside.ends_with("../secret is not inside the project"));
    let shown = recorder.calls().pop().unwrap();
    assert!(shown.ends_with(": cards.toml: ace"), "{shown}");

    // Not reached: nothing is read, though the same path is a folder of this machine.
    plugin.set_root_elsewhere(&root, Some(Arc::new(Elsewhere(false))));
    let lost = run(&mut plugin, "read-cards").unwrap_err().to_string();
    assert!(lost.ends_with("the machine of the project is not connected"));

    // Closed, and asked about again as a project of this machine.
    plugin.project_closed(&root, "cards").unwrap();
    plugin.set_root_elsewhere(&root, None);
    plugin.discover_tests(&root, "cards").unwrap();
    assert!(run(&mut plugin, "read-cards").is_err());
    let shown = recorder.calls().pop().unwrap();
    assert!(shown.ends_with("cards.toml, more/jokers.toml: ace"));

    // Still so when the folder around it is a project of a machine that is not reached; and
    // the opposite.
    let around = root.parent().unwrap();
    let there = |reached| -> Option<Arc<dyn xm_plugin_host::FolderElsewhere>> {
        Some(Arc::new(Elsewhere(reached)))
    };
    for (outer, inner, list) in [
        (there(false), None, "cards.toml, more/jokers.toml: ace"),
        (None, there(true), ": cards.toml: ace"),
        (there(false), there(true), ": cards.toml: ace"),
    ] {
        plugin.set_root_elsewhere(around, outer);
        plugin.discover_tests(around, "cards").unwrap();
        plugin.set_root_elsewhere(&root, inner);
        plugin.discover_tests(&root, "cards").unwrap();
        assert!(run(&mut plugin, "read-cards").is_err());
        let shown = recorder.calls().pop().unwrap();
        assert!(shown.ends_with(list), "{shown}");
    }
    assert!(!plugin.is_failed());
}

#[test]
fn the_time_to_read_files_has_its_own_budget() {
    let root = cards_folder("time-to-read-files");
    // Half a second in all, of which the plugin's own is a small part of its 200 ms.
    let mut plugin = load_fixture_with_tight_limits();
    plugin.discover_tests(&root, "cards").unwrap();
    plugin.run_command("read-for-long").unwrap();
    plugin.run_command("read-for-long").unwrap();

    // Past the budget of the files, they are refused and the plugin goes on.
    let limits = Limits {
        files_timeout: Duration::from_millis(100),
        ..Limits::default()
    };
    let mut plugin = PluginHost::with_limits(limits)
        .load(fixture_folder(), Box::new(Recorder::default()))
        .unwrap();
    plugin.discover_tests(&root, "cards").unwrap();
    for _ in 0..2 {
        let error = plugin.run_command("read-for-long").unwrap_err();
        assert!(error.to_string().ends_with("reading files takes too long"));
    }
    assert!(!plugin.is_failed());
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
    fs::copy(fixture_folder().join(WASM), folder.join(WASM)).unwrap();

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
    // An icon that is not there, then one that is not an image. The component is not looked
    // at yet.
    let keys = "entry = \"hello_plugin.wasm\"\nicon = \"images/icon.svg\"";
    let with_icon = manifest.replacen("entry = \"hello_plugin.wasm\"", keys, 1);
    let no_icon = folder_with_manifest("no-icon", &with_icon);
    let icon = no_icon.join("images/icon.svg");
    let _ = fs::remove_file(&icon);
    let refused = |reason: &str| match load_error(&no_icon) {
        error @ PluginError::Icon { .. } => {
            let start = format!("cannot load plugin icon {}: {reason}", icon.display());
            assert!(error.to_string().starts_with(&start), "{error}");
        }
        other => panic!("expected an icon error, got {other:?}"),
    };
    refused("");
    fs::create_dir_all(icon.parent().unwrap()).unwrap();
    fs::write(&icon, "not an image").unwrap();
    refused("it is not an SVG image: ");
    fs::write(&icon, vec![b' '; 300 * 1024]).unwrap();
    refused("it is 300 KB; the limit is 256 KB");

    // The icon of a language is read with the plugin too, and a wrong one keeps it out.
    let keys = "[[contributes.languages]]\nid = \"card\"\npatterns = [\"*.card\"]\n\
                icon = \"images/card.svg\"\n";
    let with_language = format!("{manifest}\n{keys}");
    let no_icon = folder_with_manifest("no-language-icon", &with_language);
    let icon = no_icon.join("images/card.svg");
    let _ = fs::remove_file(&icon);
    match load_error(&no_icon) {
        PluginError::Icon { path, .. } => assert_eq!(path, icon),
        other => panic!("expected an icon error, got {other:?}"),
    }
    // With the picture there, the fixture loads and has it for that language, drawn as the
    // plugin's own would be, the same for dark themes.
    fs::create_dir_all(icon.parent().unwrap()).unwrap();
    let square = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'/>";
    fs::write(&icon, square).unwrap();
    let wasm = "hello_plugin.wasm";
    fs::copy(fixture_folder().join(wasm), no_icon.join(wasm)).unwrap();
    let host = PluginHost::new();
    let plugin = host.load(&no_icon, Box::new(Recorder::default()));
    let plugin = plugin.expect("the fixture loads with the icon of a language");
    let [(language, picture)] = plugin.language_icons() else {
        panic!("one language has an icon");
    };
    assert_eq!((language.as_str(), picture.light.size), ("card", 64));
    assert_eq!(picture.light, picture.dark);

    // The icons of agents are read in the same way, for a plugin that is only its manifest.
    let catalog = "id = \"acme.agents\"\nname = \"Agents\"\nversion = \"0.1.0\"\n\
                   api_version = \"0.1\"\ncapabilities = [\"process\"]\n\
                   [[contributes.agents]]\nid = \"plain\"\nname = \"Plain\"\nprogram = \"plain\"\n\
                   [[contributes.agents]]\nid = \"drawn\"\nname = \"Drawn\"\nprogram = \"drawn\"\n\
                   icon = \"images/light.svg\"\nicon_dark = \"images/dark.svg\"\n";
    let agents = folder_with_manifest("agent-icons", catalog);
    let (light, dark) = (
        agents.join("images/light.svg"),
        agents.join("images/dark.svg"),
    );
    fs::create_dir_all(light.parent().unwrap()).unwrap();
    fs::write(&light, square).unwrap();
    let _ = fs::remove_file(&dark);
    match load_error(&agents) {
        PluginError::Icon { path, .. } => assert_eq!(path, dark),
        other => panic!("expected an icon error, got {other:?}"),
    }
    let filled = "<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'>\
                  <rect width='8' height='8' fill='#fff'/></svg>";
    fs::write(&dark, filled).unwrap();
    let plugin = host.load(&agents, Box::new(Recorder::default()));
    let plugin = plugin.expect("a plugin with agents loads without a component");
    let [(agent, picture)] = plugin.agent_icons() else {
        panic!("one agent has an icon");
    };
    assert_eq!((agent.as_str(), picture.light.size), ("drawn", 64));
    assert_ne!(picture.light, picture.dark);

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

#[test]
fn a_view_tab_is_an_editor_instance_the_plugin_opens_retitles_focuses_and_closes() {
    let (mut plugin, recorder) = load_fixture();
    let no_tab = plugin.run_command("close-card").unwrap_err();
    assert!(
        matches!(&no_tab, PluginError::Command { message, .. } if message == "no card is open in a tab"),
        "{no_tab}"
    );

    // Each tab gets an instance id of the host's, apart from those of editors for files.
    plugin.run_command("open-card").unwrap();
    plugin.run_command("open-card").unwrap();
    assert_eq!(
        recorder.calls(),
        [
            "xmide.hello open tab 0 \"Card\" with 4 nodes",
            "xmide.hello open tab 1 \"Card\" with 4 nodes"
        ]
    );

    // From then on it is one of the plugin's editors: events, patches, unsaved changes.
    let second = FIRST_TAB_INSTANCE + 1;
    plugin.editor_event(second, &view::Event::Click(2)).unwrap();
    let calls = recorder.calls();
    assert!(calls[2].contains("Signed 1 times"), "{}", calls[2]);
    assert!(calls[3].ends_with("modified: true"), "{}", calls[3]);
    assert_eq!(
        calls[4..],
        [
            "xmide.hello tab 1 title: Card (1)",
            "xmide.hello tab 1 state: Some(\"1\")"
        ]
    );
    assert_eq!(
        plugin.editor_request(second, EditorRequest::Undo).unwrap(),
        Ok(())
    );
    // It has no file to save to.
    let refused = plugin.editor_request(second, EditorRequest::Save).unwrap();
    assert!(refused.unwrap_err().contains("is not open"));

    // The plugin asks for it to be shown and to be closed; told it is closed, it forgets.
    let before = recorder.calls().len();
    plugin.run_command("focus-card").unwrap();
    plugin.run_command("close-card").unwrap();
    plugin.close_editor(second).unwrap();
    plugin.run_command("focus-card").unwrap();
    let closed = format!("xmide.hello log LogLevel::Debug: card {second} closed");
    assert_eq!(
        recorder.calls()[before..],
        [
            "xmide.hello focus tab 1",
            "xmide.hello close tab 1",
            closed.as_str(),
            "xmide.hello focus tab 0"
        ]
    );

    // A tab comes back from the state the plugin gave it in an earlier run: a new instance
    // with the plugin's tree for that state, and one of its view tabs from then on.
    let (restored, tree) = plugin.restore_tab("2").unwrap().unwrap();
    assert_eq!(restored, FIRST_TAB_INSTANCE + 2);
    let texts = |tree: &view::Tree| {
        let text = |node: &view::Node| match &node.kind {
            view::NodeKind::Text(text) => Some(text.clone()),
            _ => None,
        };
        tree.nodes.iter().filter_map(text).collect::<Vec<_>>()
    };
    assert_eq!(texts(&tree), ["Signed 2 times", "2 open"]);
    let before = recorder.calls().len();
    plugin
        .editor_event(restored, &view::Event::Click(2))
        .unwrap();
    assert_eq!(
        recorder.calls()[before + 2..],
        [
            "xmide.hello tab 2 title: Card (3)",
            "xmide.hello tab 2 state: Some(\"3\")"
        ]
    );
    // A state the plugin cannot read is refused: there is no tab. The instance it was
    // offered is not given to another tab.
    let refused = plugin.restore_tab("many").unwrap().unwrap_err();
    assert_eq!(refused, "\"many\" is not the state of a card");
    plugin.run_command("open-card").unwrap();
    let opened = "xmide.hello open tab 4 \"Card\" with 4 nodes";
    assert_eq!(recorder.calls().last().unwrap(), opened);
}

#[test]
fn a_table_says_how_many_rows_it_has_and_gives_them_a_page_at_a_time() {
    struct Tables(Arc<Mutex<Vec<view::Patch>>>, Arc<Mutex<Option<view::Tree>>>);
    impl HostHandler for Tables {
        fn log(&mut self, _: &str, _: LogLevel, _: &str) {}
        fn show_message(&mut self, _: &str, _: MessageLevel, _: &str) {}
        fn update_view(&mut self, _: &str, _: &str, _: Vec<view::Patch>) {}
        fn open_tab(&mut self, _: &str, _: u64, _: &str, tree: view::Tree) {
            *self.1.lock().unwrap() = Some(tree);
        }
        fn update_editor(&mut self, _: &str, _: u64, patches: Vec<view::Patch>) {
            self.0.lock().unwrap().extend(patches);
        }
    }
    let (patches, tree) = (Arc::default(), Arc::default());
    let handler = Tables(Arc::clone(&patches), Arc::clone(&tree));
    let mut plugin = PluginHost::new()
        .load(fixture_folder(), Box::new(handler))
        .expect("the fixture plugin loads");

    // The tree has the table, not its million rows.
    plugin.run_command("open-squares").unwrap();
    let tree = tree.lock().unwrap().take().unwrap();
    let [node] = &tree.nodes[..] else {
        panic!("{tree:?}");
    };
    let view::NodeKind::Table(table) = &node.kind else {
        panic!("{node:?}");
    };
    assert_eq!((table.row_count, table.columns.len()), (1_000_000, 2));

    // Asked for rows, the plugin gives those; at the end of the table, the ones there are.
    let mut ask = |first, count| {
        let node = node.id;
        let range = view::RowRange { node, first, count };
        let event = view::Event::RowsNeeded(range);
        plugin.editor_event(FIRST_TAB_INSTANCE, &event).unwrap();
        match patches.lock().unwrap().pop() {
            Some(view::Patch::SetRows(page)) => (page.first, page.rows),
            other => panic!("{other:?}"),
        }
    };
    let (first, rows) = ask(1000, 50);
    assert_eq!((first, rows.len()), (1000, 50));
    assert_eq!(rows[3], ["1003", "1006009"]);
    let (first, rows) = ask(999_990, 50);
    assert_eq!((first, rows.len()), (999_990, 10));

    // Asked for another order or a filter, the plugin sets the table again: the order
    // asked for, the rows the filter leaves, and another version of the data.
    let mut request = |event| {
        plugin.editor_event(FIRST_TAB_INSTANCE, &event).unwrap();
        let patch = patches.lock().unwrap().pop();
        match patch.map(|patch| match patch {
            view::Patch::SetNode(node) => node.kind,
            other => panic!("{other:?}"),
        }) {
            Some(view::NodeKind::Table(table)) => table,
            other => panic!("{other:?}"),
        }
    };
    let sort = Some(view::TableSort {
        column: 1,
        descending: true,
    });
    let node = node.id;
    let sorted = request(view::Event::SortRequested(view::SortRequest { node, sort }));
    let order = sorted.sorted_by.map(|sort| (sort.column, sort.descending));
    assert_eq!(
        (order, sorted.version),
        (Some((1, true)), table.version + 1)
    );
    let filter = view::FilterRequest {
        node,
        column: 0,
        text: "1000".into(),
    };
    let filtered = request(view::Event::FilterRequested(filter));
    assert_eq!(
        (filtered.row_count, filtered.version),
        (1000, sorted.version + 1)
    );
    let range = view::RowRange {
        node,
        first: 0,
        count: 2,
    };
    let rows = view::Event::RowsNeeded(range);
    plugin.editor_event(FIRST_TAB_INSTANCE, &rows).unwrap();
    match patches.lock().unwrap().pop() {
        Some(view::Patch::SetRows(page)) => assert_eq!(page.rows[1][0], "998000"),
        other => panic!("{other:?}"),
    }
}
