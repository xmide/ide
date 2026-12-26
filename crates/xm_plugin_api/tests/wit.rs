//! The WIT package in `wit/` must parse and resolve, and say what the rest of the crate says.

use std::path::Path;

use wit_parser::{Resolve, WorldItem, WorldKey};
use xm_plugin_api::API_VERSION;

fn names<'a>(items: impl Iterator<Item = (&'a WorldKey, &'a WorldItem)>) -> Vec<&'a str> {
    items
        .filter_map(|(key, item)| match (key, item) {
            (WorldKey::Name(name), WorldItem::Function(_)) => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_wit_package_resolves_and_has_the_v0_plugin_world() {
    let mut resolve = Resolve::default();
    let (package, _) = resolve
        .push_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("wit"))
        .expect("the WIT package parses and resolves");
    let package = &resolve.packages[package];

    assert_eq!(package.name.namespace, "xmide");
    assert_eq!(package.name.name, "plugin");
    let version = package.name.version.as_ref().expect("a package version");
    assert_eq!(
        format!("{}.{}", version.major, version.minor),
        API_VERSION,
        "the WIT package version and the manifest api_version go together"
    );

    let host = &resolve.interfaces[package.interfaces["host"]];
    let mut functions: Vec<&str> = host.functions.keys().map(String::as_str).collect();
    functions.sort_unstable();
    assert_eq!(
        functions,
        [
            "cancel-wake",
            "close-progress",
            "get-setting",
            "log",
            "open-folder",
            "open-folders",
            "set-setting",
            "set-view-badge",
            "show-message",
            "show-notification",
            "show-progress",
            "update-progress",
            "update-view",
            "wake-after",
            "write-output"
        ]
    );

    let world = &resolve.worlds[package.worlds["plugin"]];
    assert_eq!(
        names(world.exports.iter()),
        [
            "activate",
            "handle-settings-changed",
            "run-command",
            "run-server-command",
            "render-view",
            "handle-event",
            "open-editor",
            "handle-editor-event",
            "handle-editor-text",
            "handle-editor-request",
            "handle-editor-moved",
            "restore-tab",
            "close-editor",
            "handle-document-opened",
            "handle-document-text",
            "handle-document-visible",
            "handle-document-action",
            "handle-document-closed",
            "suggest",
            "cancel-suggestion",
            "handle-suggestion-outcome",
            "handle-suggestion-file-closed",
            "discover-tests",
            "run-tests",
            "debug-test",
            "cancel-test-run",
            "discover-run-configurations",
            "start-profile",
            "stop-profile",
            "handle-project-closed",
            "open-repository",
            "repository-changed",
            "run-repository-action",
            "run-history-action",
            "read-file-version",
            "read-history",
            "read-names",
            "handle-change-set",
            "close-repository",
            "handle-notification-closed",
            "handle-question-text",
            "handle-question-answered",
            "handle-wake",
            "handle-process-output",
            "handle-process-exit"
        ]
    );

    let process = &resolve.interfaces[package.interfaces["process"]];
    let functions: Vec<&str> = process.functions.keys().map(String::as_str).collect();
    assert_eq!(
        functions,
        [
            "spawn",
            "spawn-background",
            "spawn-asking",
            "write-stdin",
            "close-stdin",
            "interrupt",
            "kill"
        ]
    );

    let scm = &resolve.interfaces[package.interfaces["scm"]];
    let functions: Vec<&str> = scm.functions.keys().map(String::as_str).collect();
    assert_eq!(
        functions,
        [
            "show-changes",
            "update-changes",
            "give-file-version",
            "give-history",
            "give-names",
            "finish-action",
            "set-message",
            "set-repository",
            "set-changes",
            "set-lists",
            "set-ignored",
            "has-bin",
            "move-to-bin"
        ]
    );

    let suggestions = &resolve.interfaces[package.interfaces["suggestions"]];
    let functions: Vec<&str> = suggestions.functions.keys().map(String::as_str).collect();
    assert_eq!(functions, ["give"]);

    let questions = &resolve.interfaces[package.interfaces["questions"]];
    let functions: Vec<&str> = questions.functions.keys().map(String::as_str).collect();
    assert_eq!(
        functions,
        [
            "ask-choice",
            "ask-text",
            "ask-folder",
            "set-text-message",
            "close-question"
        ]
    );

    let files = &resolve.interfaces[package.interfaces["files"]];
    let functions: Vec<&str> = files.functions.keys().map(String::as_str).collect();
    assert_eq!(functions, ["list-files", "read-file"]);

    let editor = &resolve.interfaces[package.interfaces["editor"]];
    let functions: Vec<&str> = editor.functions.keys().map(String::as_str).collect();
    assert_eq!(
        functions,
        [
            "update",
            "edit-text",
            "set-modified",
            "read-file",
            "write-file"
        ]
    );
    assert!(editor.types.contains_key("request"));
    assert!(editor.types.contains_key("instance-id"));
    assert!(editor.types.contains_key("text-edit"));

    let tab = &resolve.interfaces[package.interfaces["tab"]];
    let functions: Vec<&str> = tab.functions.keys().map(String::as_str).collect();
    assert_eq!(
        functions,
        ["open", "set-title", "focus", "close", "set-state"]
    );

    let tests = &resolve.interfaces[package.interfaces["tests"]];
    let functions: Vec<&str> = tests.functions.keys().map(String::as_str).collect();
    assert_eq!(
        functions,
        [
            "set-items",
            "report",
            "output",
            "debug",
            "with-coverage",
            "coverage",
            "finish"
        ]
    );
    let types: Vec<&str> = tests.types.keys().map(String::as_str).collect();
    // The first is the `run` interface's, used here.
    assert_eq!(
        types,
        [
            "run-debug",
            "run-id",
            "test-item",
            "test-state",
            "test-result",
            "line-coverage",
            "file-coverage"
        ]
    );
    assert!(
        world
            .imports
            .keys()
            .any(|key| *key == WorldKey::Interface(package.interfaces["tests"])),
        "the plugin world imports the tests interface"
    );

    let run = &resolve.interfaces[package.interfaces["run"]];
    let functions: Vec<&str> = run.functions.keys().map(String::as_str).collect();
    assert_eq!(functions, ["set-configurations"]);
    let types: Vec<&str> = run.types.keys().map(String::as_str).collect();
    assert_eq!(
        types,
        [
            "debug-request",
            "build-step",
            "run-debug",
            "run-configuration"
        ]
    );
    assert!(
        world
            .imports
            .keys()
            .any(|key| *key == WorldKey::Interface(package.interfaces["run"])),
        "the plugin world imports the run interface"
    );

    let profiling = &resolve.interfaces[package.interfaces["profiling"]];
    let functions: Vec<&str> = profiling.functions.keys().map(String::as_str).collect();
    assert_eq!(functions, ["add-frames", "add-samples", "finish", "fail"]);

    let servers = &resolve.interfaces[package.interfaces["language-servers"]];
    let functions: Vec<&str> = servers.functions.keys().map(String::as_str).collect();
    assert_eq!(functions, ["set-settings"]);
    assert!(
        world
            .imports
            .keys()
            .any(|key| *key == WorldKey::Interface(package.interfaces["language-servers"])),
        "the plugin world imports the language-servers interface"
    );

    let decorations = &resolve.interfaces[package.interfaces["decorations"]];
    let functions: Vec<&str> = decorations.functions.keys().map(String::as_str).collect();
    assert_eq!(functions, ["set", "clear"]);
    let types: Vec<&str> = decorations.types.keys().map(String::as_str).collect();
    assert_eq!(
        types,
        [
            "document-id",
            "theme-color",
            "color",
            "range-style",
            "range-decoration",
            "line-text",
            "inline-text",
            "marker-icon",
            "gutter-marker",
            "decoration-set"
        ]
    );
    assert!(
        world
            .imports
            .keys()
            .any(|key| *key == WorldKey::Interface(package.interfaces["decorations"])),
        "the plugin world imports the decorations interface"
    );

    let view = &resolve.interfaces[package.interfaces["view"]];
    let mut types: Vec<&str> = view.types.keys().map(String::as_str).collect();
    types.sort_unstable();
    assert_eq!(
        types,
        [
            "canvas",
            "canvas-size",
            "code",
            "event",
            "filter-request",
            "image",
            "input-change",
            "link-click",
            "modifiers",
            "node",
            "node-id",
            "node-kind",
            "patch",
            "point",
            "pointer-action",
            "pointer-button",
            "pointer-event",
            "row-page",
            "row-range",
            "sort-request",
            "table",
            "table-column",
            "table-sort",
            "text-input",
            "tree"
        ]
    );
    assert!(
        world
            .imports
            .keys()
            .any(|key| *key == WorldKey::Interface(package.interfaces["host"])),
        "the plugin world imports the host interface"
    );
}
