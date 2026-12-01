//! The command palette: a list of every registered action, filtered as the user types.
//!
//! The palette does not run anything itself. It emits [`PaletteEvent`]s and the workspace,
//! which owns it, closes it and dispatches the chosen action.
//!
//! GPUI has no ready-made text field, and xmide's own editor does not exist yet, so the query
//! is built directly from key events: typed characters are appended, backspace removes the
//! last one. There is no cursor movement, selection or IME support for now.

use gpui::{
    Context, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, SharedString,
    Window, div, prelude::*, px, rgb,
};
use xm_actions::{ActionRegistry, Keymap, display_keystrokes};

use crate::fuzzy::fuzzy_filter;

/// Rows shown at once; the list scrolls with the selection beyond that.
const MAX_VISIBLE_ROWS: usize = 12;

const PALETTE_BG: u32 = 0x252526;
const PALETTE_BORDER: u32 = 0x454545;
const INPUT_BG: u32 = 0x3c3c3c;
const SELECTED_ROW_BG: u32 = 0x04395e;
const DIM_TEXT_COLOR: u32 = 0x8a8a8a;

pub enum PaletteEvent {
    /// The user gave up (Escape).
    Dismissed,
    /// The user chose the action with this id.
    Confirmed(SharedString),
}

struct Command {
    id: SharedString,
    title: SharedString,
    /// Keys bound to the action, already formatted for display.
    keystrokes: Option<SharedString>,
}

pub struct CommandPalette {
    /// Every action, read from the registry when the palette opens.
    commands: Vec<Command>,
    query: String,
    /// Indices into `commands` that match `query`, best first.
    matches: Vec<usize>,
    /// Index into `matches` of the highlighted row.
    selected: usize,
    focus_handle: FocusHandle,
}

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let keymap = cx.try_global::<Keymap>();
        let commands: Vec<Command> = cx
            .try_global::<ActionRegistry>()
            .into_iter()
            .flat_map(|registry| registry.iter())
            .map(|entry| Command {
                id: entry.id().clone(),
                title: entry.title().clone(),
                keystrokes: keymap
                    .and_then(|keymap| keymap.keystrokes_for(entry.id()))
                    .map(|keystrokes| display_keystrokes(keystrokes).into()),
            })
            .collect();

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window);
        let mut palette = Self {
            commands,
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            focus_handle,
        };
        palette.update_matches();
        palette
    }

    /// Recomputes the matching rows after the query changed; the best match is selected.
    fn update_matches(&mut self) {
        let titles = self.commands.iter().map(|command| command.title.as_ref());
        self.matches = fuzzy_filter(&self.query, titles);
        self.selected = 0;
    }

    fn confirm(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(&command) = self.matches.get(row) {
            cx.emit(PaletteEvent::Confirmed(self.commands[command].id.clone()));
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        // Leave shortcuts (cmd-q, cmd-shift-p, ...) to the keymap.
        if modifiers.platform || modifiers.control {
            return;
        }
        match keystroke.key.as_str() {
            "escape" => cx.emit(PaletteEvent::Dismissed),
            "enter" => self.confirm(self.selected, cx),
            "down" => self.selected = (self.selected + 1).min(self.matches.len().saturating_sub(1)),
            "up" => self.selected = self.selected.saturating_sub(1),
            "backspace" => {
                self.query.pop();
                self.update_matches();
            }
            key => {
                // `key_char` is what the key types ("A", "é", " "). It is missing in simulated
                // events, where a one-character key name is the character itself.
                let typed = match &keystroke.key_char {
                    Some(typed) => typed.as_str(),
                    None if key == "space" => " ",
                    None if key.chars().count() == 1 => key,
                    None => return,
                };
                self.query.push_str(typed);
                self.update_matches();
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = div()
            .m_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(INPUT_BG))
            .child(if self.query.is_empty() {
                div()
                    .text_color(rgb(DIM_TEXT_COLOR))
                    .child("Type the name of a command")
            } else {
                div().child(self.query.clone())
            });

        // Show a window of rows that always contains the selected one.
        let first_visible = (self.selected + 1).saturating_sub(MAX_VISIBLE_ROWS);
        let rows = self
            .matches
            .iter()
            .enumerate()
            .skip(first_visible)
            .take(MAX_VISIBLE_ROWS)
            .map(|(row, &command)| {
                let command = &self.commands[command];
                div()
                    .flex()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .cursor_pointer()
                    .when(row == self.selected, |this| this.bg(rgb(SELECTED_ROW_BG)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.confirm(row, cx)
                        }),
                    )
                    .child(command.title.clone())
                    .children(
                        command
                            .keystrokes
                            .clone()
                            .map(|keys| div().text_color(rgb(DIM_TEXT_COLOR)).child(keys)),
                    )
            })
            .collect::<Vec<_>>();

        div()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .w(px(520.0))
            .flex()
            .flex_col()
            .pb_1()
            .bg(rgb(PALETTE_BG))
            .border_1()
            .border_color(rgb(PALETTE_BORDER))
            .rounded_md()
            .shadow_lg()
            .child(input)
            .when(self.matches.is_empty(), |this| {
                this.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_color(rgb(DIM_TEXT_COLOR))
                        .child("No matching commands"),
                )
            })
            .children(rows)
    }
}
