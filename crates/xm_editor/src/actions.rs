//! What the keyboard can do in an editor: the actions, their ids and titles for the
//! registry, their default keys, and the handlers that run them.

use gpui::{Action, Context, Div, actions, prelude::*};
use xm_actions::{ActionRegistry, DuplicateActionId, Keymap};
use xm_text::Movement;

use crate::Editor;
use crate::find::FIND_CONTEXT;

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
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectUp,
        SelectDown,
        SelectToLineStart,
        SelectToLineEnd,
        SelectToBufferStart,
        SelectToBufferEnd,
        SelectAll,
        Undo,
        Redo,
        Cut,
        Copy,
        Paste,
        Newline,
        DeleteBackward,
        DeleteForward,
        InsertTab,
        Outdent,
        AddCursorAbove,
        AddCursorBelow,
        SelectBoxLeft,
        SelectBoxRight,
        SelectBoxUp,
        SelectBoxDown,
        SelectNextOccurrence,
        SelectAllOccurrences,
        RemoveSecondaryCursors,
        ShowHover,
        ShowCompletions,
        ShowSignatureHelp,
        GoToDefinition,
        GoToImplementation,
        GoToTypeDefinition,
        GoToReferences,
        FindAllReferences,
        ShowCallHierarchy,
        ShowTypeHierarchy,
        RenameSymbol,
        CodeActions,
        ClosePopup,
        AcceptSuggestion,
        AcceptSuggestionWord,
        Find,
        Replace,
        FindNext,
        FindPrevious,
        CloseFind,
        ReplaceAll,
        ToggleFindMatchCase,
        ToggleFindWholeWord,
        ToggleFindRegex,
        ToggleLineComment,
        ToggleBlockComment,
        GoToBracket,
        ToggleWordWrap,
        ToggleStickyScroll,
        ToggleMinimap,
        MovePageUp,
        MovePageDown,
        SelectPageUp,
        SelectPageDown,
        Fold,
        Unfold,
        FoldAll,
        UnfoldAll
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
    registry.register("editor.select_left", "Select Left", SelectLeft)?;
    registry.register("editor.select_right", "Select Right", SelectRight)?;
    registry.register(
        "editor.select_word_left",
        "Select Word Left",
        SelectWordLeft,
    )?;
    registry.register(
        "editor.select_word_right",
        "Select Word Right",
        SelectWordRight,
    )?;
    registry.register("editor.select_up", "Select Up", SelectUp)?;
    registry.register("editor.select_down", "Select Down", SelectDown)?;
    registry.register(
        "editor.select_to_line_start",
        "Select to Line Start",
        SelectToLineStart,
    )?;
    registry.register(
        "editor.select_to_line_end",
        "Select to Line End",
        SelectToLineEnd,
    )?;
    registry.register(
        "editor.select_to_buffer_start",
        "Select to Top",
        SelectToBufferStart,
    )?;
    registry.register(
        "editor.select_to_buffer_end",
        "Select to Bottom",
        SelectToBufferEnd,
    )?;
    registry.register("editor.select_all", "Select All", SelectAll)?;
    registry.register("editor.undo", "Undo", Undo)?;
    registry.register("editor.redo", "Redo", Redo)?;
    registry.register("editor.cut", "Cut", Cut)?;
    registry.register("editor.copy", "Copy", Copy)?;
    registry.register("editor.paste", "Paste", Paste)?;
    registry.register("editor.newline", "Insert Line Break", Newline)?;
    registry.register("editor.delete_backward", "Delete Left", DeleteBackward)?;
    registry.register("editor.delete_forward", "Delete Right", DeleteForward)?;
    registry.register("editor.insert_tab", "Insert Tab", InsertTab)?;
    registry.register("editor.outdent", "Outdent Line", Outdent)?;
    registry.register(
        "editor.add_cursor_above",
        "Add Cursor Above",
        AddCursorAbove,
    )?;
    registry.register(
        "editor.add_cursor_below",
        "Add Cursor Below",
        AddCursorBelow,
    )?;
    registry.register(
        "editor.select_box_left",
        "Column Select Left",
        SelectBoxLeft,
    )?;
    registry.register(
        "editor.select_box_right",
        "Column Select Right",
        SelectBoxRight,
    )?;
    registry.register("editor.select_box_up", "Column Select Up", SelectBoxUp)?;
    registry.register(
        "editor.select_box_down",
        "Column Select Down",
        SelectBoxDown,
    )?;
    registry.register(
        "editor.remove_secondary_cursors",
        "Remove Secondary Cursors",
        RemoveSecondaryCursors,
    )?;
    registry.register("editor.show_hover", "Show Hover", ShowHover)?;
    registry.register(
        "editor.show_completions",
        "Trigger Suggest",
        ShowCompletions,
    )?;
    registry.register(
        "editor.show_signature_help",
        "Trigger Parameter Hints",
        ShowSignatureHelp,
    )?;
    registry.register(
        "editor.go_to_definition",
        "Go to Definition",
        GoToDefinition,
    )?;
    registry.register(
        "editor.go_to_implementation",
        "Go to Implementations",
        GoToImplementation,
    )?;
    registry.register(
        "editor.go_to_type_definition",
        "Go to Type Definition",
        GoToTypeDefinition,
    )?;
    registry.register(
        "editor.go_to_references",
        "Go to References",
        GoToReferences,
    )?;
    registry.register(
        "editor.find_all_references",
        "Find All References",
        FindAllReferences,
    )?;
    registry.register(
        "editor.show_call_hierarchy",
        "Show Call Hierarchy",
        ShowCallHierarchy,
    )?;
    registry.register(
        "editor.show_type_hierarchy",
        "Show Type Hierarchy",
        ShowTypeHierarchy,
    )?;
    registry.register("editor.rename_symbol", "Rename Symbol", RenameSymbol)?;
    registry.register("editor.code_actions", "Code Actions...", CodeActions)?;
    registry.register(
        "editor.close_popup",
        "Close Hover and Suggestions",
        ClosePopup,
    )?;
    registry.register(
        "editor.accept_suggestion",
        "Accept Inline Suggestion",
        AcceptSuggestion,
    )?;
    registry.register(
        "editor.accept_suggestion_word",
        "Accept Next Word of Inline Suggestion",
        AcceptSuggestionWord,
    )?;
    registry.register("editor.find", "Find", Find)?;
    registry.register("editor.replace", "Replace", Replace)?;
    registry.register("editor.find_next", "Find Next", FindNext)?;
    registry.register("editor.find_previous", "Find Previous", FindPrevious)?;
    registry.register("editor.close_find", "Close Find", CloseFind)?;
    registry.register("editor.replace_all", "Replace All", ReplaceAll)?;
    registry.register(
        "editor.toggle_find_match_case",
        "Find: Match Case",
        ToggleFindMatchCase,
    )?;
    registry.register(
        "editor.toggle_find_whole_word",
        "Find: Match Whole Word",
        ToggleFindWholeWord,
    )?;
    registry.register(
        "editor.toggle_find_regex",
        "Find: Use Regular Expression",
        ToggleFindRegex,
    )?;
    registry.register(
        "editor.toggle_line_comment",
        "Toggle Line Comment",
        ToggleLineComment,
    )?;
    registry.register(
        "editor.toggle_block_comment",
        "Toggle Block Comment",
        ToggleBlockComment,
    )?;
    registry.register(
        "editor.select_next_occurrence",
        "Select Next Occurrence",
        SelectNextOccurrence,
    )?;
    registry.register(
        "editor.select_all_occurrences",
        "Select All Occurrences",
        SelectAllOccurrences,
    )?;
    registry.register("editor.go_to_bracket", "Go to Bracket", GoToBracket)?;
    registry.register(
        "editor.toggle_word_wrap",
        "Toggle Word Wrap",
        ToggleWordWrap,
    )?;
    registry.register(
        "editor.toggle_minimap",
        "View: Toggle Minimap",
        ToggleMinimap,
    )?;
    registry.register(
        "editor.toggle_sticky_scroll",
        "View: Toggle Sticky Scroll",
        ToggleStickyScroll,
    )?;
    registry.register("editor.move_page_up", "Cursor Page Up", MovePageUp)?;
    registry.register("editor.move_page_down", "Cursor Page Down", MovePageDown)?;
    registry.register("editor.select_page_up", "Select Page Up", SelectPageUp)?;
    registry.register(
        "editor.select_page_down",
        "Select Page Down",
        SelectPageDown,
    )?;
    registry.register("editor.fold", "Fold", Fold)?;
    registry.register("editor.unfold", "Unfold", Unfold)?;
    registry.register("editor.fold_all", "Fold All", FoldAll)?;
    registry.register("editor.unfold_all", "Unfold All", UnfoldAll)
}

