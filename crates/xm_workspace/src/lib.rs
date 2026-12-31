//! The xmide window shell: the frame every window shows around its content.
//!
//! ```text
//! +--------------------------------------------+
//! |                 Title bar                  |
//! +----+-----------+---------------------------+
//! | A  |           |                           |
//! | c  |   Side    |        Editor area        |
//! | t  |   dock    |                           |
//! | i  |           +---------------------------+
//! | v. |           |        Bottom dock        |
//! +----+-----------+---------------------------+
//! |                 Status bar                 |
//! +--------------------------------------------+
//! ```
//!
//! The bottom dock is still a placeholder with a label. The rail, the side dock and
//! the status bar draw what is registered in [`SidePanelRegistry`] and [`StatusBarRegistry`].
//! All colours come from the active theme (`xm_theme`). The two docks can be resized by
//! dragging the thin handle on their inner edge, and hidden or shown again with the
//! [`ToggleSideDock`] and [`ToggleBottomDock`] actions. [`ToggleCommandPalette`] shows the
//! command palette on top of everything. Notifications ([`notify`]) are toasts over the
//! bottom-right corner. A secondary side dock, on the right, appears while something is
//! registered in [`SecondarySidePanelRegistry`]; [`ToggleSecondarySideDock`] hides it. The
//! bottom dock shows the panels of [`BottomPanelRegistry`], one tab each.
//!
//! A window with no folder and no tab has a start screen in the place of the editor area. One
//! starts so, with the docks hidden: opening a folder shows them.
// Tests make the folders they work on, on this disk. Outside them, see clippy.toml.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod activity_bar;
mod agent_changes;
mod agent_chat;
mod agent_chats;
mod agent_chosen_role;
mod agent_commands;
mod agent_deed;
mod agent_files;
mod agent_form;
mod agent_import;
mod agent_install;
mod agent_instructions;
mod agent_launch;
mod agent_link;
mod agent_messages;
mod agent_notices;
mod agent_options;
mod agent_picture_files;
mod agent_picture_large;
mod agent_pictures;
mod agent_plan;
mod agent_problems;
mod agent_prompt_pictures;
mod agent_question;
mod agent_quota;
mod agent_request;
mod agent_roles;
mod agent_runs;
mod agent_skill_commands;
mod agent_skills;
mod agent_terminal;
mod agent_text;
mod agent_things;
mod agent_tool_parts;
mod agent_tools;
mod agent_tree;
mod agent_trust;
mod agent_unsaved;
mod agent_updates;
mod agent_usage;
mod agent_waiting;
mod agents;
mod agents_panel;
mod agents_tab;
mod asked;
mod asked_diagnostics;
mod asked_project;
mod auto_save;
mod bottom_dock;
mod breadcrumbs;
mod breakpoint_edit;
mod breakpoints;
mod call_hierarchy_panel;
mod change_peek;
mod change_tabs;
mod changed_lines;
mod changes_files;
mod changes_page;
mod checks_again;
mod close;
mod closing_agents;
mod command_palette;
mod commands;
mod commits_tab;
mod compared_text;
mod conflicts;
mod connector_import;
mod connector_tab;
mod context_menu;
mod contributions;
mod coverage_markers;
mod custom_editors;
mod debug_attach;
mod debug_builds;
mod debug_changes;
mod debug_control;
mod debug_hover;
mod debug_panel;
mod debug_sections;
mod debug_sessions;
mod debug_stop;
mod debug_variables;
mod debug_waits;
mod decorators;
mod delete;
mod detached_window;
mod diagnostics;
mod diff_tab;
mod disk_changes;
mod dock;
mod dock_resize;
mod dock_window;
mod document_sync;
mod edit_preview;
mod edit_work;
mod editor_area;
mod excludes;
mod explorer;
mod file_moves;
mod file_nesting;
mod file_states;
mod file_tab;
mod file_versions;
mod files;
mod flame_graph;
mod folder_window;
mod fuzzy;
mod fuzzy_path;
mod go_to_file;
mod go_to_line;
mod grammars;
mod group_page;
mod history;
mod history_limits;
mod history_tab;
mod icon_button;
mod icon_themes;
mod indentation_popup;
mod kept;
mod kept_form;
mod kept_secrets;
mod keys_tab;
mod keys_tab_change;
mod language_server_status;
mod language_servers;
mod language_servers_popup;
mod languages;
#[cfg(test)]
mod large_project;
mod line_actions;
mod line_messages;
mod local_history;
mod lsp_call_hierarchy;
mod lsp_code_actions;
mod lsp_code_lenses;
mod lsp_completion;
mod lsp_definition;
mod lsp_folding;
mod lsp_formatting;
mod lsp_highlights;
mod lsp_hover;
mod lsp_inlay_hints;
mod lsp_outline;
mod lsp_quick_fixes;
mod lsp_references;
mod lsp_rename;
mod lsp_semantic_tokens;
mod lsp_signature;
mod lsp_symbols;
mod message_action;
mod missing_program;
mod notifications;
mod nowhere;
mod output;
mod owner_icons;
mod palette_host;
mod provider_tab;
use editor_area::EditorArea;
mod main_menu;
mod outline_panel;
mod pane;
mod pane_drop;
mod pane_group;
mod panel_header;
mod panes;
mod picture;
mod placeholder_panel;
mod places;
mod platform;
mod plugin_commands;
mod problem_marks;
mod problem_patterns;
mod problem_steps;
mod problems_panel;
mod profile_tab;
mod profilers;
mod project;
mod project_folders;
mod project_roots;
mod question_popup;
mod rail;
mod rail_order;
mod real_paths;
mod recent_folders;
mod references_panel;
mod remote;
mod remote_changes;
mod remote_container;
mod remote_ftp;
mod remote_index;
mod remote_open;
mod remote_reach;
mod remote_search;
mod remote_state;
mod replace;
mod repositories;
mod repository_changes;
mod repository_status;
mod role_tab;
mod run_before;
mod run_compounds;
mod run_configurations;
mod run_controls;
mod run_file_marks;
mod run_problems;
mod run_templates;
mod running;
mod said;
mod save;
mod search_everywhere;
mod search_panel;
mod secondary_dock;
mod secret_field;
mod secrets;
mod seen;
mod session;
mod settings;
mod settings_file;
mod settings_tab;
mod settings_transfer;
mod shown_folder;
mod source_control_actions;
mod source_control_chosen;
mod source_control_commands;
mod source_control_message;
mod source_control_panel;
mod source_control_rows;
mod ssh_question;
mod start_screen;
mod status_bar;
mod status_popup;
mod suggestion_fit;
mod suggestions;
mod tab_across;
mod tabs;
mod terminal_keys;
mod terminal_panel;
mod terminal_settings;
mod test_explorer;
mod test_markers;
mod test_watch;
mod tests_panel;
mod text_matches;
mod theme_choices;
mod theme_create;
mod themes;
mod this_machine;
mod title_bar;
mod untold_files;
mod user_keys;
mod user_keys_write;
mod user_run_configurations;
mod user_snippets;
mod version_tab;
mod window_frame;
mod window_place;
mod workspace_edit;

