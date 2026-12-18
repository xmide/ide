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
    let wasm = target_dir.join(TARGET).join("debug").join(&manifest.entry);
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
            "run-command",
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
            "discover-tests",
            "run-tests",
            "debug-test",
            "cancel-test-run",
            "discover-run-configurations",
            "handle-notification-closed",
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