/// Adds the editor's default keys (the macOS ones) to a keymap. They only apply inside an
/// editor.
pub fn bind_default_keys(keymap: Keymap) -> Keymap {
    let keymap = [
        ("shift-enter", "editor.find_previous"),
        ("cmd-enter", "editor.replace_all"),
        ("cmd-alt-c", "editor.toggle_find_match_case"),
        ("cmd-alt-w", "editor.toggle_find_whole_word"),
        ("cmd-alt-r", "editor.toggle_find_regex"),
    ]
    .into_iter()
    .fold(keymap, |keymap, (keys, id)| {
        keymap.bind_in(FIND_CONTEXT, keys, id)
    });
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
        ("shift-left", "editor.select_left"),
        ("shift-right", "editor.select_right"),
        ("alt-shift-left", "editor.select_word_left"),
        ("alt-shift-right", "editor.select_word_right"),
        ("shift-up", "editor.select_up"),
        ("shift-down", "editor.select_down"),
        ("shift-home", "editor.select_to_line_start"),
        ("shift-end", "editor.select_to_line_end"),
        ("cmd-shift-left", "editor.select_to_line_start"),
        ("cmd-shift-right", "editor.select_to_line_end"),
        ("cmd-shift-up", "editor.select_to_buffer_start"),
        ("cmd-shift-down", "editor.select_to_buffer_end"),
        ("cmd-a", "editor.select_all"),
        ("cmd-z", "editor.undo"),
        ("cmd-shift-z", "editor.redo"),
        ("cmd-x", "editor.cut"),
        ("cmd-c", "editor.copy"),
        ("cmd-v", "editor.paste"),
        ("enter", "editor.newline"),
        ("backspace", "editor.delete_backward"),
        ("delete", "editor.delete_forward"),
        ("tab", "editor.insert_tab"),
        ("shift-tab", "editor.outdent"),
        ("cmd-alt-up", "editor.add_cursor_above"),
        ("cmd-alt-down", "editor.add_cursor_below"),
        ("cmd-alt-shift-left", "editor.select_box_left"),
        ("cmd-alt-shift-right", "editor.select_box_right"),
        ("cmd-alt-shift-up", "editor.select_box_up"),
        ("cmd-alt-shift-down", "editor.select_box_down"),
        ("alt-z", "editor.toggle_word_wrap"),
        ("cmd-alt-[", "editor.fold"),
        ("cmd-alt-]", "editor.unfold"),
        ("cmd-k cmd-0", "editor.fold_all"),
        ("cmd-k cmd-j", "editor.unfold_all"),
        ("pageup", "editor.move_page_up"),
        ("pagedown", "editor.move_page_down"),
        ("shift-pageup", "editor.select_page_up"),
        ("shift-pagedown", "editor.select_page_down"),
        ("cmd-d", "editor.select_next_occurrence"),
        ("cmd-shift-l", "editor.select_all_occurrences"),
        ("escape", "editor.remove_secondary_cursors"),
        ("cmd-k cmd-i", "editor.show_hover"),
        ("ctrl-space", "editor.show_completions"),
        ("cmd-shift-space", "editor.show_signature_help"),
        ("f12", "editor.go_to_definition"),
        ("cmd-f12", "editor.go_to_implementation"),
        ("shift-f12", "editor.go_to_references"),
        ("shift-alt-f12", "editor.find_all_references"),
        ("shift-alt-h", "editor.show_call_hierarchy"),
        ("shift-f6", "editor.rename_symbol"),
        ("f2", "editor.rename_symbol"),
        ("cmd-.", "editor.code_actions"),
        ("cmd-/", "editor.toggle_line_comment"),
        // shift-\\ on a US keyboard: with shift, a key is called what it writes.
        ("cmd-|", "editor.go_to_bracket"),
        ("shift-alt-a", "editor.toggle_block_comment"),
        ("cmd-f", "editor.find"),
        ("cmd-alt-f", "editor.replace"),
        ("f3", "editor.find_next"),
        ("cmd-g", "editor.find_next"),
        ("shift-f3", "editor.find_previous"),
        ("cmd-shift-g", "editor.find_previous"),
        ("escape", "editor.close_find"),
        // After the other escapes: the key first closes the popup, while there is one.
        ("escape", "editor.close_popup"),
        // After what these keys do otherwise: theirs only while a suggestion is shown.
        ("tab", "editor.accept_suggestion"),
        ("cmd-right", "editor.accept_suggestion_word"),
    ]
    .into_iter()
    .fold(keymap, |keymap, (keys, id)| {
        keymap.bind_in(KEY_CONTEXT, keys, id)
    })
}

