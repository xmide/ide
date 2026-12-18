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
use xm_plugin_api::guest::{self, LogLevel, MessageLevel, Plugin, editor, process, view};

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

    // A custom editor from the manifest, opened for a file in a tab (see "Custom editors").
    fn open_editor(_editor_id: String, _: editor::InstanceId, path: String) -> view::Tree {
        let text = view::NodeKind::Text(path);
        view::Tree {
            root: 1,
            nodes: vec![view::Node { id: 1, kind: text, children: vec![] }],
        }
    }

    fn handle_editor_event(_: editor::InstanceId, _event: view::Event) {}

    // The text of a file open in an editor declared with `text = true`.
    fn handle_editor_text(_: editor::InstanceId, _version: u64, _text: String) {}

    // Save, undo, redo or reload, asked of an editor that keeps the file's data.
    fn handle_editor_request(_: editor::InstanceId, _: editor::Request) -> Result<(), String> {
        Ok(())
    }

    // The file of an open editor was renamed or moved.
    fn handle_editor_moved(_: editor::InstanceId, _path: String) {}

    // A view tab comes back from the state it was given (see "View tabs").
    fn restore_tab(_: editor::InstanceId, _state: String) -> Result<Tree, String> {
        Err("this plugin has no tabs to restore".into())
    }

    fn close_editor(_: editor::InstanceId) {}

    // The user answered a notification shown with `show_notification`.
    fn handle_notification_closed(_: guest::NotificationId, _action: Option<u32>) {}

    // What a process the plugin started printed, and its end (see "Processes").
    fn handle_process_output(_: process::ProcessId, _: process::OutputStream, _: Vec<u8>) {}

    fn handle_process_exit(_: process::ProcessId, _exit_code: Option<i32>) {}
}

