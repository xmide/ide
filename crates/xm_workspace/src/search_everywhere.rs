//! Search Everywhere: one field that finds files, commands and symbols of the project
//! together, each kind in a group of its own with a few rows. It opens where the search
//! field of the title bar is.
//!
//! Like the command palette and Go to File, which stay for one kind alone, it does nothing
//! itself: it emits [`EverywhereEvent`]s and the workspace, which owns it, closes it and
//! does what was chosen. Files are found as Go to File finds them, in the background, and
//! commands as the palette does. The symbols are those the language servers find: the
//! workspace asks them as the query changes, and the popup takes what they have answered
//! so far. With no server that looks for symbols, or nothing found, there is no such group.

use std::path::Path;
use std::sync::Arc;

use gpui::{
    App, Context, Entity, EventEmitter, Focusable, KeyDownEvent, MouseButton, MouseDownEvent,
    SharedString, Subscription, Task, Window, div, prelude::*, px,
};
use xm_actions::ActionRegistry;
use xm_editor::{Editor, EditorEvent};

use crate::command_palette::{Command, commands};
use crate::fuzzy::fuzzy_filter;
use crate::go_to_file::{FoundFile, best_files, render_found_path};
use crate::lsp_definition::Definition;
use crate::{ChosenFile, ProjectSymbol, Workspace};

/// How many rows a group has at most: whoever wants more of one kind types more, or uses
/// the popup of that kind.
const GROUP_ROWS: usize = 5;

pub(crate) enum EverywhereEvent {
    /// The user gave up (Escape).
    Dismissed,
    /// The query is this now: the symbols that fit it are wanted.
    Asked(String),
    File(ChosenFile),
    /// The action with this id.
    Command(SharedString),
    Symbol(ProjectSymbol),
}

/// The kinds of things found, in the order of their groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Files,
    Commands,
    Symbols,
}

impl Group {
    fn title(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Commands => "Commands",
            Self::Symbols => "Symbols",
        }
    }
}

/// The files of the project with the version of the index they came from, if a folder is
/// open; those opened recently; and the folder they are named from.
type ProjectFiles = (
    Option<(Arc<Vec<String>>, u64)>,
    Arc<Vec<String>>,
    Option<Arc<Path>>,
);

