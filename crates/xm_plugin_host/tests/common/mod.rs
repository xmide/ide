//! The fixture plugin of `xm_plugin_api`, built for `wasm32-wasip2`
//! (`rustup target add wasm32-wasip2`), shared by the test files.
#![allow(dead_code)] // Each test file uses a part of it.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

use xm_plugin_api::MANIFEST_FILE;

const TARGET: &str = "wasm32-wasip2";

/// The fixture's component, as its manifest names it.
pub const WASM: &str = "hello_plugin.wasm";

/// A plugin folder holding the fixture's manifest and its component, built once per test run.
pub fn fixture_folder() -> &'static Path {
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
pub fn folder_with_manifest(name: &str, manifest: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();
    folder
}