xm_plugin_api::export_plugin!(Hello);
```

Every plugin implements the whole trait for now, including one without views (return any
small tree: `render_view` is only called for views the manifest declares), without custom
editors (the same for `open_editor`; leave `handle_editor_text` empty and answer `Ok(())` in `handle_editor_request`) or without processes (leave the two handlers empty).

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

An icon is optional: `icon = "icon.svg"`, and `icon_dark` for another one in dark themes
(decision-40). It is a square `.svg` or `.png` in the plugin's folder, of at most 256 KB. An SVG
keeps its colours, but text in it must be outlines; a PNG is best at 64 x 64 pixels. A file that
is missing or wrong keeps the plugin from loading. Without an icon, the IDE shows the first letter
of the plugin's name.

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
| `side-panel` | The side dock, with an entry in the rail |
| `secondary-side-panel` | The secondary side dock, on the other side of the editor area |
| `bottom-panel` | The bottom dock, under the editor area, as one of its tabs |

The secondary side dock is for views that stay beside the code, such as a chat. It has no
content of its own: it appears when a plugin has a view there, shows a row to switch between
views when there are several, and the user hides it with "Toggle Secondary Side Bar"
(`cmd-alt-b`). The bottom dock is for wide, short content, such as a log or a table of
results: each view there is a tab, by its title, beside the IDE's own panels, and the user
hides the dock with "Toggle Panel" (`cmd-j`). A view is written the same way wherever it is
shown.

| Node kind | Shows | Reports |
| --- | --- | --- |
| `Column`, `Row` | Its children, stacked or side by side | |
| `Text(text)` | Plain text | |
| `Button(label)` | A push button | `Event::Click(id)` |
| `TextInput { value, placeholder }` | A single-line text field | `Event::InputChanged { node, value }` |
| `List` | Its children as the items of a scrollable list | `Event::Click(item id)` |
| `Table { columns, row_count, header, version }` | A table whose rows are fetched in pages (see below) | `Event::RowsNeeded { node, first, count }` |
| `Image { data, width }` | A PNG, JPEG, GIF, WebP or SVG (see below) | |
| `Canvas { width, height, commands }` | A drawing: lines, shapes and text (see below) | `Event::CanvasResized(size)`, `Event::CanvasPointer(event)` |
| `Markdown(text)` | Markdown text with its format (see below) | `Event::LinkClicked { node, target }` |

Node ids are chosen by the plugin. Keep the same id for the same thing: the IDE keeps focus,
scroll position and typed text by id.

`render_view` returns the first tree. To change it later, usually from `handle_event`, send
patches with `guest::update_view(view_id, &[...])`:

- `Patch::SetNode(node)` adds a node or replaces the one with that id (kind and children);
- `Patch::RemoveNode(id)` removes a node and everything below it;
- `Patch::SetTree(tree)` replaces everything.

A view in the side panel can have buttons in the header of its panel, at most four, each for
a command of the plugin:

```toml
[[contributes.views.buttons]]   # after the view it is for
command = "refresh"             # an id of contributes.commands
icon = "rotate-cw"              # an icon of the IDE, by name
title = "Refresh"               # optional; without it, the title of the command
```

The icons are the IDE's own, so that the same action looks the same everywhere: those in
`xm_plugin_api::ICONS`, named as in [Lucide](https://lucide.dev/icons). A click runs the command
as the command palette does.

A view can have a badge with a count, such as how many files changed:
`guest::set_view_badge(view_id, count)`. The IDE shows it on the icon of a side panel, and in
the tab of a view in the other docks, also while the view itself is not on screen. 0 takes it
away. Set it again in `activate`: it is not kept when the plugin or the IDE stops.

The tree must be well formed once the whole batch is applied: children exist, one parent each.

### Images

An `Image` node has the bytes of the picture, as a file would (decision-41); the IDE tells the
format from them. Without a `width` it is shown at its own size, and with one it is that wide and
as high as its shape asks. It never takes more than the width there is.

```rust
NodeKind::Image(Image { data: png_bytes, width: Some(320) })
```

Bytes that are no image, or too large a one (16 MB, 8192 pixels a side, 32 million pixels), show
a box with the reason, and the rest of the view as it was. An SVG cannot bring in other files.
The bytes cross to the IDE each time the node is set, so set it again only when it changes.

### Drawings

A `Canvas` node shows what no other node does, such as a chart or a diagram (decision-43). It is a
list of commands from `guest::drawing`, drawn in order, in points from its top left corner:

```rust
let stroke = Stroke { color: Color::Theme(ThemeColor::Accent), width: 2.0, dashed: false };
NodeKind::Canvas(Canvas {
    width: None, // the room there is
    height: Some(200),
    commands: vec![Command::Line(Line { points, stroke })],
    pointer: false,
    navigable: false,
})
```

`Color::Theme` colours follow the theme by themselves. Set the node again to change the drawing. A
canvas holds 10 000 commands and 50 000 elements, and each command 10 000 (a point, a step of a path, a dash, a
character and a command are one each); over that, or with paths too tangled to build, it shows a
box with the reason.

`Event::CanvasResized(size)` says how large the canvas is when it is first shown and each time that
changes: set the node again with a drawing for that size. It also has the `character_width` of the
code font at a size of 1, to make room for a `monospace` text:
`text.chars().count() as f32 * font_size * size.character_width`.

A drawing can change many times a second: the IDE builds it in the background, shows the one before
until it is ready, and skips those that come while it builds one.

With `pointer: true` the canvas reports what the pointer does on it, as `Event::CanvasPointer`
(decision-44): `Moved`, `Left`, `Pressed` and `Released`, with the position in the coordinates of
the commands. What is at that position is yours to find. After a press, moves and the release
arrive wherever the pointer goes, with the `button` that is down: that is a drag.

With `navigable: true` the user can scroll to what of the drawing is outside the canvas, and zoom
with the command key (control outside macOS) and scrolling. The IDE does it without asking the
plugin: the commands do not change, and the positions of `Event::CanvasPointer` are in their
coordinates at any zoom. `Moved` is also sent when the drawing moves under the pointer.

### Markdown

A `Markdown` node draws CommonMark text, with strikethrough, task lists and tables, in the colours
of the theme (decision-42). The user can select its text and copy it. HTML is shown as it is
written, and an image as its alternative text: use an `Image` node for one you have.

A click on a link to `http`, `https` or `mailto` opens it in the system. Any other link is yours:

```rust
Event::LinkClicked(link) => open_note(&link.target), // [see this](notes/today.md)
```

The node is as tall as its text and does not scroll: put it in a `List` if it can be long.

### Tables with many rows

A `Table` node has no children: it says how many rows there are, and the IDE asks for the
ones it is about to show (decision-20). A query result of a million rows costs what is on
screen. A list of many items is a table with one column and `header: false`.

```rust
// In the tree:
NodeKind::Table(Table {
    columns: vec![TableColumn { title: "Name".into(), width: Some(200) }, /* ... */],
    row_count: 1_000_000,
    header: true,
    version: 1,
})