pub use agent_chat::{ProjectCommands, ProjectRules};
pub use agent_launch::NoLaunch;
pub use agent_roles::{AgentFiles, AgentRoles, NoRoles};
pub use agent_tools::lend_tools_by_program;
pub use agent_trust::AgentTrust;
pub use agent_unsaved::register_agent_settings;
pub use agents::{
    AgentKey, AgentSurroundings, Agents, DeclaredAdapter, DeclaredAgent, DeclaredInterface,
    HowToInstall,
};
pub use agents_panel::AgentsPanel;
pub use auto_save::register_auto_save_settings;
pub use bottom_dock::{HideBottomPanel, ShowBottomPanel};
pub use breadcrumbs::register_breadcrumb_settings;
pub use breakpoint_edit::BreakpointOption;
pub use breakpoints::{BREAKPOINT_MARKERS, BreakpointLanguages, breakpoints_allowed};
pub use call_hierarchy_panel::CallHierarchyPanel;
pub use close::{ask_before_quitting, is_quitting, quit};
pub use command_palette::{CommandPalette, PaletteEvent};
pub use context_menu::{ContextMenu, ContextMenuItem};
pub use contributions::{
    BottomPanelRegistry, BuildPanelView, DuplicateId, FocusPanelView, PanelIcon, PanelProjects,
    SecondarySidePanelRegistry, SidePanel, SidePanelRegistry, StatusAlignment, StatusBarRegistry,
    StatusItem,
};
pub use coverage_markers::COVERAGE_MARKERS;
pub use custom_editors::{
    AnswerEditorRequest, BuildEditorView, CustomEditor, CustomEditorData, CustomEditorRegistry,
    CustomEditorView, EditorMoved, EditorRequest, register_editor_association_settings,
};
pub use debug_changes::register_debug_settings;
pub use debug_control::DebugControl;
pub use debug_panel::{
    BreakpointRow, CallStackRow, CompoundRow, DebugPanel, RunRow, SessionRow, VariableRow,
};
pub use debug_sessions::{
    DebugArguments, DebugAttach, DebugLaunchFields, DebugSessionState, DebugStart,
    DebuggerRegistry, DeclaredDebugConfiguration, DeclaredDebugger, RunningDebugSession,
};
pub use debug_stop::{
    CHOSEN_FRAME_MARKERS, DebugFrame, DebugStop, DebugThread, STOPPED_LINE_MARKERS,
};
pub use debug_variables::{DebugScope, DebugVariable, DebugVariables};
pub use decorators::{
    DecoratorRegistry, DocumentDecorations, DocumentNews, clear_decorations, set_decorations,
    unregister_decorator,
};
pub use diagnostics::{Diagnostic, ListedProblem, Problem, Severity};
pub use diff_tab::{DiffContent, DiffSide};
pub use dock::{Dock, DockLimits};
pub use excludes::{PluginExcludes, register_exclude_settings};
pub use explorer::Explorer;
pub use file_moves::register_file_move_settings;
pub use file_nesting::register_file_nesting_settings;
pub use file_tab::FileMessage;
pub use file_versions::{FileContent, VersionRequest, give_file_version, read_file_version};
pub use folder_window::{
    FolderToOpen, FolderWindow, ask_for_folder, folders_in_use, open_folder_in,
};
pub use go_to_file::{ChosenFile, FileFinder, FinderEvent};
pub use grammars::{DeclaredGrammar, GrammarRegistry, colour_code_blocks, highlight_code};
pub use group_page::say_change_set;
pub(crate) use history::read_names;
pub use history::{History, HistoryEvent, HistoryRequest, NamesRequest, give_history, give_names};
pub use icon_themes::init_icon_themes;
pub use kept::finish_giving_up;
pub use language_servers::{
    DeclaredLanguageServer, LanguageServerRegistry, LanguageServerState, RunningLanguageServer,
};
pub use languages::{LanguageIcons, LanguageIdRegistry, language_icon, language_id};
pub use local_history::{LocalHistory, register_local_history_settings};
pub use lsp_outline::OutlineSymbol;
pub use lsp_quick_fixes::QUICK_FIX_MARKERS;
pub use lsp_symbols::ProjectSymbol;
pub use main_menu::OpenMainMenu;
pub use notifications::{
    INFO_LIFETIME, Notification, NotificationCenter, NotificationLevel, Progress, notify,
    notify_with_actions,
};
pub use outline_panel::OutlinePanel;
pub use output::{MAX_CHANNEL_SIZE, OutputChannels, OutputPanel};
pub use owner_icons::{OwnerIcon, OwnerIcons};
pub use pane::{DetachedTab, DraggedTab, Pane, PaneEvent};
pub use pane_group::{Area, Axis, Direction, Divider, PaneGroup};
pub use panel_header::{PanelButton, PanelButtonAction};
pub use placeholder_panel::PlaceholderPanel;
pub use plugin_commands::{
    ClientCommands, CommandAnswer, CommandOutcome, CommandRunner, GivenCommand,
};
pub use problem_marks::register_problem_settings;
pub use problem_patterns::{ProblemPattern, ProblemPatterns};
pub use problems_panel::ProblemsPanel;
pub use profilers::{
    ProfileId, ProfileMeasure, ProfileRequest, Profiler, Profilers, finish_profile,
};
pub use project_roots::{OpenProjects, ProjectKindRegistry};
pub use question_popup::{Answer, Choice, Question, QuestionPopup, ask_user, close_question};
pub use rail::register_rail_settings;
pub use recent_folders::{
    OpenRecent, RecentFolder, RecentFolders, recent_folder_label, recent_label,
    remote_folder_argument,
};
pub use references_panel::ReferencesPanel;
pub use remote_container::register_container_settings;
pub use remote_ftp::{FtpCertificates, FtpRoots};
pub use remote_open::{NewWindows, RemoteSsh, close_left_connections};
pub use remote_reach::FoldersElsewhere;
pub use repositories::{
    SourceControl, SourceControlRequest, StartAction, register_source_control_settings,
};
pub use run_compounds::{CompoundMember, RunCompound};
pub use run_configurations::{
    BuildStep, RunConfiguration, RunConfigurations, RunDebug, RunDiscovery,
};
pub use run_controls::{ChooseRun, RunChoice};
pub use running::{RunState, RunStatus};
pub use search_panel::SearchPanel;
pub use secrets::{Secret, SecretError, SecretOwner, Secrets};
pub use session::{RestoreView, SavedView, SessionStore, ViewTabRestorers};
pub use settings::{SETTINGS_FILE_VARIABLE, init_settings, user_settings_file};
pub use settings_tab::Scope as SettingsScope;
pub use settings_transfer::{InstalledPlugin, InstalledPlugins};
pub use source_control_actions::{
    ActionOn, ActionRun, ActionTarget, ChosenLines, HistoryTarget, ProviderAction,
    finish_repository_action, run_message_action,
};
pub use source_control_commands::{provider_commands, register_provider_commands};
pub use source_control_panel::SourceControlPanel;
pub use ssh_question::{
    ProcessQuestion, ask_for_process, process_asks_no_more, withdraw_process_question,
};
pub use suggestion_fit::GivenSuggestion;
pub use suggestions::{
    SuggestionAsk, SuggestionNews, give_suggestion, register_suggestion_settings,
    register_suggestions, unregister_suggestions,
};
pub use terminal_panel::TerminalPanel;
pub use terminal_settings::register_terminal_settings;
pub use test_explorer::{
    TestRequest, Tests, cancel_test_run, cover_tests, debug_test, finish_test_run, run_tests,
    test_coverage, test_output,
};
pub use test_markers::TEST_MARKERS;
pub use tests_panel::{CoverageRow, TestRow, TestSaid, TestsPanel};
pub use theme_choices::{ChooseIconTheme, ChooseTheme, ThemeChoices, ThemeList};
pub use themes::{init_themes, register_theme_settings};
pub use this_machine::LocalWindows;
pub use title_bar::title_bar_options;
pub use user_keys::{USER_KEYS_EXAMPLE, USER_KEYS_FILE, init_user_keys, parse_user_keys};
pub use user_run_configurations::{
    USER_RUN_FILE, USER_RUN_OWNER, parse_user_file, parse_user_runs,
};
pub use user_snippets::{
    PROJECT_SNIPPETS, SNIPPETS_EXAMPLE, UserSnippet, parse_snippets, user_snippets_folder,
};
pub use window_place::saved_window_place;
// What a plugin says of the files of its agent.
pub use xm_agents::{
    EmptyTools, InstructionRules, KindVariables, LeaveOut, McpJsonRules, ProviderKind,
    ProviderVariables, RoleFormat, RoleId, RoleKeys, RoleRules, RoleWriteError, SkillFirst,
    SkillRules, UpdateRules, UserVariables,
};
/// What asks for the newest versions of the agents ([`Agents::ask_for_updates`]).
pub use xm_http::Client as HttpClient;
pub use xm_tests::{
    FileCoverage, RunId, TestExplorer, TestItem, TestResult, TestRoot, TestRun, TestState,
    TestSummary,
};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui::{
    AnyView, App, Context, Div, Entity, EntityId, FocusHandle, Hsla, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, SharedString, Subscription, Window, actions, div, prelude::*, px,
};
use xm_actions::{ActionRegistry, DuplicateActionId};
use xm_editor::{Document, Editor, EditorEvent};
use xm_project::{Breakpoints, FileIndex, Session, Worktree};
use xm_text::Buffer;

use dock_resize::DockPosition;
pub use nowhere::user_gave_command;
use nowhere::{Commands as _, is_keyboard_kept};
use window_frame::{SURFACE_BORDER, frame_background, surface};

actions!(
    workspace,
    [
        ToggleSideDock,
        ToggleSecondarySideDock,
        ShowOutline,
        ShowAgents,
        /// Goes to the question that is shown while the user writes.
        AnswerQuestion,
        /// Sends what is written in the Agents panel.
        SendPrompt,
        /// Picks files of pictures that go with the prompt.
        AddPictures,
        /// What can be chosen in the chat with an agent, as its model or its mode.
        ChangeAgentOptions,
        /// Lists the subagents of the chat, to read what one does.
        ShowSubagents,
        /// Goes to what can be opened in the conversation of the chat, with the keyboard.
        ShowAgentConversation,
        /// The chat and its subagents as a tree of cards, in a tab.
        ShowAgentTree,
        /// To the chat with an agent that is after the one that is shown, or before it.
        NextAgentChat,
        PreviousAgentChat,
        /// The choice of an agent, for a chat beside those there are.
        NewAgentChat,
        /// Copies all of the chat that is shown to one beside it.
        CopyAgentChat,
        /// Goes on with the chat that is shown in the agent's own interface, in a terminal.
        GoOnInTerminal,
        /// Tells the agent of each chat to stop it, with its subagents.
        StopAllAgents,
        /// How full the context of the chat is, and what it cost.
        ShowAgentUsage,
        /// The agent of the chat, if it says that a newer version is there.
        UpdateAgent,
        /// That it says so.
        DismissNewAgentVersion,
        ToggleBottomDock,
        NewTerminal,
        ToggleCommandPalette,
        GoToFile,
        GoToLine,
        SearchEverywhere,
        GoBack,
        GoForward,
        ReopenWith,
        FindInFiles,
        ReplaceInFiles,
        NextSearchResult,
        PreviousSearchResult,
        NextProblem,
        PreviousProblem,
        OpenFile,
        OpenFolder,
        AddFolder,
        RemoveFolder,
        /// The coding agents there are, and how each is started.
        OpenAgents,
        /// The agents of a file that the user chooses.
        ImportAgents,
        /// The servers of tools that the agents share.
        OpenConnectors,
        /// The providers of models that the user has a key of.
        OpenModelProviders,
        SearchAgentRoles,
        SearchAgentSkills,
        /// The files with instructions of the agent that is chosen in its tab.
        GoToAgentInstructions,
        /// Goes to the tools that the chosen agent is lent.
        GoToAgentTools,
        /// The own interface of an agent, which the user chooses.
        OpenAgentInTerminal,
        StopTrustingFolder,
        OpenRemoteFolder,
        OpenContainerFolder,
        OpenFtpFolder,
        ReconnectRemote,
        DisconnectRemote,
        ClearRecent,
        CreateTheme,
        CloseFolder,
        CloseWindow,
        Minimise,
        Zoom,
        OpenSettings,
        OpenSettingsFile,
        ExportSettings,
        ImportSettings,
        OpenUserSnippets,
        OpenUserKeys,
        OpenKeyBindings,
        OpenProjectSettingsFile,
        RefreshExplorer,
        ToggleExcludedFiles,
        /// The versions of the file of the active tab or, in the Explorer, of the selected one.
        ShowLocalHistory,
        /// The commits of the repository of the active file, or of the folder.
        ShowRepositoryHistory,
        /// The commits that changed the file of the active tab or, in the Explorer, the selected
        /// one.
        ShowFileHistory,
        /// The commits that changed the selected lines of the active file, or that of the cursor.
        ShowLineHistory,
        /// What was changed in the active file since it was saved, side by side.
        CompareWithSaved,
        /// Shows the two texts that a tab compares in one column, or side by side.
        ToggleDiffColumns,
        /// Turns the suggestions of plugins while typing off, or on.
        ToggleSuggestions,
        /// The next block of lines that differs, in a tab that compares two texts or in a
        /// file that is not as in its last version.
        NextChange,
        PreviousChange,
        /// The next file of a page with the changes of several.
        NextChangedFile,
        PreviousChangedFile,
        /// Opens the file of that page where the cursor is, at its line.
        OpenChangedFile,
        /// Shows under the line of the cursor what it was in the last version of the file.
        ShowLineChange,
        /// The next place of the active file where two versions are still to be put together.
        NextConflict,
        PreviousConflict,
        AcceptAllCurrent,
        AcceptAllIncoming,
        AcceptAllBoth,
        RevealActiveFile,
        NewFile,
        NewFolder,
        RenameEntry,
        DeleteEntry,
        /// Does the first of what can be done with the message that is being written, as to
        /// commit with it.
        RunMainMessageAction,
        NewTab,
        Save,
        SaveAs,
        SaveAll,
        FormatDocument,
        SourceAction,
        Refactor,
        OrganizeImports,
        FixAll,
        ToggleBreakpoint,
        StartDebugging,
        StartDebuggingWith,
        AttachToProcess,
        StopDebugging,
        RefreshTests,
        RunTestsWithCoverage,
        ClearTestCoverage,
        WatchAllTests,
        StopWatchingTests,
        RunLast,
        PickRun,
        PickProfile,
        EditRunConfigurations,
        AddRunConfiguration,
        StopRun,
        DebugContinue,
        DebugPause,
        DebugStepOver,
        DebugStepInto,
        DebugStepOut,
        DebugStepBack,
        DebugReverseContinue,
        ApplyCodeChanges,
        EditBreakpointCondition,
        EditBreakpointHitCount,
        EditBreakpointLogMessage,
        CloseActiveTab,
        ActivateNextTab,
        ActivatePreviousTab,
        SplitRight,
        SplitDown,
        FocusNextPane,
        FocusPreviousPane,
        MoveTabToNextPane,
        /// Puts the active tab in a window of its own, with nothing but tabs.
        MoveTabToNewWindow
    ]
);

