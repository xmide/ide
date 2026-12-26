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

/// Builds the plugin crate in `source` for [`TARGET`] and returns the folder its component
/// is in. `name` keeps the builds of different plugins apart.
fn build(source: &Path, name: &str, release: bool) -> PathBuf {
    let target_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-build"));
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(cargo)
        .args(["build", "--locked", "--target", TARGET, "--target-dir"])
        .arg(&target_dir)
        .args(release.then_some("--release"))
        .current_dir(source)
        .output()
        .expect("cargo runs");
    assert!(
        output.status.success(),
        "building {} for {TARGET} failed (is the target installed? \
         `rustup target add {TARGET}`):\n{}",
        source.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let profile = if release { "release" } else { "debug" };
    target_dir.join(TARGET).join(profile)
}

/// A plugin folder holding the fixture's manifest and its component, built once per test run.
pub fn fixture_folder() -> &'static Path {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER.get_or_init(|| fixture_folder_of("hello-plugin", WASM))
}

/// [`fixture_folder`] for the fixture plugin `name`, whose component is called `wasm`. Built
/// each time it is called.
pub fn fixture_folder_of(name: &str, wasm: &str) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../xm_plugin_api/tests/fixtures");
    let source = source.join(name);
    let built = build(&source, name, false);

    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::copy(source.join(MANIFEST_FILE), folder.join(MANIFEST_FILE)).unwrap();
    fs::copy(built.join(wasm), folder.join(wasm)).unwrap();
    folder
}

/// A plugin folder called `name` with the fixture as one that gives suggestions in greeting
/// cards.
pub fn suggesting_folder(name: &str) -> PathBuf {
    let manifest = fs::read_to_string(fixture_folder().join(MANIFEST_FILE)).unwrap();
    let manifest = manifest.replacen("entry =", "capabilities = [\"text\"]\nentry =", 1);
    let suggestions = "\n[contributes.suggestions]\nlanguages = [\"greeting\"]\n";
    let folder = folder_with_manifest(name, &(manifest + suggestions));
    fs::copy(fixture_folder().join(WASM), folder.join(WASM)).unwrap();
    folder
}

/// A plugin folder holding the example plugin (`examples/counter-plugin`) as its guide says
/// to build it: its manifest, and its release component where the manifest expects it.
pub fn example_folder() -> PathBuf {
    example_folder_of("counter-plugin")
}

/// [`example_folder`] for the example plugin in `examples/<name>`.
pub fn example_folder_of(name: &str) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let source = source.join(name);
    let built = build(&source, name, true);

    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let manifest = fs::read_to_string(source.join(MANIFEST_FILE)).unwrap();
    let entry = xm_plugin_api::Manifest::parse(&manifest)
        .unwrap()
        .entry
        .unwrap();
    let component = folder.join(&entry);
    fs::create_dir_all(component.parent().unwrap()).unwrap();
    fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();
    fs::copy(built.join(entry.file_name().unwrap()), component).unwrap();
    folder
}

/// A plugin folder with only the given manifest in it.
pub fn folder_with_manifest(name: &str, manifest: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(MANIFEST_FILE), manifest).unwrap();
    folder
}
