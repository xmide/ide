# Counter: an example plugin

A side panel that counts the clicks on its button, and a command, "Counter: Reset", that sets
the count back to zero. It is the starting point for a plugin of your own, and this page walks
through the whole loop: create, build, install, change, reload.

What a plugin can declare and call is described in
[`xm_plugin_api`'s README](../../crates/xm_plugin_api/README.md).

| File | What it is |
| --- | --- |
| [`xmide-plugin.toml`](xmide-plugin.toml) | The manifest: the plugin's id and what it adds to the IDE |
| [`src/lib.rs`](src/lib.rs) | The plugin: a Rust library built as a WebAssembly component |
| [`Cargo.toml`](Cargo.toml) | A crate of its own, outside the IDE's workspace |

## 1. Set up the target (once)

```sh
rustup target add wasm32-wasip2
```

## 2. Create your plugin

Copy this folder anywhere, then:

- in `Cargo.toml`, set the package `name` and make the `xm_plugin_api` path point at
  `ide/crates/xm_plugin_api` in your checkout of xmide;
- in `xmide-plugin.toml`, set `id` (two parts or more, like `acme.counter`), `name`, and the
  file name at the end of `entry`: the package name with `_` for `-`, plus `.wasm`.

To try the loop first, skip this step and use this folder as it is.

## 3. Build

In the plugin's folder:

```sh
cargo build --target wasm32-wasip2 --release
```

The component is written to `target/wasm32-wasip2/release/`, which is where the manifest's
`entry` says it is. Nothing has to be copied by hand.

## 4. Install

Start xmide, open the command palette (`cmd-shift-p`) and run
**Plugins: Install from Folder...**. Choose the plugin's folder, the one with
`xmide-plugin.toml` in it.

The IDE copies the manifest and the component into its plugins folder, under the plugin's id
(on macOS, `~/Library/Application Support/xmide/plugins/example.counter`), starts the plugin
and says "Installed Counter 0.1.0." From then on:

- the activity bar has a **C** entry, the first letter of the view's title, that shows the
  counter;
- the command palette has **Counter: Reset**.

The plugin is started again each time xmide is. To remove it, delete its folder from the
plugins folder.

## 5. Change, rebuild, install again

Change something, for example the button's label in `src/lib.rs`, then build as in step 3 and
run **Plugins: Install from Folder...** on the same folder. The new build replaces the
installed one and is started in its place. xmide keeps running.

The plugin starts from nothing each time: the count is back to zero, and you select its panel
again in the activity bar.

## A shorter loop: run the plugin from where it is built

Installing copies the plugin, so each new build has to be installed again. To skip that, start
xmide with the folder that contains your plugin's folder as its plugins folder:

```sh
XMIDE_PLUGINS_DIR=/path/to/the/parent/of/your/plugin cargo run
```

Every folder with a manifest directly inside it is then a plugin, loaded from where it is,
and nothing is installed. After each build, run **Plugins: Reload Plugins** from the command
palette: every plugin is stopped and started again from its folder.

## When something goes wrong

- A plugin that cannot be installed or started is reported in a notification with the reason:
  a manifest that is not valid, a component that has not been built, an id that is already
  running from another folder.
- What the plugin writes with `guest::log` goes to the terminal xmide was started from, as
  `xmide: [example.counter] ...`.
- A plugin that panics or does not answer within a few seconds is stopped, and the IDE says
  so. Fix it, build, and install or reload.