/// Adds the workspace's actions to the registry, under their stable ids.
pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), DuplicateActionId> {
    registry.register(
        "workspace.toggle_side_dock",
        "Toggle Side Bar",
        ToggleSideDock,
    )?;
    registry.register(
        "workspace.toggle_secondary_side_dock",
        "Toggle Secondary Side Bar",
        ToggleSecondarySideDock,
    )?;
    registry.register("workspace.show_outline", "Show Outline", ShowOutline)?;
    registry.register("workspace.show_agents", "Show Agents", ShowAgents)?;
    registry.register(
        "workspace.answer_question",
        "Answer the Question",
        AnswerQuestion,
    )?;
    registry.register(
        "workspace.send_prompt",
        "Agents: Send the Prompt",
        SendPrompt,
    )?;
    registry.register(
        "workspace.add_pictures",
        "Agents: Add Pictures to the Prompt",
        AddPictures,
    )?;
    registry.register(
        "workspace.change_agent_options",
        "Agents: Change the Model, the Mode or Another Option",
        ChangeAgentOptions,
    )?;
    registry.register(
        "workspace.show_subagents",
        "Agents: Show the Subagents",
        ShowSubagents,
    )?;
    registry.register(
        "workspace.show_agent_conversation",
        // The key is of the box, where it goes to its start first.
        "Agents: Go to the Conversation (Command-Up at the Start of the Box)",
        ShowAgentConversation,
    )?;
    registry.register(
        "workspace.show_agent_tree",
        "Agents: Show the Tree of the Chat and Its Subagents",
        ShowAgentTree,
    )?;
    registry.register(
        "workspace.next_agent_chat",
        "Agents: Next Chat",
        NextAgentChat,
    )?;
    registry.register(
        "workspace.previous_agent_chat",
        "Agents: Previous Chat",
        PreviousAgentChat,
    )?;
    registry.register("workspace.new_agent_chat", "Agents: New Chat", NewAgentChat)?;
    registry.register(
        "workspace.copy_agent_chat",
        "Agents: Copy to a New Chat",
        CopyAgentChat,
    )?;
    registry.register(
        "workspace.stop_all_agents",
        "Agents: Stop All Chats and Their Subagents",
        StopAllAgents,
    )?;
    registry.register(
        "workspace.show_agent_usage",
        "Agents: Show the Context and the Cost of the Chat",
        ShowAgentUsage,
    )?;
    registry.register(
        "workspace.update_agent",
        "Agents: Update the Agent of the Chat...",
        UpdateAgent,
    )?;
    registry.register(
        "workspace.dismiss_new_agent_version",
        "Agents: Dismiss the New Version of the Agent",
        DismissNewAgentVersion,
    )?;
    registry.register(
        "workspace.toggle_bottom_dock",
        "Toggle Panel",
        ToggleBottomDock,
    )?;
    registry.register(
        "workspace.new_terminal",
        "Terminal: Create New Terminal",
        NewTerminal,
    )?;
    registry.register(
        "workspace.toggle_command_palette",
        "Show Command Palette",
        ToggleCommandPalette,
    )?;
    registry.register("workspace.go_to_file", "Go to File...", GoToFile)?;
    registry.register(go_to_line::GO_TO_LINE_ID, "Go to Line...", GoToLine)?;
    registry.register(
        "workspace.search_everywhere",
        "Search Everywhere...",
        SearchEverywhere,
    )?;
    registry.register("workspace.go_back", "Go Back", GoBack)?;
    registry.register("workspace.go_forward", "Go Forward", GoForward)?;
    registry.register("workspace.reopen_with", "Reopen With...", ReopenWith)?;
    registry.register("workspace.find_in_files", "Find in Files", FindInFiles)?;
    registry.register(
        "workspace.replace_in_files",
        "Replace in Files",
        ReplaceInFiles,
    )?;
    registry.register(
        "workspace.next_search_result",
        "Next Search Result",
        NextSearchResult,
    )?;
    registry.register(
        "workspace.previous_search_result",
        "Previous Search Result",
        PreviousSearchResult,
    )?;
    registry.register("workspace.next_problem", "Go to Next Problem", NextProblem)?;
    registry.register(
        "workspace.previous_problem",
        "Go to Previous Problem",
        PreviousProblem,
    )?;
    registry.register("workspace.open_file", "Open File...", OpenFile)?;
    registry.register("workspace.open_folder", "Open Folder...", OpenFolder)?;
    registry.register(
        "workspace.add_folder",
        "Add Folder to Project...",
        AddFolder,
    )?;
    registry.register(
        "workspace.remove_folder",
        "Remove Folder from Project",
        RemoveFolder,
    )?;
    registry.register("workspace.open_agents", "Agents: Open Agents", OpenAgents)?;
    registry.register(
        "workspace.import_agents",
        "Agents: Import Agents from a File...",
        ImportAgents,
    )?;
    registry.register(
        "workspace.open_connectors",
        "Agents: Open Connectors",
        OpenConnectors,
    )?;
    registry.register(
        "workspace.open_model_providers",
        "Agents: Open Model Providers",
        OpenModelProviders,
    )?;
    registry.register(
        "workspace.search_agent_roles",
        "Agents: Search Roles",
        SearchAgentRoles,
    )?;
    registry.register(
        "workspace.search_agent_skills",
        "Agents: Search Skills",
        SearchAgentSkills,
    )?;
    registry.register(
        "workspace.go_to_agent_instructions",
        "Agents: Go to Instruction Files",
        GoToAgentInstructions,
    )?;
    registry.register(
        "workspace.go_to_agent_tools",
        "Agents: Go to Tools from xmide",
        GoToAgentTools,
    )?;
    registry.register(
        "workspace.open_agent_in_terminal",
        "Agents: Open an Agent in a Terminal...",
        OpenAgentInTerminal,
    )?;
    registry.register(
        "workspace.go_on_in_terminal",
        "Agents: Go On in a Terminal",
        GoOnInTerminal,
    )?;
    registry.register(
        "workspace.stop_trusting_folder",
        "Agents: Stop Trusting a Folder...",
        StopTrustingFolder,
    )?;
    registry.register(
        "workspace.open_remote_folder",
        "Open Remote Folder...",
        OpenRemoteFolder,
    )?;
    registry.register(
        "workspace.open_container_folder",
        "Open Folder in Container...",
        OpenContainerFolder,
    )?;
    registry.register(
        "workspace.open_ftp_folder",
        "Open FTP Folder...",
        OpenFtpFolder,
    )?;
    registry.register(
        "workspace.reconnect_remote",
        "Remote: Reconnect",
        ReconnectRemote,
    )?;
    registry.register(
        "workspace.disconnect_remote",
        "Remote: Disconnect",
        DisconnectRemote,
    )?;
    registry.register("workspace.clear_recent", "Clear Recent", ClearRecent)?;
    registry.register(
        "workspace.create_theme",
        "Create Theme from Current...",
        CreateTheme,
    )?;
    registry.register("workspace.close_folder", "Close Folder", CloseFolder)?;
    registry.register("workspace.close_window", "Close Window", CloseWindow)?;
    registry.register("workspace.minimise", "Minimise", Minimise)?;
    registry.register("workspace.zoom", "Zoom", Zoom)?;
    registry.register(
        "workspace.open_settings",
        "Preferences: Open Settings",
        OpenSettings,
    )?;
    registry.register(
        "workspace.open_settings_file",
        "Preferences: Open Settings File",
        OpenSettingsFile,
    )?;
    registry.register(
        "workspace.export_settings",
        "Preferences: Export Settings...",
        ExportSettings,
    )?;
    registry.register(
        "workspace.import_settings",
        "Preferences: Import Settings...",
        ImportSettings,
    )?;
    registry.register(
        "workspace.open_key_bindings",
        "Preferences: Open Key Bindings",
        OpenKeyBindings,
    )?;
    registry.register(
        "workspace.open_user_keys",
        "Preferences: Open Key Bindings File",
        OpenUserKeys,
    )?;
    registry.register(
        "workspace.open_user_snippets",
        "Snippets: Open User Snippets",
        OpenUserSnippets,
    )?;
    registry.register(
        "workspace.open_project_settings_file",
        "Preferences: Open Project Settings File",
        OpenProjectSettingsFile,
    )?;
    registry.register(
        "workspace.refresh_explorer",
        "Refresh Explorer",
        RefreshExplorer,
    )?;
    registry.register(
        "workspace.toggle_excluded_files",
        "Toggle Excluded Files",
        ToggleExcludedFiles,
    )?;
    registry.register(
        "workspace.reveal_active_file",
        "Reveal Active File in Explorer",
        RevealActiveFile,
    )?;
    registry.register(
        "workspace.show_local_history",
        "Local History of File",
        ShowLocalHistory,
    )?;
    registry.register(
        "workspace.show_repository_history",
        "Show History of Repository",
        ShowRepositoryHistory,
    )?;
    registry.register(
        "workspace.show_file_history",
        "Show History of File",
        ShowFileHistory,
    )?;
    registry.register(
        "workspace.show_line_history",
        "Show History of Selected Lines",
        ShowLineHistory,
    )?;
    registry.register(
        "workspace.compare_with_saved",
        "Compare with Saved",
        CompareWithSaved,
    )?;
    registry.register(
        "workspace.toggle_diff_columns",
        "Toggle One Column in a Comparison",
        ToggleDiffColumns,
    )?;
    registry.register(
        "workspace.toggle_suggestions",
        "Toggle Suggestions While Typing",
        ToggleSuggestions,
    )?;
    registry.register("workspace.next_change", "Next Change", NextChange)?;
    registry.register(
        "workspace.previous_change",
        "Previous Change",
        PreviousChange,
    )?;
    registry.register(
        "workspace.next_changed_file",
        "Next Changed File",
        NextChangedFile,
    )?;
    registry.register(
        "workspace.previous_changed_file",
        "Previous Changed File",
        PreviousChangedFile,
    )?;
    registry.register(
        "workspace.open_changed_file",
        "Open the Changed File Here",
        OpenChangedFile,
    )?;
    registry.register(
        "workspace.show_line_change",
        "Show What Changed at the Cursor",
        ShowLineChange,
    )?;
    registry.register("workspace.next_conflict", "Next Conflict", NextConflict)?;
    registry.register(
        "workspace.previous_conflict",
        "Previous Conflict",
        PreviousConflict,
    )?;
    registry.register(
        "workspace.accept_all_current",
        "Accept All Current",
        AcceptAllCurrent,
    )?;
    registry.register(
        "workspace.accept_all_incoming",
        "Accept All Incoming",
        AcceptAllIncoming,
    )?;
    registry.register(
        "workspace.accept_all_both",
        "Accept All Both",
        AcceptAllBoth,
    )?;
    registry.register("workspace.new_file", "New File in Folder...", NewFile)?;
    registry.register("workspace.new_folder", "New Folder...", NewFolder)?;
    registry.register("workspace.rename_entry", "Rename...", RenameEntry)?;
    registry.register("workspace.delete_entry", "Delete", DeleteEntry)?;
    registry.register(
        "workspace.run_main_message_action",
        "Commit",
        RunMainMessageAction,
    )?;
    registry.register("workspace.new_tab", "New File", NewTab)?;
    registry.register("workspace.save", "Save", Save)?;
    registry.register("workspace.save_as", "Save As...", SaveAs)?;
    registry.register("workspace.save_all", "Save All", SaveAll)?;
    registry.register(
        "workspace.format_document",
        "Format Document",
        FormatDocument,
    )?;
    registry.register("workspace.source_action", "Source Action...", SourceAction)?;
    registry.register("workspace.refactor", "Refactor...", Refactor)?;
    registry.register(
        "workspace.organize_imports",
        "Organize Imports",
        OrganizeImports,
    )?;
    registry.register("workspace.fix_all", "Fix All", FixAll)?;
    registry.register(
        "workspace.toggle_breakpoint",
        "Toggle Breakpoint",
        ToggleBreakpoint,
    )?;
    registry.register(
        "workspace.start_debugging",
        "Start Debugging",
        StartDebugging,
    )?;
    registry.register(
        "workspace.start_debugging_with",
        "Start Debugging With...",
        StartDebuggingWith,
    )?;
    registry.register(
        "workspace.attach_to_process",
        "Debug: Attach to Process\u{2026}",
        AttachToProcess,
    )?;
    registry.register("workspace.stop_debugging", "Stop Debugging", StopDebugging)?;
    registry.register("workspace.refresh_tests", "Tests: Refresh", RefreshTests)?;
    registry.register(
        "workspace.run_tests_with_coverage",
        "Tests: Run All With Coverage",
        RunTestsWithCoverage,
    )?;
    registry.register(
        "workspace.clear_test_coverage",
        "Tests: Clear Coverage",
        ClearTestCoverage,
    )?;
    registry.register(
        "workspace.watch_all_tests",
        "Tests: Watch All",
        WatchAllTests,
    )?;
    registry.register(
        "workspace.stop_watching_tests",
        "Tests: Stop Watching",
        StopWatchingTests,
    )?;
    registry.register("workspace.run_last", "Run: Run Last", RunLast)?;
    registry.register(
        "workspace.run_configuration",
        "Run: Run Configuration\u{2026}",
        PickRun,
    )?;
    registry.register(
        "workspace.profile_configuration",
        "Run: Profile\u{2026}",
        PickProfile,
    )?;
    registry.register(
        "workspace.edit_run_configurations",
        "Run: Edit Run Configurations",
        EditRunConfigurations,
    )?;
    registry.register(
        "workspace.add_run_configuration",
        "Run: Add Run Configuration\u{2026}",
        AddRunConfiguration,
    )?;
    registry.register("workspace.stop_run", "Run: Stop", StopRun)?;
    registry.register("workspace.debug_continue", "Debug: Continue", DebugContinue)?;
    registry.register("workspace.debug_pause", "Debug: Pause", DebugPause)?;
    registry.register(
        "workspace.debug_step_over",
        "Debug: Step Over",
        DebugStepOver,
    )?;
    registry.register(
        "workspace.debug_step_into",
        "Debug: Step Into",
        DebugStepInto,
    )?;
    registry.register("workspace.debug_step_out", "Debug: Step Out", DebugStepOut)?;
    registry.register(
        "workspace.debug_step_back",
        "Debug: Step Back",
        DebugStepBack,
    )?;
    registry.register(
        "workspace.debug_reverse_continue",
        "Debug: Reverse Continue",
        DebugReverseContinue,
    )?;
    registry.register(
        "workspace.apply_code_changes",
        "Debug: Apply Code Changes",
        ApplyCodeChanges,
    )?;
    registry.register(
        "workspace.edit_breakpoint_condition",
        "Breakpoint: Edit Condition...",
        EditBreakpointCondition,
    )?;
    registry.register(
        "workspace.edit_breakpoint_hit_count",
        "Breakpoint: Edit Hit Count...",
        EditBreakpointHitCount,
    )?;
    registry.register(
        "workspace.edit_breakpoint_log_message",
        "Breakpoint: Edit Log Message...",
        EditBreakpointLogMessage,
    )?;
    registry.register("workspace.close_active_tab", "Close Tab", CloseActiveTab)?;
    registry.register("workspace.activate_next_tab", "Next Tab", ActivateNextTab)?;
    registry.register(
        "workspace.activate_previous_tab",
        "Previous Tab",
        ActivatePreviousTab,
    )?;
    registry.register("workspace.split_right", "Split Right", SplitRight)?;
    registry.register("workspace.split_down", "Split Down", SplitDown)?;
    registry.register(
        "workspace.focus_next_pane",
        "Focus Next Pane",
        FocusNextPane,
    )?;
    registry.register(
        "workspace.focus_previous_pane",
        "Focus Previous Pane",
        FocusPreviousPane,
    )?;
    registry.register(
        "workspace.move_tab_to_next_pane",
        "Move Tab to Next Pane",
        MoveTabToNextPane,
    )?;
    registry.register(
        "workspace.move_tab_to_new_window",
        "Move Tab to New Window",
        MoveTabToNewWindow,
    )
}

