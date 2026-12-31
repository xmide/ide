# xm_plugin_api

The plugin-facing API of xmide. One crate, used from both sides:

- the IDE uses it to read plugin manifests (`Manifest`) and to host plugins;
- a plugin uses it, with the `guest` feature, to implement the API in Rust.

The contract itself is the WIT package in [`wit/`](wit/plugin.wit) (`xmide:plugin`), whose
major.minor version is the manifest's `api_version`. Changing the manifest format or the WIT
files is a change to the plugin API and needs a recorded decision.

## Writing a plugin in Rust

A plugin is a folder with an `xmide-plugin.toml` manifest and a WebAssembly component. The
component is a Rust library crate built for `wasm32-wasip2`.

A plugin that only describes things the IDE does by itself needs no component and no code:
see "Plugins without code" below.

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

A plugin implements only the methods it uses (decision-62). The others have a default: they do
nothing, the tree of a view is empty, a command is unknown, a test run is finished. The IDE
calls a method only for something the manifest declares or the plugin started:

| Methods | For |
|---------|-----|
| `activate` | every plugin, once, after it is loaded |
| `run_command` | `contributes.commands` |
| `render_view`, `handle_event` | `contributes.views` |
| `open_editor`, `close_editor`, `handle_editor_event`, `handle_editor_text`, `handle_editor_request`, `handle_editor_moved` | `contributes.editors` |
| `restore_tab`, and the two of events and closing above | view tabs the plugin opened |
| `handle_document_opened`, `_text`, `_visible`, `_action`, `_closed` | `contributes.decorations` |
| `suggest`, `cancel_suggestion`, `handle_suggestion_outcome`, `_file_closed` | `contributes.suggestions` |
| `discover_tests`, `run_tests`, `debug_test`, `cancel_test_run` | `contributes.tests` |
| `discover_run_configurations` | `contributes.run` |
| `start_profile`, `stop_profile` | `contributes.profilers` |
| `handle_project_closed` | `contributes.tests` and `contributes.run` |
| `handle_settings_changed` | `contributes.settings` |
| `handle_notification_closed` | notifications shown with `show_notification`, and progress the user cancels |
| `run_repository_action` | what can be done in the repositories, if the manifest has `contributes.scm.actions` |
| `run_history_action` | what can be done with a commit or a name of the history, if the manifest has actions on those |
| `handle_change_set` | sets of changes shown with `scm::show_changes` |
| `handle_question_answered`, `handle_question_text` | questions to the user, asked with `questions::ask_choice` and `questions::ask_text` |
| `handle_wake` | wakes asked for with `wake_after` |
| `handle_process_output`, `handle_process_exit` | processes the plugin started |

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

A command is all this manifest contributes. What else there can be, each with its section
below: views, custom editors, kinds of project, languages, language servers, debuggers, coding
agents, run configurations, tests, decorations and suggestions while typing. A key the IDE does not know is refused, with its
name, so a typo is found when the plugin is loaded.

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

## Commands

A command is something the user runs from the command palette, with a key, or with a button
of one of the plugin's views:

```toml
[[contributes.commands]]
id = "say-hello"             # unique in the plugin
title = "Hello: Say Hello"   # what the palette shows
key = "cmd-alt-h"            # optional: its key, unless the user gives it another
```

The IDE calls `run_command("say-hello")`. An error it returns is shown to the user as a
notification. The call has five seconds: for work that takes longer, start it and return,
and show how it goes with `show_progress`.

## Questions to the user

A plugin asks the user to choose from a list, or for a text, and the IDE draws it in the
place of the command palette (decision-96). No capability is needed:

```rust
use xm_plugin_api::guest::questions::{self, Answer, Choice, ChoiceQuestion, QuestionId};

let question = questions::ask_choice(&ChoiceQuestion {
    title: "Switch to a branch".into(),       // said in the empty field
    choices: vec![Choice {
        id: "refs/heads/main".into(),         // what the answer names it by: unique
        label: "main".into(),
        note: Some("origin/main".into()),     // dimmed, after the label
        detail: Some("2 days ago".into()),    // a second line
        icon: Some("git-branch".into()),      // one of the icons of the IDE
        chosen: false,                        // ticked from the start, if several can be
    }],
    several: false,
});

fn handle_question_answered(question: QuestionId, answer: Answer) {
    match answer {
        Answer::Chosen(ids) => {}             // in the order of the list
        Answer::Text(text) => {}
        Answer::None => {}                    // closed or left, or it could not be asked
    }
}
```

What the user types is looked for in the label and the note; a list of thousands is fine.
With `several` they tick as many as they want, or none, with Tab or a click, and Enter is
done.

`ask_text` asks for one line, with a title over the field and a start value. The plugin is
told each change of it with `handle_question_text`, and may say something under the field with
`questions::set_text_message`: that the name is taken, say. With an error there the user cannot
answer until the plugin takes it away with `None`. The start value is not told, so say at once
if something is wrong with it, and check the text of the answer again: the user may be faster
than the plugin.

Both return an id at once, and the answer comes later, once. There is one question at a time,
of all plugins, and a new one takes the place of the last, so ask only in answer to something
the user did. `questions::close_question` takes one away, which is then not answered.

`ask_folder` asks for a folder with the dialog of the system, whose button says what you give it, as
"Clone Here" (decision-118). The answer is a `text`, the path, or `None`. It is a folder of the
machine the IDE runs on, also in a window that works on another, and what the plugin then runs in it
runs there, also if its path is inside that of a folder that is open on another machine. One with
the very same path cannot be told apart: the user is told so, and the answer is `None`.

## Opening a folder

A plugin that made a folder for the user, as a copy of a repository, opens it with
`open_folder` (decision-106). No capability is needed:

```rust,ignore
guest::open_folder("/work/app-fix", Some(&root), FolderWindow::New)?;
```

`FolderWindow::New` is a window of its own, or this one if it has nothing open, and
`FolderWindow::This` takes the place of the folder that is open. A window that has the folder
already comes to the front instead. `root` is a project or a repository the plugin was asked
about: the folder is on the machine that one is on, and "this" window is the one that has it.
Without a root it is a folder of the user's machine, and "this" is the window in use. A window
with a folder of another machine keeps it: what is asked for in it opens in a new one.

Only for what the user just asked for: a window that opens by itself takes the keyboard from
them. If it was long ago, as at the end of a long copy, say so with `show_notification` and a
button that opens it. The IDE tells the user if the folder cannot be opened.

`open_folders()` says which folders are open in the window where the user ran the last command of
the plugin (decision-118), for a command that is about the folder and not about something in it. What
you start in one of them runs on its machine.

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
| `Code { text, language }` | Text to read as in an editor, with Find (see below) | |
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

A view that makes sense only with some kind of project says which, and is shown only in the
windows whose folder has one, at any depth (decision-63):

```toml
[[contributes.views]]
id = "crates"
title = "Crates"
location = "side-panel"
projects = ["cargo"]            # ids of `contributes.projects` of this plugin
```

It comes and goes as such projects appear in the folder and go. The plugin is not told, and can
update the view also while it is not shown. Without `projects` a view is always shown.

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

### Text to read as in an editor

A `Code` node shows its text in an editor that does not change it (decision-91): with the colours
of its language, line numbers, Find, selection and copy. The language is named as people do (`rust`,
`Rust` or `rs`), and has colours if the IDE or a plugin knows it.

```rust
NodeKind::Code(Code { text: listing, language: Some("rust".into()) })
```

It takes the room there is and scrolls by itself: put it in a `Column`, not in a `List`. A text of a
hundred thousand lines scrolls as a short one, but all of it is sent each time that the node is set:
set it when the text changes, and another node when something around it does. When its tab or its
view gets the focus, the first `Code` in it has it.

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
  in `open_editor` to show it, and for a `Request::Reload`. A file can be 128 MiB at most,
  half of the memory a plugin has, and 50 MiB on another machine. For a larger one the `Err`
  says its size and the limit: show it, or answer the `Reload` with it.
- `guest::editor::write_file(instance, &bytes)` replaces the file's contents: the answer to
  a `Request::Save`. A file written at another time looks to the IDE like one changed by
  another program, and the editor is asked to reload it.

The time these two take does not count in the five seconds of a call: a file of another
machine may be slow. Both answer `Err(message)` if the file cannot be read or written, and
for an instance that is not open or belongs to an editor with `text = true`.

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

The user is asked to allow it when they install the plugin, and again only if a later version
declares more (decision-80). If they refuse, the plugin is not installed. So declare what the
plugin uses, and no more.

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
process its input is over, `process::interrupt(id)` asks it to end, as Ctrl-C does in a
terminal, so that it can write what it has first, and `process::kill(id)` stops it, with the
processes it started. The IDE stops the processes of a plugin when the plugin stops. None of them
has a terminal: to open `/dev/tty` fails. One that asks at its standard input then waits until you
close that.

The user can read what a process prints in a channel of its own in the Output panel. For one
that is of no use to them, such as a tool the plugin asks what is in the project, start it with
`process::spawn_background`, which is the same without the channel. If it fails, it is up to
the plugin to say so. What it wants the user to be able to read of many of those, as each command
with why it failed, it writes with `guest::write_output(text)` in the one channel that has the name
of the plugin (decision-109). No colours are shown there.

To read all that a process prints once it ends, a `process::Collector` keeps it, for as many
processes as there are, each with what it is for:

```rust,ignore
enum Asked {
    Version,
    Changes { repository: u64 },
}
static ASKED: Mutex<process::Collector<Asked>> = Mutex::new(process::Collector::new());

// To start one:
let id = process::spawn_background(&options)?;
ASKED.lock().unwrap().started(id, Asked::Version);

fn handle_process_output(id: process::ProcessId, output: process::OutputStream, bytes: Vec<u8>) {
    ASKED.lock().unwrap().printed(id, output, &bytes);
}

fn handle_process_exit(id: process::ProcessId, exit_code: Option<i32>) {
    // `None` for a process that is for something else.
    let ended = ASKED.lock().unwrap().ended(id, exit_code);
    if let Some(ended) = ended {
        // `ended.purpose`, `is_ok()`, `stdout_text()`, `stderr_text()`, or the bytes
    }
}
```

`retain` forgets those that are not wanted any more, as when a project closes, and gives their
ids to be killed.

### A process that asks for a password

`git push` over HTTPS, or with an SSH key that has a passphrase, asks the user for it. Start such
a process with `process::spawn_asking`, which is as `spawn_background`, and name the variables
that tell it which program to ask with (decision-107):

```rust,ignore
let options = process::SpawnOptions {
    program: "git".into(),
    args: vec!["push".into()],
    cwd: Some(root),
    env: vec![
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),    // not on a terminal the IDE may have
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()), // ssh neither
    ],
};
process::spawn_asking(&options, &["GIT_ASKPASS".into(), "SSH_ASKPASS".into()])?;
```

The IDE shows what the process asks, with the names of the plugin and of the program, and hides
what the user types: the question is taken for a secret unless it has a `(yes/no`, or begins with
`Username for '`, as that of git. The answer goes to the process. The IDE does not keep it, and does not give it to the
plugin: do not have the process print it. If the user closes the question, the process gets no
answer and fails as it does then; say so with what it printed.

In a project of another machine the process runs there and asks in the same way: with a script in a
folder of its own in the home folder there, which the answer reaches through a named pipe. It is in
no file, argument or variable there. Without a home folder that scripts can be run from, nobody is
asked: the variables are not set.

## Files

A plugin has no access to the disk, but it can read the files of the projects it works on with
`guest::files`, from [`wit/files.wit`](wit/files.wit). It needs no capability:

```rust,ignore
for file in files::list_files(&root, &["*.rs".into()])? {
    let source = files::read_file(&root, &file.path)?;
}
```

