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
use xm_plugin_api::guest::{self, LogLevel, MessageLevel, Plugin, process, view};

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

    // The tree of a view from the manifest, each time the IDE starts showing it.
    fn render_view(_view_id: String) -> view::Tree {
        let text = view::NodeKind::Text("Hello".into());
        view::Tree {
            root: 1,
            nodes: vec![view::Node { id: 1, kind: text, children: vec![] }],
        }
    }

    // What the user did in a view: a click, or new text in a text input.
    fn handle_event(_view_id: String, _event: view::Event) {}

    // What a process the plugin started printed, and its end (see "Processes").
    fn handle_process_output(_: process::ProcessId, _: process::OutputStream, _: Vec<u8>) {}

    fn handle_process_exit(_: process::ProcessId, _exit_code: Option<i32>) {}
}

xm_plugin_api::export_plugin!(Hello);
```

Every plugin implements the whole trait for now, including one without views (return any
small tree: `render_view` is only called for views the manifest declares) or without processes
(leave the two handlers empty).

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

A complete example, with the steps to install it in a running xmide and to reload it after a
change, is [`examples/counter-plugin`](../../examples/counter-plugin). The plugin the tests
use, with commands that crash and probe the sandbox on purpose, is
[`tests/fixtures/hello-plugin`](tests/fixtures/hello-plugin).

## Views

A view is a tree of nodes the plugin describes and the IDE draws (`guest::view`, from
[`wit/view.wit`](wit/view.wit)). The tree is flat: a `Tree` is a root id plus a list of `Node`s,
and each node names its children by id.

The manifest says where each view is shown, with `location`:

| `location` | Where |
| --- | --- |
| `side-panel` | The side dock, with an entry in the activity bar |
| `secondary-side-panel` | The secondary side dock, on the other side of the editor area |

The secondary side dock is for views that stay beside the code, such as a chat. It has no
content of its own: it appears when a plugin has a view there, shows a row to switch between
views when there are several, and the user hides it with "Toggle Secondary Side Bar"
(`cmd-alt-b`). A view is written the same way wherever it is shown.

| Node kind | Shows | Reports |
| --- | --- | --- |
| `Column`, `Row` | Its children, stacked or side by side | |
| `Text(text)` | Plain text | |
| `Button(label)` | A push button | `Event::Click(id)` |
| `TextInput { value, placeholder }` | A single-line text field | `Event::InputChanged { node, value }` |
| `List` | Its children as the items of a scrollable list | `Event::Click(item id)` |

Node ids are chosen by the plugin. Keep the same id for the same thing: the IDE keeps focus,
scroll position and typed text by id.

`render_view` returns the first tree. To change it later, usually from `handle_event`, send
patches with `guest::update_view(view_id, &[...])`:

- `Patch::SetNode(node)` adds a node or replaces the one with that id (kind and children);
- `Patch::RemoveNode(id)` removes a node and everything below it;
- `Patch::SetTree(tree)` replaces everything.

The tree must be well formed once the whole batch is applied: children exist, one parent each.

## Custom editors

A plugin can declare an editor of its own for some files, such as a notebook for `*.ipynb`:

```toml
[[contributes.editors]]
id = "notebook"            # unique in the plugin
title = "Notebook"         # shown where the user chooses an editor
patterns = ["*.ipynb"]     # at least one
priority = "default"       # optional
```

A pattern describes a file's name, without its folders: `*` stands for any run of characters,
`?` for one, and letters match in either case (`Data.IPYNB` is a `*.ipynb`).

| `priority` | Meaning |
| --- | --- |
| `default` (when left out) | Matching files open in this editor |
| `option` | Matching files open as text; the user can choose this editor for them |

For now the IDE only reads the declaration: files are not opened with custom editors yet, and
the calls a plugin draws one with are not part of the API yet.

## Processes

A plugin cannot start a process itself: it asks the IDE to run one (a language server, a build
tool) with `guest::process`, from [`wit/process.wit`](wit/process.wit). The manifest must
declare the capability, or `spawn` returns an error:

```toml
capabilities = ["process"]
```

```rust
let server = process::spawn(&process::SpawnOptions {
    program: "rust-analyzer".into(), // a path, or a name looked up in PATH
    args: vec![],
    cwd: Some(project_folder),       // without one: the IDE's own working folder
    env: vec![],                     // added to the IDE's environment
})?;
process::write_stdin(server, request.as_bytes())?;
```

What the process prints arrives in `handle_process_output(id, output, bytes)`, where `output`
is `Stdout` or `Stderr`. The bytes of one output come in order but split anywhere: collect them
and cut the lines or messages yourself. `handle_process_exit(id, exit_code)` is the last call
for a process; `exit_code` is `None` if it was killed. `process::close_stdin(id)` tells the
process its input is over and `process::kill(id)` stops it. The IDE stops the processes of a
plugin when the plugin stops.

## What a plugin can call

`xm_plugin_api::guest` re-exports the host functions of the WIT package. In API 0.1:

| Function | Effect |
| --- | --- |
| `log(level, message)` | A line in the IDE's log, tagged with the plugin id |
| `show_message(level, message)` | A notification shown to the user |
| `update_view(view_id, patches)` | Changes the tree of one of the plugin's views |
| `process::spawn(options)` | Starts a process; needs the `process` capability |
| `process::write_stdin(id, bytes)` | Writes to its standard input |
| `process::close_stdin(id)` | Closes its standard input |
| `process::kill(id)` | Stops it |
