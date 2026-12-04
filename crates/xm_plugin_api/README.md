# xm_plugin_api

The plugin-facing API of xmide. One crate, used from both sides:

- the IDE uses it to read plugin manifests (`Manifest`) and, later, to host plugins;
- a plugin uses it, with the `guest` feature, to implement the API in Rust.

The contract itself is the WIT package in [`wit/`](wit/plugin.wit) (`xmide:plugin`), whose
major.minor version is the manifest's `api_version`. Changing the manifest format or the WIT
files is a change to the plugin API and needs a recorded decision.

## Writing a plugin in Rust

A plugin is a folder with an `xmide-plugin.toml` manifest and a WebAssembly component. The
component is a Rust library crate built for `wasm32-wasip2`.

### 1. Set up the target (once)

```sh
rustup target add wasm32-wasip2
```

Nothing else is needed: for this target `cargo build` produces a component directly.

### 2. Create the crate

`Cargo.toml`:

```toml
[package]
name = "hello-plugin"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
xm_plugin_api = { path = "<xmide>/ide/crates/xm_plugin_api", features = ["guest"] }
```

`src/lib.rs`: implement `Plugin` on a type and export it once.

```rust
use xm_plugin_api::guest::{self, LogLevel, MessageLevel, Plugin};

struct Hello;

impl Plugin for Hello {
    // Called once, after the component is loaded.
    fn activate() {
        guest::log(LogLevel::Info, "hello plugin activated");
    }

    // `id` is a command id from the manifest; an error is a message for the user.
    fn run_command(id: String) -> Result<(), String> {
        match id.as_str() {
            "say-hello" => {
                guest::show_message(MessageLevel::Info, "Hello from a plugin");
                Ok(())
            }
            _ => Err(format!("unknown command: {id}")),
        }
    }
}

xm_plugin_api::export_plugin!(Hello);
```

`xmide-plugin.toml`, next to `Cargo.toml` (format: decision-6):

```toml
id = "acme.hello"
name = "Hello"
version = "0.1.0"
api_version = "0.1"
entry = "hello_plugin.wasm"

[[contributes.commands]]
id = "say-hello"
title = "Hello: Say Hello"
```

### 3. Build

```sh
cargo build --target wasm32-wasip2 --release
```

The component is `target/wasm32-wasip2/release/hello_plugin.wasm` (the crate name with `_` for
`-`). `entry` is a path inside the plugin folder, so copy the file next to the manifest, or
point `entry` at where it is built.

A complete example is the fixture the tests build:
[`tests/fixtures/hello-plugin`](tests/fixtures/hello-plugin).

## What a plugin can call

`xm_plugin_api::guest` re-exports the host functions of the WIT package. In API 0.1:

| Function | Effect |
| --- | --- |
| `log(level, message)` | A line in the IDE's log, tagged with the plugin id |
| `show_message(level, message)` | A notification shown to the user |
