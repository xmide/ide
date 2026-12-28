//! The workspace side of the popups that open over the window, the command palette and Go
//! to File: opening and closing them, drawing them, and doing what the user picked.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    Action, AnyView, App, Context, Div, Entity, MouseButton, MouseDownEvent, Pixels, Window, div,
    prelude::*, px,
};
use xm_actions::ActionRegistry;
use xm_text::{Point, Selection};

use crate::command_palette::CommandsHere;
use crate::go_to_line::{GO_TO_LINE_ID, read_only_text};
use crate::nowhere::Keys;
use crate::source_control_commands::RunProviderAction;
use crate::title_bar::{search_field_top, search_field_width};
use crate::{
    ChosenFile, CommandPalette, Direction, FileFinder, FinderEvent, PaletteEvent, Workspace,
};

/// How many recently opened files the workspace remembers for Go to File.
const MAX_RECENT_FILES: usize = 50;

/// How wide the popups are when the search field is narrower, if the window has room.
const MIN_WIDTH: Pixels = px(520.0);

impl Workspace {
    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        self.keep_focus_inside_tab(window, cx);
        self.file_finder = None;
        self.search_everywhere = None;
        let mut here = self.commands_here(cx);
        // A detached window has no docks nor what goes with them, and the window of a dock
        // has that dock alone: only what something in it handles now, or the application
        // does, can be chosen there.
        let its = window.window_handle();
        let of_dock = self.dock_windows.iter().any(|(_, window)| *window == its);
        self.palette_from = of_dock.then(|| (its, window.focused(cx)));
        self.palette_over_text = read_only_text(window, cx).map(|text| text.downgrade());
        if of_dock || self.areas().any(|area| area.detached && area.window == its) {
            let all = cx.try_global::<ActionRegistry>();
            let all: Vec<_> = all.into_iter().flat_map(|all| all.iter()).collect();
            let all: Vec<_> = all
                .iter()
                .map(|entry| (entry.id().clone(), entry.build()))
                .collect();
            for (id, action) in all {
                let handled =
                    window.is_action_available(&*action, cx) || cx.is_action_available(&*action);
                if !handled {
                    here.left_out.push(id);
                }
            }
        }
        let palette = cx.new(|cx| CommandPalette::new(&here, window, cx));
        let subscription = cx.subscribe_in(&palette, window, Self::on_palette_event);
        self.command_palette = Some((palette, subscription));
        cx.notify();
    }

    /// Keeps what has the keyboard inside the active tab, for when the popup that is about to
    /// open goes. One popup in the place of another leaves what is kept.
    pub(crate) fn keep_focus_inside_tab(&mut self, window: &Window, cx: &App) {
        if !self.has_popup() {
            self.palette_aim = self.provider_aim(window, cx);
        }
        let pane = self.area.pane.read(cx);
        let its = self.area.window == window.window_handle();
        if its && pane.has_focus_inside(window, cx) {
            let focused = pane.active_id().zip(window.focused(cx));
            self.palette_over = focused.map(|(view, focused)| (view, focused.downgrade()));
        }
    }

    /// Whether one of the popups of the title bar is open.
    pub(crate) fn has_popup(&self) -> bool {
        self.command_palette.is_some()
            || self.file_finder.is_some()
            || self.search_everywhere.is_some()
    }

    /// Shows a popup that was made to choose from something, in place of any other.
    pub(crate) fn show_picker(
        &mut self,
        picker: gpui::Entity<crate::CommandPalette>,
        chosen: gpui::Subscription,
        cx: &mut Context<Self>,
    ) {
        self.file_finder = None;
        self.command_palette = Some((picker, chosen));
        cx.notify();
    }

    /// Closes whichever popup is open.
    pub(crate) fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let palette = self.command_palette.take();
        self.file_finder = None;
        self.search_everywhere = None;
        // One beside the text is not what is closed.
        let is_aside =
            |(it, _): &(gpui::Entity<crate::QuestionPopup>, _)| it.read(cx).keys == Keys::OfText;
        if !self.question.as_ref().is_some_and(is_aside) {
            self.leave_question(cx);
        }
        // The popup had the keyboard focus; give it back to the editor the user was in, or
        // to what had it in the window of a dock, or the text Go to Line is about.
        match self.palette_from.take().filter(|_| palette.is_some()) {
            Some((_, focused)) => focused
                .into_iter()
                .for_each(|focused| focused.focus(window)),
            None => {
                let active = self.area.pane.read(cx).active_id();
                let over = self.palette_over.take();
                let over = over.filter(|(view, _)| Some(*view) == active);
                match over.and_then(|(_, focused)| focused.upgrade()) {
                    Some(focused) => focused.focus(window),
                    None => self.focus_active_tab(window, cx),
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn on_palette_event(
        &mut self,
        _palette: &Entity<CommandPalette>,
        event: &PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_command_palette(window, cx);
        let text = self.palette_over_text.take().and_then(|it| it.upgrade());
        // It is about the text that had the keyboard before the palette did; all else is about
        // the active tab.
        if let (PaletteEvent::Confirmed(id), Some(text)) = (event, text)
            && id.as_ref() == GO_TO_LINE_ID
        {
            return self.go_to_line_in(text, window, cx);
        }
        if let PaletteEvent::Confirmed(action_id) = event
            && let Some(registry) = cx.try_global::<ActionRegistry>()
            && let Some(entry) = registry.get(action_id)
        {
            self.run_chosen_command(entry.build(), window, cx);
        }
    }

    /// The commands for a popup that is about to open.
    pub(crate) fn commands_here(&self, cx: &App) -> CommandsHere {
        let (mut left_out, titles) = self.provider_commands_here(cx);
        left_out.extend(self.commands_left_out(cx));
        CommandsHere { left_out, titles }
    }

    /// Runs a command that was chosen in a popup, which is closed.
    pub(crate) fn run_chosen_command(
        &mut self,
        command: Box<dyn Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(command) = command.as_any().downcast_ref::<RunProviderAction>() {
            // To what the popup was opened over.
            let aim = std::mem::take(&mut self.palette_aim);
            self.do_provider_command(command, &aim, window, cx);
            return;
        }
        // Dispatched like a key binding would: to whatever has the focus now.
        window.dispatch_action(command, cx);
    }

    /// Opens Go to File, or closes it if it is open.
    pub fn toggle_go_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_finder.is_some() {
            self.close_command_palette(window, cx);
            return;
        }
        // The files of another machine are listed there, which needs a connection.
        if !self.has_file_list() && self.tell_not_here("Go to File", cx) {
            return;
        }
        // And again each time, since nothing there tells of a new file.
        self.list_remote_files(cx);
        self.keep_focus_inside_tab(window, cx);
        self.command_palette = None;
        self.palette_from = None;
        self.search_everywhere = None;
        let files = self.file_index.as_ref();
        let files = files.map(|index| (index.files(), index.version()));
        let (recent, names) = (Arc::new(self.recent_project_files()), self.file_names());
        let include_ignored = self
            .file_index
            .as_ref()
            .is_some_and(|index| index.includes_ignored());
        let hidden = self.file_index.as_ref().map(|index| index.hidden());
        let finder = cx.new(|cx| {
            let finder = FileFinder::new(files, recent, names, include_ignored, window, cx);
            finder.with_hidden(hidden.unwrap_or_default())
        });
        let note = self.file_list_note();
        finder.update(cx, |finder, cx| finder.set_note(note, cx));
        let subscription = cx.subscribe_in(&finder, window, Self::on_finder_event);
        self.file_finder = Some((finder, subscription));
        cx.notify();
    }

    fn on_finder_event(
        &mut self,
        _finder: &Entity<FileFinder>,
        event: &FinderEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let FinderEvent::IncludeIgnored(include) = event {
            // The index lists again; the popup gets the new list from `refresh_file_finder`.
            if let Some(index) = &self.file_index {
                index.set_include_ignored(*include);
            }
            // That of another machine lists nothing itself.
            self.list_remote_files(cx);
            return;
        }
        self.close_command_palette(window, cx);
        if let FinderEvent::Confirmed(chosen) = event
            && let Some(project) = &self.project
        {
            // From the folder as the Explorer names it, so a file is the same file whichever
            // of the two opened it.
            let path = project.names().path_of(&chosen.path);
            self.open_chosen_file(path, chosen, window, cx);
        }
    }

    /// Opens what Go to File chose: in a new pane to the right if asked, and at a line.
    pub(crate) fn open_chosen_file(
        &mut self,
        path: PathBuf,
        chosen: &ChosenFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !chosen.split {
            self.open_file(&path, window, cx);
        } else if self.has_tab(&path, cx) {
            // Split from its tab, so both are editors of the same document.
            self.open_file(&path, window, cx);
            self.split_active_tab(Direction::Right, window, cx);
        } else {
            self.split_pane(Direction::Right, window, cx);
            self.open_file(&path, window, cx);
        }
        let Some(line) = chosen.line else {
            return;
        };
        self.in_active_editor(cx, move |_, editor, cx| {
            editor.update(cx, |editor, cx| {
                // A line past the end goes to the last one.
                let buffer = editor.buffer();
                let line = line.min(buffer.line_count() - 1);
                let offset = buffer.point_to_offset(Point::new(line, 0)).unwrap_or(0);
                editor.jump_to(Selection::cursor(offset), cx);
            });
        });
    }

    /// Puts `path` at the top of the recently opened files.
    pub(crate) fn remember_recent_file(&mut self, path: &Path) {
        self.recent_files.retain(|recent| recent != path);
        self.recent_files.insert(0, path.to_path_buf());
        self.recent_files.truncate(MAX_RECENT_FILES);
    }

    /// The recently opened files that are in the project, most recent first, named like
    /// the index names them.
    pub(crate) fn recent_project_files(&self) -> Vec<String> {
        let names = self.file_names();
        let recent = self.recent_files.iter();
        recent.filter_map(|path| names.name_of(path)).collect()
    }

    /// Gives an open Go to File the index's list, when the index has a newer one.
    pub(crate) fn refresh_file_finder(&mut self, cx: &mut Context<Self>) {
        if let (Some(chat), Some(index)) = (self.agent_chat(cx).cloned(), &self.file_index)
            && chat.read(cx).files_version != index.version()
        {
            let version = index.version();
            // The files that go with what is written there may be others.
            chat.update(cx, |chat, cx| {
                chat.files_version = version;
                cx.notify();
            });
        }
        if let (Some((popup, _)), Some(index)) = (&self.search_everywhere, &self.file_index)
            && popup.read(cx).version() != index.version()
        {
            let (files, version) = (index.files(), index.version());
            popup.update(cx, |popup, cx| popup.set_files(files, version, cx));
        }
        if let (Some((finder, _)), Some(index)) = (&self.file_finder, &self.file_index)
            && finder.read(cx).version() != index.version()
        {
            let (files, hidden, version) = (index.files(), index.hidden(), index.version());
            finder.update(cx, |finder, cx| {
                finder.set_files(files, hidden, version, cx)
            });
        }
    }

    /// The popup that is open, if any, on a layer over the whole of `window`, if that is the
    /// window the user is in: the one it was asked from.
    /// It is where the search field of the title bar is, over it.
    pub(crate) fn render_palette_overlay(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let palette = self.command_palette.as_ref();
        let palette = palette.map(|(palette, _)| AnyView::from(palette.clone()));
        let finder = self.file_finder.as_ref();
        let finder = finder.map(|(finder, _)| AnyView::from(finder.clone()));
        let everywhere = self.search_everywhere.as_ref();
        let everywhere = everywhere.map(|(popup, _)| AnyView::from(popup.clone()));
        let question = self.question.as_ref();
        let question = question.map(|(popup, _)| AnyView::from(popup.clone()));
        let popup = palette.or(finder).or(everywhere).or(question)?;
        // In the window it was asked from, where that is known.
        let asked_in = self.palette_from.as_ref().map(|(window, _)| *window);
        let asked_in = asked_in.filter(|_| self.command_palette.is_some());
        let question = self.question.as_ref().filter(|_| !self.has_popup());
        let asked_in = asked_in.or(question.map(|(popup, _)| popup.read(cx).window));
        if asked_in.unwrap_or(self.area.window) != window.window_handle() {
            return None;
        }
        let is_aside = question.is_some_and(|(it, _)| it.read(cx).keys == Keys::OfText);
        let available = window.viewport_size().width;
        let width = search_field_width(available, self.own_title_controls)
            .max(MIN_WIDTH.min(available - px(16.0)));
        let top = search_field_top(xm_theme::sizes(cx).title_bar_height);
        Some(
            // A layer over the whole window: it keeps clicks away from what is behind,
            // and a click outside the popup closes it.
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_start()
                .pt(top)
                // Nor is a click in the text that the user writes one outside of a question.
                .when(!is_aside, |layer| {
                    layer.occlude().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            this.close_command_palette(window, cx)
                        }),
                    )
                })
                .child(
                    div()
                        .debug_selector(|| "palette".into())
                        .w(width)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                // It is the question that is chosen, and nothing that comes later.
                                if this.question.is_some() {
                                    this.nowhere.is_typed_in();
                                }
                            }),
                        )
                        .child(popup),
                ),
        )
    }
}