/// Makes `element` run the editor's actions. GPUI delivers an action to the handlers of the
/// focused element and its ancestors, so this goes on the editor's root element.
///
/// An editor of a single line does not handle the keys that need several lines (up, down,
/// enter, tab). An action nobody handles leaves its key to the elements around, so the owner of
/// the editor can use those keys: a list under a search field moves with up and down.
///
/// See [`keep_from_host`].
macro_rules! swallow {
    ($element:expr, $($action:ty),+) => {
        $element$(.on_action(|_: &$action, _, _| {}))+
    };
}

/// Around a view shown inside a code editor (`line_view.rs`): the keys of a code editor
/// that a text field leaves to whoever is around it (up, down, enter, tab and the like) end
/// here instead of reaching the editor the view is in, which would move its cursor or type
/// in its text. A view that wants one of them handles its action itself. Escape is not
/// kept: the editor only takes it while it has a popup or several cursors.
pub(crate) fn keep_from_host(element: Div) -> Div {
    swallow!(
        element,
        MoveUp,
        MoveDown,
        SelectUp,
        SelectDown,
        MovePageUp,
        MovePageDown,
        SelectPageUp,
        SelectPageDown,
        AddCursorAbove,
        AddCursorBelow,
        SelectBoxLeft,
        SelectBoxRight,
        SelectBoxUp,
        SelectBoxDown,
        SelectNextOccurrence,
        SelectAllOccurrences,
        Newline,
        InsertTab,
        Outdent,
        ToggleLineComment,
        ToggleBlockComment,
        GoToBracket,
        ShowHover,
        ShowCompletions,
        GoToDefinition,
        GoToImplementation,
        GoToTypeDefinition,
        GoToReferences,
        FindAllReferences,
        ShowCallHierarchy,
        ShowTypeHierarchy,
        RenameSymbol,
        CodeActions
    )
}