`root` is the folder of a project the IDE asked the plugin about, in `discover_tests` or
`discover_run_configurations`, as it was given, while it is open. The paths are from there, always with `/`. A
pattern is for the name of a file; without patterns the list has all the files, but not what
git ignores. Nothing outside the root can be read, also through a link.

The IDE asks again often, so keep what you found in each file, and read only those whose
`size` or `modified` changed. A file can be 8 MiB at most and a list 100 000 files. The time
these functions take does not count in the five seconds of a call, but they can take ten
seconds in all in one call. Past a limit they return an error.

The folder of a profile that is being recorded is also taken as a `root` (see
[Profilers](#profilers)), and its files can be of up to 128 MiB.

### Projects on another machine

The user can open a folder of another machine, over SSH. A plugin is asked about its projects
as about any other and needs no change (decision-73): the root is the path of the project on
that machine, and the IDE does the work there.

- `files::list_files` and `files::read_file` are answered by that machine, under the same
  limits. Each file of a list is asked about over the connection, so give patterns. With no
  connection they return an error; the IDE asks again later.
- Run configurations, build steps and language servers of such a root run on that machine,
  so name programs that are found in its `PATH`.
- The folder of a process says where it runs: give `cwd` in the root for a tool that works
  on the project. It then runs on that machine: the program is looked up in its `PATH`, and
  `env` goes on top of the environment programs have there. A program that comes with the
  plugin is of the user's machine and is not started there, and with no connection the
  `spawn` returns an error; nothing is started in either case. A process without `cwd` runs
  on the user's machine, where the paths of the root are not.
- An editor that keeps the file's data reads and writes it on that machine, through
  `read-file` and `write-file` as always; with no connection they return an error. A file
  of that machine outside the open folder opens as text.

A plugin cannot tell which machine a root is on, and must not suppose that a path under it is
a path of the machine the IDE runs on.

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

The IDE looks for the roots in the folder the user opens, and again as files come and go. A
file belongs to the nearest root above it. The kinds are what the rest hangs on: a language
server runs once for each root of the kinds it names, and the plugin is asked for the tests
and for what can be run of each root of the kinds `contributes.tests` and `contributes.run`
name.

A plugin that keeps something for each project it was asked about forgets it when the project is
not open any more (decision-64):

```rust,ignore
fn handle_project_closed(root: String, project: String) {
    // `root` and `project` as they were given when the plugin was asked.
}
```

It is called once, when no window has the project: its marker was deleted, another folder was
opened, or the window was closed. From then on its files cannot be read, and what the plugin says
of it is dropped; runs of its tests that are going still have to be finished. If the project
comes back, the plugin is asked about it again. It is not called for a project the plugin was
never asked about, nor when the IDE quits.

## Settings

Options the user changes in Preferences are declared in the manifest's `contributes.settings`
(decision-65). The plugin reads them with `get_setting` and is told when they change
(decision-66):

```rust,ignore
fn handle_settings_changed(keys: Vec<String>) {
    for key in keys {
        // The user's value, and the one in the project that has this file, if it has one.
        let user = guest::get_setting(&key, None);
        let here = guest::get_setting(&key, Some("/work/app/src/main.rs"));
    }
}
```

A key is as the manifest writes it, without the plugin's id: a plugin reads only its own
settings. Every value is the default where no settings file gives
one. Until the IDE gives the values, as in `activate`, every setting has its default; right
after `activate` the plugin is told the keys whose values differ. Later it is told each time one
changes, for the user or in an open project; the keys may include one whose value is back to
what it was.

When the user says in a question that an answer is for always, the plugin can write it in a
setting of its own, in the user's file (decision-115):

```rust,ignore
guest::set_setting("commit-all", &SettingValue::Text("always".into()))?;
```

It is an error if the manifest has no such setting, or does not allow that value (64 KB at most). The file is
written just after, so `get_setting` has the new value once `handle_settings_changed` says so; if
it cannot be written the user is told. A project that gives the setting a value keeps its own.

## Doing something later

A plugin runs only when it is called, and must not wait in a call. For what is done from time to
time, as asking a server for news, it has itself called again (decision-116):

```rust,ignore
guest::wake_after(300)?;

fn handle_wake(_: WakeId) {
    look_for_news();
    // Once for each `wake_after`.
    let _ = guest::wake_after(300);
}
```

At least 1 second, and at most 16 wakes waiting at once, or it is an error; `cancel_wake(id)`
takes one back. A wake can come late. None comes while the computer sleeps, and one
whose time passed then comes once, within some seconds after it.

## Excludes

A plugin can leave files and folders out of the project while it is active, as the user's
`files.exclude` and `search.exclude` settings do (decision-67). It needs no component for that:

```toml
[contributes.excludes]
files = ["__pycache__/", ".venv/"]   # out of the Explorer, Go to File and Find in Files
search = ["*.lock"]                  # out of Find in Files only
```

Patterns are written as in a `.gitignore`, from the root of the project. They come before the
user's, so the user brings back what a plugin leaves out with a pattern starting with `!`.

## Languages

A plugin says which files are written in a language it knows, and what the IDE has to know of
the language itself:

```toml
[[contributes.languages]]
id = "python"                # the language's own id, the same for every plugin
patterns = ["*.py"]          # at least one, written like those of a custom editor
indent_after = [":"]         # optional
line_comment = "#"           # optional
```

`name`, optional, is what the user reads (`Python`); without it, the id.

`indent_after` is what a line that opens a block ends with: Enter after it adds a level of
indentation. The opening brackets `( [ {` do so in every language and are not listed. An
ending that starts with a letter, a digit or `_` is a whole word: `do` is not found in `undo`.
Spaces at the end of a line do not count, but anything else after the ending does, such as
a comment.

`line_comment` is what starts a comment that goes on to the end of the line, and
`block_comment = ["/*", "*/"]` what starts and what ends one that can be anywhere
(decision-74). With them
the user comments code out and back in: Toggle Line Comment (`cmd-/`) and Toggle Block Comment
(`shift-alt-a`). A language with only block comments, such as HTML, has them used for lines
too. Write the markers without spaces around: the IDE puts one between a marker and the code.
If two plugins say how comments are written in the same language, the one loaded first is
listened to.

`not_closed = ["'"]` lists the opening brackets and quotes that are not closed by themselves in
the language (decision-75). In any other, typing one of ``( [ { " ' ` `` brings its closing one.
It is for those that also stand alone, as the apostrophe of a lifetime in Rust. Typed with
something selected, they still go around it. If several plugins say it of the same language, it
is what any of them lists.

### File icons

A language can have a picture for its files, drawn beside them in the Explorer (decision-68):

```toml
[[contributes.languages]]
id = "python"
patterns = ["*.py"]
icon = "icons/python.svg"            # optional
icon_dark = "icons/python-dark.svg"  # optional, only with an icon: for dark themes
```

They are given like the plugin's own icon: a square `.svg` or `.png` in the plugin's folder,
of at most 256 KB, and one that is missing or wrong keeps the plugin from loading. It is
shown small, at about 15 points, so a simple drawing works best.

The picture is of the language: every file of that language has it, also those another
plugin knows by other names. If two plugins give the same language a picture, the one loaded
first has it. It goes before the logo the IDE has of its own for those files, and after the
icon theme the user chose.

### Syntax colours

A language's files are coloured with a [tree-sitter](https://tree-sitter.github.io) grammar
and a query, which the plugin brings as two files of its folder (decision-57):

```toml
[[contributes.languages]]
id = "toml"
patterns = ["*.toml"]
grammar = "grammars/toml.wasm"               # the grammar, as WebAssembly
highlights = "queries/toml/highlights.scm"   # what to colour; needed with a grammar
grammar-name = "toml"                        # optional: see below
injections = "queries/toml/injections.scm"   # optional: see "Pieces in another language"
```

The grammar is the file `tree-sitter build --wasm` makes: one file for every machine, which
the IDE runs in a sandbox of its own, where it sees nothing but the text it parses. It
exports a function called `tree_sitter_<name>`, after what the grammar calls itself. That
name is taken to be the language's id with `_` for `-`; say it with `grammar-name` if it is
another (`c_sharp` for a language with the id `csharp`).

The query is the `highlights.scm` that comes with most grammars. Each of its captures says
what a piece of the text is, and the first part of the capture's name, before a dot, decides
the colour: `@comment`, `@keyword`, `@string`, `@number`, `@constant`, `@escape`, `@type`,
`@constructor`, `@function`, `@variable`, `@property`, `@operator`, `@punctuation`,
`@attribute`. So `@function.method` and `@function.builtin` are both drawn as a function.
A capture with any other name has no colour. A capture inside another wins over it, and of
several on the same text, the one written last in the query.

The files are read when the first file of the language is opened, or the first one with a
piece in it, not when the plugin is loaded. If they cannot be used, the user is told why, under the plugin's name, and the files
of the language are shown without colours.

When several plugins bring a grammar for the same language id, the one loaded first is used:
plugins are loaded in the order of their folders' names (decision-58). The IDE has no
grammars of its own: a file whose language no plugin brings one for is shown without colours.

### Pieces in another language

A file can have pieces written in another language, as the CSS in an HTML file. `injections`
is the query that finds them (decision-61), as the `injections.scm` that comes with many
grammars:

```scheme
; The same language for all that the pattern matches...
((style_element (raw_text) @injection.content)
 (#set! injection.language "css"))
; ...or the one the text says.
(fenced_code_block
  (info_string (language) @injection.language)
  (code_fence_content) @injection.content)
```

The language is called by its id, its name or the ending of its files (`javascript`,
`JavaScript`, `js`), in either case, and may be another plugin's. Its grammar is loaded when
the first piece in it is seen. A piece whose language no plugin brings is no error: it is
coloured as its own file's query says, as is one whose grammar cannot be loaded, which the
user is told of.

Each piece is parsed by itself, and all of it, with what the grammar around it finds inside:
`injection.combined`, `injection.include-children`, `injection.self` and `injection.parent`
change nothing. Of two pieces that overlap, the one that starts first is used, or else the
longer one.

## Plugins without code

A plugin whose manifest has no `entry` has no component: it is its manifest and the files
the manifest names. It is loaded and listed like any other, and never called. It can
contribute what the IDE does by itself:

- kinds of project (`contributes.projects`),
- languages, with their grammars (`contributes.languages`),
- language servers (`contributes.language-servers`, with the capability `process`),
- debuggers (`contributes.debuggers`),
- coding agents (`contributes.agents`, with the capability `process`),
- how problems are written in the output of what is run (`contributes.problems`).

A whole language plugin, with nothing to build but the grammar:

```toml
id = "acme.toml"
name = "TOML"
version = "0.1.0"
api_version = "0.1"

[[contributes.languages]]
id = "toml"
patterns = ["*.toml"]
grammar = "toml.wasm"
highlights = "highlights.scm"
```

Commands, views, custom editors, decorations, suggestions, tests and run configurations need the
plugin's code: a manifest that has any of them and no `entry` is refused.

## Language servers

The IDE is the client of language servers: it starts them, tells them of the files that are
open and edited, and shows what they find (diagnostics, hover, completion, go to definition,
rename, formatting). A plugin only says which server serves which files:

```toml
capabilities = ["process"]   # a server is a program the IDE runs for the plugin

[[contributes.language-servers]]
id = "rust-analyzer"         # unique in the plugin
languages = ["rust"]         # ids of `contributes.languages` of this plugin
projects = ["cargo"]         # ids of `contributes.projects` of this plugin
program = "rust-analyzer"
args = []                    # optional
install = "rustup component add rust-analyzer"   # optional: how to get the program
```

`program` is a name looked up in the user's `PATH`, an absolute path, or a path with folders
(`bin/server`), which is inside the plugin's folder. The server speaks the protocol on its
standard input and output.

When the program is not there, on this machine or on the one the folder is on, the user is told
which one is missing, and then `install` as it is written: "To get it: rustup component add
rust-analyzer". It is one line of at most 200 characters, a command or a few words, without
characters that are not seen, and should be right on every platform. The IDE only shows it: it never runs it.

One that is started and fails before it answers anything may be missing too: the `rust-analyzer`
of rustup is in the `PATH` also when the toolchain has none. The user is told how it ended, and
then "If it is not installed: rustup component add rust-analyzer". Of one that answered, only
how it ended.

One server is started for each project root of the kinds named, the first time a file of one
of its languages is opened there, in the folder of the root. A file is told only to the
server of its own root, so two projects in one folder never see each other's files. The
user sees the servers that run, and what they print, from the status bar.

Some servers run a compiler or another check only when a file is saved in the editor, and not when
a coding agent, git or a terminal changes one. `check-again` names the server's own notification
that makes it check everything, which is sent with `{}` as its parameters:

```toml
check-again = "rust-analyzer/runFlycheck"   # in its entry
```

It is sent once such changes have been still for some seconds and the server is not at work, and
less and less often while files go on changing. A server without it is not asked.

A server that has settings is given them in the manifest, named and nested as the server's own
documentation says:

```toml
[contributes.language-servers.settings]   # right after its [[contributes.language-servers]]
rust-analyzer.check.command = "clippy"
```

These are the same in every project. The server is sent all of them once it has started
(`workspace/didChangeConfiguration`), and each section it asks for (`workspace/configuration`),
null for one that is not there. They can hold anything but dates. A server without this table is
not told that it can ask; an empty one (`settings = {}`) says that it can.

What depends on the project is given by the plugin's code while it runs, laid over the settings
of the manifest, with `guest::language_servers`, from
[`wit/language-servers.wit`](wit/language-servers.wit):

```rust
/// Gives rust-analyzer the check the user chose for the project at `root`.
fn choose_check(root: &str) {
    if let Some(SettingValue::Text(check)) = guest::get_setting("check", Some(root)) {
        let settings = format!(r#"{{"rust-analyzer": {{"check": {{"command": "{check}"}}}}}}"#);
        if let Err(error) = language_servers::set_settings("rust-analyzer", root, &settings) {
            guest::log(LogLevel::Error, &error);
        }
    }
}
```

The settings are a JSON object as text, and replace all that was given before for that server
and project; `{}` goes back to the manifest's. The server is not started again: it is told, now
if it runs or when it starts. This works for a server whose manifest entry has `settings`, also
empty, and in a project the plugin was asked about with `discover_tests` or
`discover_run_configurations`, until `handle_project_closed`. So a good place to call it is in
one of these two, and again in `handle_settings_changed` for the projects it was asked about.

Some servers have commands that are for their client to run, and only offer what leads to them
(a "Run" above a test, how many times a function is used) to a client that says it runs them.
The manifest lists those the plugin runs, and what the server is told the client can do under
`experimental`, written as the server's documentation says:

```toml
commands = ["rust-analyzer.runSingle", "rust-analyzer.showReferences"]   # in its entry

[contributes.language-servers.experimental]
commands = { commands = ["rust-analyzer.runSingle", "rust-analyzer.showReferences"] }
```

When the user chooses a code lens or a code action of that server that names one of them, the
plugin is given it, with the folder the server runs in and what the server passed with it, a
JSON array as text. It answers with what the IDE does next, in the IDE's own terms:

```rust
fn run_server_command(
    _server: String,
    _root: String,
    command: String,
    arguments: String,
) -> Result<CommandOutcome, String> {
    match command.as_str() {
        // The id of one of the tests the plugin gave with `tests::set_items`.
        "rust-analyzer.runSingle" => Ok(CommandOutcome::RunTests(vec![test_of(&arguments)?])),
        "rust-analyzer.showReferences" => Ok(CommandOutcome::ShowLocations(Locations {
            title: "References".into(),
            // The third argument, as the server wrote it.
            places: places_of(&arguments)?,
        })),
        _ => Err(format!("unknown command: {command}")),
    }
}
```

The outcomes are `Done`, `RunTests` and `DebugTest` with ids of the plugin's tests, `Run` and
`Debug` with the id of one of its run configurations, and `ShowLocations`. An error is shown to
the user. A command the manifest does not list is the server's, and the IDE asks the server to
run it.

Otherwise the plugin's code is not called for any of this.

## Debuggers

The IDE is also the client of debug adapters (the Debug Adapter Protocol): it owns the
breakpoints, the stepping, the call stack and the variables. A plugin says in which files
breakpoints can be set and, if it has one, which adapter debugs them:

```toml
capabilities = ["process"]   # only needed with a program

[[contributes.debuggers]]
id = "lldb"                  # unique in the plugin
languages = ["rust"]         # ids of `contributes.languages` of this plugin
program = "lldb-dap"         # optional: the adapter, named as a language server's program
args = []                    # optional, only with a program
install = "install LLVM, or Xcode on macOS"   # optional, only with a program: as a
                             # language server's
```

An adapter that a script looks for (`program = "sh"`) is known to be missing when the script ends
with the code 127, as a shell does for a command it does not find; a server too.

Without a `program`, the debugger only makes the gutter of those files take breakpoints.

With one, there are two ways to start it. A run configuration can say it is debugged with it
(see "Run configurations"): this is the usual one, for programs that are built first. Or the
debugger has configurations of its own, for the file being edited, which **Start Debugging**
offers:

```toml
[[contributes.debuggers.configurations]]
name = "Debug this file"     # what the user chooses; unique in the debugger
request = "launch"           # optional: "launch" (the default) or "attach"
[contributes.debuggers.configurations.arguments]   # optional
program = "${file}"
cwd = "${root}"
```

`arguments` is what the adapter is told with the request, in its own terms: any keys and
values the adapter takes, but no dates. In its texts, at any depth, `${file}` is the file
being edited and `${root}` the folder of its project.

Each adapter has its own names for what every program is started with. A debugger that says
them has them filled in for a run configuration that is debugged (decision-56), so neither
the plugin nor the user writes them twice:

```toml
[contributes.debuggers.launch]   # optional, only with a program; each key is optional
program = "program"          # what the adapter calls the program to debug,
args = "args"                # its arguments (only with `program`),
cwd = "cwd"                  # the folder it is started in,
env = "env"                  # and its environment
env-format = "list"          # optional: "map" (the default), an object, or "list",
                             # texts written NAME=value
```

An adapter can also be attached to a program that already runs. A debugger that says how its
adapter is told which one is offered by **Debug: Attach to Process...**, where the user
chooses a process among those that run (decision-85):

```toml
[contributes.debuggers.attach]   # optional, only with a program
process = "pid"              # what the adapter calls the id of the process, in an attach
process-format = "number"    # optional: "number" (the default) or "text"
[contributes.debuggers.attach.arguments]   # optional: what else it is told with the attach
stopOnEntry = false
```

In the texts of these `arguments`, at any depth, `${root}` is the folder that is open; they
cannot hold the field of the process. Stopping such a session leaves the program running.

Some adapters can put changed code into the program that runs, each with a request of its
own. A debugger that names it (decision-93) has it sent by **Debug: Apply Code Changes**, and
when a file it debugs is saved if the setting `debug.apply_changes_on_save` is on:

```toml
apply-changes = "hotReload"  # in [[contributes.debuggers]]; optional, only with a program
```

The request has no arguments; the adapter reads the files. What it answers is printed in the
output of the session, and a refusal is shown to the user with the adapter's reason.

The folder and the environment of the configuration are filled in wherever its debug part
does not give them. The program and its arguments are filled in only if the debug part
names no program: one that does is debugging another program than the one that is run, as
a configuration that runs a build tool does. What the debug part says always wins.

## Coding agents

The IDE is the client of coding agents too: it starts them and speaks the
[Agent Client Protocol](https://agentclientprotocol.com) to them, on the standard input and
output of a program. A plugin says which agents there are (decision-122), and its code is not
called for any of it:

```toml
capabilities = ["process"]   # an agent is a program the IDE runs for the plugin

[[contributes.agents]]
id = "opencode"              # unique in the plugin
name = "OpenCode"            # what the user reads
icon = "icons/opencode.svg"            # optional
icon_dark = "icons/opencode-dark.svg"  # optional, only with an icon: for dark themes
program = "opencode"         # named as a language server's program
args = ["acp"]               # optional: what makes it speak the protocol
env = { NAME = "value" }     # optional: added to its environment when it does
install = "npm install -g opencode-ai" # optional: the command that gets the program
install-brings = "A program for documents too."  # optional: what that brings besides; see below
terminal = ["opencode"]      # optional: the command of its own interface; see below
terminal-resume = ["--session", "{id}"] # optional: what opens a past chat there; see below
connector-sign-in = false    # optional: whether it can sign in to a connector's service; see below
takes-connectors = true      # optional: whether it takes the connectors of a chat; see below
reads-mcp-json = true        # optional: whether it reads the .mcp.json of a project; see below
unasked = "Changes files. It asks before it runs a command."  # optional: see below

[contributes.agents.mcp-json]  # optional, only with reads-mcp-json = true: what it does then; see below
above = true                   # it reads the file of every folder above too
# how it is told not to start some of them; or, in its place, own-yes = true: it waits for a yes in its
# own interface, and does not ask in a chat
leave-out = { meta = ["one", "names"], by = "agent-acp", from = "1.2.3" }

[[contributes.agents.project-commands]]  # optional: commands in files of a project that it runs by itself
file = ".one/settings.json"    # JSON, or TOML if it ends in .toml, from the folder of the chat
commands = ["hooks.*.*.command", "keyHelper"]  # where in it the commands are
variables = ["env.*"]          # optional: and variables that it sets for itself
without-asking = { mode = ["never"] }  # optional: and values that have it ask the user less
repository = false             # optional: it is read from the root of the git repository too

[[contributes.agents.project-rules]]  # optional: rules in files of a project that take questions away
file = ".one/own.json"         # as above
rules = ["allow.*"]            # where in it the rules are, in the same form
repository = true              # optional: as above
```

`program` is the command of the agent, the one its user types. Put in `args` only what makes it
speak the protocol.

The user can also open the agent's own interface in a terminal tab (decision-132). `terminal` says
what opens it: a program, named as `program` is, and its arguments. Without the key it is `program`
with no arguments, or nothing for an agent that has no `args` and no adapter, which does nothing but
speak the protocol. So most agents do not need it. It is for one whose interface is another command
(`["vibe"]` where `program` is `vibe-acp`) or needs arguments, and `[]` says that there is none.
When the first of the list is the same as `program` it is the command of the user, also if they
chose another in the IDE. `args` and `env`, those of the adapter too, are not given to it. No shell
reads the list. The page of the agent shows it, and only that page: a terminal can be opened from
other places without it. A character that is not seen is refused, and so is a space that is not the usual one.

`terminal-resume` lets the user open a past chat there, from the list of past chats (decision-152).
It is the arguments in place of those of `terminal`, for the same program, with `{id}` in one of
them, alone or in a part of it (`["resume", "{id}"]`, `["--resume={id}"]`). There the IDE puts the
name that the agent gave the chat over the protocol: ASCII letters, digits, `-` and `_`, the first a
letter or a digit. A chat with another name is not opened there. Each entry is one argument, and no
shell reads them. Give the key only if the interface knows a chat by that same name: some have others
there, or begin a new chat without a word. If a server of the agent goes on after its terminal, add
what makes it end with that, as the chat may be opened in the IDE again. Without the key the user is
not offered it. A version of the IDE from before this key refuses the manifest and names it.

The user can give an agent connectors (MCP servers, decision-148). A service at an address can want
the user to sign in, and it is the agent that does that, or cannot. `connector-sign-in` says which,
for the agent as the IDE starts it: with an adapter, what works through that. It is `true` if a chat
in the IDE is enough: the agent has the page of the service opened (OAuth) and goes on once the user
is back. It is `false` if it cannot, also if it can only in its own terminal or for the servers of
its own list. Then the form of the connector names the agent, so that the user adds a token as a
secret. Say either only if its maker does or you tried it, and leave it out if not: where others say
it, the form tells that it is not known of this one. A version of the IDE from before this key
refuses the manifest and names it.

Some agents have no use of connectors in a chat: they leave out the servers that the request for a
session comes with, or refuse the session because of them. Say `takes-connectors = false` of one that
does, as the IDE starts it, also if it has servers in settings of its own. Then its chats are asked for
with no server at all, so it has no tools of the IDE either, and the user reads that where connectors
are listed for it and in a chat that would have had one. The user is not asked about those of the
project, but for what the agent starts by itself. Say it only if its maker does, its source shows it or
you tried it: what the agent can use after all, the user cannot give it any more. `true` is the same as
without the key. A version of the IDE from before this key refuses the manifest and names it.

A project can name servers in a file `.mcp.json`, and some agents start those by themselves.
`reads-mcp-json` says whether this one does, as the IDE starts it: `true` also if it first asks the
user, or wants the folder trusted. To one with `false` the IDE gives them, each after the user said yes
to it. To one with `true` it gives none, or each server would be there twice. Leave it out if you do not
know: then the IDE gives none, and the chat says why, once a plugin has the key for any agent. A version
of the IDE from before this key refuses the manifest and names it.

Somebody else may have written that file, so an agent with `true` starts none before the user saw it: the
IDE asks about each server, and with a no there is no chat. Say in `mcp-json` what is better for yours:

- `leave-out`, if it can be told for one chat not to start the servers of the file with these names, with
  nothing written into a file. `meta` is where the IDE puts a list of their names in `_meta` of the
  request for a session: `["one", "names"]` is `{"one": {"names": ["github"]}}`. Then it asks about each
  as for an agent with `false`, and gives those with a yes itself. The same request must have no other
  effect: the user's own servers and the rest of the project's settings stay. `by` is the program that
  does it, as it names itself in `agentInfo`, and `from` its first version that does. With an older one,
  or another program that the user chose, the IDE asks and starts no chat after a no. **The IDE relies on
  this**: a name that is not left out is a program that runs without a yes.
- `own-yes`, if it starts none before the user allowed them or trusted the folder in its own interface,
  and does not ask for that in a chat. Then the IDE asks nothing, and the chat says once that they can be
  missing. Not for one that asks only sometimes.
- `above`, if it reads the file of each folder above that of the chat too.

A version of the IDE from before this table refuses the manifest and names it.

Files of a project can also name commands that an agent runs by itself, as hooks or a helper that gets a
key (decision-161). `project-commands` says in which files, each with at least one of `commands`,
`variables` and `without-asking`: keys with a dot between them, each in the one before, and `*` for every key of a table or
everything in a list. Before a chat starts, the IDE shows the user what is at those places and asks. With a
no there is no chat, and after a yes it asks again when something there changes. A table with a
`command` that has besides only numbers, yes or no and `type = "command"` is shown as that command, and all
else as it is written, also what has another form than these keys. If not all fits, only how many there are
is shown. Name what the agent runs, as the IDE starts it,
without a question in the chat, and variables if they can change what it starts or reaches. Not what it
leaves out until the user allowed it in its own interface, as the hooks of Codex, nor what only its
interface in a terminal does. **What is not named here nobody is told of.** A version of the IDE from before
this key refuses the manifest and names it.

`without-asking` is in the same question: what a file can set to have the agent ask the user less, or work
without its bounds, with the values that do, or `["*"]` for any but `false`. Use it only where the agent does not write
the answers of the user itself. Another value is said to nobody, so also name new ones.

A file of a project can have rules by which an agent does things without asking the user (decision-161).
`project-rules` says where, in the form of `project-commands`. In the first chat of the user with the agent
in a folder, the IDE says over the prompt how many rules are there, with a link to the file. It asks nothing,
and does not say it again. It is for an agent that writes into the same file what the user answered in a chat. A
place with `false`, or with nothing, is no rule. Name only what counts without a word of the user, not what
the agent leaves out until the user trusts the folder in its own interface, and not what the chat shows
anyway, as the mode it starts in. A version of the IDE from before this key refuses the manifest and names it.

The user can have an agent paid by a key of their own, or work with a server on their computer: a
provider of models (decision-150). An agent takes it through the protocol if it says so
(`providers`), as the adapters of Claude and Codex do, and then its plugin says nothing. For one that
takes it only in variables of its environment, `provider` names them (decision-154), for each kind of
address that it can work with: `anthropic` (Messages), `openai-responses` and `openai-chat` (Chat
Completions). It is a table of the agent, so it goes after its `[[contributes.agents]]`:

```toml
[contributes.agents.provider]
without = ["ACME_HEADERS"]     # optional: see below

[contributes.agents.provider.openai-responses]
address = "ACME_BASE_URL"      # the variable that the address goes in
key = "ACME_API_KEY"           # the one for the key
bearer-key = "ACME_TOKEN"      # optional: the one for a key that is sent as Authorization: Bearer,
                               # if that is another
model = "ACME_MODEL"           # optional: only if the agent has to be told a model
env = { ACME_TYPE = "openai" } # optional: what else goes with an address of this kind
```

The agent has them in the chats that the user pays with a provider, and in no other: not in its own
interface in a terminal, nor when it signs in. They count more than a variable of the same name that
the user gave the agent or has in the shell, and those of the other kinds are taken away. `without`
is for the rest: what would count more than these, as a file or a command that gives a key, or would
go beside them, as headers with another key. A plugin never sees the key. For a server on the
computer of the user that needs none, the variable of the key has a word that is no key.

With `model` the agent is not given a provider for which the user wrote no model. Leave it out if the
agent starts without one and the user can choose it in the chat.

A name has capitals, digits and `_`. That of the address has `URL`, `HOST`, `BASE`, `ENDPOINT`,
`ADDRESS` or `URI` in it, that of the key `KEY`, `TOKEN` or `AUTH`, and that of the model `MODEL`.
One that can change more than what the agent works with (`PATH`, `HOME`, `NODE_OPTIONS`, `DYLD_...`,
`..._PROXY`) is refused, and so is one that is in `env` or `command-env`. Name a variable only if the
maker of the agent does, and only if it counts when the agent speaks the protocol. If the agent has a
file of a project say where a key goes, over the variable, do not name any. A version of the IDE from
before this key refuses the manifest and names it.

`unasked` says what the agent does without asking the user first, as the IDE starts it and with
nothing changed in its settings: whether it runs commands, changes files or goes to the web, and what
of the project can take its questions away. Plain words, in one line of at most 500 characters: no
formatting is read in them. The user sees them before a command of the plugin installs the agent, on
its page, and in a new chat until they have sent it their first message; there again if the words are
others in a later version. Say what you found out, and not that it is safe. If you do not know, leave
the key out: the user is told that the plugin does not say it, which is not shown as an agent that
asks. A version of the IDE from before this key refuses the manifest and names it.

`install` is one line of at most 200 characters. Unlike that of a language server it must be a
command, right on every platform, and not words about one: the user is offered to run it in a
terminal, after seeing all of it (decision-133). It runs in their shell and home folder. An agent
that no such command gets has no `install`, and can have `how-to-install`.

`install-brings` says what the command of `install` brings or changes besides the program: another
program, rights that the system is asked for, a file of the user that is written, a command that is
renamed. Look for it in the scripts of the package, and say it in plain words, in one line of at most
300 characters. The user reads it over the button and in the question, before they say yes, as the
words of the plugin, after "What the command also installs or changes": begin with the thing itself.
An adapter can have it too, beside its own `install`. Leave it out if you did not look, and also if
you found nothing: the user is then told nothing of it. A command that sets up a program that uses
the computer, and asks for the rights for it, is better left out.

`how-to-install` is for an agent without `install`, and the user reads it in place of a command:

```toml
how-to-install = { says = "Its maker has a script for each system.", page = "https://example.com/install" }
```

`says` is why there is no command and what to do, in one line of at most 300 characters. `page`
is optional: the page of its maker, at most 200 characters, that says how it is installed. It is
shown whole, and opened in the browser only by a click on it, or with Enter in the Agents panel. So
it starts with `https://`, the name of its server has only small letters from a to z, digits and `-`,
and it has no user, password or port. No address in `says` can be opened.
A version of the IDE from before these two keys refuses the manifest and names them (decision-160).

Some agents do not speak the protocol, and another program, an adapter, does it for them and
runs their command. Both are said, each with its own way to get it:

```toml
[[contributes.agents]]
id = "codex"
name = "Codex"
program = "codex"            # the agent's own command
install = "npm install -g @openai/codex"

[contributes.agents.adapter]   # right after its [[contributes.agents]]
program = "codex-acp"        # what the IDE starts and speaks to
args = []                    # optional
env = {}                     # optional
command-env = "CODEX_PATH"   # needed: the variable that tells the adapter where the
                             # agent's own command is
install = "npm install -g @agentclientprotocol/codex-acp"   # optional
```

The IDE always sets the variable of `command-env` to the path of the user's command, and does not
start the adapter when the command is not there. The key is needed because adapters may bring a
copy of the command and run that one unless they are told: the user would work with another
version than the one they installed. An adapter that cannot be told is described as an agent that
speaks the protocol itself: its program is the adapter, and it has no `adapter`.

An agent with an adapter has no `args` and no `env` of its own: those of the program that speaks
the protocol are in `adapter`.

`env` is for what the program needs to speak the protocol or to be used from an IDE. Everyone who
has the plugin can read it: never put a key or a token there.

An agent is known by the id of its plugin and its own. Two plugins that name an agent with the same
id have two agents, and what the user gives one of them (the program to use, a key) is not given
to the other.

The IDE looks for the command and the adapter in the `PATH` of the user's shell, each on its own.
The ones it finds are run with `--version`, with nothing to read and for a few seconds at most, and
the first number like `1.2.3` in what they print is their version. That is done for the agents of
the plugins the user has, and not before something of the IDE needs to know, such as its list of
agents. A program that does not know `--version`, or fails, has no version there and works the
same.

Many agents have subagents, or roles: files that say what one is for and how it works. `roles` says
where they are and how they are written (decision-128); the IDE reads them, and has no screen for
them yet. It is a table of the agent, so it goes after its `[[contributes.agents]]`, here that of
Codex:

```toml
[contributes.agents.roles]
format = "toml"                # or "markdown", with a header of YAML
user = ".codex/agents"         # their folder in the user's
user-variable = "CODEX_HOME"   # optional: if set, it is what goes before /agents
project = [".codex/agents"]    # their folders in a project; user, project or both are needed
id = "name"                    # what the agent knows one by; see below
first = "project"              # optional: whose is used when both have it, or "user"
# session-option = "agent"     # optional: how a chat takes a role; Codex has none, see below
keys = { name = "name", description = "description", instructions = "developer_instructions", model = "model" }
```

A folder is names with `/` between them, of ASCII letters, digits, spaces and `. _ - + @`, at least
two, and the last one is `agents`, `agent` or `droids`: the IDE looks in no other. It looks in the
folders in them too, but not with `subfolders = false`, for an agent that reads only what is directly
in its folders. A version of the IDE from before that key, or before `droids`, refuses the manifest.
It looks at the files that end in `.md` or `.toml` as `format` says, or in one of `endings`
(`[".agent.md", ".md"]`), which end so too. In `project` new files go to the first folder, and of two
roles with the same id in two of them that of the one named before is taken for the one the agent
uses. That was not tried with the tools yet, so put first the one that yours prefers.

`user-variable` is the name of one variable, which has the folder that `user` is in. For one that has
another folder it is a table, in `roles`, `instructions` and `skills` alike (decision-155): each folder
with its variable, as a path from the user's folder, or `~` for that itself.

```toml
[contributes.agents.roles]
format = "markdown"
id = "path"
user = ".config/one/agents"
user-variable = { "~" = "ONE_CLI_HOME", ".config" = "XDG_CONFIG_HOME", ".config/one" = "ONE_CONFIG_DIR" }
```

What is in the folder moves with it, so here `ONE_CLI_HOME` leads to `$ONE_CLI_HOME/.config/one/agents`
and `XDG_CONFIG_HOME` to `$XDG_CONFIG_HOME/one/agents`. If several are set, the one of the deepest
folder counts. The table has 1 to 4 folders, each with something of `user` in it, and no variable
twice. The last name of a path never comes from a variable. One that is empty is not set, and for one
without a whole path the IDE says so, and neither reads nor writes there. An IDE from before the table
refuses the manifest.

`id` is `"name"`, the key of the file that `keys.name` says; `"path"`, where the file is in the folder
without its ending, joined with `path-separator` (`/` if it is not there); or `"name-or-path"`, the
path for a file with no name.

With some agents a whole chat can work as one of its roles, which is chosen in an option of the
session. `session-option` is the id of that option (`configOptions` in the protocol, not its name nor
its category): `"agent"` for the adapter of Claude, `"mode"` for OpenCode. It is not an argument of
the command, as `--agent`, and the older `modes` of the protocol cannot be named. Its values are the
ids of roles, and may be others too, as `default`. It is 1 to 60 ASCII letters, digits, `.`, `_` or
`-`. When a chat takes a role of the project there, the IDE shows what its file has; when it finds no
file for the value, it says so. Leave it out if the agent has none, or if you do not know: the option
can be chosen all the same, but the IDE does not know that it is about roles. If the agent gives the
option another id later, it is as if this were left out, and the IDE cannot tell. A version of the IDE
from before this key refuses the manifest, and names the key, so the plugin does not load there.

`keys` has what the agent calls each part of a role: `name`, `description`, `tools` (only if it is a
list of names), `model`, `colour` and, needed in TOML and only there, `instructions`. Leave out what
the agent does not have. `empty-tools` goes with `keys.tools`, and says what the agent makes of a
list that is there with nothing in it, `[]`, and not of a key with nothing after it: `"all"` its
tools, or `"none"` of its own, also if the role can still get some, as from other keys that it has,
MCP servers or extensions. Leave it out if you do not know, and the IDE says that. `colours` goes
with `keys.colour`: `"hex"` for any as `#rrggbb`, or the list of their names. `new` has the keys and
texts that every new file is given, at most 20, each a line of at most 200 characters:
`{ mode = "subagent" }`.

Most agents read files with instructions by themselves when they start, as `CLAUDE.md` or
`AGENTS.md`. `instructions` says which (decision-145), so that the IDE can show the user which there
are. It is a table of the agent too, here that of Claude:

```toml
[contributes.agents.instructions]
user = [".claude/CLAUDE.md"]            # in the user's folder
user-variable = "CLAUDE_CONFIG_DIR"     # optional: if set, it is the folder of the first of user; or a table
project = ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"]   # in each folder of the project
project-fallback = ["AGENTS.md", ".claude/AGENTS.md"]   # optional: all read if none of project is there
```

`user` and `project` are the files that the agent reads all of, if they are there; one of the two is
needed. `user-fallback` and `project-fallback` are those it reads, all of them too, only where there
is none of the first ones. So an agent that takes one file and not both has the one that goes first
in `project` and the other in the fallback:

| | `user` | `user-fallback` | `project` | `project-fallback` |
|---|---|---|---|---|
| Codex | `.codex/AGENTS.override.md` | `.codex/AGENTS.md` | `AGENTS.override.md` | `AGENTS.md` |
| OpenCode | `.config/opencode/AGENTS.md` | `.claude/CLAUDE.md` | `AGENTS.md` | `CLAUDE.md` |
| Copilot CLI | `.copilot/copilot-instructions.md` | | `.github/copilot-instructions.md`, `AGENTS.md`, `CLAUDE.md`, ... | |

An agent that reads only one file of a list, the first that is there, has `reads = "first"`. This is
OMP:

```toml
[contributes.agents.instructions]
reads = "first"    # of user the first that is there, and of project the first that is there
user = [".omp/agent/AGENTS.md", ".agent/AGENTS.md", ".agents/AGENTS.md"]
user-variable = "PI_CODING_AGENT_DIR"    # moves the first, and the other two stay
project = [".omp/AGENTS.md", ".claude/CLAUDE.md", ".agent/AGENTS.md", ".agents/AGENTS.md", "AGENTS.md", "CLAUDE.md"]
```

The order is that of the agent. There is no fallback with it: that is the next name of the list.
Without `reads`, or with `"all"`, all of a list are read. For one of two files a fallback says the
same, and is also known to an IDE from before `reads`. After one that is empty, or is no file, the
page says that the next may be skipped, as agents differ in that.

A file is names with `/` between them, as a folder of `roles`, and ends in `.md`. One of the user is
in a folder, and none is called `._` and something, as those that macOS adds on some disks. Each list
has at most 8. `user-variable` has the folder of the first of `user`, or is a table as in `roles`. It
moves all files of the user that are in that folder, those of `user-fallback` too, and those in another
stay where they are, as the `.claude/CLAUDE.md` that Grok Build reads beside its own. Where the first
is not one that it moves, use the table. Name also the files that other agents read: `AGENTS.md` is in
the list of each.

The IDE looks at whether the files are there and how long they are, and opens none by itself. It
never says that one was used, as there is more that cannot be said here. Leave it out, and do not
name something near it in its place:

- files in the folders above the project, which most agents read, some only up to the root of the
  repository, and below it. The rule is that of one folder: a `CLAUDE.md` above the project keeps
  Claude from reading the `AGENTS.md` in it;
- folders with any number of files, as `.claude/rules` or `.github/instructions`;
- what a file includes, as with `@path`;
- what the settings of the agent name, leave out or change, as `project_doc_fallback_filenames`;
- a third choice where all of a list are read: `reads = "first"` is for lists of which one is.

If it is not known which files of the user there are, or which of a project, leave that list out: the
page says that the plugin names none, and not that there are none.

A version of the IDE from before this table, or before `reads`, refuses the manifest and names the
key, so the plugin does not load there. One from before files of `user` in several folders refuses
those too, if there is a variable. The page of the agent, in Agents, lists the files that are there,
and says that there may be more.

An agent can have skills: folders with a `SKILL.md` and what that needs beside it, which it uses by
itself or when it is asked to. Say where they are, and the page of the agent lists them:

```toml
[contributes.agents.skills]
user = [".claude/skills"]               # in the user's folder
user-variable = "CLAUDE_CONFIG_DIR"     # optional: if set, it is the folder of the first of user
project = [".claude/skills"]            # in each folder of the project
id = "name"                             # what the agent knows one by: or "path", or "name-or-path"
first = "user"                          # optional: or "project", or "both"
order-known = true                      # optional: false if the order of a list is a guess
others = "every folder with a dot"      # optional: where it looks too, if that cannot be named
command = "/{id}"                       # optional: what is written in a chat to have one used
```

One of `user` and `project` is needed. A folder is written as those of `roles`, its last name is
`skills`, and it is in another one. Each list has at most 8, and of two skills with the same id the
one of the folder named before goes first. `user-variable` moves the folders of the user that are
beside the first, as with `instructions`, or is a table as in `roles`. The path of a skill is the name of its folder.

`first` is for the same id in the user's and in the project's: which of the two the agent takes, or
`"both"` if it has both. Agents differ in that, so leave it out if it is not known, or if the order
goes across the two lists: the page then says that it is not known.

If the maker names several folders and not which goes first, name them all and write
`order-known = false`. Of two with the same id in one list it is then said that it is not known which
goes first. A folder left out would hide the skills of the project that are in it. `others` is for what
a list cannot have, as every folder that begins with a dot, or `skills` in the project itself: one line
of at most 160 characters, which goes on after "The agent has skills from other folders too, which are
not looked in:". With it a chat does not say of a command that it is a skill of the user's alone, unless
theirs go first.

`command` starts with `/`, has `{id}` once, and is at most 60 letters and marks without spaces. It is
only shown.

The IDE reads the `SKILL.md` that is in a folder of a named one, and no deeper, and runs nothing. In
a project it follows no link out of it. Of a skill of the project the page shows all that is in the
header, as that can let tools run without asking, and what is beside the file. It says that there may
be more, so `others` is not for what is so with most agents: folders above the project, those of
plugins or of the settings of the agent, and commands that are single files.

A version of the IDE from before this table, or before `order-known` and `others`, refuses the manifest
and names the key, so the plugin does not load there.

An agent can get old without the user knowing, as when new models need a newer version. Say where the
newest one is found, and the IDE tells the user when they open a chat with the agent (decision-158):

```toml
[contributes.agents.updates]
npm = "@anthropic-ai/claude-code"       # the package of npm that has `program`
channel = "latest"                      # optional: the tag of npm that has the newest version
run = ["update"]                        # optional: `claude update`, with which it updates itself
blocked-by = "DISABLE_UPDATES"          # optional: the variable with which the user blocks updates
```

`npm` is the name of a package, `name` or `@scope/name`, and there is no key for an address: the IDE
asks npm itself, at most once a day, and sends nothing but that name. It is the package of `program`,
not that of the adapter. An agent that is in no package of npm has no `updates` yet. Only versions of
three numbers are compared, both that of npm and the one that `program --version` prints.

`run` has the arguments with which the agent's own program updates itself, 1 to 10 of them. The IDE
runs the program that the chat uses with these and nothing else, in a terminal, after the user saw the
whole command and said yes. Give it only if the agent finds out by itself how it was installed, or says
that it cannot: many users have it from Homebrew or a script. Without it the user is told of the new
version, and that they update it as they installed it.

If the variable of `blocked-by` is in the environment of the agent, and not empty, `0` or `false`,
nothing is asked or said. A version of the IDE from before this table refuses the manifest and names
it.

The icons are given like the plugin's own, and one that is missing or wrong keeps the plugin from
loading. Most are trademarks: check that you may ship them.

This version of the IDE reads, checks and finds agents, and does not show or start them yet.

## Run configurations

What can be run in a project: the binaries of a workspace, the scripts of a package. The IDE
owns the list, starts the programs and shows what they print; the plugin says what there is
(`guest::run`, from [`wit/run.wit`](wit/run.wit)).

```toml
[contributes.run]
projects = ["cargo"]         # ids of `contributes.projects` of this plugin
```

For each root of those kinds the IDE calls `discover_run_configurations(root, project)`,
when it finds the root and again whenever its files change. The plugin answers then or
later, with the whole list:

```rust,ignore
fn discover_run_configurations(root: String, _project: String) {
    let serve = run::RunConfiguration {
        id: "serve".into(),          // the same from one answer to the next
        label: "Serve".into(),       // what the user reads
        program: "cargo".into(),     // a name in the PATH, or a path, from `cwd` if not absolute
        args: vec!["run".into()],
        cwd: None,                   // an absolute path; the root without one
        env: vec![("LOG".into(), "debug".into())],
        debug: Some(run::RunDebug {
            debugger: "lldb".into(), // a debugger with an adapter, of this plugin or another
            request: run::DebugRequest::Launch,
            // A JSON object as text, or "" for none: what the adapter is told.
            arguments: format!(r#"{{"program": "{root}/target/debug/server"}}"#),
            // Run before the adapter is started, which is not if it fails.
            build: Some(run::BuildStep {
                program: "cargo".into(),
                args: vec!["build".into()],
                cwd: None,
                env: vec![],
            }),
        }),
    };
    run::set_configurations(&root, &[serve]);
}
```

The plugin is not told when one is run, and needs no capability for it: to find what there
is, read the project's files with `guest::files`, or ask a tool with
`process::spawn_background`, which does need `process`. With `debug`, the configuration can
also be debugged; without, only run. The user adds configurations of their own in
`.xmide/run.toml`, which are listed with the plugins'.

## Profilers

Where a program spends its time or its memory (decision-92). The IDE owns the profile and what
is shown of it; the plugin knows the profiler of its language: how a program is started under
it, and how to read what it writes (`guest::profiling`, from
[`wit/profiling.wit`](wit/profiling.wit)).

```toml
[[contributes.profilers]]
id = "sampler"               # unique in this plugin
name = "Sampler"             # what the user reads
projects = ["cargo"]         # ids of `contributes.projects`, of those in `contributes.run`
measures = ["cpu"]           # "cpu", "memory" or both
```

The IDE asks with `start_profile(profile, request)` for the program of a run configuration of
such a project: one of the plugin's, or another of the same project, such as one the user
wrote. The plugin starts it under its profiler with `process::spawn`, which needs `process`,
and has the profiler write in `request.folder`: an empty folder it can read with
`guest::files`, as it reads those of a project, until the profile is over. When the program
ended, it says what was recorded:

```rust,ignore
let frame = |name: &str, line| profiling::Frame {
    name: name.into(),           // as the user reads it, without what a compiler added
    module: Some("cards".into()),
    file: Some("/work/cards/src/deck.rs".into()), // an absolute path
    line: Some(line),            // the first is 0; where it starts, or a line of it that ran
};
let first = profiling::add_frames(profile, &[frame("main", 3), frame("deal", 11)])?;
profiling::add_samples(profile, &[profiling::Sample {
    stack: vec![first, first + 1], // the outermost first
    weight: 1000,                // microseconds, or bytes for a profile of memory
}])?;
profiling::finish(profile);
```

Both may be called as often as it takes, with some thousands at a time. The IDE merges the
stacks, so the same one may come many times. Every profile has to be ended, with `finish` or, if
there is none, with `fail` and the reason; by then the profiler must have ended, since its folder
is deleted.

`stop_profile` says that the user has seen enough: the plugin ends the program, lets the profiler
write what it recorded until then, and says it. `process::kill` is not the way: it ends the
profiler too, with nothing written. What is spawned has to end only the program when it is told,
for example a shell script that waits for its standard input to be closed
(`process::close_stdin`). A program on another machine is not profiled yet: the plugin is not asked.

## Source control

A plugin can be a provider of source control: it knows a tool (Git, Mercurial) and says what
the repositories of the open folders are and what changed in each. The IDE finds the
repositories and owns everything the user sees of them; the plugin never draws
(`guest::scm`, from [`wit/scm.wit`](wit/scm.wit), decision-82).

```toml
[contributes.scm]
name = "Git"                 # what the user reads
markers = [".git"]           # a folder that holds a file or folder named so is a repository
```

For each folder with a marker the IDE calls `open_repository(repository, root, marker)`:
`repository` is the id the plugin names it by from then on, `root` its folder, and `marker`
what was found there, which says what kind it is when a tool marks them differently (for Git,
a folder `.git` is a repository and a file `.git` a worktree or a submodule). A window's
folder may hold many repositories, each opened on its own. The plugin answers then or later,
and again whenever something changed, always with the whole of it:

```rust,ignore
fn open_repository(repository: scm::RepositoryId, root: String, _marker: String) {
    scm::set_repository(repository, &scm::Repository {
        name: "ide".into(),              // what the user reads
        kind: scm::RepositoryKind::Main, // or Worktree, or Submodule
        parent: None,                    // the folder of the repository those two belong to
        head: Some(scm::Head {
            name: "main".into(),         // a branch, a tag or a short version
            detached: false,
            upstream: Some("origin/main".into()),
            ahead: 2,                    // versions to send
            behind: 0,                   // versions to take
            operation: None,             // "Rebasing 2/5", while one is not finished
        }),
        watch: Vec::new(),               // other folders where the tool keeps something of it
        offers: Vec::new(),              // what can be done now and not always: see below
        base: None,                      // what files on disk are compared with: see below
        versions: Vec::new(),            // those a changed file can be opened in: see below
        history: None,                   // what the history holds now, if it has one: see below
    });
    scm::set_changes(repository, &[scm::ChangeGroup {
        id: "staged".into(),             // the same from one answer to the next
        label: "Staged Changes".into(),  // what the user reads
        files: vec![scm::ChangedFile {
            path: "src/main.rs".into(),  // from the root, with `/`
            state: scm::FileState::Modified,
            original_path: None,         // where a renamed or copied file comes from
        }],
        compare: None,                   // the two versions to look at: see below
    }]);
}

fn repository_changed(repository: scm::RepositoryId, changes: scm::RepositoryChanges) {
    // Look again, at `changes.files` or at `changes.state`, and say what is new.
}

fn close_repository(repository: scm::RepositoryId) {
    // Forget it: what is said of it from now on is dropped.
}
```

The groups and their names are the plugin's: the IDE shows them in the order they come. A
state is one of `Modified`, `TypeChanged` (a link in place of a file), `Added`, `Deleted`, `Renamed`, `Copied`, `Untracked` and
`Conflict`, and the IDE gives each its letter and colour. A repository that is closed and
found again is opened with another id. To look at a repository the plugin starts its tool in
`root` with `process::spawn_background`, which needs the `process` capability; in a folder on
another machine the tool runs there.

The Explorer dims what the tool ignores (decision-110), which the plugin says apart, only when
it is another: `scm::set_ignored(repository, &paths)`, with paths from the root as those above. A
folder stands for all that is in it, as `git status --ignored` names them; what is in it is not to
be named, for there may be very many. The IDE takes the first 100000. What is in a group too, as
a file that was added in spite of that, is not dimmed.

What else a repository has, as work that was put aside, is in lists under its changes
(decision-117). Each has a heading that is closed until the user opens it, and is not there
without items:

```rust,ignore
let stash = scm::ListItem {
    id: commit.clone(), // not its number: that is another's once one before it is gone
    title: "On main: half of it".into(),
    note: Some("2 days ago".into()),
    icon: Some("archive".into()), // one of the IDE's
};
let stashes = scm::ItemList { id: "stashes".into(), label: "Stashes".into(), items: vec![stash] };
scm::set_lists(repository, &[stashes]); // all of them, whenever one is another
```

```toml
[[contributes.scm.actions]]
id = "show-stash"
title = "Show Changes"
on = "item"                  # those that are chosen: `items` of the target has their ids
groups = ["stashes"]         # optional: only for these lists
opens = true                 # what a click and Enter do: it only shows something

[[contributes.scm.actions]]
id = "drop-all"
title = "Drop All..."
on = "group"                 # the heading of a list, if that is named in `groups`
groups = ["stashes"]
```

What changed in a file is seen by comparing two versions of it (decision-98). The plugin names
them, for all the files of a group, and says what a file is in one when it is asked. The file on
disk is the IDE's, with what is typed and not saved:

```rust,ignore
let version = |id: &str, title: &str| scm::FileVersion {
    id: id.into(),
    title: title.into(),
    stamp: None, // or what it holds now, as the hash of the commit
};
// The group of what is staged: the last commit beside the index.
compare: Some(scm::Comparison {
    old: version("head", "HEAD"),
    new: Some(version("index", "Index")),
}),
// The group of what is not: the index beside the file on disk.
compare: Some(scm::Comparison { old: version("index", "Index"), new: None }),
// In `set_repository`, what the marks beside the text of a file on disk go by.
base: Some(version("index", "Index")),
// There too, those that the menu of a changed file opens it in: "Open File in HEAD".
versions: vec![version("head", "HEAD")],

fn read_file_version(
    request: scm::VersionRequest,
    repository: scm::RepositoryId,
    version: String,                       // "index"
    path: String,                          // "src/main.rs"
) {
    // Start the tool and return. When it has ended:
    scm::give_file_version(request, Ok(Some(&bytes)));
    // Ok(None): it is not in that version. Err("why"): it could not be read.
}
```

The bytes are those the file would have on disk, with its line endings there. A file that was
renamed or copied is asked for by its `original_path` in the old version. Every request must be
answered, once and within a minute. A plugin has 256 MB of memory, so it should look at the size
of a file first and answer with an error for a very large one; the IDE shows none over 50 MB.

What a version holds may change under the same id, as the index does: the IDE asks again for
what it shows whenever the plugin has said something of the repository, with `set_changes` or
`set_repository`, also if it is the same as before. With a `stamp`, only if that is another.

The history of a repository is shown for one with a `history` (decision-102): the plugin gives its
commits in pages, and the IDE draws the lines between them from their parents.

```rust,ignore
// In `set_repository`: what it holds now, as a hash of all the names and where they point,
// of the head and of what it follows.
history: Some(hash),

fn read_history(
    request: scm::HistoryRequest,
    repository: scm::RepositoryId,
    query: scm::HistoryQuery,     // names, a file and lines of it, an author, a text
    after: Option<String>,        // the `next` of the page before; None for the first
    count: u32,
) {
    // Start the tool and return. When it has ended:
    scm::give_history(request, Ok(&scm::HistoryPage {
        commits: vec![scm::Commit {
            id: "8f3a…".into(),
            short_id: "8f3a21c".into(),
            parents: vec![],              // the first is the one the others were put into
            author: "Alice".into(),
            email: "alice@example.com".into(),
            time: 1_700_000_000,          // seconds since 1970, UTC
            summary: "Read the header".into(),
            body: "".into(),
            names: vec![scm::CommitName {
                id: "refs/heads/main".into(), // what `query.names` has
                title: "main".into(),
                kind: scm::NameKind::Branch,
                is_current: true,
            }],
            is_head: true,
            is_unsent: false,             // the head has it and its upstream does not
        }],
        next: Some("500".into()),         // your own words for where to go on; None at the end
    }));
    // or Err("why it could not be read")
}
```

No commit may come after one of its parents, in one page or in two. As with a version of a file,
every request must be answered once, within a minute. When `history` is another text than before,
the IDE asks for the first page again. It does not say when it no longer waits for an answer: what
the user types to search for is asked for after a pause.

The user can look for words, and limit the history to an author, to a file and to what is reached
from chosen names (decision-108): that is what `query` has, and a commit is given if all of it holds.
Say with `next` where you are, also in a page with few commits or none, rather than read
all of a long history for one page. For the names to choose from, every one of the repository:

```rust,ignore
fn read_names(request: scm::NamesRequest, repository: scm::RepositoryId) {
    // now, or when the tool has ended; the `id` of each is what `query.names` has
    scm::give_names(request, Ok(&names)); // or Err("why they could not be read")
}
```

A set of changes between any two versions, as what a commit changed, is shown on a page of its own,
one file under another (decision-104):

```rust,ignore
scm::show_changes(repository, &scm::ChangeSet {
    id: "commit-8f3a21c".into(),      // yours: shown again under the same id, it is the same page
    title: "Read the header".into(),  // of the tab
    note: Some("3 commits".into()),   // beside the names of the versions
    compare: scm::Comparison { old, new: Some(new) }, // without `new`, with the file on disk
    files: vec![scm::SetFile {
        file,                         // a `ChangedFile`, as in a group
        lines: Some(scm::LineCounts { removed: 1, added: 4 }), // if you know
        is_generated: false,          // true for a lock file: it is there, folded
    }],
    switches: vec![scm::SetSwitch {   // what the user can choose, at the top of the page
        id: "uncommitted".into(),
        label: "Uncommitted changes".into(),
        is_on: false,
    }],
});

fn handle_change_set(repository: scm::RepositoryId, set: String, event: scm::SetEvent) {
    match event {
        // Say with `scm::update_changes` what the set is now, with its switches.
        scm::SetEvent::Switched(switch) => compare_again(repository, set, switch),
        // Nobody needs it any more.
        scm::SetEvent::Closed => forget(repository, set),
    }
}
```

The versions of its files are asked for with `read_file_version`, only of those that come near what
is in view. While the page is open, say with `update_changes` what is in the set when that is
something else, as after `repository_changed`; it opens nothing if the page was closed. The files
of a group are opened like this by the IDE, from a button of the group.

What can be done is in the manifest (decision-97), and the IDE draws it: a button on the row
under the pointer, and an item of its menu.

```toml
[[contributes.scm.actions]]
id = "stage"                 # unique among those with the same `on`
title = "Stage Changes"      # what the user reads
on = "file"                  # or "group", or "repository"; see below for others
groups = ["changes"]         # optional: only for these groups
button = "plus"              # optional: a button too, with this icon; a row has at most 4

[[contributes.scm.actions]]
id = "abort-merge"
title = "Abort Merge"
on = "repository"
when_offered = true          # only while `offers` of the repository names it
```

```rust,ignore
fn run_repository_action(
    run: scm::ActionRun,
    repository: scm::RepositoryId,
    action: String,                  // "stage"
    targets: Vec<scm::ActionTarget>, // the files chosen, by their groups
    message: Option<String>,         // what is written, if it is done with a message
) {
    // Start the tool and return. When it has ended:
    scm::finish_action(run, None);   // or Some("why it failed")
}
```

Where the folder has no repository the view offers commands of the plugin, at most four, each a
button with the title of the command, without the name of the provider before it (decision-118). As all commands they are in the palette too, and
they get what they are about with `open_folders`, or ask for it:

```toml
[[contributes.commands]]
id = "init"
title = "Git: Initialise Repository"

[[contributes.scm.start]]
command = "init"
without_folder = false       # true: also where no folder is open, as to clone one
```

What is on a repository, a group or a message is in the command palette too, as "Git: Fetch":
the name in `[contributes.scm]`, then the title. The user can give it a key, by its id:
`acme.git.scm.repository.fetch`, with the id of the plugin, the `on` and the id of the action. It
is done to the repository the user is in, in the Changes view or with the active file, or the user
chooses. One on a group is asked for all the groups it is for that have files, in one call.

The files the user chose come together, in one call, however many; for a group, `files` is
empty, and for a repository there are no targets. Every action must be finished, once, also one
that did nothing: until then the IDE says that it runs. The error is shown to the user after the
title. Then the plugin looks again, as after any change. Actions may be asked for while others
run, so one that must wait for another is the plugin's to hold. Before throwing something away,
ask (see "Questions to the user"). A file that the tool does not know is best moved to the bin of the
system, from where the user can put it back (decision-112): `scm::move_to_bin(repository, &paths)`,
with paths from the root, if `scm::has_bin(repository)`. On another machine there is none.

The history has actions too (decision-105): on a commit, on two that are chosen together, and on a
name that points at one. They are in the menu of each.

```toml
[[contributes.scm.actions]]
id = "show-changes"
title = "Show Changes"
on = "commit"
opens = true                 # what Enter, a double click and the button of a commit do:
                             # it only shows something. The first that can be done now.

[[contributes.scm.actions]]
id = "compare"
title = "Compare"
on = "commits"               # without one of these only one commit can be chosen
opens = true                 # the same for the two

[[contributes.scm.actions]]
id = "switch"
title = "Switch to the Branch"
on = "name"
names = ["branch"]           # optional; also "current-branch", "remote-branch", "tag", "other"

[[contributes.scm.actions]]
id = "restore"
title = "Restore File"
on = "commit"
of_file = true               # optional, on a commit or two: only while the history of a file, or
                             # of some of its lines, is shown (decision-119)
```

```rust,ignore
fn run_history_action(
    run: scm::ActionRun,
    repository: scm::RepositoryId,
    action: String,
    target: scm::HistoryTarget, // `Commits` with one id, or with two, that further down in the
                                // history first; or `Name`
    file: Option<String>,       // the one whose history the user looks at, as `query.file` has it;
                                // never for a name
) {
    // Start the tool and return. When it has ended, to show what a commit changed:
    scm::show_changes(repository, &changes);
    scm::finish_action(run, None);
}
```

An action that is done with a text, as a commit is with its message, is `on = "message"`
(decision-99). Its repository then has a box to write that:

```toml
[[contributes.scm.actions]]
id = "continue-merge"
title = "Continue Merge"
on = "message"
when_offered = true          # it goes before the commit while there is a merge

[[contributes.scm.actions]]
id = "commit"
title = "Commit"
on = "message"
```

The first that can be done now is the main one, and the others come after it; none is for a
group or has a `button`. The action is given all that is written, which may be nothing: an
error says so if that will not do. The text stays until the plugin sets another, with
`instead_of` only if nobody changed it meanwhile:

```rust,ignore
// The commit has ended well: the box is empty again, unless the next message is begun.
scm::set_message(repository, "", Some(&message));
scm::finish_action(run, None);
// A merge has begun, and the tool prepared its message: only where nothing is written.
scm::set_message(repository, "Merge branch 'fix'", Some(""));
```

While one of these actions runs in a repository no other of them can be begun there.

An action on some lines of a file, as staging a part of it, is `on = "lines"` (decision-101):

```toml
[[contributes.scm.actions]]
id = "stage"
title = "Stage"              # a verb: the IDE adds "Selected Lines" where it is for those
on = "lines"
groups = ["changes"]         # the groups whose two versions it is for
```

It is a button on each block of lines that differ in the tab of a change, and on the lines that
are selected there. What the gutter shows of a change has it too, if a group with the file
compares the `base` of the repository with the file on disk. The action has one target, with one
file and `lines`: the two versions that were compared, and for each block the lines of the old
one and those in their place in the new one, from the first, which is 0, up to the end. Lines are
what is between line breaks, so a text that ends with one has an empty line after it. Then to
take the new lines into the old version, or to put the old ones back in the new, is:

```rust,ignore
/// `text` with the lines of each block replaced by those of `other`.
fn replaced(text: &str, other: &str, blocks: &[(LineRange, LineRange)]) -> String {
    let [lines, others] = [text, other].map(|it| it.split('\n').collect::<Vec<&str>>());
    let (mut made, mut at) = (Vec::<&str>::new(), 0);
    for (range, with) in blocks {
        made.extend(&lines[at..range.start as usize]);
        made.extend(&others[with.start as usize..with.end as usize]);
        at = range.end as usize;
    }
    made.extend(&lines[at..]);
    made.join("\n")
}
```

If one of the two is the file on disk the IDE has saved it before, so its lines are those there.
Where a part of a block is selected whose sides have as many lines, each line goes with the one in its
place; where they do not, the first part goes with all the lines of the other side. The versions
have the `stamp` they had for the user: with another the lines may be others, and an error is
better than the wrong ones. Give the versions of these groups one. While such an action runs no
other of them can be begun in the repository, so say what changed, with `set_changes`, before
`finish_action`: the user may click on the next block at once.

The status bar says the head of the repository of the active file, and how many versions it is
ahead and behind. What a click on each does is an action too (decision-100), done to the
repository, with no targets:

```toml
[[contributes.scm.actions]]
id = "switch"
title = "Switch Branch..."
on = "head"                  # a click on the name of the head

[[contributes.scm.actions]]
id = "sync"
title = "Pull and Push"
on = "upstream"              # a click on the counts
```

Of several with the same `on`, a click does the first that can be done now. They have no
`button`, and are in no menu: for that, declare them for the repository too.

The plugin watches nothing itself: `repository_changed` says when something may have changed,
whoever changed it, and which part (decision-95). `files` is the files of the repository that
are in the folders the user has open, but not those that are ignored, except one that comes to a
folder that the Explorer shows; a change of their mode alone is not told. `state` is what the tool keeps for itself: the marker, with all that is in
it if it is a folder, and the places the plugin names in `watch`, as absolute paths. A Git
worktree has its head in a folder of its main repository, so its provider names that one. A
place may come to be later. One that is a file is looked at every few seconds. A burst of
changes is told once; the first call comes when the watch begins, soon after
`open_repository`, and another when it begins for what `watch` names. On another machine nothing is watched, and the plugin is
told of both parts whenever the window looks there again, every ten seconds or less often.

The IDE cannot tell who changed something, so a plugin is told of what it does itself too.
After an action that is what it needs. But to *look* must change nothing under the marker, nor
name other places in `watch` each time, or each look brings the next, for ever: `git status`
writes its index unless it is started with the variable `GIT_OPTIONAL_LOCKS=0`, and writes for
its file system monitor unless with `-c core.fsmonitor=false`. What cannot be avoided, or says
nothing, is named in the manifest: `quiet = ["lfs/tmp", "objects"]` in `[contributes.scm]`, paths
from the marker, or from a folder in `watch`, whose names are patterns. A change there alone is
not told as one of `state` (decision-113). A plugin that is told again while its tool still runs
starts it once more when that is done, not another beside it.

## Problems in the output of what is run

A compiler or a linter without a language server only prints what it finds. A plugin says how
that is written, and the IDE lists it in the Problems panel and underlines it (decision-76):

```toml
[[contributes.problems]]
projects = ["cargo"]         # ids of `contributes.projects` of this plugin
source = "rustc"             # what found them, for the user
lines = [
    '^(?<severity>error|warning)(\[(?<code>\w+)\])?: (?<message>.+)$',
    '^ *--> (?<file>.+):(?<line>\d+):(?<column>\d+)$',
]
```

`lines` has a [regular expression](https://docs.rs/regex/latest/regex/#syntax) for each line a
problem takes, which follow each other in the output. Write them between single quotes, where
TOML leaves `\` alone. Their groups are the parts of the problem:

- `file`, `line` and `message` are needed, in any of the lines. A file that is not absolute is
  looked for from the folder the program runs in, and then from the folders above it up to the
  root of the run. One that is not there is no problem.
- `column`, or else the whole line is underlined; `end_line` and `end_column`, the place after
  its last character. Lines and columns count from one, and columns in characters.
- `severity`: what starts with `err`, `fatal`, `warn`, `info`, `note`, `hint` or `help`, or is
  `E`, `F` or `W`. For any other, and without the group, the key `severity` says it: `"error"`
  (the default), `"warning"`, `"info"` or `"hint"`.
- `code`: its name for the program, as `E0308`.

Some programs write the file once and its problems below it. With `repeat = true` the last line
can come any number of times, and what the lines before it said is for all of them:

```toml
lines = [
    '^(?<file>/.+)$',
    '^ +(?<line>\d+):(?<column>\d+) +(?<severity>error|warning) +(?<message>.+?) {2,}(?<code>\S+)$',
]
repeat = true
```

The output of every run whose folder is inside a project of those kinds is read: the plugin's
configurations, the user's, and what is built before debugging. Colours are taken off first.
The problems stay until the same thing is run again. One that a language server says too is
listed once, as the server says it: the same place and severity, and the same code or first
line of the message. It needs no component and no capability.

## Tests

The IDE owns the Tests panel; the plugin knows the tool (`guest::tests`, from
[`wit/tests.wit`](wit/tests.wit)).

```toml
[contributes.tests]
projects = ["cargo"]         # ids of `contributes.projects` of this plugin
debug = true                 # optional: a single test can also be debugged
coverage = true              # optional: a run can measure which lines the tests run
```

The IDE asks what the tests of each root are with `discover_tests(root, project)`, and the
plugin answers with the whole tree, then or later:

```rust,ignore
tests::set_items(&root, &[
    tests::TestItem {
        id: "deck".into(),           // the same from one answer to the next
        parent: None,                // at the top
        label: "deck".into(),
        file: Some(format!("{root}/src/deck.rs")),
        line: None,
    },
    tests::TestItem {
        id: "deck::deals_five".into(),
        parent: Some("deck".into()),
        label: "deals_five".into(),
        file: Some(format!("{root}/src/deck.rs")),
        line: Some(41),              // the first line is 0
    },
]);
```

To run some, the IDE calls `run_tests(run, root, tests)`: `tests` are ids, one that groups
others standing for all under it, and an empty list for every test of the root. The plugin
says how each goes with `tests::report(run, id, &result)` (`Running`, `Passed`, `Failed`,
`Skipped`, with a message, a place and how long it took), passes on what the tool prints
with `tests::output(run, text)`, and ends with `tests::finish(run)`. Every run must be
finished, whatever happens, also after `cancel_test_run(run)`: what was reported before
still counts, and what was not is taken as not run. Several runs may be going at once.

With `debug = true`, the IDE calls `debug_test(run, root, test)` for a single test. The
plugin does what it takes to know what to debug (builds the test, passing on what that
prints), says it once with `tests::debug(run, &how)`, where `how` is a `run::RunDebug` as a
run configuration has, and finishes the run. The debug session goes on by itself.

With `coverage = true`, a run can be one with coverage (decision-86): the user wants to see
which lines the tests run. It is started with `run_tests` as any other, and the plugin asks
whether it is one, runs the tests so that its tool measures it, and says what was run:

```rust,ignore
if tests::with_coverage(run) {
    // ... run the tests under the coverage tool, read what it wrote ...
    tests::coverage(run, &[tests::FileCoverage {
        file: format!("{root}/src/deck.rs"),          // an absolute path, in the root
        lines: vec![
            tests::LineCoverage { line: 0, hits: 3 }, // the first line is 0
            tests::LineCoverage { line: 4, hits: 0 }, // could have been run, and was not
        ],
    }]);
}
```

A line that is not listed cannot be run (a comment, a blank). `coverage` may be called
several times before the run is finished: what is said of a file replaces what the run said
of it before. The tests are still reported as in any run. The IDE marks the lines in the
editor and says how much of each file was run; it keeps that until the next run with
coverage of the root, or until the file is edited.

## Decorations

What a plugin draws on the text of a file open in the text editor, without changing it
(`guest::decorations`, from [`wit/decorations.wit`](wit/decorations.wit)): styled ranges,
text after the end of a line, text between two characters, and markers in the gutter.

```toml
[contributes.decorations]
languages = ["rust"]         # ids of languages, of this plugin or of any other
patterns = ["*.lock"]        # and, or instead, file names, as for an editor
```

For each such file that is open the IDE calls `handle_document_opened(document, path,
language)`, then `handle_document_text(document, version, text)` once and again each time the
text changes, `handle_document_visible(document, first, last)` with the lines on screen, and
`handle_document_closed(document)` at the end. The plugin answers when it likes:

```rust,ignore
fn handle_document_text(document: decorations::DocumentId, version: u64, text: String) {
    let warning = decorations::Color::Theme(decorations::ThemeColor::Warning);
    let ranges = text.match_indices("TODO").map(|(start, found)| decorations::RangeDecoration {
        start: start as u32,         // bytes of the text as UTF-8
        end: (start + found.len()) as u32,
        style: decorations::RangeStyle {
            foreground: Some(warning),
            background: None,
            underline: None,
        },
        hover: Some("Something left to do".into()),
    });
    let set = decorations::DecorationSet {
        ranges: ranges.collect(),
        line_texts: vec![],
        inline_texts: vec![],
        gutter_markers: vec![],
    };
    decorations::set(document, version, "todos", &set);
}
```

A set has a name the plugin chooses, and `set` replaces all of it; a plugin can keep several
(`blame`, `colours`) and replace each when it has something newer. The plugin runs beside
the editor, so every `set` names the version of the text it was worked out for: one for a
text that has changed since is dropped, as the newer text is on its way. Between two sets
the IDE moves the decorations with the edits. A colour is one of the theme (`Theme`), which
follows light and dark, or a fixed one (`Rgba(0xRRGGBBAA)`). A line text, an inline text or
a gutter marker with an `action` can be clicked: the plugin is told with
`handle_document_action(document, action)`. A line text with `only_at_cursor` is shown only on
the line of the cursor, while nothing is selected there (decision-103): the plugin gives one for
each line it has something to say of, as who wrote it, and is not called when the cursor moves.
A set has one text for a line: what is to stand beside another is in a set of its own.
`decorations::clear(document, name)` takes a set
away.

## Suggestions while typing

What to write next, shown dimmed at the cursor while the user writes: Tab accepts it, Cmd-Right its
next word, Escape sends it away (`guest::suggestions`, from
[`wit/suggestions.wit`](wit/suggestions.wit), decision-126).

```toml
capabilities = ["text"]      # needed: the plugin is given the text of what the user writes

[contributes.suggestions]
languages = ["rust"]         # optional: only in these, of this plugin or of any other;
                             # without it, in every file
```

The capability is one the user is asked about when the plugin is installed. They read that the
plugin is given that text and, if it has `process` or `network` too, that it can send it elsewhere.

When the user stops typing for a moment the IDE calls `suggest(request)`, with the whole text, its
version, the cursor and the language. The plugin answers with `give`, then or later. A source that
finds its answer at once is only this:

```rust,ignore
fn suggest(request: SuggestionRequest) {
    let line = request.text[..request.cursor as usize].rsplit('\n').next().unwrap_or_default();
    let suggestion = (line.trim() == "fn main").then(|| Suggestion {
        start: request.cursor,       // bytes of `request.text`, as UTF-8
        end: request.cursor,
        text: "() {\n    \n}".into(),
    });
    suggestions::give(request.id, suggestion.as_ref());
}
```

- **One request at a time.** `cancel_suggestion(id)` says that an answer is no longer wanted, as
  when the cursor went elsewhere, and work on it can stop. A new request ends the one before too.
  Nothing has to be answered: an answer nobody waits for is dropped.
- **Late answers.** The user writes on meanwhile. The offsets are always those of the text of the
  request: the IDE takes off what was typed since, and drops the suggestion if it does not begin
  that way.
- **Ranges.** `start..end` is what `text` replaces. Only what is written at the cursor, or after it
  in its line, can be shown, so the rest must be as it is there: `text` begins with what the range
  has before the cursor, has what the range has after it in the line, and ends with the lines
  after that. The editor closes brackets by itself: with the cursor in `add(|)`, `a, b);` in place
  of the `)` is right, and is shown around it. In place of nothing it is all written, and there
  are two brackets then. One that changes other text is dropped, and so is one that has what is
  there only inside other words, or in more than eight parts, or that writes only after a word of
  the rest of the line, away from the cursor.
- **What became of it.** `handle_suggestion_outcome(id, outcome)` says that it was `Shown`, that a
  part of it was accepted (`AcceptedPart`, with how many bytes of `text` are written, from its
  start), and once how it ended: `Accepted`, `Rejected` or `Gone`, which is nobody's opinion. One
  given while the IDE took the request back is `Gone` too.
- **Files.** The first request in a file is the first the plugin hears of it: a file that is only
  read is not given. `file` is the same number in every window until
  `handle_suggestion_file_closed(file)`, which comes after the end of what was suggested in it, and
  another `version` is another text. The file can be outside the project, and on another machine if
  the window works there: `path` and `root` are then paths of that machine.
- **Several plugins.** All those for the language are asked, and the first suggestion that can be
  shown is. The others are cancelled.

The plugin is not asked while the user has them off (`suggestions.enabled`, for all or for a
language, or `suggestions.paused`, which the command Toggle Suggestions While Typing changes), for
files that usually hold secrets, as `.env`, or that `suggestions.exclude` names, nor for texts over
a megabyte. It does not see the difference.

A plugin that has a language server as its source runs it as a [process](#processes) and keeps it
told from this alone: `didOpen` with the first request of a `file`, `didChange` with the whole
text when `version` is another, `didClose` with `handle_suggestion_file_closed`. A cancel is a
`$/cancelRequest`. The protocol counts lines and UTF-16 units, and this API bytes: the plugin
converts them, with the `text` of the request.

## What a plugin can call

`xm_plugin_api::guest` re-exports the host functions of the WIT package. In API 0.1:

| Function | Effect |
| --- | --- |
| `log(level, message)` | A line in the IDE's log, tagged with the plugin id |
| `write_output(text)` | Adds text to the plugin's channel in the Output panel, for the user to read when they want |
| `show_message(level, message)` | A notification shown to the user |
| `set_setting(key, value)` | Writes one of the plugin's own settings in the user's settings file |
| `wake_after(seconds)`, `cancel_wake(id)` | Has `handle_wake(id)` called once after that time; takes it back |
| `open_folder(folder, root, window)` | Opens a folder in this window or in a new one, or goes to the window that has it |
| `open_folders()` | The folders of the window where the user ran the last command of the plugin |
| `show_notification(level, message, actions)` | A notification with buttons (at most three; the first is the main one, in the accent colour); returns its id, and the answer comes to `handle_notification_closed(id, action)`: the index of the button clicked, or `None` if the user closed it |
| `questions::ask_choice(question)`, `questions::ask_text(question)`, `questions::ask_folder(action)` | Asks the user to choose from a list, for a text, or for a folder; see "Questions to the user" |
| `questions::set_text_message(question, message)`, `questions::close_question(question)` | Says something under the text being asked for; takes a question away |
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
| `tab::set_state(instance, state)` | Gives it the text it is restored from the next time the IDE starts, with `restore_tab` |
| `decorations::set(document, version, name, set)` | Replaces one of the plugin's sets of decorations on an open document |
| `decorations::clear(document, name)` | Takes one away |
| `suggestions::give(request, suggestion)` | Answers what the plugin was asked with `suggest` |
| `tests::set_items(root, items)` | Says what the tests of a project are |
| `tests::report(run, test, result)` | Says how a test of a run is going or went |
| `tests::output(run, text)` | Passes on what a run prints |
| `tests::debug(run, how)` | Says what to debug, for a run started with `debug_test` |
| `tests::finish(run)` | Ends a run |
| `run::set_configurations(root, configurations)` | Says what can be run in a project |
| `profiling::add_frames(profile, frames)` | Adds frames for the samples of a profile to name; returns the index of the first |
| `profiling::add_samples(profile, samples)` | Adds samples: a stack of frames and its weight |
| `profiling::finish(profile)` | The profile is said |
| `profiling::fail(profile, message)` | Says why there is no profile |
| `scm::set_repository(repository, info)` | Says what a repository the plugin looks after is |
| `scm::set_changes(repository, groups)` | Says what changed in it, in groups |
| `scm::set_lists(repository, lists)` | Says what else it has, in lists under its changes |
| `scm::set_ignored(repository, paths)` | Says which files the tool ignores in it, a whole folder once |
| `scm::set_message(repository, text, instead_of)` | Sets what is written in its message box, if that is `instead_of` |
| `scm::show_changes(repository, set)` | Shows a set of changes on a page, or goes to the page that has it |
| `scm::update_changes(repository, set)` | Says what a set that is on a page has now |
| `scm::give_history(request, page)` | Gives the commits that `read_history` asked for |
| `scm::give_names(request, names)` | Gives the names of the repository that `read_names` asked for |
| `scm::finish_action(run, error)` | Says that an action the user chose has ended, or why it failed |
| `language_servers::set_settings(server, root, settings)` | Gives one of the plugin's language servers its settings in a project |
| `files::list_files(root, patterns)` | The files of a project the IDE asked about, or of a profile that is being recorded |
| `files::read_file(root, path)` | Reads one of them |
| `process::spawn(options)` | Starts a process; needs the `process` capability |
| `process::spawn_background(options)` | The same, without a channel in the Output panel |
| `process::spawn_asking(options, ask_with)` | The same, for one that asks the user for a password |
| `process::Collector` | Not a call: keeps what processes print until they end |
| `process::write_stdin(id, bytes)` | Writes to its standard input |
| `process::close_stdin(id)` | Closes its standard input |
| `process::interrupt(id)` | Asks it to end, as Ctrl-C does |
| `process::kill(id)` | Stops it |