/// Thickness of the strip the user grabs to resize a dock.
const RESIZE_HANDLE_SIZE: Pixels = px(4.0);
/// Space always left to the editor area, whatever the docks ask for.
const EDITOR_AREA_MIN_WIDTH: Pixels = px(200.0);
const EDITOR_AREA_MIN_HEIGHT: Pixels = px(100.0);

const SIDE_DOCK_WIDTH: Pixels = px(260.0);
const SIDE_DOCK_LIMITS: DockLimits = DockLimits {
    min: px(160.0),
    max: px(600.0),
};
const SECONDARY_DOCK_WIDTH: Pixels = px(300.0);
const BOTTOM_DOCK_HEIGHT: Pixels = px(200.0);
const BOTTOM_DOCK_LIMITS: DockLimits = DockLimits {
    min: px(80.0),
    max: px(500.0),
};

/// Root view of an xmide window.
pub struct Workspace {
    side_dock: Dock,
    /// On the right. Drawn only while it has a panel: see `secondary_dock.rs`.
    secondary_dock: Dock,
    /// Whether the docks are still hidden because no folder was opened in this window.
    docks_await_folder: bool,
    bottom_dock: Dock,
    /// The dock being resized, from mouse down on its handle until the button is released.
    resizing: Option<DockPosition>,
    /// Keyboard focus of the window while nothing more specific has it: after a click
    /// outside the panes, on a dock for example. Key bindings only reach the action handlers
    /// of the focused element and its ancestors, so something must always have the focus.
    focus_handle: FocusHandle,
    /// The command palette while it is open, with the subscription to its events. Dropping
    /// the subscription stops listening, so both are kept and cleared together.
    command_palette: Option<(Entity<CommandPalette>, Subscription)>,
    /// The Go to File popup while it is open, kept like the command palette. Only one of
    /// the two is open at a time. See `palette_host.rs`.
    file_finder: Option<(Entity<FileFinder>, Subscription)>,
    /// The popup that looks for files, commands and symbols at once, while it is open.
    search_everywhere: Option<(Entity<search_everywhere::SearchEverywhere>, Subscription)>,
    /// A question to the user, while it is asked.
    question: Option<(Entity<QuestionPopup>, Subscription)>,
    /// The places the user has been, to go back to. See `places.rs`.
    places: places::Places,
    /// The kinds of file (`*.png`) the user was asked about, as several default editors are
    /// for them, and answered or closed the list: not asked again in this window.
    asked_editors: HashSet<String>,
    /// The folder the user opened, if any. See `project.rs`.
    project: Option<Worktree>,
    /// The files of the machine the window works on. See `files.rs`.
    files: std::sync::Arc<dyn xm_project::Files>,
    /// The other machine the window's folder is on, as the user names it; `None` for this
    /// one. See [`Workspace::open_remote_folder`].
    machine: Option<gpui::SharedString>,
    /// The connection to that machine: kept for as long as the window has its folder, or is
    /// choosing one. See `remote_open.rs`.
    remote_connection: Option<remote::Remote>,
    /// Whether that connection is there, and what asks it now and then. See
    /// `remote_state.rs`.
    remote_state: remote_state::RemoteState,
    remote_watch: Option<gpui::Task<()>>,
    /// What looks at the folder of another machine from time to time. See
    /// `remote_changes.rs`.
    remote_look: Option<gpui::Task<()>>,
    /// What keeps the roots and the language servers of a folder of another machine.
    remote_work: Option<gpui::Task<()>>,
    /// How the folder is reached by the plugins, in a window that works on another machine.
    remote_reach: Option<std::sync::Arc<remote_reach::KeptReach>>,
    /// Whether the files of the folder are being listed there. See `remote_index.rs`.
    remote_listing: bool,
    /// The list of the files of a folder that was listed folder by folder is not whole.
    file_list_cut: bool,
    /// How many files such a list has at most.
    most_walked_files: usize,
    /// What waits to connect again by itself, and how many times it has tried.
    remote_retry: Option<gpui::Task<()>>,
    remote_tries: u32,
    /// The last write asked for of each file, closed once it ended. See `files.rs`.
    writes: HashMap<std::path::PathBuf, async_channel::Receiver<Option<xm_project::FileStamp>>>,
    /// Where paths really are, as the files said: see `real_paths.rs`.
    real_paths: HashMap<std::path::PathBuf, Option<std::path::PathBuf>>,
    /// What is known of how the project's tree is being read again (`project.rs`).
    tree_refresh: project::TreeRefresh,
    /// The folders of the project to read as soon as the tree has them: those that lead to
    /// what the Explorer's filter found.
    wanted_folders: HashSet<std::path::PathBuf>,
    /// What is to be done with the entry at a path once the tree has it.
    wanted_entries: Vec<(std::path::PathBuf, file_moves::WithEntry)>,
    /// Every file of that folder, listed in the background, for Go to File.
    file_index: Option<FileIndex>,
    /// The projects found in that folder. See `project_roots.rs`.
    project_roots: project_roots::FoundRoots,
    /// The language servers started for that folder. See `language_servers.rs`.
    language_servers: Vec<language_servers::Running>,
    /// The symbols of the project last asked for. See `lsp_symbols.rs`.
    project_symbols: lsp_symbols::ProjectSymbols,
    /// What the language servers said can be folded. See `lsp_folding.rs`.
    folding: lsp_folding::FoldingRanges,
    /// The workspace edits made, to undo and redo each as one. See `workspace_edit.rs`.
    made_edits: Vec<workspace_edit::MadeEdit>,
    /// Whether one of them is being undone or redone: the files have not answered yet.
    edit_travels: bool,
    /// How many were started so far: the last one's number.
    language_servers_started: u64,
    /// What Find All References last found. See `references_panel.rs`.
    found_references: Option<references_panel::FoundReferences>,
    /// What Show Call Hierarchy last found. See `lsp_call_hierarchy.rs`.
    call_hierarchy: Option<lsp_call_hierarchy::CallHierarchy>,
    /// The quick fixes of the line of the cursor. See `lsp_quick_fixes.rs`.
    quick_fixes: lsp_quick_fixes::QuickFixes,
    /// The symbols of the active file. See `lsp_outline.rs`.
    outline: lsp_outline::Outline,
    /// The inlay hints of the active file. See `lsp_inlay_hints.rs`.
    inlay_hints: lsp_inlay_hints::InlayHints,
    /// The semantic tokens of the active file. See `lsp_semantic_tokens.rs`.
    semantic_tokens: lsp_semantic_tokens::SemanticTokens,
    /// The code lenses of the active file. See `lsp_code_lenses.rs`.
    code_lenses: lsp_code_lenses::CodeLenses,
    /// The uses of the symbol at the cursor. See `lsp_highlights.rs`.
    symbol_uses: lsp_highlights::SymbolUses,
    /// The window this workspace was made in, for what a language server asks to have done
    /// in it.
    main_window: gpui::AnyWindowHandle,
    /// What is being debugged from this window. See `debug_sessions.rs`.
    debug_sessions: Vec<debug_sessions::DebugSession>,
    /// How many debug sessions this workspace started so far: the id of the last one.
    debug_sessions_started: u64,
    /// The runs whose sessions were restarted: debugged again once their programs have
    /// ended (see `debug_waits.rs`).
    debugged_again: Vec<debug_waits::WaitingRun>,
    /// The session whose stop, controls and status are shown: one of `debug_sessions`,
    /// while there are any.
    selected_debug_session: Option<xm_project::DebugSessionId>,
    /// What Start Debugging was last chosen to start, project by project; saved with the
    /// folder's session.
    debug_choices: Vec<xm_project::DebugChoice>,
    /// The file that has the mark of the line the program being debugged is stopped on.
    stopped_line: Option<std::path::PathBuf>,
    /// The editor whose hover popup was last given the value of a variable.
    value_shown: Option<gpui::WeakEntity<Editor>>,
    /// The roots this workspace has in the model of the tests.
    test_roots: test_explorer::TestRoots,
    /// The roots this workspace has among the run configurations.
    run_roots: run_configurations::RunRoots,
    /// The repositories of its folders (see `repositories.rs`).
    found_repositories: repositories::FoundRepositories,
    /// What happened to the files of its repositories, as it was last worked out.
    known_states: std::cell::RefCell<file_states::KnownStates>,
    /// What is wrong in the user's file of run configurations, while it is open.
    run_file_problem: run_file_marks::RunFileProblem,
    /// Where that is, by line and character.
    run_file_problem_place: diagnostics::ProblemPlace,
    /// What the user chose to run with the buttons beside the tabs.
    chosen_run: Option<RunChoice>,
    /// How the changes of its repositories are shown.
    source_control_layout: xm_project::SourceControlLayout,
    /// The tabs that show what changed in a file: see `change_tabs.rs`.
    change_tabs: Vec<change_tabs::ChangeTab>,
    opening_change: Option<change_tabs::OpeningChange>,
    /// Those buttons: see [`Workspace::place_run_controls`].
    run_controls: Entity<run_controls::RunControls>,
    /// The programs of run configurations started in this window: the last of each.
    runs: Vec<running::Run>,
    /// The configurations that wait for what runs before them. See `run_before.rs`.
    run_chains: Vec<run_before::RunChain>,
    /// Where the folders of what an agent asked to run really were when it did, if they were there.
    real_folders: HashMap<PathBuf, Option<PathBuf>>,
    /// What they wrote as problems.
    run_problems: run_problems::RunProblems,
    runs_started: u64,
    /// Which test each test marker of the open files is for.
    test_marks: test_markers::TestMarks,
    /// The tests that are run again when a file is saved. See `test_watch.rs`.
    test_watch: test_watch::TestWatch,
    /// The user's own snippets, by language. See `user_snippets.rs`.
    user_snippets: user_snippets::UserSnippets,
    /// The output channels of the debug sessions that ended: removed when the next starts.
    ended_debug_channels: Vec<SharedString>,
    /// The file that has the mark of the line of the chosen frame of the call stack.
    chosen_frame_line: Option<std::path::PathBuf>,
    /// The watch on that folder, for changes made by other programs. See `project.rs`.
    project_watch: Option<project::ProjectWatch>,
    /// Keeps the settings of that folder read. See `settings.rs`.
    settings_project: Option<std::sync::Arc<std::path::Path>>,
    /// The Explorer shows, dimmed, what `files.exclude` leaves out.
    pub(crate) show_excluded_files: bool,
    /// The Agents tab, while it is open. See `agents_tab.rs`.
    agents_tab: Option<gpui::WeakEntity<agents_tab::AgentsTab>>,
    /// The tab with the tree of the chat, while it is open. See `agent_tree.rs`.
    agent_tree: Option<gpui::WeakEntity<agent_tree::AgentTree>>,
    /// The forms of roles that are open. See `role_tab.rs`.
    role_tabs: Vec<gpui::WeakEntity<role_tab::RoleTab>>,
    /// The forms of connectors that are open. See `connector_tab.rs`.
    connector_tabs: Vec<gpui::WeakEntity<connector_tab::ConnectorTab>>,
    /// Those of providers of models. See `provider_tab.rs`.
    provider_tabs: Vec<gpui::WeakEntity<provider_tab::ProviderTab>>,
    /// The Key Bindings tab, while it is open. See `keys_tab.rs`.
    keys_tab: Option<gpui::WeakEntity<keys_tab::KeysTab>>,
    /// The pages with all the changes of a group, or of a set that a provider shows. See
    /// `group_page.rs`.
    group_pages: Vec<group_page::GroupPage>,
    viewed_files: group_page::ViewedFiles,
    /// The tabs with the versions of a file. See `history_tab.rs`.
    history_tabs: Vec<gpui::WeakEntity<history_tab::HistoryTab>>,
    /// The tabs with a file as it was in a version: see `version_tab.rs`.
    version_tabs: Vec<gpui::WeakEntity<version_tab::VersionTab>>,
    /// The tab with the history of a repository, while it is open. See `commits_tab.rs`.
    commits_tab: Option<gpui::WeakEntity<commits_tab::CommitsTab>>,
    /// The Settings tab, while it is open. See `settings_tab.rs`.
    settings_tab: Option<gpui::WeakEntity<settings_tab::SettingsTab>>,
    /// The panes of this window, how they are arranged and the one in use. See
    /// `editor_area.rs`.
    area: EditorArea,
    /// The areas of the other windows of this Workspace: of the windows detached from this
    /// one, and the one of this window while the user is in a detached one. See
    /// `detached_window.rs`.
    other_areas: Vec<EditorArea>,
    /// The window the user was last asked in about unsaved changes.
    asked_in: Option<gpui::AnyWindowHandle>,
    /// The tab being dragged, as last heard by the root of its window. See `tab_across.rs`.
    dragged_tab: Option<DraggedTab>,
    /// The files that have a tab. See `file_tab.rs`.
    open_files: Vec<file_tab::OpenFile>,
    /// What the custom editors that keep their file's data gave for their tabs, by view. See
    /// `custom_editors.rs`.
    editor_data: HashMap<EntityId, Entity<CustomEditorData>>,
    /// What the custom editors that want to know of a new path gave for their tabs, by view.
    editor_moves: HashMap<EntityId, EditorMoved>,
    /// What waits for a file that is being read to be shown, by the view of the tab that
    /// says so. See [`Workspace::in_active_editor`].
    wanted_in_editor: HashMap<EntityId, file_tab::InEditor>,
    /// While a file that was read takes the place of its message: the user may be typing
    /// elsewhere, and no tab takes the keyboard. See `file_tab.rs`.
    keyboard_stays: bool,
    /// The open text files decorators were told of. See `decorators.rs`.
    decorated: Vec<decorators::DecoratedFile>,
    /// The wait before asking for a suggestion. See `suggestions.rs`.
    suggesting: suggestions::Suggesting,
    /// The files opened in this window, most recent first, for Go to File. Bounded by
    /// `MAX_RECENT_FILES`; see `palette_host.rs`.
    recent_files: Vec<PathBuf>,
    /// What is open in the project's folder, as last written down or read back: see
    /// `session.rs`.
    session: Session,
    /// The project's breakpoints, saved with the session. See `breakpoints.rs`.
    breakpoints: Breakpoints,
    /// See `auto_save.rs`.
    auto_save: auto_save::AutoSave,
    /// The menu a right-click in the breakpoints' lane opened, and the field one of a
    /// breakpoint's options is being typed in. See `breakpoint_edit.rs`.
    breakpoint_menu: Option<(Entity<ContextMenu>, Subscription)>,
    breakpoint_edit: Option<breakpoint_edit::BreakpointEdit>,
    /// What changed at some lines, while it is shown under them. See `change_peek.rs`.
    change_peek: Option<change_peek::OpenPeek>,
    /// The popup of an item of the status bar, while one is open.
    status_popup: Option<status_popup::StatusPopup>,
    /// What ssh asks while it connects, while it is shown. See `ssh_question.rs`.
    ssh_question: Option<ssh_question::SshQuestion>,
    /// Has the keyboard after a question that the user did not answer. See `nowhere.rs`.
    nowhere: nowhere::Nowhere,
    /// What processes of plugins ask, until what is shown is answered.
    waiting_questions: std::collections::VecDeque<ssh_question::Asked>,
    /// The field a symbol's new name is being typed in. See `lsp_rename.rs`.
    rename_edit: Option<lsp_rename::RenameEdit>,
    /// Changes shown for the user to choose. See `edit_preview.rs`.
    edit_preview: Option<edit_preview::OpenPreview>,
    /// While the files of the last time are being opened again: not the time to write down
    /// what is open.
    restoring_session: bool,
    /// Asking another machine which files of its folder's session are there, to open them.
    /// Dropped with the folder: the next one has its own.
    remote_session: Option<gpui::Task<()>>,
    /// The window is closing, with those detached from it: what was open stays written down
    /// as it was, not as its windows go one by one.
    closing: bool,
    /// The files of the session being restored that are there, on another machine.
    session_files: Option<HashSet<PathBuf>>,
    /// Writes down where the window is, after a pause. See `window_place.rs`.
    place_writer: Option<gpui::Task<()>>,
    /// Where each of the other windows is: those detached from this one and those of the
    /// docks. See `window_place.rs`.
    window_places: HashMap<gpui::WindowId, xm_project::WindowPlace>,
    /// What each view tab that has a state is opened again from: its owner and the state.
    view_states: HashMap<EntityId, (String, String)>,
    /// The view tabs that were open in the folder the last time and wait for their owner.
    saved_views: Vec<SavedView>,
    /// Number given to the last untitled tab, so titles are never reused.
    untitled_count: usize,
    /// Id of the panel the side dock shows. `None` when no panel is registered.
    active_panel: Option<SharedString>,
    /// The views of the panels shown so far in this window, by panel id. A view is built
    /// the first time its panel is shown and kept, with whatever state it has.
    /// Each with the number of the registration it was built from.
    panel_views: HashMap<SharedString, (u64, AnyView)>,
    /// The same two for the secondary side dock.
    active_secondary_panel: Option<SharedString>,
    secondary_panel_views: HashMap<SharedString, (u64, AnyView)>,
    /// The chats with coding agents, once the Agents panel was shown.
    agent_chats: Option<Entity<agent_chats::AgentChats>>,
    /// Whether an agent of theirs was at work a moment ago. See `checks_again.rs`.
    is_agent_at_work: bool,
    /// And for the bottom dock.
    active_bottom_panel: Option<SharedString>,
    bottom_panel_views: HashMap<SharedString, (u64, AnyView)>,
    /// The bottom panels the user took out of the tab strip, in this window.
    hidden_bottom_panels: HashSet<SharedString>,
    /// The panel the bottom dock showed the last time in this folder, until it is
    /// registered and shown again, or the user chooses another.
    wanted_bottom_panel: Option<SharedString>,
    /// The keyboard focus of the bottom dock, for a panel that has none of its own.
    bottom_dock_focus: FocusHandle,
    /// Around the panel of each side dock, to know when the keyboard is inside it.
    side_dock_focus: FocusHandle,
    secondary_dock_focus: FocusHandle,
    /// The menu of the bottom dock's tab strip while it is open. See `bottom_dock.rs`.
    bottom_dock_menu: Option<(Entity<ContextMenu>, Subscription)>,
    /// Where the tabs of each dock are scrolled to (side, secondary, bottom), with the
    /// panel that was active when they were last drawn.
    dock_tab_scrolls: [(gpui::ScrollHandle, std::cell::RefCell<Option<SharedString>>); 3],
    /// The docks that are out of the main window, each with its window. See `dock_window.rs`.
    dock_windows: Vec<(activity_bar::PanelDock, gpui::AnyWindowHandle)>,
    /// With the command palette asked from a dock's window, or Go to Line about a text that is
    /// only read: the window, and what gets the keyboard back there. See `palette_host.rs`.
    palette_from: Option<(gpui::AnyWindowHandle, Option<FocusHandle>)>,
    /// The text that is only read and had the keyboard when the command palette was asked, for
    /// Go to Line.
    palette_over_text: Option<gpui::WeakEntity<Editor>>,
    /// What had the keyboard inside the active tab, and that tab, when a popup opened over
    /// it: its find field, or a text of a plugin's view.
    palette_over: Option<(EntityId, gpui::WeakFocusHandle)>,
    /// The repositories the commands of a provider would be done to when a popup opened.
    palette_aim: source_control_commands::Aim,
    /// The menu of the project switcher, of the configurations to run or of the rail's More,
    /// while it is open,
    /// kept in the same way.
    header_menu: Option<(Entity<ContextMenu>, Subscription)>,
    /// Whether the title bar has the main menu button and the window's buttons.
    own_title_controls: bool,
    /// In place of the menus of the application, which the test platform does not keep.
    #[cfg(test)]
    test_main_menus: Option<Vec<gpui::OwnedMenu>>,
    /// Which menu the More of the rail opened last. See `rail.rs`.
    more_menu: Option<EntityId>,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();

