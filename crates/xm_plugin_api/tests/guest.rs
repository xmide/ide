//! The guest bindings must let a plugin crate build into a component of the `plugin` world.
//! Builds the fixture plugin for `wasm32-wasip2` (`rustup target add wasm32-wasip2`).

use std::{env, fs, path::Path, process::Command};

use wit_parser::{
    WorldItem, WorldKey,
    decoding::{DecodedWasm, decode},
};
use xm_plugin_api::{MANIFEST_FILE, Manifest};

const TARGET: &str = "wasm32-wasip2";

#[test]
fn the_fixture_plugin_builds_into_a_component_of_the_plugin_world() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hello-plugin");
    let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("hello-plugin");

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(cargo)
        .args(["build", "--locked", "--target", TARGET, "--target-dir"])
        .arg(&target_dir)
        .current_dir(&fixture)
        .output()
        .expect("cargo runs");
    assert!(
        output.status.success(),
        "building the fixture plugin for {TARGET} failed (is the target installed? \
         `rustup target add {TARGET}`):\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let manifest = Manifest::parse(&fs::read_to_string(fixture.join(MANIFEST_FILE)).unwrap())
        .expect("the fixture's manifest is valid");
    let wasm = target_dir
        .join(TARGET)
        .join("debug")
        .join(manifest.entry.as_ref().unwrap());
    let DecodedWasm::Component(resolve, world) = decode(&fs::read(&wasm).unwrap()).unwrap() else {
        panic!("{} is not a component", wasm.display());
    };
    let world = &resolve.worlds[world];

    let exports: Vec<&str> = world
        .exports
        .iter()
        .filter_map(|(key, item)| match (key, item) {
            (WorldKey::Name(name), WorldItem::Function(_)) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        exports,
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

    let imports_host = world.imports.keys().any(|key| match key {
        WorldKey::Interface(id) => resolve.id_of(*id).as_deref() == Some("xmide:plugin/host@0.1.0"),
        WorldKey::Name(_) => false,
    });
    assert!(imports_host, "the component imports xmide:plugin/host");
}

/// The Rust block of the README that holds `needle`, as it is written there.
fn readme_block(readme: &str, fence: &str, needle: &str) -> String {
    let opening = format!("```{fence}\n");
    let blocks = readme.split(&opening).skip(1);
    let mut blocks = blocks.filter_map(|rest| rest.split_once("\n```").map(|(block, _)| block));
    let block = blocks.find(|block| block.contains(needle));
    block
        .unwrap_or_else(|| panic!("no {fence} block with {needle}"))
        .to_owned()
}

/// What the README tells a reader to write is a plugin: its `src/lib.rs` builds into a
/// component as it is written, with its `Cargo.toml`, and its manifest is one.
#[test]
fn the_plugin_of_the_readme_builds_as_it_is_written() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let readme = fs::read_to_string(here.join("README.md")).unwrap();
    let source = readme_block(&readme, "rust", "export_plugin!");
    let cargo_toml = readme_block(&readme, "toml", "crate-type");
    let manifest = readme_block(&readme, "toml", "api_version");

    let manifest = Manifest::parse(&manifest).expect("the README's manifest is valid");
    assert_eq!(
        manifest.entry.as_deref(),
        Some(Path::new("hello_plugin.wasm"))
    );

    // A crate of its own, outside the workspace, with the place of this crate filled in.
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("readme-plugin");
    fs::create_dir_all(folder.join("src")).unwrap();
    let placeholder = "<xmide>/ide/crates/xm_plugin_api";
    assert!(cargo_toml.contains(placeholder));
    let cargo_toml = cargo_toml.replace(placeholder, &here.to_string_lossy());
    fs::write(
        folder.join("Cargo.toml"),
        format!("{cargo_toml}\n\n[workspace]\n"),
    )
    .unwrap();
    fs::write(folder.join("src/lib.rs"), source).unwrap();
    // The same dependencies as the fixture, so nothing new has to be fetched.
    let lock = here.join("tests/fixtures/hello-plugin/Cargo.lock");
    fs::copy(lock, folder.join("Cargo.lock")).unwrap();

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(cargo)
        .args(["build", "--locked", "--target", TARGET, "--target-dir"])
        .arg(folder.join("target"))
        .current_dir(&folder)
        .output()
        .expect("cargo runs");
    assert!(
        output.status.success(),
        "the plugin of the README does not build:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let wasm = folder
        .join("target")
        .join(TARGET)
        .join("debug")
        .join(manifest.entry.as_ref().unwrap());
    assert!(matches!(
        decode(&fs::read(&wasm).unwrap()).unwrap(),
        DecodedWasm::Component(..)
    ));
}