pub(crate) struct SearchEverywhere {
    /// Every file of the project, if a folder is open, and those opened recently.
    files: Option<Arc<Vec<String>>>,
    /// The version of the index `files` came from.
    version: u64,
    recent: Arc<Vec<String>>,
    /// The folder the files and the symbols are named from.
    root: Option<Arc<Path>>,
    commands: Vec<Command>,
    query_editor: Entity<Editor>,
    found_files: Vec<FoundFile>,
    /// Indices into `commands`.
    found_commands: Vec<usize>,
    found_symbols: Vec<ProjectSymbol>,
    /// The highlighted row, counted through the groups.
    selected: usize,
    /// The files being looked for. Replacing it drops, and so cancels, the one before.
    filtering: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<EverywhereEvent> for SearchEverywhere {}

impl SearchEverywhere {
    /// `files` and `recent` as Go to File takes them, named from `root`; `left_out` the
    /// actions that are not offered.
    pub(crate) fn new(
        workspace: Entity<Workspace>,
        (files, recent, root): ProjectFiles,
        left_out: &[SharedString],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query_editor = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder("Search files, commands and symbols");
            editor
        });
        query_editor.focus_handle(cx).focus(window);
        let edited = cx.subscribe(&query_editor, |popup, _, event, cx| {
            if matches!(event, EditorEvent::Edited) {
                popup.update_matches(cx);
                cx.emit(EverywhereEvent::Asked(popup.query(cx)));
            }
        });
        // The servers answer the workspace, one by one.
        let answered = cx.observe(&workspace, |popup, workspace, cx| {
            let workspace = workspace.read(cx);
            if workspace.project_symbols_query() != popup.query(cx).trim() {
                return;
            }
            let found: Vec<_> = workspace
                .project_symbols()
                .iter()
                .take(GROUP_ROWS)
                .collect();
            if found.iter().copied().ne(popup.found_symbols.iter()) {
                popup.found_symbols = found.into_iter().cloned().collect();
                popup.keep_selection_inside();
                cx.notify();
            }
        });
        let (files, version) = files.unzip();
        let mut popup = Self {
            files,
            version: version.unwrap_or(0),
            recent,
            root,
            commands: commands(left_out, cx),
            query_editor,
            found_files: Vec::new(),
            found_commands: Vec::new(),
            found_symbols: Vec::new(),
            selected: 0,
            filtering: None,
            _subscriptions: [edited, answered],
        };
        popup.update_matches(cx);
        popup
    }

    /// The version of the index its files came from.
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    /// The index listed the files again: they are looked for again.
    pub(crate) fn set_files(
        &mut self,
        files: Arc<Vec<String>>,
        version: u64,
        cx: &mut Context<Self>,
    ) {
        (self.files, self.version) = (Some(files), version);
        let symbols = std::mem::take(&mut self.found_symbols);
        self.update_matches(cx);
        self.found_symbols = symbols;
    }

    fn query(&self, cx: &App) -> String {
        self.query_editor.read(cx).buffer().text()
    }

    /// Looks for the query again: the commands now, the files in the background. The
    /// symbols found for another query go.
    fn update_matches(&mut self, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let titles = self.commands.iter().map(|command| command.title.as_ref());
        self.found_commands = fuzzy_filter(&query, titles);
        self.found_commands.truncate(GROUP_ROWS);
        self.found_symbols.clear();
        self.selected = 0;
        cx.notify();
        let Some(files) = self.files.clone() else {
            return;
        };
        let recent = self.recent.clone();
        let filter =
            cx.background_spawn(async move { best_files(&query, &files, &recent, GROUP_ROWS) });
        self.filtering = Some(cx.spawn(async move |popup, cx| {
            let found = filter.await;
            let _ = popup.update(cx, |popup, cx| {
                popup.found_files = found;
                popup.selected = 0;
                cx.notify();
            });
        }));
    }

    /// How many rows each group has, those with none left out.
    fn groups(&self) -> Vec<(Group, usize)> {
        let all = [
            (Group::Files, self.found_files.len()),
            (Group::Commands, self.found_commands.len()),
            (Group::Symbols, self.found_symbols.len()),
        ];
        all.into_iter().filter(|(_, rows)| *rows > 0).collect()
    }

    fn row_count(&self) -> usize {
        self.groups().iter().map(|(_, rows)| rows).sum()
    }

    fn keep_selection_inside(&mut self) {
        self.selected = self.selected.min(self.row_count().saturating_sub(1));
    }

    /// What is shown, top to bottom: the name of each group, then what its rows say.
    #[cfg(test)]
    pub(crate) fn listed(&self) -> Vec<String> {
        let mut listed = Vec::new();
        for (group, rows) in self.groups() {
            listed.push(format!("{}:", group.title()));
            for row in 0..rows {
                listed.push(match group {
                    Group::Files => self.found_files[row].path.to_string(),
                    Group::Commands => self.commands[self.found_commands[row]].title.to_string(),
                    Group::Symbols => self.found_symbols[row].name.clone(),
                });
            }
        }
        listed
    }

    #[cfg(test)]
    pub(crate) fn query_editor(&self) -> &Entity<Editor> {
        &self.query_editor
    }

    /// Says what the row `row`, counted through the groups, is.
    fn confirm(&mut self, row: usize, split: bool, cx: &mut Context<Self>) {
        let mut before = 0;
        for (group, rows) in self.groups() {
            if row >= before + rows {
                before += rows;
                continue;
            }
            let row = row - before;
            cx.emit(match group {
                Group::Files => EverywhereEvent::File(ChosenFile {
                    path: self.found_files[row].path.clone(),
                    line: None,
                    split,
                }),
                Group::Commands => {
                    let command = &self.commands[self.found_commands[row]];
                    EverywhereEvent::Command(command.id.clone())
                }
                Group::Symbols => EverywhereEvent::Symbol(self.found_symbols[row].clone()),
            });
            return;
        }
    }

    /// The keys the query editor does not handle, as in the other popups.
    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(EverywhereEvent::Dismissed),
            "enter" => self.confirm(self.selected, event.keystroke.modifiers.platform, cx),
            "down" => self.selected = (self.selected + 1).min(self.row_count().saturating_sub(1)),
            "up" => self.selected = self.selected.saturating_sub(1),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Where a symbol is: what it is in, and its file from the folder.
    fn place_of(&self, symbol: &ProjectSymbol) -> String {
        let root = self.root.as_deref();
        let file = root.and_then(|root| symbol.path.strip_prefix(root).ok());
        let file = file.unwrap_or(&symbol.path).to_string_lossy().into_owned();
        match &symbol.container {
            Some(container) if !container.is_empty() => format!("{container} · {file}"),
            _ => file,
        }
    }
}

