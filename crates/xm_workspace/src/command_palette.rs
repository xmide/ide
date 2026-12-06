//! The command palette: a list of every registered action, filtered as the user types.
//!
//! The palette does not run anything itself. It emits [`PaletteEvent`]s and the workspace,
//! which owns it, closes it and dispatches the chosen action.
//!
//! The query is typed in a single-line [`Editor`], which has the keyboard focus while the
//! palette is open; cursor, selection, clipboard and composition are the editor's. The
//! palette listens for its changes to filter the list, and handles the few keys the editor
//! leaves alone: escape, enter, up and down.
//!
//! The same popup also lets the user pick one of a few things that are not actions
//! ([`CommandPalette::pick`]): the event then carries the id of the item chosen.

use gpui::{
    Context, Entity, EventEmitter, Focusable, KeyDownEvent, MouseButton, MouseDownEvent,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use xm_actions::{ActionRegistry, Keymap, display_keystrokes};
use xm_editor::{Editor, EditorEvent};

use crate::fuzzy::fuzzy_filter;

/// Rows shown at once; the list scrolls with the selection beyond that.
const MAX_VISIBLE_ROWS: usize = 12;

pub enum PaletteEvent {
    /// The user gave up (Escape).
    Dismissed,
    /// The user chose the action, or the item, with this id.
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
    /// Where the user types what to look for.
    query_editor: Entity<Editor>,
    /// Indices into `commands` that match the query, best first.
    matches: Vec<usize>,
    /// Index into `matches` of the highlighted row.
    selected: usize,
    /// Said in place of the list when nothing matches.
    nothing_matches: &'static str,
    /// Listening to the query being edited; kept because dropping it stops it.
    _query_subscription: Subscription,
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
        let placeholder = "Type the name of a command";
        Self::with_rows(commands, placeholder, "No matching commands", window, cx)
    }

    /// The popup with these items, each an id and what the user reads, in place of the
    /// actions: [`PaletteEvent::Confirmed`] carries the id of the one chosen.
    pub fn pick(
        items: impl IntoIterator<Item = (SharedString, SharedString)>,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = items.into_iter().map(|(id, title)| Command {
            id,
            title,
            keystrokes: None,
        });
        Self::with_rows(rows.collect(), placeholder, "Nothing matches", window, cx)
    }

    fn with_rows(
        commands: Vec<Command>,
        placeholder: &'static str,
        nothing_matches: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query_editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder(placeholder);
            editor
        });
        query_editor.focus_handle(cx).focus(window);
        let query_subscription = cx.subscribe(&query_editor, |palette, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                palette.update_matches(cx);
                cx.notify();
            }
        });
        let mut palette = Self {
            commands,
            query_editor,
            matches: Vec::new(),
            selected: 0,
            nothing_matches,
            _query_subscription: query_subscription,
        };
        palette.update_matches(cx);
        palette
    }

    /// What the rows that match the query say, best match first.
    pub fn rows(&self) -> impl Iterator<Item = &SharedString> {
        self.matches
            .iter()
            .map(|&command| &self.commands[command].title)
    }

    /// The editor the query is typed in.
    pub fn query_editor(&self) -> &Entity<Editor> {
        &self.query_editor
    }

    /// Recomputes the matching rows after the query changed; the best match is selected.
    fn update_matches(&mut self, cx: &mut Context<Self>) {
        let query = self.query_editor.read(cx).buffer().text();
        let titles = self.commands.iter().map(|command| command.title.as_ref());
        self.matches = fuzzy_filter(&query, titles);
        self.selected = 0;
    }

    fn confirm(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(&command) = self.matches.get(row) {
            cx.emit(PaletteEvent::Confirmed(self.commands[command].id.clone()));
        }
    }

    /// The keys the query editor does not handle arrive here, because the editor's element
    /// is inside the palette's and an unhandled key goes on to the elements around.
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(PaletteEvent::Dismissed),
            "enter" => self.confirm(self.selected, cx),
            "down" => self.selected = (self.selected + 1).min(self.matches.len().saturating_sub(1)),
            "up" => self.selected = self.selected.saturating_sub(1),
            // Anything else is not ours: text goes on to the editor as typed input.
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let input = div()
            .m_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(colors.input_background)
            .child(self.query_editor.clone());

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
                    .when(row == self.selected, |this| {
                        this.bg(colors.list_selection_background)
                    })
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
                            .map(|keys| div().text_color(colors.text_muted).child(keys)),
                    )
            })
            .collect::<Vec<_>>();

        div()
            .on_key_down(cx.listener(Self::on_key_down))
            .w(px(520.0))
            .flex()
            .flex_col()
            .pb_1()
            .bg(colors.elevated_background)
            .border_1()
            .border_color(colors.elevated_border)
            .rounded_md()
            .shadow_lg()
            .child(input)
            .when(self.matches.is_empty(), |this| {
                this.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_color(colors.text_muted)
                        .child(self.nothing_matches),
                )
            })
            .children(rows)
    }
}
