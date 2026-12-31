//! The commands that can be used only sometimes: Save with a text to save, Step Over while a
//! program is stopped. Each is handled only then, for what nothing handles is disabled in the
//! menu bar, and its key is left to whoever has the keyboard, such as a program in the terminal.
//!
//! A command that tells the user why it cannot go on (Start Debugging, Add Run Configuration)
//! is not one of them: it is always handled.

use gpui::{Action, Context, Div, Window, prelude::*};

use crate::conflicts::{Accepted, has_conflicts};
use crate::debug_control::DebugControl;
use crate::go_to_line::read_only_text;
use crate::search_panel::SearchPanel;
use crate::*;

/// What a command does.
type Act = fn(&mut Workspace, &mut Window, &mut Context<Workspace>);

/// Makes `root` do `act` for the action `A`, if it can be `used`.
fn on<A: Action>(root: Div, used: bool, act: Act, cx: &mut Context<Workspace>) -> Div {
    root.when(used, |root| {
        root.on_action(cx.command(move |this, _: &A, window, cx| act(this, window, cx)))
    })
}

impl Workspace {
    /// Makes `root`, which is around everything in the window, handle the commands of this
    /// module that can be used now.
    pub(crate) fn handle_usable_commands(
        &self,
        root: Div,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let folder = self.project.is_some();
        let root = on::<NewFile>(
            root,
            folder,
            |it, w, cx| it.start_new_entry(false, w, cx),
            cx,
        );
        let root = on::<NewFolder>(
            root,
            folder,
            |it, w, cx| it.start_new_entry(true, w, cx),
            cx,
        );
        let open: Act = |it, w, cx| it.open_settings_file(SettingsScope::Project, w, cx);
        let settings = self.settings_project.is_some();
        let root = on::<OpenProjectSettingsFile>(root, settings, open, cx);

        let root = on::<CloseFolder>(root, folder, |it, w, cx| it.close_folder(w, cx), cx);
        let recent = !RecentFolders::folders(cx).is_empty();
        let root = on::<ClearRecent>(root, recent, |it, _, cx| it.clear_recent(cx), cx);

        let root = on::<OpenAgents>(root, true, |it, w, cx| it.open_agents(w, cx), cx);
        let import: Act = |it, w, cx| it.import_agents(w, cx);
        let root = on::<ImportAgents>(root, true, import, cx);
        let connectors: Act = |it, w, cx| it.open_connectors(w, cx);
        let root = on::<OpenConnectors>(root, true, connectors, cx);
        let providers: Act = |it, w, cx| it.open_providers(w, cx);
        let root = on::<OpenModelProviders>(root, true, providers, cx);
        let search: Act = |it, w, cx| it.search_agent_roles(w, cx);
        let root = on::<SearchAgentRoles>(root, true, search, cx);
        let skills: Act = |it, w, cx| it.search_agent_skills(w, cx);
        let root = on::<SearchAgentSkills>(root, true, skills, cx);
        let files: Act = |it, w, cx| it.go_to_agent_instructions(w, cx);
        let root = on::<GoToAgentInstructions>(root, true, files, cx);
        let tools: Act = |it, w, cx| it.go_to_agent_tools(w, cx);
        let root = on::<GoToAgentTools>(root, true, tools, cx);
        let choose: Act = |it, w, cx| it.choose_agent_interface(w, cx);
        let root = on::<OpenAgentInTerminal>(root, folder, choose, cx);
        let stop: Act = |it, _, cx| it.stop_trusting_folder(cx);
        let root = on::<StopTrustingFolder>(root, true, stop, cx);

        // A match to go to.
        let found = self.panel_view(SearchPanel::ID).cloned();
        let found = found.and_then(|view| view.downcast::<SearchPanel>().ok());
        let found = folder && found.is_some_and(|panel| panel.read(cx).has_results());
        let next: Act = |it, w, cx| it.step_search_result(true, w, cx);
        let previous: Act = |it, w, cx| it.step_search_result(false, w, cx);
        let root = on::<NextSearchResult>(root, found, next, cx);
        let root = on::<PreviousSearchResult>(root, found, previous, cx);
        let wrong = self.problem_counts() != (0, 0);
        let next: Act = |it, w, cx| it.step_problem(true, w, cx);
        let previous: Act = |it, w, cx| it.step_problem(false, w, cx);
        let root = on::<NextProblem>(root, wrong, next, cx);
        let root = on::<PreviousProblem>(root, wrong, previous, cx);

        // The active tab. The tab actions belong to the panes, which handle them when the focus
        // is in one. These are reached when it is not (after a click on a dock): the action is
        // passed to the active pane.
        let tabs = self.area.pane.read(cx).tab_count();
        let several = self.area.panes.len() > 1;
        let view = self.area.pane.read(cx).active_id();
        let text = view.is_some_and(|view| self.editor_of(view, cx).is_some());
        let file = self.open_files.iter();
        let file = file
            .clone()
            .find(|file| view.is_some_and(|view| file.views.contains(&view)));
        let document = text
            || view.is_some_and(|view| self.editor_data.contains_key(&view))
            || file.is_some_and(|file| file.document.is_some());
        let root = on::<Save>(root, document, |it, w, cx| it.save_active_tab(w, cx), cx);
        let elsewhere = view.is_some_and(|view| self.view_document(view, cx).is_some());
        let save_as: Act = |it, w, cx| it.save_active_tab_as(w, cx);
        let root = on::<SaveAs>(root, elsewhere, save_as, cx);
        let history = self.repository_with_history(cx).is_some();
        let show: Act = |it, w, cx| it.show_history_at_hand(w, cx);
        let root = on::<ShowRepositoryHistory>(root, history, show, cx);
        let history = self.file_at_hand_with_history(cx).is_some();
        let show: Act = |it, w, cx| it.show_history_of_file_at_hand(w, cx);
        let root = on::<ShowFileHistory>(root, history, show, cx);
        let its = self.active_text_file(cx);
        let history = its.is_some_and(|(path, _)| self.file_with_history(&path, cx).is_some());
        let show: Act = |it, w, cx| it.show_history_of_lines(w, cx);
        let root = on::<ShowLineHistory>(root, history, show, cx);
        let compared = self.active_text_file(cx).is_some();
        let compare: Act = |it, w, cx| it.compare_with_saved(w, cx);
        let root = on::<CompareWithSaved>(root, compared, compare, cx);
        let differs = self.active_diff(cx);
        let columns: Act = |it, _, cx| {
            if let Some(diff) = it.active_diff(cx) {
                diff.update(cx, |diff, cx| diff.toggle_columns(cx));
            }
            if let Some(page) = it.active_changes_page(cx) {
                page.update(cx, |page, cx| page.toggle_columns(cx));
            }
        };
        let compares = differs.is_some() || self.active_changes_page(cx).is_some();
        let root = on::<ToggleDiffColumns>(root, compares, columns, cx);
        let suggests = self.has_suggestion_sources(cx);
        let toggle: Act = |it, _, cx| it.toggle_suggestions(cx);
        let root = on::<ToggleSuggestions>(root, suggests, toggle, cx);
        let changed = self.active_editor(cx);
        let changed = changed.is_some_and(|editor| {
            let document = editor.read(cx).document().read(cx);
            !document.line_changes().is_empty()
        });
        let show: Act = |it, w, cx| it.show_change_at_cursor(w, cx);
        let root = on::<ShowLineChange>(root, changed, show, cx);
        let page = self.active_changes_page(cx);
        let page = page.is_some_and(|page| page.read(cx).has_files());
        let differs = match differs {
            Some(diff) => diff.read(cx).has_changes(),
            None => changed || page,
        };
        let next: Act = |it, w, cx| it.step_changed_file(true, w, cx);
        let previous: Act = |it, w, cx| it.step_changed_file(false, w, cx);
        let open: Act = |it, w, cx| it.open_changed_file(w, cx);
        let root = on::<NextChangedFile>(root, page, next, cx);
        let root = on::<PreviousChangedFile>(root, page, previous, cx);
        let root = on::<OpenChangedFile>(root, page, open, cx);
        let next: Act = |it, w, cx| it.step_change(true, w, cx);
        let previous: Act = |it, w, cx| it.step_change(false, w, cx);
        let root = on::<NextChange>(root, differs, next, cx);
        let root = on::<PreviousChange>(root, differs, previous, cx);
        let conflicts = self.active_editor(cx);
        let conflicts = conflicts.is_some_and(|editor| {
            let document = editor.read(cx).document().read(cx);
            has_conflicts(document)
        });
        let next: Act = |it, _, cx| it.step_conflict(true, cx);
        let previous: Act = |it, _, cx| it.step_conflict(false, cx);
        let root = on::<NextConflict>(root, conflicts, next, cx);
        let root = on::<PreviousConflict>(root, conflicts, previous, cx);
        let current: Act = |it, _, cx| it.accept_conflicts(Accepted::Current, cx);
        let incoming: Act = |it, _, cx| it.accept_conflicts(Accepted::Incoming, cx);
        let both: Act = |it, _, cx| it.accept_conflicts(Accepted::Both, cx);
        let root = on::<AcceptAllCurrent>(root, conflicts, current, cx);
        let root = on::<AcceptAllIncoming>(root, conflicts, incoming, cx);
        let root = on::<AcceptAllBoth>(root, conflicts, both, cx);
        let modified = !self.modified_views(cx).is_empty();
        let root = on::<SaveAll>(root, modified, |it, w, cx| it.save_all(w, cx), cx);
        let reopen: Act = |it, w, cx| it.show_reopen_with(w, cx);
        let root = on::<ReopenWith>(root, file.is_some(), reopen, cx);
        let root = on::<FormatDocument>(root, text, |it, _, cx| it.format_active_document(cx), cx);
        let source: Act =
            |it, w, cx| it.request_source_actions(crate::lsp_code_actions::SOURCE, w, cx);
        let root = on::<SourceAction>(root, text, source, cx);
        let root = on::<Refactor>(root, text, |it, w, cx| it.request_refactorings(w, cx), cx);
        let organize: Act = |it, w, cx| it.request_source_actions("source.organizeImports", w, cx);
        let root = on::<OrganizeImports>(root, text, organize, cx);
        let fix_all: Act = |it, w, cx| it.request_source_actions("source.fixAll", w, cx);
        let root = on::<FixAll>(root, text, fix_all, cx);
        let close: Act = |it, _, cx| {
            it.area
                .pane
                .update(cx, |it, cx| it.request_close_active_tab(cx))
        };
        let next: Act = |it, _, cx| it.area.pane.update(cx, |it, cx| it.cycle_tabs(true, cx));
        let previous: Act = |it, _, cx| it.area.pane.update(cx, |it, cx| it.cycle_tabs(false, cx));
        let root = on::<CloseActiveTab>(root, tabs > 0 || several, close, cx);
        let root = on::<ActivateNextTab>(root, tabs > 1, next, cx);
        let root = on::<ActivatePreviousTab>(root, tabs > 1, previous, cx);
        // Of every window of this Workspace, the detached ones too: they are done in the one
        // they are used in.
        let palette: Act = |it, w, cx| it.toggle_command_palette(w, cx);
        let root = on::<ToggleCommandPalette>(root, true, palette, cx);
        let root = on::<GoToFile>(root, true, |it, w, cx| it.toggle_go_to_file(w, cx), cx);
        // In any text of a tab, also one of no file, and in one that is only read.
        let any_text = self.active_editor(cx).is_some() || read_only_text(window, cx).is_some();
        let root = self.handle_go_to_line(root, any_text, cx);
        let everywhere: Act = |it, w, cx| it.toggle_search_everywhere(w, cx);
        let root = on::<SearchEverywhere>(root, true, everywhere, cx);
        let (back, forward) = (self.places.can_go(true), self.places.can_go(false));
        let root = on::<GoBack>(root, back, |it, w, cx| it.go_to_place(true, w, cx), cx);
        let root = on::<GoForward>(root, forward, |it, w, cx| it.go_to_place(false, w, cx), cx);
        let root = on::<CloseWindow>(root, true, |it, w, cx| it.close_window(w, cx), cx);
        // In whichever window: the active pane is of the one they are used in.
        let right: Act = |it, w, cx| drop(it.split_active_tab(Direction::Right, w, cx));
        let down: Act = |it, w, cx| drop(it.split_active_tab(Direction::Down, w, cx));
        let root = on::<SplitRight>(root, true, right, cx);
        let root = on::<SplitDown>(root, true, down, cx);
        let detach: Act = |it, w, cx| it.move_tab_to_new_window(w, cx);
        let root = on::<MoveTabToNewWindow>(root, self.can_move_tab_to_new_window(cx), detach, cx);
        let move_tab: Act = |it, w, cx| it.move_tab_to_next_pane(w, cx);
        let root = on::<MoveTabToNextPane>(root, several && tabs > 0, move_tab, cx);
        let next: Act = |it, w, cx| it.focus_adjacent_pane(true, w, cx);
        let previous: Act = |it, w, cx| it.focus_adjacent_pane(false, w, cx);
        let root = on::<FocusNextPane>(root, several, next, cx);
        let root = on::<FocusPreviousPane>(root, several, previous, cx);
        let toggle: Act = |it, _, cx| it.toggle_secondary_side_dock(cx);
        let secondary = self.active_secondary_panel.is_some();
        let root = on::<ToggleSecondarySideDock>(root, secondary, toggle, cx);
        let outline: Act = |it, _, cx| it.show_outline(cx);
        let root = on::<ShowOutline>(root, true, outline, cx);
        let asked = self.ssh_question.is_some() || self.question.is_some();
        let root = on::<AnswerQuestion>(root, asked, |it, w, cx| it.answer_question(w, cx), cx);
        let root = on::<ShowAgents>(root, true, |it, w, cx| it.show_agents(w, cx), cx);
        let options: Act = |it, w, cx| it.change_agent_options(w, cx);
        let root = on::<ChangeAgentOptions>(root, self.has_agent_options(cx), options, cx);
        let can_add = self.can_add_pictures(cx);
        let root = on::<AddPictures>(root, can_add, |it, w, cx| it.add_pictures(w, cx), cx);
        let subagents: Act = |it, w, cx| it.show_subagents(w, cx);
        let root = on::<ShowSubagents>(root, self.has_subagents(cx), subagents, cx);
        let conversation: Act = |it, w, cx| it.show_agent_conversation(w, cx);
        let root = on::<ShowAgentConversation>(root, self.has_agent_chat(cx), conversation, cx);
        let tree: Act = |it, w, cx| it.show_agent_tree(w, cx);
        let root = on::<ShowAgentTree>(root, self.has_agent_chat(cx), tree, cx);
        let several = self.has_several_agent_chats(cx);
        let next: Act = |it, w, cx| it.step_agent_chat(true, w, cx);
        let previous: Act = |it, w, cx| it.step_agent_chat(false, w, cx);
        let root = on::<NextAgentChat>(root, several, next, cx);
        let root = on::<PreviousAgentChat>(root, several, previous, cx);
        let root = on::<NewAgentChat>(root, true, |it, w, cx| it.start_agent_chat(w, cx), cx);
        let copy: Act = |it, w, cx| it.copy_agent_chat(w, cx);
        let root = on::<CopyAgentChat>(root, self.can_copy_agent_chat(cx), copy, cx);
        let there: Act = |it, _, cx| it.go_on_in_terminal(cx);
        let root = on::<GoOnInTerminal>(root, self.has_agent_chat(cx), there, cx);
        let stop: Act = |it, _, cx| it.stop_agents(cx);
        let root = on::<StopAllAgents>(root, self.can_stop_agents(cx), stop, cx);
        let usage: Act = |it, w, cx| it.show_agent_usage(w, cx);
        let root = on::<ShowAgentUsage>(root, self.has_agent_usage(cx), usage, cx);
        let new = self.new_agent_version(cx);
        let agents = Agents::try_global(cx).map(|it| it.read(cx));
        let can_update = new
            .as_ref()
            .is_some_and(|it| agents.is_some_and(|all| all.updater(it).is_some()));
        let update: Act = |it, w, cx| it.update_agent_of_chat(w, cx);
        let root = on::<UpdateAgent>(root, can_update, update, cx);
        let dismiss: Act = |it, _, cx| it.dismiss_new_agent_version(cx);
        let root = on::<DismissNewAgentVersion>(root, new.is_some(), dismiss, cx);

        // Breakpoints, which are on a line of a text: not while the keyboard is in the old
        // version of a comparison, whose cursor is on another.
        let text = text && read_only_text(window, cx).is_none();
        let edit: [Act; 3] = [
            |it, w, cx| it.edit_breakpoint_option(BreakpointOption::Condition, w, cx),
            |it, w, cx| it.edit_breakpoint_option(BreakpointOption::HitCount, w, cx),
            |it, w, cx| it.edit_breakpoint_option(BreakpointOption::LogMessage, w, cx),
        ];
        let toggle: Act = |it, _, cx| it.toggle_breakpoint_at_cursor(cx);
        let root = on::<ToggleBreakpoint>(root, text, toggle, cx);
        let root = on::<EditBreakpointCondition>(root, text, edit[0], cx);
        let root = on::<EditBreakpointHitCount>(root, text, edit[1], cx);
        let root = on::<EditBreakpointLogMessage>(root, text, edit[2], cx);

        let root = self.handle_run_commands(root, cx);
        let root = self.handle_provider_commands(root, cx);
        self.handle_undo(root, document, cx)
    }