impl Render for SearchEverywhere {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = xm_theme::colors(cx);
        let input = div()
            .mb(px(4.0))
            .px(px(10.0))
            .py(px(5.0))
            .rounded(xm_theme::CONTROL_RADIUS)
            .bg(colors.input_background)
            .child(self.query_editor.clone());
        let muted = |text: SharedString| {
            div()
                .flex_none()
                .max_w_1_2()
                .truncate()
                .text_color(colors.text_muted)
                .child(text)
        };
        let mut list = Vec::new();
        let mut row = 0;
        for (group, rows) in self.groups() {
            let heading = div()
                .debug_selector(|| format!("everywhere-group-{}", group.title()))
                .px(px(10.0))
                .pt(px(6.0))
                .pb(px(2.0))
                .text_size(px(11.0))
                .text_color(colors.text_muted)
                .child(group.title());
            list.push(heading.into_any_element());
            for of_group in 0..rows {
                let at = row;
                row += 1;
                let line = xm_theme::popup_row(at == self.selected, cx)
                    .debug_selector(move || format!("everywhere-row-{at}"))
                    .py_1()
                    .overflow_hidden()
                    .justify_between()
                    .gap_2()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.confirm(at, false, cx)
                        }),
                    );
                let line = match group {
                    Group::Files => line.child(render_found_path(&self.found_files[of_group], cx)),
                    Group::Commands => {
                        let command = &self.commands[self.found_commands[of_group]];
                        let keys = command.keystrokes.clone().map(muted);
                        line.child(command.title.clone()).children(keys)
                    }
                    Group::Symbols => {
                        let symbol = &self.found_symbols[of_group];
                        let name = div().truncate().child(symbol.name.clone());
                        line.child(name).child(muted(self.place_of(symbol).into()))
                    }
                };
                list.push(line.into_any_element());
            }
        }
        let nothing = list.is_empty().then(|| {
            div()
                .px(px(10.0))
                .py_1()
                .text_color(colors.text_muted)
                .child("Nothing matches")
        });
        xm_theme::popup(cx)
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .flex()
            .flex_col()
            .p(xm_theme::POPUP_PADDING)
            .child(input)
            .children(nothing)
            .children(list)
    }
}

impl Workspace {
    /// Opens Search Everywhere, or closes it if it is open.
    pub fn toggle_search_everywhere(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_everywhere.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        self.command_palette = None;
        self.file_finder = None;
        let files = self.file_index.as_ref();
        let files = files.map(|index| (index.files(), index.version()));
        let recent = Arc::new(self.recent_project_files());
        let root = self.project.as_ref();
        let root = root.map(|project| Arc::from(project.entry(project.root()).path()));
        let left_out = self.commands_left_out(cx);
        let workspace = cx.entity();
        let popup = cx.new(|cx| {
            SearchEverywhere::new(workspace, (files, recent, root), &left_out, window, cx)
        });
        let subscription = cx.subscribe_in(&popup, window, Self::on_everywhere_event);
        self.search_everywhere = Some((popup, subscription));
        cx.notify();
    }

    fn on_everywhere_event(
        &mut self,
        _popup: &Entity<SearchEverywhere>,
        event: &EverywhereEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let EverywhereEvent::Asked(query) = event {
            self.ask_project_symbols(query.trim(), cx);
            return;
        }
        self.close_command_palette(window, cx);
        match event {
            EverywhereEvent::Dismissed | EverywhereEvent::Asked(_) => {}
            EverywhereEvent::File(chosen) => {
                if let Some(project) = &self.project {
                    let root = project.entry(project.root()).path();
                    let path = root.join(chosen.path.as_ref());
                    self.open_chosen_file(path, chosen, window, cx);
                }
            }
            EverywhereEvent::Command(id) => {
                let registry = cx.try_global::<ActionRegistry>();
                if let Some(entry) = registry.and_then(|registry| registry.get(id)) {
                    // Dispatched like a key binding would: to whatever has the focus now.
                    window.dispatch_action(entry.build(), cx);
                }
            }
            EverywhereEvent::Symbol(symbol) => match symbol.position {
                Some(position) => {
                    let (path, encoding) = (symbol.path.clone(), symbol.encoding);
                    let place = Definition {
                        path,
                        position,
                        encoding,
                    };
                    self.go_to_definition(&place, window, cx);
                }
                // The server said only the file.
                None => self.open_file(&symbol.path, window, cx),
            },
        }
    }
}
