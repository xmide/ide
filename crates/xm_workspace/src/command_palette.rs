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
//! ([`CommandPalette::pick`]): the event then carries the id of the item chosen. Or it asks for
//! a text ([`CommandPalette::ask`]): one row says what will be done with it, and the event
//! carries the text.

use std::collections::HashMap;

use gpui::{
    App, Context, Entity, EventEmitter, Focusable, KeyDownEvent, MouseButton, MouseDownEvent,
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

#[derive(Clone)]
pub(crate) struct Command {
    pub(crate) id: SharedString,
    pub(crate) title: SharedString,
    /// Keys bound to the action, already formatted for display; of an item that is not
    /// an action, what else is shown of it.
    pub(crate) keystrokes: Option<SharedString>,
}

/// What a window has of the registered actions.
#[derive(Default)]
pub(crate) struct CommandsHere {
    /// The ids of those it has not.
    pub(crate) left_out: Vec<SharedString>,
    /// What some are called here, by their ids.
    pub(crate) titles: HashMap<SharedString, SharedString>,
}

/// Every registered action that is `here`.
pub(crate) fn commands(here: &CommandsHere, cx: &App) -> Vec<Command> {
    let keymap = cx.try_global::<Keymap>();
    let all = cx.try_global::<ActionRegistry>();
    let all = all.into_iter().flat_map(|registry| registry.iter());
    all.filter(|entry| !here.left_out.contains(entry.id()))
        .map(|entry| Command {
            id: entry.id().clone(),
            title: here.titles.get(entry.id()).unwrap_or(entry.title()).clone(),
            keystrokes: keymap
                .and_then(|keymap| keymap.keystrokes_for(entry.id()))
                .map(|keystrokes| display_keystrokes(keystrokes).into()),
        })
        .collect()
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
    nothing_matches: SharedString,
    /// When it asks for a text: what the row says will be done with it, or why it cannot be.
    asking: Option<Check>,
    /// With that, what can be chosen without typing it; see [`Self::pick_or_ask`].
    offered: Vec<Command>,
    /// Listening to the query being edited; kept because dropping it stops it.
    _query_subscription: Subscription,
}

/// What a text the user typed would do, or why it cannot be used.
type Check = Box<dyn Fn(&str, &App) -> Result<SharedString, SharedString>>;

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    /// Every registered action that is `here`.
    pub(crate) fn new(here: &CommandsHere, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let commands = commands(here, cx);
        let placeholder = "Type the name of a command";
        Self::with_rows(commands, placeholder, "No matching commands", window, cx)
    }

    /// The popup with these items, each an id and what the user reads, in place of the
    /// actions: [`PaletteEvent::Confirmed`] carries the id of the one chosen.
    pub fn pick(
        items: impl IntoIterator<Item = (SharedString, SharedString)>,
        placeholder: impl Into<SharedString>,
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

    /// As [`Self::pick`], with a third text for each item: shown beside what the user
    /// reads, and not looked in for what is typed.
    pub fn pick_with_details(
        items: impl IntoIterator<Item = (SharedString, SharedString, SharedString)>,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = items.into_iter().map(|(id, title, detail)| Command {
            id,
            title,
            keystrokes: Some(detail).filter(|detail| !detail.is_empty()),
        });
        Self::with_rows(rows.collect(), placeholder, "Nothing matches", window, cx)
    }

    /// The popup with a field for a text: `check` says what it would do, in the one row, or why
    /// it cannot be. [`PaletteEvent::Confirmed`] carries the text, without spaces around it.
    pub fn ask(
        placeholder: &'static str,
        check: impl Fn(&str, &App) -> Result<SharedString, SharedString> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut palette = Self::with_rows(Vec::new(), placeholder, "", window, cx);
        palette.asking = Some(Box::new(check));
        palette.update_matches(cx);
        palette
    }

    /// Both: these items to choose from, as [`Self::pick`], and what is typed as one more
    /// row if `check` takes it, as [`Self::ask`]. [`PaletteEvent::Confirmed`] carries the id
    /// of the item, or the text.
    pub fn pick_or_ask(
        items: impl IntoIterator<Item = (SharedString, SharedString)>,
        placeholder: impl Into<SharedString>,
        check: impl Fn(&str, &App) -> Result<SharedString, SharedString> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut palette = Self::with_rows(Vec::new(), placeholder, "", window, cx);
        let offered = items.into_iter().map(|(id, title)| Command {
            id,
            title,
            keystrokes: None,
        });
        palette.offered = offered.collect();
        palette.asking = Some(Box::new(check));
        palette.update_matches(cx);
        palette
    }

    fn with_rows(
        commands: Vec<Command>,
        placeholder: impl Into<SharedString>,
        nothing_matches: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = placeholder.into();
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
            nothing_matches: nothing_matches.into(),
            asking: None,
            offered: Vec::new(),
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

    /// What is said in place of the rows when there are none.
    pub fn nothing_matches(&self) -> &SharedString {
        &self.nothing_matches
    }

    /// The editor the query is typed in.
    pub fn query_editor(&self) -> &Entity<Editor> {
        &self.query_editor
    }

    /// Recomputes the matching rows after the query changed; the best match is selected.
    fn update_matches(&mut self, cx: &mut Context<Self>) {
        let query = self.query_editor.read(cx).buffer().text();
        if let Some(check) = &self.asking {
            let text = query.trim();
            // What is offered and matches comes first; then the text itself, if it is not
            // one of those.
            let titles = self.offered.iter().map(|command| command.title.as_ref());
            let offered = fuzzy_filter(text, titles).into_iter();
            let mut rows: Vec<Command> = offered.map(|at| self.offered[at].clone()).collect();
            match check(text, cx) {
                Ok(title) if !rows.iter().any(|row| row.id.as_ref() == text) => {
                    rows.push(Command {
                        id: text.to_owned().into(),
                        title,
                        keystrokes: None,
                    });
                }
                Err(reason) if rows.is_empty() => self.nothing_matches = reason,
                _ => {}
            }
            self.matches = (0..rows.len()).collect();
            self.commands = rows;
            self.selected = 0;
            return;
        }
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
        let input = xm_theme::field(cx)
            .mb(px(4.0))
            .child(div().flex_1().min_w_0().child(self.query_editor.clone()));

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
                xm_theme::popup_row(row == self.selected, cx)
                    .justify_between()
                    .py_1()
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

        xm_theme::popup(cx)
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .flex()
            .flex_col()
            .p(xm_theme::POPUP_PADDING)
            .child(input)
            .when(self.matches.is_empty(), |this| {
                this.child(
                    div()
                        .px(px(10.0))
                        .py_1()
                        .text_color(colors.text_muted)
                        .child(self.nothing_matches.clone()),
                )
            })
            .children(rows)
    }
}
