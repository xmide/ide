//! What the keyboard can do in an editor: the actions, their ids and titles for the
//! registry, their default keys, and the handlers that run them.

use gpui::{Action, Context, Div, actions, prelude::*};
use xm_actions::{ActionRegistry, DuplicateActionId, Keymap};
use xm_text::Movement;

use crate::Editor;

/// The key context of an editor. Bindings made with `Keymap::bind_in(KEY_CONTEXT, ...)` only
/// apply while an editor has the keyboard focus.
pub const KEY_CONTEXT: &str = "Editor";

actions!(
    editor,
    [
        MoveLeft,
        MoveRight,
        MoveWordLeft,
        MoveWordRight,
        MoveUp,
        MoveDown,
        MoveToLineStart,
        MoveToLineEnd,
        MoveToBufferStart,
        MoveToBufferEnd,
        Newline,
        DeleteBackward,
        DeleteForward,
        InsertTab
    ]
);

/// Adds the editor's actions to the registry, under their stable ids.
pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), DuplicateActionId> {
    registry.register("editor.move_left", "Cursor Left", MoveLeft)?;
    registry.register("editor.move_right", "Cursor Right", MoveRight)?;
    registry.register("editor.move_word_left", "Cursor Word Left", MoveWordLeft)?;
    registry.register("editor.move_word_right", "Cursor Word Right", MoveWordRight)?;
    registry.register("editor.move_up", "Cursor Up", MoveUp)?;
    registry.register("editor.move_down", "Cursor Down", MoveDown)?;
    registry.register(
        "editor.move_to_line_start",
        "Cursor to Line Start",
        MoveToLineStart,
    )?;
    registry.register(
        "editor.move_to_line_end",
        "Cursor to Line End",
        MoveToLineEnd,
    )?;
    registry.register(
        "editor.move_to_buffer_start",
        "Cursor to Top",
        MoveToBufferStart,
    )?;
    registry.register(
        "editor.move_to_buffer_end",
        "Cursor to Bottom",
        MoveToBufferEnd,
    )?;
    registry.register("editor.newline", "Insert Line Break", Newline)?;
    registry.register("editor.delete_backward", "Delete Left", DeleteBackward)?;
    registry.register("editor.delete_forward", "Delete Right", DeleteForward)?;
    registry.register("editor.insert_tab", "Insert Tab", InsertTab)
}

/// Adds the editor's default keys (the macOS ones) to a keymap. They only apply inside an
/// editor.
pub fn bind_default_keys(keymap: Keymap) -> Keymap {
    [
        ("left", "editor.move_left"),
        ("right", "editor.move_right"),
        ("alt-left", "editor.move_word_left"),
        ("alt-right", "editor.move_word_right"),
        ("up", "editor.move_up"),
        ("down", "editor.move_down"),
        ("home", "editor.move_to_line_start"),
        ("end", "editor.move_to_line_end"),
        ("cmd-left", "editor.move_to_line_start"),
        ("cmd-right", "editor.move_to_line_end"),
        ("cmd-up", "editor.move_to_buffer_start"),
        ("cmd-down", "editor.move_to_buffer_end"),
        ("enter", "editor.newline"),
        ("backspace", "editor.delete_backward"),
        ("delete", "editor.delete_forward"),
        ("tab", "editor.insert_tab"),
    ]
    .into_iter()
    .fold(keymap, |keymap, (keys, id)| {
        keymap.bind_in(KEY_CONTEXT, keys, id)
    })
}

/// Makes `element` run the editor's actions. GPUI delivers an action to the handlers of the
/// focused element and its ancestors, so this goes on the editor's root element.
pub(crate) fn handle_actions(element: Div, cx: &mut Context<Editor>) -> Div {
    /// One handler: when action `A` arrives, move the cursor.
    fn on<A: Action>(element: Div, movement: Movement, cx: &mut Context<Editor>) -> Div {
        element.on_action(
            cx.listener(move |editor, _: &A, _window, cx| editor.move_cursor(movement, cx)),
        )
    }
    let element = on::<MoveLeft>(element, Movement::Left, cx);
    let element = on::<MoveRight>(element, Movement::Right, cx);
    let element = on::<MoveWordLeft>(element, Movement::WordLeft, cx);
    let element = on::<MoveWordRight>(element, Movement::WordRight, cx);
    let element = on::<MoveUp>(element, Movement::Up, cx);
    let element = on::<MoveDown>(element, Movement::Down, cx);
    let element = on::<MoveToLineStart>(element, Movement::LineStart, cx);
    let element = on::<MoveToLineEnd>(element, Movement::LineEnd, cx);
    let element = on::<MoveToBufferStart>(element, Movement::BufferStart, cx);
    let element = on::<MoveToBufferEnd>(element, Movement::BufferEnd, cx);
    // Keys that edit. Plain typing does not come through actions but through the system's
    // text input (see `input.rs`).
    element
        .on_action(cx.listener(|editor, _: &Newline, _window, cx| editor.insert("\n", cx)))
        .on_action(cx.listener(|editor, _: &InsertTab, _window, cx| editor.insert("\t", cx)))
        .on_action(
            cx.listener(|editor, _: &DeleteBackward, _window, cx| {
                editor.delete(Movement::Left, cx)
            }),
        )
        .on_action(
            cx.listener(|editor, _: &DeleteForward, _window, cx| {
                editor.delete(Movement::Right, cx)
            }),
        )
}