// In `handle_event` / `handle_editor_event`:
Event::RowsNeeded(range) => {
    let rows = fetch(range.first, range.count); // Vec<Vec<String>>, one cell per column
    let page = RowPage { node: range.node, first: range.first, rows };
    guest::update_view(view_id, &[Patch::SetRows(page)]); // now, or when they are known
}
```

The IDE keeps the rows it was given while the node has the same `version`, whatever else
changes in the tree. When the data changed, set the node with another `version`: the IDE
drops its rows and asks again. A `SetRows` for a node that is not a table, or for rows past
`row_count`, refuses the batch it is in.

The IDE asks in pages of 100 rows around what is in view, each once, and forgets rows far
from view, which it asks for again when the user comes back. Rows it was not given yet show
as `…`. A table takes the height its column has left, so put it in a `Column` (or make it the
root). Not there yet: resizing and sorting columns, and selecting cells.

## Custom editors

A plugin can declare an editor of its own for some files, such as a notebook for `*.ipynb`:

```toml
[[contributes.editors]]
id = "notebook"            # unique in the plugin
title = "Notebook"         # shown where the user chooses an editor
patterns = ["*.ipynb"]     # at least one
priority = "default"       # optional
text = false               # optional: see "Editors of a file's text"
```

A pattern describes a file's name, without its folders: `*` stands for any run of characters,
`?` for one, and letters match in either case (`Data.IPYNB` is a `*.ipynb`).

| `priority` | Meaning |
| --- | --- |
| `default` (when left out) | Matching files open in this editor |
| `option` | Matching files open as text; the user can choose this editor for them |

Every tab is an editor of its own, an *instance*, drawn like a view (see "Views") but named
by a number the IDE chooses instead of a view id:

- `open_editor(editor_id, instance, path)` is called when a tab opens. `editor_id` is the id
  from the manifest and `path` the file. It returns the tab's first tree. The same file can
  be open in several instances at once (a split), each with its own tree.
- `handle_editor_event(instance, event)` says what the user did in that tab.
- `guest::editor::update(instance, &[...])` changes that tab's tree with patches, at any time
  until it is closed.
- `handle_editor_moved(instance, path)` says the user renamed or moved the file in the IDE:
  the tab stays, with the same instance, and `path` is the file's new place (decision-17).
- `close_editor(instance)` is the last call for an instance: forget what you kept for it.

Keep per-instance state by `instance`, as
[`tests/fixtures/hello-plugin`](tests/fixtures/hello-plugin) does for its greeting cards.

Such an editor keeps the file's data itself (decision-15), and tells the IDE about it:

- `guest::editor::set_modified(instance, true)` says the editor has changes that are not in
  the file: the tab is marked, and the user is asked before it is closed. `false` takes the
  mark away.
- `handle_editor_request(instance, request)` is the IDE asking the editor for something:
  `Request::Save` (write the data to the file), `Request::Undo`, `Request::Redo`, and
  `Request::Reload` (the file was changed by another program: read it again and drop unsaved
  changes; the user agreed if there were any). Answer `Err(message)` if it did not work:
  the user is told. After a `Save` or a `Reload` that worked the IDE takes the mark away
  itself; after `Undo` and `Redo` call `set_modified` if that changed.

A plugin has no access to files of its own. Such an editor reaches its file, and only that
one, through the IDE (decision-16):

- `guest::editor::read_file(instance)` returns the bytes of the file as it is on disk now:
  in `open_editor` to show it, and for a `Request::Reload`.
- `guest::editor::write_file(instance, &bytes)` replaces the file's contents: the answer to
  a `Request::Save`. A file written at another time looks to the IDE like one changed by
  another program, and the editor is asked to reload it.

Both answer `Err(message)` if the file cannot be read or written, and for an instance that
is not open or belongs to an editor with `text = true`.

### Editors of a file's text

An editor that is another way to look at a text file (a table for a CSV, a form for a
configuration file) declares `text = true` (decision-14). The IDE then keeps the text, as it
does for a text tab: it reads the file, marks the tab as modified, saves, undoes and redoes,
and follows the file on disk. The user can move the file to the text editor and back without
losing changes.

- `handle_editor_text(instance, version, text)` gives the plugin the whole text: once after
  `open_editor`, and each time the text changes, whoever changed it (the plugin, the same
  file in another tab, Undo, the file on disk). A later text has a greater `version`.
- `guest::editor::edit_text(instance, version, &[TextEdit { start, end, text }])` replaces
  bytes `start..end` of the text with `text`. Offsets are for the text of that `version`,
  count UTF-8 bytes and fall between characters; the edits of one call do not overlap and
  are one step for Undo.

An edit for a version that is no longer the current one is dropped: the newer text is on its
way to `handle_editor_text`, and the plugin decides again from it. So show what
`handle_editor_text` gave you, not what you asked for.

## View tabs

A plugin can open a tab of its own, not for a file: the results of a query, the response to a
request (decision-18). A view tab is an editor instance without a file:

```rust
let instance = guest::tab::open("Results", &tree); // where the user is working
guest::tab::set_title(instance, "Results (42)");
guest::tab::focus(instance);                        // to the front, with the keyboard
guest::tab::close(instance);                        // without asking the user
```

From `open` on, the tab is one of the plugin's open editors (see "Custom editors"): change it
with `editor::update`, take clicks in `handle_editor_event`, mark unsaved changes with
`editor::set_modified` and answer `Request::Save`, `Undo` and `Redo` in
`handle_editor_request`. `close_editor(instance)` is called when the tab is gone, whether the
user or the plugin closed it. It has no file: `read_file` and `write_file` refuse it.

The tab opens in the window the user is in, and stays there.

A tab that should come back when the IDE starts again is given a state (decision-19): text
the plugin writes and reads itself, 64 KiB at most, replaced each time it changes.

```rust
guest::tab::set_state(instance, Some(r#"{"query":"select 1"}"#))?; // `None` takes it away
```

In a later run the plugin is asked for the tab with `restore_tab(instance, state)`: return
its tree for that state, and keep `instance` as the id of the tab, which is an open view tab
as if `open` had returned it, with the title and the state it had. Return an error for a
state that cannot be restored: no tab is shown. A tab that has no state is not restored.

The IDE keeps the state with the folder that was open, and restores the tab when that folder
is opened again and the plugin is loaded, after the file tabs. If the plugin is not there
that time, the tab waits for a later one.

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

The user can read what a process prints in a channel of its own in the Output panel. For one
that is of no use to them, such as a tool the plugin asks what is in the project, start it with
`process::spawn_background`, which is the same without the channel. If it fails, it is up to
the plugin to say so.

## Files

A plugin has no access to the disk, but it can read the files of the projects it works on with
`guest::files`, from [`wit/files.wit`](wit/files.wit). It needs no capability:

```rust,ignore
for file in files::list_files(&root, &["*.rs".into()])? {
    let source = files::read_file(&root, &file.path)?;
}
```

`root` is the folder of a project the IDE asked the plugin about, in `discover_tests` or
`discover_run_configurations`, as it was given. The paths are from there, always with `/`. A
pattern is for the name of a file; without patterns the list has all the files, but not what
git ignores. Nothing outside the root can be read, also through a link.

The IDE asks again often, so keep what you found in each file, and read only those whose
`size` or `modified` changed. A file can be 8 MiB at most and a list 100 000 files. The time
these functions take does not count in the five seconds of a call, but they can take ten
seconds in all in one call. Past a limit they return an error.

## Projects

A folder the user opens can hold several projects, of different languages: `backend/` with
a `pyproject.toml`, `frontend/` with a `package.json`. A plugin says which kinds of project
it knows, and what marks the folder of one:

```toml
[[contributes.projects]]
id = "cargo"                 # unique in the plugin
markers = ["Cargo.lock"]     # at least one
outer-markers = ["Cargo.toml"]  # optional
```

A folder that directly holds a file or a folder with such a name is the root of a project of
that kind. Markers are written like the patterns of a custom editor: a name without folders,
`*` for any run of characters, `?` for one, letters in either case (`["*.sln", "*.csproj"]`).
Projects can be nested, and a folder can be a project of several kinds, of one plugin or of
several.

Some names are in every part of a project and not only at its top: each crate of a Cargo
workspace has a `Cargo.toml`. A name in `outer-markers` marks a folder only if `markers`
does not already, and only if the folder is in no other project of the kind: the outermost
folder with the name. So a workspace that has no `Cargo.lock` yet is still one project, and
one that has is found as before (decision-53).

Not there yet: the IDE reads the kinds but does not look for their roots, and nothing is
done per project.

## Languages

A plugin says which files are written in a language it knows, and what the IDE has to know of
the language itself:

```toml
[[contributes.languages]]
id = "python"                # the language's own id, the same for every plugin
patterns = ["*.py"]          # at least one, written like those of a custom editor
indent_after = [":"]         # optional
```

`indent_after` is what a line that opens a block ends with: Enter after it adds a level of
indentation. The opening brackets `( [ {` do so in every language and are not listed. An
ending that starts with a letter, a digit or `_` is a whole word: `do` is not found in `undo`.
Spaces at the end of a line do not count, but anything else after the ending does, such as
a comment.

## What a plugin can call

`xm_plugin_api::guest` re-exports the host functions of the WIT package. In API 0.1:

| Function | Effect |
| --- | --- |
| `log(level, message)` | A line in the IDE's log, tagged with the plugin id |
| `show_message(level, message)` | A notification shown to the user |
| `show_notification(level, message, actions)` | A notification with buttons (at most three; the first is the main one, in the accent colour); returns its id, and the answer comes to `handle_notification_closed(id, action)`: the index of the button clicked, or `None` if the user closed it |
| `show_progress(title, message, percentage, cancellable)` | A notification with a progress bar (`None` percentage: not known); returns its id. With `cancellable`, a Cancel button that calls `handle_notification_closed(id, None)` |
| `update_progress(id, message, percentage)` | Changes its message and how far it got |
| `close_progress(id)` | Takes it away when the work is over |
| `update_view(view_id, patches)` | Changes the tree of one of the plugin's views |
| `set_view_badge(view_id, count)` | Shows a count on the icon or the tab of one of the plugin's views; 0 takes it away |
| `editor::update(instance, patches)` | Changes the tree of one of the plugin's open editors |
| `editor::edit_text(instance, version, edits)` | Changes the text of an open editor declared with `text = true` |
| `editor::set_modified(instance, modified)` | Says whether an open editor that keeps the file's data has unsaved changes |
| `editor::read_file(instance)` | Reads the file of such an editor |
| `editor::write_file(instance, bytes)` | Writes it |
| `tab::open(title, tree)` | Opens a view tab and returns its instance id |
| `tab::set_title(instance, title)` | Changes its title |
| `tab::focus(instance)` | Brings it to the front |
| `tab::close(instance)` | Closes it |
| `files::list_files(root, patterns)` | The files of a project the IDE asked about |
| `files::read_file(root, path)` | Reads one of them |
| `process::spawn(options)` | Starts a process; needs the `process` capability |
| `process::spawn_background(options)` | The same, without a channel in the Output panel |
| `process::write_stdin(id, bytes)` | Writes to its standard input |
| `process::close_stdin(id)` | Closes its standard input |
| `process::kill(id)` | Stops it |
