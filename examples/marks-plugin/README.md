# Marks: an example plugin that decorates text

In `*.txt` and `*.md` files open in the text editor, `TODO` and `FIXME` are coloured and say
what they are when the pointer rests on them, and every line with words shows how many it
has after its end. Nothing is written to the file: the plugin only draws on its text.

It shows the two shapes of the decorations API (decision-33): styled ranges of the text, and
text that is not part of the file. Text inside a line and gutter markers are given the same
way, in the other two lists of a set.

| File | What it is |
| --- | --- |
| [`xmide-plugin.toml`](xmide-plugin.toml) | The manifest: `contributes.decorations` names the files |
| [`src/lib.rs`](src/lib.rs) | The plugin: `handle_document_text` works the decorations out |

How it goes:

1. The IDE calls `handle_document_opened` for each such file that is open, then
   `handle_document_text` with its text and a version, and again after every change.
2. The plugin calls `decorations::set(document, version, name, set)`. A set replaces the
   one of the same name on that document; other names stay. This plugin has two: `marks`
   and `words`.
3. A set for a version the text no longer has is dropped by the IDE, so a plugin that is
   slow never draws on the wrong text. Until the next set arrives, the IDE moves what is
   drawn with the edits.

Build and install it as the [counter example](../counter-plugin/README.md) says:
`cargo build --target wasm32-wasip2 --release` in this folder, then "Plugins: Install from
Folder…" with this folder.