        let area = EditorArea::new(window, cx);
        area.pane.update(cx, |pane, _| pane.set_active(true));
        cx.observe_window_bounds(window, Self::window_moved)
            .detach();
        let this = cx.weak_entity();
        let run_controls = cx.new(|cx| run_controls::RunControls::new(this, cx));

        // Closing the window goes through the workspace, which may have unsaved changes.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |workspace, cx| {
                workspace.window_should_close(window, cx)
            })
            .unwrap_or(true)
        });

        // While the user was in another program, the project's folder may have changed.
        cx.observe_window_activation(window, |workspace, window, cx| {
            if window.is_window_active() {
                workspace.window_activated(window, cx);
                workspace.refresh_project(cx);
                // Those that were refused are asked for again.
                workspace.watch_loaded_directories();
                workspace.check_open_files(window, cx);
                workspace.repositories_may_have_changed();
                workspace.note_look_there(cx);
                workspace.note_look_here(cx);
                if let Some(index) = &workspace.file_index {
                    index.look_again();
                }
            }
        })
        .detach();

        Self::observe_notifications(cx);
        Self::keep_file_excludes(cx);
        Self::keep_problem_marks(cx);
        Self::keep_file_states(cx);
        Self::keep_rail_setting(cx);
        rail_order::read_rail_order(cx);
        // Clear Recent can be used, or not any more.
        cx.observe_global::<RecentFolders>(|_, cx| cx.notify())
            .detach();
        bottom_dock::keep_panel_commands(cx);

        // Quitting drops nothing, and a language server left running would stay.
        cx.on_app_quit(|workspace, _| {
            workspace.end_language_servers();
            workspace.end_debug_sessions();
            workspace.end_runs();
            async {}
        })
        .detach();

        // An editor that leaves the registry (its plugin was unloaded) leaves its tabs, and
        // one that arrives (its plugin was loaded after the file opened) takes them.
        cx.observe_global_in::<CustomEditorRegistry>(window, |workspace, window, cx| {
            workspace.reopen_files_of_changed_editors(window, cx);
        })
        .detach();
        // Which files can have breakpoints follows the debuggers and languages plugins bring.
        cx.observe_global::<BreakpointLanguages>(Self::refresh_breakpoints)
            .detach();
        cx.observe_global::<LanguageIdRegistry>(|workspace, cx| {
            workspace.refresh_breakpoints(cx);
            workspace.tell_languages(cx);
            workspace.sync_colours(cx);
        })
        .detach();
        // A plugin brought a grammar or took it away, or one is loaded.
        cx.observe_global::<GrammarRegistry>(Self::sync_colours)
            .detach();
        // What changed in the repositories is counted on the rail, and listed.
        cx.observe_global::<SourceControl>(|_, cx| cx.notify())
            .detach();
        // And what the open files are compared with may be another.
        cx.observe_global::<SourceControl>(Self::sync_changed_lines)
            .detach();
        cx.observe_global_in::<SourceControl>(window, Self::sync_change_tabs)
            .detach();
        cx.observe_global_in::<SourceControl>(window, Self::sync_group_pages)
            .detach();
        // How the tests stand is shown in the gutter of their files.
        cx.observe_global::<Tests>(Self::sync_test_markers).detach();
        cx.observe_global::<Tests>(|_, cx| tests_panel::count_failed_tests(cx))
            .detach();
        // The owner of view tabs that were open the last time may register after them.
        cx.observe_global_in::<ViewTabRestorers>(window, |workspace, window, cx| {
            workspace.restore_saved_views(window, cx);
        })
        .detach();

        let mut workspace = Self {
            focus_handle,
            side_dock: Dock::new(SIDE_DOCK_WIDTH, SIDE_DOCK_LIMITS),
            docks_await_folder: true,
            secondary_dock: Dock::new(SECONDARY_DOCK_WIDTH, SIDE_DOCK_LIMITS),
            bottom_dock: Dock::new(BOTTOM_DOCK_HEIGHT, BOTTOM_DOCK_LIMITS),
            resizing: None,
            command_palette: None,
            file_finder: None,
            search_everywhere: None,
            question: None,
            places: places::Places::default(),
            asked_editors: HashSet::new(),
            file_index: None,
            project_roots: project_roots::FoundRoots::default(),
            language_servers: Vec::new(),
            project_symbols: lsp_symbols::ProjectSymbols::default(),
            folding: lsp_folding::FoldingRanges::default(),
            made_edits: Vec::new(),
            edit_travels: false,
            language_servers_started: 0,
            found_references: None,
            call_hierarchy: None,
            quick_fixes: lsp_quick_fixes::QuickFixes::default(),
            outline: lsp_outline::Outline::default(),
            inlay_hints: lsp_inlay_hints::InlayHints::default(),
            semantic_tokens: lsp_semantic_tokens::SemanticTokens::default(),
            code_lenses: lsp_code_lenses::CodeLenses::default(),
            symbol_uses: lsp_highlights::SymbolUses::default(),
            main_window: window.window_handle(),
            debug_sessions: Vec::new(),
            debug_sessions_started: 0,
            debugged_again: Vec::new(),
            selected_debug_session: None,
            debug_choices: Vec::new(),
            stopped_line: None,
            value_shown: None,
            chosen_frame_line: None,
            ended_debug_channels: Vec::new(),
            test_roots: test_explorer::TestRoots::default(),
            run_roots: run_configurations::RunRoots::default(),
            found_repositories: repositories::FoundRepositories::default(),
            known_states: Default::default(),
            run_file_problem: None,
            run_file_problem_place: Default::default(),
            chosen_run: None,
            source_control_layout: Default::default(),
            change_tabs: Vec::new(),
            version_tabs: Vec::new(),
            opening_change: None,
            run_controls,
            runs: Vec::new(),
            run_chains: Vec::new(),
            real_folders: HashMap::new(),
            run_problems: run_problems::RunProblems::default(),
            runs_started: 0,
            test_marks: test_markers::TestMarks::default(),
            test_watch: test_watch::TestWatch::default(),
            user_snippets: user_snippets::UserSnippets::default(),
            // Start on the first registered panel.
            active_panel: cx
                .try_global::<SidePanelRegistry>()
                .and_then(|panels| panels.iter().next())
                .map(|panel| panel.id.clone()),
            project: None,
            files: std::sync::Arc::new(xm_project::LocalFiles),
            machine: None,
            remote_connection: None,
            remote_state: remote_state::RemoteState::default(),
            remote_watch: None,
            remote_look: None,
            remote_work: None,
            remote_reach: None,
            remote_listing: false,
            file_list_cut: false,
            most_walked_files: remote_index::WALK_MOST_FILES,
            remote_retry: None,
            remote_tries: 0,
            writes: HashMap::new(),
            real_paths: HashMap::new(),
            tree_refresh: project::TreeRefresh::default(),
            wanted_folders: HashSet::new(),
            wanted_entries: Vec::new(),
            project_watch: None,
            settings_project: None,
            show_excluded_files: false,
            agents_tab: None,
            agent_tree: None,
            role_tabs: Vec::new(),
            connector_tabs: Vec::new(),
            provider_tabs: Vec::new(),
            keys_tab: None,
            group_pages: Vec::new(),
            viewed_files: group_page::ViewedFiles::default(),
            history_tabs: Vec::new(),
            commits_tab: None,
            settings_tab: None,
            area,
            other_areas: Vec::new(),
            asked_in: None,
            dragged_tab: None,
            panel_views: HashMap::new(),
            // Its first panel becomes active when one is registered.
            active_secondary_panel: None,
            secondary_panel_views: HashMap::new(),
            agent_chats: None,
            is_agent_at_work: false,
            active_bottom_panel: None,
            bottom_panel_views: HashMap::new(),
            hidden_bottom_panels: HashSet::new(),
            wanted_bottom_panel: None,
            bottom_dock_focus: cx.focus_handle(),
            side_dock_focus: cx.focus_handle(),
            secondary_dock_focus: cx.focus_handle(),
            bottom_dock_menu: None,
            dock_tab_scrolls: Default::default(),
            dock_windows: Vec::new(),
            palette_from: None,
            palette_over_text: None,
            palette_over: None,
            palette_aim: Default::default(),
            header_menu: None,
            own_title_controls: platform::OWN_TITLE_CONTROLS,
            #[cfg(test)]
            test_main_menus: None,
            more_menu: None,
            open_files: Vec::new(),
            editor_data: HashMap::new(),
            editor_moves: HashMap::new(),
            wanted_in_editor: HashMap::new(),
            keyboard_stays: false,
            decorated: Vec::new(),
            suggesting: None,
            recent_files: Vec::new(),
            session: Session::default(),
            breakpoints: Breakpoints::default(),
            auto_save: auto_save::AutoSave::default(),
            breakpoint_menu: None,
            status_popup: None,
            ssh_question: None,
            nowhere: nowhere::Nowhere::new(cx),
            waiting_questions: std::collections::VecDeque::new(),
            breakpoint_edit: None,
            change_peek: None,
            rename_edit: None,
            edit_preview: None,
            restoring_session: false,
            remote_session: None,
            closing: false,
            session_files: None,
            place_writer: None,
            window_places: HashMap::new(),
            view_states: HashMap::new(),
            saved_views: Vec::new(),
            untitled_count: 0,
        };
        for dock in workspace.docks() {
            dock.hide();
        }
        // The start screen has the keyboard for the pane.
        workspace.focus_active_tab(window, cx);
        workspace
    }

    /// The docks around the editor area.
    pub(crate) fn docks(&mut self) -> [&mut Dock; 3] {
        [
            &mut self.side_dock,
            &mut self.secondary_dock,
            &mut self.bottom_dock,
        ]
    }

    /// The pane the user is working in. Other crates open their own tabs through it, with
    /// [`Pane::open_tab`].
    pub fn pane(&self) -> &Entity<Pane> {
        &self.area.pane
    }

    /// Opens a tab with an empty editor, named Untitled-1, Untitled-2, ..., ready to type in.
    pub fn open_untitled_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.untitled_count += 1;
        let title = format!("Untitled-{}", self.untitled_count);
        self.open_editor_tab(title, Buffer::new(), window, cx);
    }

    /// Opens a tab with an editor on `buffer` and gives it the keyboard focus.
    pub(crate) fn open_editor_tab(
        &mut self,
        title: String,
        buffer: Buffer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Editor> {
        let document = cx.new(|_| Document::new(buffer));
        self.open_document_tab(title, document, window, cx)
    }

    /// Opens a tab in the active pane with a new editor on `document`, which other tabs may
    /// be showing too, and gives it the keyboard focus.
    pub(crate) fn open_document_tab(
        &mut self,
        title: String,
        document: Entity<Document>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Editor> {
        let editor = cx.new(|cx| Editor::for_document(document, window, cx));
        self.follow_editor(&editor, window, cx);
        // The document may have unsaved changes already, made in another tab.
        let modified = editor.read(cx).is_modified(cx);
        self.area.pane.update(cx, |pane, cx| {
            pane.open_tab(title, editor.clone(), cx);
            pane.set_modified(editor.entity_id(), modified);
            cx.notify();
        });
        self.focus_active_tab(window, cx);
        editor
    }

    /// Does what `editor`, a text editor of a tab, asks for, and what follows from its
    /// edits.
    pub(crate) fn follow_editor(
        &mut self,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Its cursor may have moved: see `places.rs`.
        cx.observe(editor, |this, editor, cx| {
            this.note_place(cx);
            this.look_for_quick_fixes(&editor, cx);
            this.look_for_symbol_uses(&editor, cx);
            this.look_for_outline(cx);
            this.look_for_inlay_hints(cx);
            this.look_for_semantic_tokens(cx);
            this.look_for_code_lenses(cx);
            this.check_asked_suggestion(&editor, cx);
        })
        .detach();
        // The pane draws the tab but cannot ask its view anything, so the editor's state
        // is passed on. The subscription ends by itself when the tab closes and the editor
        // is dropped.
        cx.subscribe_in(
            editor,
            window,
            |this, editor, event: &EditorEvent, window, cx| match event {
                EditorEvent::ModifiedChanged => {
                    let modified = editor.read(cx).is_modified(cx);
                    if let Some(pane) = this.pane_of(editor.entity_id(), cx) {
                        pane.update(cx, |pane, cx| {
                            pane.set_modified(editor.entity_id(), modified);
                            cx.notify();
                        });
                    }
                }
                // The colours follow the text.
                EditorEvent::Edited => {
                    this.highlight_view(editor.entity_id(), cx);
                    this.check_run_file(editor.entity_id(), cx);
                    this.forget_coverage_of_edited(editor.entity_id(), cx);
                    this.sync_documents(cx);
                    this.sync_decorators(cx);
                    this.auto_save_after_edit(editor, window, cx);
                    this.suggest_after_pause(editor, cx);
                }
                EditorEvent::FocusLost => {
                    this.auto_save_on_focus_change(editor, window, cx);
                    this.stop_suggesting(editor, cx);
                }
                EditorEvent::HoverRequested(place) => this.request_hover(editor, *place, cx),
                EditorEvent::CompletionsRequested(place) => {
                    this.request_completions(editor, *place, cx);
                    this.request_snippets(editor, *place, cx);
                }
                EditorEvent::SignatureHelpRequested(place) => {
                    this.request_signature_help(editor, *place, cx)
                }
                EditorEvent::DefinitionRequested(place) => {
                    this.request_definition(editor, *place, xm_lsp::GoTo::Definition, window, cx)
                }
                EditorEvent::ImplementationRequested(place) => this.request_definition(
                    editor,
                    *place,
                    xm_lsp::GoTo::Implementation,
                    window,
                    cx,
                ),
                EditorEvent::TypeDefinitionRequested(place) => this.request_definition(
                    editor,
                    *place,
                    xm_lsp::GoTo::TypeDefinition,
                    window,
                    cx,
                ),
                EditorEvent::ReferencesRequested(place) => {
                    this.request_references(editor, *place, false, window, cx)
                }
                EditorEvent::AllReferencesRequested(place) => {
                    this.request_references(editor, *place, true, window, cx)
                }
                EditorEvent::CallHierarchyRequested(place) => {
                    let kind = lsp_call_hierarchy::HierarchyKind::Calls;
                    this.request_hierarchy(editor, *place, kind, window, cx)
                }
                EditorEvent::TypeHierarchyRequested(place) => {
                    let kind = lsp_call_hierarchy::HierarchyKind::Types;
                    this.request_hierarchy(editor, *place, kind, window, cx)
                }
                EditorEvent::RenameRequested(place) => {
                    this.request_rename(editor, *place, window, cx)
                }
                EditorEvent::CodeActionsRequested(range) => {
                    this.request_code_actions(editor, range.clone(), window, cx)
                }
                EditorEvent::LineChangeClicked(index) => {
                    this.click_line_change(editor, *index, window, cx)
                }
                EditorEvent::GutterClicked(place) if place.owner == BREAKPOINT_MARKERS => {
                    this.toggle_breakpoint_in(editor.entity_id(), place.line, cx)
                }
                EditorEvent::GutterMenuRequested(place) if place.owner == BREAKPOINT_MARKERS => {
                    this.open_breakpoint_menu(editor, place.line, window, cx)
                }
                EditorEvent::GutterClicked(place) if place.owner == QUICK_FIX_MARKERS => {
                    this.quick_fix_lane_clicked(editor, place.line, window, cx)
                }
                EditorEvent::GutterClicked(place) if place.owner == TEST_MARKERS => {
                    this.test_marker_clicked(editor.entity_id(), place, cx)
                }
                EditorEvent::GutterClicked(place) => this.marker_clicked(editor, place, cx),
                EditorEvent::GutterMenuRequested(_) | EditorEvent::GutterHovered(_) => {}
                EditorEvent::Suggestion { id, fate } => this.suggestion_became(*id, *fate, cx),
            },
        )
        .detach();
        cx.subscribe(
            editor,
            |this, editor, event: &xm_editor::DecorationClicked, cx| {
                if event.owner == conflicts::owner() {
                    return this.conflict_clicked(&editor, &event.action, cx);
                }
                this.decoration_clicked(&editor, event, cx);
            },
        )
        .detach();
    }

    /// Changes the pane, redraws it and moves the focus to the tab that ends up active. The
    /// tab actions all go through here.
    pub(crate) fn update_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Pane),
    ) {
        self.area.pane.update(cx, |pane, cx| {
            change(pane);
            cx.notify();
        });
        self.focus_active_tab(window, cx);
    }

    /// Gives the keyboard focus to the active pane: to the view of its active tab, or to the
    /// pane itself if it has none.
    pub(crate) fn focus_active_tab(&self, window: &mut Window, cx: &App) {
        if self.keyboard_stays {
            return;
        }
        let target = self.area.pane.read(cx).focus_target();
        let its = self.area.window;
        if its == window.window_handle() {
            target.focus(window);
            return;
        }
        // The pane is drawn in another window: the keyboard goes to it there, and that
        // window comes to the front, once this one is done with what it is doing.
        let later = cx.to_async().spawn(async move |cx| {
            let is_kept = cx.update(is_keyboard_kept).unwrap_or_default();
            let _ = its.update(cx, |_, window, _| {
                target.focus(window);
                if !is_kept {
                    window.activate_window();
                }
            });
        });
        later.detach();
    }

    /// Gives the keyboard to the active tab if it is inside a dock that is not going to be
    /// drawn, or that is going to show another panel than the one in `shown`, because that
    /// one is gone. It must not stay there: keys reach the window's actions through what has the
    /// keyboard, and nothing that is not drawn passes them on. Called before drawing.
    fn leave_hidden_docks(&self, shown: [Option<SharedString>; 3], window: &mut Window, cx: &App) {
        let docks = [
            // Not drawn here while it is out, as the others.
            (
                self.side_dock.is_visible() && !self.is_dock_out(activity_bar::PanelDock::Side),
                &self.side_dock_focus,
            ),
            (
                self.is_secondary_dock_shown()
                    && !self.is_dock_out(activity_bar::PanelDock::Secondary),
                &self.secondary_dock_focus,
            ),
            (
                // A preview is drawn in its place, and nothing while it is out.
                self.bottom_dock.is_visible()
                    && self.edit_preview.is_none()
                    && !self.is_bottom_dock_out(),
                &self.bottom_dock_focus,
            ),
        ];
        let replaced = shown.iter().zip(self.active_panels());
        let replaced = replaced.map(|(shown, now)| shown.is_some() && *shown != now);
        let mut left = docks.iter().zip(replaced);
        if left.any(|((drawn, focus), replaced)| {
            (!drawn || replaced) && focus.contains_focused(window, cx)
        }) {
            self.focus_active_tab(window, cx);
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.active_panels();
        self.forget_removed_panels(cx);
        self.leave_hidden_docks(shown, window, cx);
        self.keep_keyboard_here(window, cx);
        self.place_run_controls(cx);
        let viewport = window.viewport_size();
        let colors = xm_theme::colors(cx);
        let sizes = xm_theme::sizes(cx);

        // Right-hand column: the editor area takes the space the bottom dock leaves.
        let mut center = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(self.render_panes(window.window_handle(), cx));
        // The handle of a dock is there even when the dock is hidden, to drag it back out.
        let out = self.is_bottom_dock_out();
        if !out {
            center = center.child(self.resize_handle(DockPosition::Bottom, cx));
        }
        let bars = sizes.title_bar_height + sizes.status_bar_height;
        let around = bars + SURFACE_BORDER * 2.0;
        let available = viewport.height - around - EDITOR_AREA_MIN_HEIGHT;
        let height = self.bottom_dock.size_within(available);
        if let Some(preview) = self.render_preview(height) {
            center = center.child(preview);
        } else if self.bottom_dock.is_visible() && !out {
            // Its panels under their tabs, or an empty region while it has none.
            center = center.child(if self.has_bottom_panels(cx) {
                self.render_bottom_dock(window, cx).h(height).flex_none()
            } else {
                region("Bottom dock", colors.bottom_dock_background)
                    .h(height)
                    .flex_none()
            });
        }

        // The docks and the editor area, left to right.
        let mut body = div().flex().flex_row();
        // What is left for the docks at the sides, the left one first.
        let around = self.rail_width(cx) + sizes.surface_margin + SURFACE_BORDER * 2.0;
        let mut available = viewport.width - around - EDITOR_AREA_MIN_WIDTH;
        let side_out = self.is_dock_out(activity_bar::PanelDock::Side);
        if self.side_dock.is_visible() && !side_out {
            let width = self.side_dock.size_within(available);
            available -= width;
            body = body.child(self.render_side_dock(window, cx).w(width).flex_none());
        }
        if !side_out {
            body = body.child(self.resize_handle(DockPosition::Side, cx));
        }
        let mut body = body.child(center);
        // The secondary side dock and its handle only exist while it has a panel, and is
        // not out.
        if self.active_secondary_panel.is_some()
            && !self.is_dock_out(activity_bar::PanelDock::Secondary)
        {
            body = body.child(self.resize_handle(DockPosition::Secondary, cx));
            if self.secondary_dock.is_visible() {
                let width = self.secondary_dock.size_within(available);
                let dock = self.render_secondary_dock(window, cx);
                body = body.child(dock.w(width).flex_none());
            }
        }

        // Everything above the status bar.
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(self.render_rail(viewport.height, cx))
            .child(surface(xm_theme::theme(cx), body));
        let status_bar = self.render_status_bar(cx);

        // Mouse moves and releases are handled on the root, so a drag keeps working when the
        // pointer leaves the thin handle. Actions are handled here too: the root holds the
        // focus, so key bindings find these handlers.
        div()
            .track_focus(&self.focus_handle)
            .map(|root| Self::hear_user(root, cx))
            .on_action(
                cx.command(|this, _: &ToggleSideDock, _window, cx| this.toggle_side_dock(cx)),
            )
            .on_action(
                cx.command(|this, _: &ToggleBottomDock, _window, cx| this.toggle_bottom_dock(cx)),
            )
            .on_action(
                cx.command(|this, _: &NewTerminal, window, cx| this.new_terminal(window, cx)),
            )
            .on_action(
                cx.command(|this, action: &rail::ShowSidePanel, _window, cx| {
                    this.select_panel(&action.id, cx)
                }),
            )
            .on_action(cx.command(|this, action: &ShowBottomPanel, window, cx| {
                this.show_bottom_panel(&action.id, window, cx)
            }))
            .on_action(cx.command(|this, action: &HideBottomPanel, window, cx| {
                this.hide_bottom_panel(&action.id, window, cx)
            }))
            .on_action(
                cx.command(|this, _: &FindInFiles, window, cx| this.find_in_files(window, cx)),
            )
            .on_action(
                cx.command(|this, _: &ReplaceInFiles, window, cx| {
                    this.replace_in_files(window, cx)
                }),
            )
            .on_action(
                cx.command(|this, _: &OpenFile, window, cx| this.prompt_for_files(window, cx)),
            )
            .on_action(|_: &Minimise, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(
                cx.command(|this, _: &CreateTheme, window, cx| this.ask_new_theme(window, cx)),
            )
            .on_action(cx.command(|this, recent: &OpenRecent, window, cx| {
                this.open_recent(&recent.0, window, cx);
            }))
            .on_action(
                cx.command(|this, _: &OpenFolder, window, cx| this.prompt_for_folder(window, cx)),
            )
            .on_action(
                cx.command(|this, _: &AddFolder, window, cx| this.prompt_to_add_folder(window, cx)),
            )
            .on_action(
                cx.command(|this, _: &RemoveFolder, window, cx| this.remove_folder(window, cx)),
            )
            .on_action(cx.command(|this, _: &OpenRemoteFolder, window, cx| {
                this.choose_remote_machine(window, cx);
            }))
            .on_action(cx.command(|this, _: &OpenContainerFolder, window, cx| {
                this.choose_container(window, cx);
            }))
            .on_action(cx.command(|this, _: &OpenFtpFolder, window, cx| {
                this.choose_ftp_server(window, cx);
            }))
            .on_action(cx.command(|this, _: &ReconnectRemote, window, cx| {
                this.reconnect_remote(window, cx);
            }))
            .on_action(cx.command(|this, _: &DisconnectRemote, _, cx| {
                this.disconnect_remote(cx);
            }))
            .on_action(cx.command(|this, _: &RefreshExplorer, _window, cx| {
                this.refresh_project(cx);
                this.walk_remote_files(true, cx);
            }))
            .on_action(
                cx.command(|this, _: &RenameEntry, window, cx| this.start_rename(window, cx)),
            )
            .on_action(cx.command(|this, _: &ShowLocalHistory, window, cx| {
                this.show_history_of_active_file(window, cx)
            }))
            .on_action(cx.command(|this, _: &RevealActiveFile, window, cx| {
                this.reveal_active_file(window, cx)
            }))
            .on_action(cx.command(|this, _: &ToggleExcludedFiles, _window, cx| {
                this.show_excluded_files = !this.show_excluded_files;
                cx.notify();
            }))
            .on_action(
                cx.command(|this, _: &DeleteEntry, window, cx| this.start_delete(window, cx)),
            )
            .on_action(cx.command(|this, _: &NewTab, _window, cx| {
                this.area
                    .pane
                    .update(cx, |pane, cx| pane.request_new_tab(cx))
            }))
            .on_action(
                cx.command(|this, _: &StartDebugging, window, cx| this.start_debugging(window, cx)),
            )
            .on_action(cx.command(|this, _: &StartDebuggingWith, window, cx| {
                this.start_debugging_with(window, cx)
            }))
            .on_action(cx.command(|this, _: &AttachToProcess, window, cx| {
                this.attach_to_process(window, cx)
            }))
            .on_action(cx.command(|this, _: &RefreshTests, _, cx| this.refresh_tests(cx)))
            .on_action(cx.command(|this, _: &RunTestsWithCoverage, _, cx| {
                this.run_tests_with_coverage(cx);
            }))
            .on_action(cx.command(|this, _: &ClearTestCoverage, _, cx| {
                this.clear_test_coverage(cx);
            }))
            .on_action(cx.command(|this, _: &WatchAllTests, _, cx| this.watch_all_tests(cx)))
            .on_action(cx.command(|this, _: &StopWatchingTests, _, cx| {
                this.stop_watching_tests(cx);
            }))
            .on_action(cx.command(|this, part: &OpenMainMenu, window, cx| {
                this.open_main_menu(&part.0, window, cx);
            }))
            .on_action(cx.command(|this, chosen: &ChooseRun, _, cx| {
                this.choose_run(chosen.0.clone(), cx);
            }))
            .on_action(cx.command(|this, _: &AddRunConfiguration, window, cx| {
                this.add_run_configuration(window, cx);
            }))
            .on_action(cx.command(|this, _: &OpenSettings, window, cx| {
                this.open_settings(window, cx);
            }))
            .on_action(cx.command(|this, _: &ExportSettings, window, cx| {
                this.export_settings(window, cx);
            }))
            .on_action(cx.command(|this, _: &ImportSettings, window, cx| {
                this.import_settings(window, cx);
            }))
            .on_action(cx.command(|this, _: &OpenKeyBindings, window, cx| {
                this.open_key_bindings(window, cx);
            }))
            .on_action(cx.command(|this, _: &OpenUserKeys, window, cx| {
                this.open_user_keys(window, cx);
            }))
            .on_action(cx.command(|this, _: &OpenUserSnippets, window, cx| {
                this.open_user_snippets(window, cx);
            }))
            .on_action(cx.command(|this, _: &OpenSettingsFile, window, cx| {
                this.open_settings_file(SettingsScope::User, window, cx);
            }))
            .on_action(cx.command(|this, _: &EditRunConfigurations, window, cx| {
                this.edit_run_configurations(window, cx);
            }))
            .map(|root| self.handle_usable_commands(root, window, cx))
            .map(|root| self.tab_drag_across_windows(root, cx))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(frame_background(&colors))
            .text_color(colors.text)
            .text_sm()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.drag_resize(event, window, cx);
                this.drag_in_window(event, window, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, window, cx| {
                    this.resizing = None;
                    this.end_drags(window, cx);
                }),
            )
            .child(self.render_title_bar(window, cx))
            .child(body)
            .child(status_bar)
            .children(self.render_notifications(cx))
            .children(self.render_palette_overlay(window, cx))
            .children(self.render_bottom_dock_menu(cx).filter(|_| !out))
            .children(self.render_header_menu(cx))
            .children(self.render_status_popup(window, cx))
            .children(self.render_ssh_question(window, cx))
            .children(self.render_nowhere(&self.focus_handle, window, cx))
            .children(
                self.breakpoint_menu
                    .as_ref()
                    .map(|(menu, _)| ContextMenu::overlay(menu, cx)),
            )
    }
}

/// A placeholder region: a filled box with its name centred. Content that does not fit is
/// clipped so a region never pushes its neighbours when the window gets small.
fn region(label: impl Into<SharedString>, background: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .bg(background)
        .child(label.into())
}

#[cfg(test)]
mod tests;