    /// Makes `root` handle Go to Line, if there is a `text` to go to a line of.
    pub(crate) fn handle_go_to_line(&self, root: Div, text: bool, cx: &mut Context<Self>) -> Div {
        on::<GoToLine>(root, text, |it, w, cx| it.toggle_go_to_line(w, cx), cx)
    }

    /// Makes `root` handle the commands to run and debug that can be used now. They are
    /// about what runs, not about a window: the root of a dock's window takes them too.
    pub(crate) fn handle_run_commands(&self, root: Div, cx: &mut Context<Self>) -> Div {
        // What runs, or ran.
        let last = self.last_run(cx).is_some();
        let root = on::<RunLast>(
            root,
            last,
            |it, _, cx| {
                it.run_last(cx);
            },
            cx,
        );
        let root = on::<PickRun>(
            root,
            !self.run_choices(cx).is_empty(),
            |it, window, cx| it.pick_run(window, cx),
            cx,
        );
        let root = on::<PickProfile>(
            root,
            self.can_profile(cx),
            |it, window, cx| it.pick_profile(window, cx),
            cx,
        );
        let running = self.is_anything_running();
        let root = on::<StopRun>(
            root,
            running,
            |it, _, cx| {
                it.stop_last_run();
                cx.notify();
            },
            cx,
        );
        let debugged = self.selected_session().is_some();
        let root = on::<StopDebugging>(root, debugged, |it, _, _| it.stop_debugging(), cx);
        let stopped = self.debug_control_applies(DebugControl::Continue);
        let pauses = self.debug_control_applies(DebugControl::Pause);
        let go: Act = |it, _, _| it.debug_control(DebugControl::Continue);
        let pause: Act = |it, _, _| it.debug_control(DebugControl::Pause);
        let over: Act = |it, _, _| it.debug_control(DebugControl::StepOver);
        let into: Act = |it, _, _| it.debug_control(DebugControl::StepInto);
        let out: Act = |it, _, _| it.debug_control(DebugControl::StepOut);
        let back: Act = |it, _, _| it.debug_control(DebugControl::StepBack);
        let reverse: Act = |it, _, _| it.debug_control(DebugControl::ReverseContinue);
        let goes_back = self.debug_control_applies(DebugControl::StepBack);
        let root = on::<DebugContinue>(root, stopped, go, cx);
        let root = on::<DebugPause>(root, pauses, pause, cx);
        let root = on::<DebugStepOver>(root, stopped, over, cx);
        let root = on::<DebugStepInto>(root, stopped, into, cx);
        let root = on::<DebugStepOut>(root, stopped, out, cx);
        let root = on::<DebugStepBack>(root, goes_back, back, cx);
        let root = on::<DebugReverseContinue>(root, goes_back, reverse, cx);
        let changes = self.can_apply_code_changes();
        on::<ApplyCodeChanges>(root, changes, |it, _, _| it.apply_code_changes(), cx)
    }

    /// Undo and Redo, with a workspace edit to take back or a `document` in the active tab.
    fn handle_undo(&self, root: Div, document: bool, cx: &mut Context<Self>) -> Div {
        if !document && self.made_edits.is_empty() {
            return root;
        }
        // A workspace edit is undone and redone as one, before the editor takes these.
        root.capture_action(cx.listener(|this, _: &xm_editor::Undo, window, cx| {
            if this.travel_workspace_edit(true, window, cx) {
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &xm_editor::Redo, window, cx| {
            if this.travel_workspace_edit(false, window, cx) {
                cx.stop_propagation();
            }
        }))
        // A text editor takes these itself; they come this far from other tabs.
        .on_action(cx.listener(|this, _: &xm_editor::Undo, _window, cx| {
            this.travel_active_document(true, cx)
        }))
        .on_action(cx.listener(|this, _: &xm_editor::Redo, _window, cx| {
            this.travel_active_document(false, cx)
        }))
    }
}