/// For the same reason escape is only handled while there is a `popup` to close (hover,
/// completions, or a suggestion to dismiss) or
/// there are `several_cursors` to go back from: otherwise it is for whoever is around, to
/// close a popup of their own.
pub(crate) fn handle_actions(
    element: Div,
    (multi_line, in_box): (bool, bool),
    several_cursors: bool,
    popup: bool,
    cx: &mut Context<Editor>,
) -> Div {
    /// What most actions are: one of the editor's methods, given a movement.
    type Act = fn(&mut Editor, Movement, &mut Context<Editor>);
    /// One handler: when action `A` arrives, call `act` with `movement`.
    fn on<A: Action>(element: Div, act: Act, movement: Movement, cx: &mut Context<Editor>) -> Div {
        element.on_action(cx.listener(move |editor, _: &A, _window, cx| act(editor, movement, cx)))
    }
    /// The same for the rectangle, which has to know how wide the text is drawn.
    fn on_box<A: Action>(element: Div, movement: Movement, cx: &mut Context<Editor>) -> Div {
        element.on_action(
            cx.listener(move |editor, _: &A, window, cx| editor.extend_box(movement, window, cx)),
        )
    }
    let go: Act = Editor::move_cursor;
    let element = on::<MoveLeft>(element, go, Movement::Left, cx);
    let element = on::<MoveRight>(element, go, Movement::Right, cx);
    let element = on::<MoveWordLeft>(element, go, Movement::WordLeft, cx);
    let element = on::<MoveWordRight>(element, go, Movement::WordRight, cx);
    let element = on::<MoveToLineStart>(element, go, Movement::LineStart, cx);
    let element = on::<MoveToLineEnd>(element, go, Movement::LineEnd, cx);
    let element = on::<MoveToBufferStart>(element, go, Movement::BufferStart, cx);
    let element = on::<MoveToBufferEnd>(element, go, Movement::BufferEnd, cx);
    // The same movements with shift select on the way.
    let select: Act = Editor::select;
    let element = on::<SelectLeft>(element, select, Movement::Left, cx);
    let element = on::<SelectRight>(element, select, Movement::Right, cx);
    let element = on::<SelectWordLeft>(element, select, Movement::WordLeft, cx);
    let element = on::<SelectWordRight>(element, select, Movement::WordRight, cx);
    let element = on::<SelectToLineStart>(element, select, Movement::LineStart, cx);
    let element = on::<SelectToLineEnd>(element, select, Movement::LineEnd, cx);
    let element = on::<SelectToBufferStart>(element, select, Movement::BufferStart, cx);
    let element = on::<SelectToBufferEnd>(element, select, Movement::BufferEnd, cx);
    // Keys that edit. Plain typing does not come through actions but through the system's
    // text input (see `input.rs`).
    let element = on::<DeleteBackward>(element, Editor::delete, Movement::Left, cx);
    let element = on::<DeleteForward>(element, Editor::delete, Movement::Right, cx);
    let element = element
        .on_action(cx.listener(|editor, _: &SelectAll, _window, cx| editor.select_all(cx)))
        // A text that is only read has nothing to undo, but what it is in may have.
        .on_action(cx.listener(
            |editor, _: &Undo, _window, cx| match editor.is_read_only() {
                true => cx.propagate(),
                false => editor.undo(cx),
            },
        ))
        .on_action(cx.listener(
            |editor, _: &Redo, _window, cx| match editor.is_read_only() {
                true => cx.propagate(),
                false => editor.redo(cx),
            },
        ))
        .on_action(cx.listener(|editor, _: &Cut, _window, cx| editor.cut(cx)))
        .on_action(cx.listener(|editor, _: &Copy, _window, cx| editor.copy(cx)))
        .on_action(cx.listener(|editor, _: &Paste, _window, cx| editor.paste(cx)));
    let element = element.when(several_cursors, |element| {
        element.on_action(
            cx.listener(|editor, _: &RemoveSecondaryCursors, _window, cx| {
                editor.remove_secondary_cursors(cx)
            }),
        )
    });
    if !multi_line {
        return element;
    }
    let element = element
        .on_action(cx.listener(|editor, _: &ShowHover, _window, cx| editor.ask_hover_at_cursor(cx)))
        .on_action(
            cx.listener(|editor, _: &ShowCompletions, _window, cx| editor.ask_completions(cx)),
        )
        .on_action(
            cx.listener(|editor, _: &ShowSignatureHelp, _window, cx| editor.ask_signature(cx)),
        )
        .on_action(cx.listener(|editor, _: &GoToDefinition, _window, cx| editor.ask_definition(cx)))
        .on_action(
            cx.listener(|editor, _: &GoToImplementation, _window, cx| {
                editor.ask_implementation(cx)
            }),
        )
        .on_action(
            cx.listener(|editor, _: &GoToTypeDefinition, _window, cx| {
                editor.ask_type_definition(cx)
            }),
        )
        .on_action(cx.listener(|editor, _: &GoToReferences, _window, cx| editor.ask_references(cx)))
        .on_action(
            cx.listener(|editor, _: &FindAllReferences, _window, cx| editor.ask_all_references(cx)),
        )
        .on_action(
            cx.listener(|editor, _: &ShowCallHierarchy, _window, cx| editor.ask_call_hierarchy(cx)),
        )
        .on_action(
            cx.listener(|editor, _: &ShowTypeHierarchy, _window, cx| editor.ask_type_hierarchy(cx)),
        )
        .on_action(cx.listener(|editor, _: &RenameSymbol, _window, cx| editor.ask_rename(cx)))
        .on_action(cx.listener(|editor, _: &CodeActions, _window, cx| editor.ask_code_actions(cx)))
        .when(popup, |element| {
            element.on_action(
                cx.listener(|editor, _: &ClosePopup, _window, cx| editor.close_popup(cx)),
            )
        });
    // While the list of completions shows, up and down move in it, and enter and tab
    // write the chosen one.
    let go_or_choose: Act = Editor::move_cursor_or_choose;
    let element = on::<MoveUp>(element, go_or_choose, Movement::Up, cx);
    let element = on::<MoveDown>(element, go_or_choose, Movement::Down, cx);
    let element = on::<SelectUp>(element, select, Movement::Up, cx);
    let element = on::<SelectDown>(element, select, Movement::Down, cx);
    let element = on_box::<SelectBoxLeft>(element, Movement::Left, cx);
    let element = on_box::<SelectBoxRight>(element, Movement::Right, cx);
    let element = on_box::<SelectBoxUp>(element, Movement::Up, cx);
    let element = on_box::<SelectBoxDown>(element, Movement::Down, cx);
    let element = element
        .on_action(
            cx.listener(|editor, _: &AddCursorAbove, _window, cx| editor.add_cursors(true, cx)),
        )
        .on_action(
            cx.listener(|editor, _: &AddCursorBelow, _window, cx| editor.add_cursors(false, cx)),
        )
        .on_action(cx.listener(|editor, _: &Newline, _window, cx| {
            crate::LastWritten::now(cx);
            editor.complete_or(Editor::insert_newline, cx)
        }))
        .on_action(cx.listener(|editor, _: &InsertTab, _window, cx| {
            let tab = |editor: &mut Editor, cx: &mut Context<Editor>| {
                editor.go_to_stop_or(false, Editor::insert_tab, cx)
            };
            editor.complete_or(tab, cx)
        }))
        .on_action(cx.listener(|editor, _: &Outdent, _window, cx| {
            editor.go_to_stop_or(true, Editor::outdent, cx)
        }))
        .on_action(
            cx.listener(|editor, _: &ToggleLineComment, _window, cx| {
                editor.toggle_line_comment(cx)
            }),
        )
        .on_action(cx.listener(|editor, _: &ToggleBlockComment, _window, cx| {
            editor.toggle_block_comment(cx)
        }))
        .on_action(
            cx.listener(|editor, _: &SelectNextOccurrence, _window, cx| {
                editor.select_next_occurrence(cx)
            }),
        )
        .on_action(
            cx.listener(|editor, _: &SelectAllOccurrences, _window, cx| {
                editor.select_all_occurrences(cx)
            }),
        )
        .on_action(cx.listener(|editor, _: &GoToBracket, _window, cx| editor.go_to_bracket(cx)))
        .on_action(cx.listener(|editor, _: &MovePageUp, _, cx| editor.move_page(false, false, cx)))
        .on_action(cx.listener(|editor, _: &MovePageDown, _, cx| editor.move_page(true, false, cx)))
        .on_action(cx.listener(|editor, _: &SelectPageUp, _, cx| editor.move_page(false, true, cx)))
        .on_action(
            cx.listener(|editor, _: &SelectPageDown, _, cx| editor.move_page(true, true, cx)),
        );
    if in_box {
        return element;
    }
    // How a file is shown.
    element
        .on_action(
            cx.listener(|editor, _: &ToggleWordWrap, _window, cx| editor.toggle_word_wrap(cx)),
        )
        .on_action(cx.listener(|editor, _: &ToggleMinimap, _window, cx| editor.toggle_minimap(cx)))
        .on_action(cx.listener(|editor, _: &ToggleStickyScroll, _window, cx| {
            editor.toggle_sticky_scroll(cx)
        }))
        .on_action(cx.listener(|editor, _: &Fold, _, cx| editor.fold(cx)))
        .on_action(cx.listener(|editor, _: &Unfold, _, cx| editor.unfold(cx)))
        .on_action(cx.listener(|editor, _: &FoldAll, _, cx| editor.fold_all(cx)))
        .on_action(cx.listener(|editor, _: &UnfoldAll, _, cx| editor.unfold_all(cx)))
}
