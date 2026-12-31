//! xmide binary: wiring only. It starts the GPUI application, registers actions and the
//! default keymap, and opens the main window.

mod menus;
mod platform;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::Instant;

use gpui::{
    App, Application, Bounds, Context, Window, WindowBounds, WindowHandle, WindowOptions, actions,
    point, prelude::*, px, size,
};
use xm_actions::{ActionRegistry, Keymap};
use xm_icons::{Icon, IconAssets};
use xm_settings::SettingsRegistry;
use xm_workspace::{
    AgentsPanel, BottomPanelRegistry, CallHierarchyPanel, DebugPanel, Explorer, OpenRecent,
    OpenSettings, OpenSettingsFile, OutlinePanel, OutputPanel, ProblemsPanel, RecentFolder,
    ReferencesPanel, SearchPanel, SecondarySidePanelRegistry, SettingsScope, SidePanelRegistry,
    SourceControlPanel, StatusAlignment, StatusBarRegistry, TerminalPanel, TestsPanel,
    ThemeChoices, Workspace,
};

actions!(
    xmide,
    [About, NewWindow, OpenRepository, Quit, ReportProblem]
);

/// Where the code of xmide is, and a new report of a problem.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const NEW_REPORT: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new");

/// Keys that work out of the box. Those of the user are laid over them: see `init_user_keys`.
fn default_keymap() -> Keymap {
    let keymap = Keymap::new()
        .bind("cmd-q", "app.quit")
        .bind("cmd-b", "workspace.toggle_side_dock")
        .bind("cmd-alt-b", "workspace.toggle_secondary_side_dock")
        .bind("cmd-j", "workspace.toggle_bottom_dock")
        .bind("ctrl-shift-`", "workspace.new_terminal")
        .bind("cmd-shift-p", "workspace.toggle_command_palette")
        .bind("cmd-shift-o", "workspace.go_to_file")
        .bind("ctrl-g", "workspace.go_to_line")
        .bind("cmd-p", "workspace.search_everywhere")
        .bind("ctrl--", "workspace.go_back")
        .bind("ctrl-shift--", "workspace.go_forward")
        .bind_in(
            Explorer::KEY_CONTEXT,
            "cmd-backspace",
            "workspace.delete_entry",
        )
        .bind_in(
            SourceControlPanel::MESSAGE_KEY_CONTEXT,
            "cmd-enter",
            "workspace.run_main_message_action",
        )
        .bind("cmd-shift-f", "workspace.find_in_files")
        .bind("cmd-shift-h", "workspace.replace_in_files")
        .bind("f4", "workspace.next_search_result")
        .bind("shift-f4", "workspace.previous_search_result")
        .bind("f8", "workspace.next_problem")
        .bind("shift-f8", "workspace.previous_problem")
        .bind("cmd-o", "workspace.open_file")
        .bind("cmd-k cmd-o", "workspace.open_folder")
        .bind("cmd-n", "workspace.new_tab")
        .bind("cmd-shift-n", "app.new_window")
        .bind("cmd-shift-w", "workspace.close_window")
        .bind("cmd-k f", "workspace.close_folder")
        .bind("cmd-k d", "workspace.compare_with_saved")
        .bind("alt-f5", "workspace.next_change")
        .bind("alt-shift-f5", "workspace.previous_change")
        .bind("alt-f6", "workspace.next_changed_file")
        .bind("alt-shift-f6", "workspace.previous_changed_file")
        .bind("cmd-m", "workspace.minimise")
        .bind("cmd-,", "workspace.open_settings")
        .bind("cmd-k cmd-s", "workspace.open_key_bindings")
        .bind("cmd-s", "workspace.save")
        .bind("cmd-shift-s", "workspace.save_as")
        .bind("cmd-alt-s", "workspace.save_all")
        .bind("shift-alt-f", "workspace.format_document")
        .bind("ctrl-shift-r", "workspace.refactor")
        .bind("shift-alt-o", "workspace.organize_imports")
        .bind("cmd-f8", "workspace.toggle_breakpoint")
        .bind("f9", "workspace.toggle_breakpoint")
        .bind("f5", "workspace.start_debugging")
        .bind("shift-f5", "workspace.stop_debugging")
        .bind("ctrl-f5", "workspace.run_last")
        .bind("ctrl-shift-f5", "workspace.stop_run")
        .bind("f6", "workspace.debug_pause")
        .bind("f10", "workspace.debug_step_over")
        .bind("f11", "workspace.debug_step_into")
        .bind("shift-f11", "workspace.debug_step_out")
        .bind("cmd-w", "workspace.close_active_tab")
        .bind("ctrl-tab", "workspace.activate_next_tab")
        .bind("ctrl-shift-tab", "workspace.activate_previous_tab")
        .bind("cmd-\\", "workspace.split_right")
        .bind("cmd-k cmd-\\", "workspace.split_down")
        .bind("cmd-k cmd-right", "workspace.focus_next_pane")
        .bind("cmd-k cmd-left", "workspace.focus_previous_pane")
        .bind("ctrl-cmd-right", "workspace.move_tab_to_next_pane")
        // Outside a text editor too: a custom editor working on a file's text has no key
        // context of its own, and the workspace takes these for it.
        .bind("cmd-z", "editor.undo")
        .bind("cmd-shift-z", "editor.redo");
    let (agents, prompt) = (AgentsPanel::KEY_CONTEXT, AgentsPanel::PROMPT_KEY_CONTEXT);
    // After those of the editor, as its box is one: the last on the same keys wins.
    xm_editor::bind_default_keys(keymap)
        .bind("ctrl-cmd-i", "workspace.show_agents")
        .bind("cmd-alt-a", "workspace.answer_question")
        // While the keyboard is in the panel, whose chats are its tabs. With one chat the last two
        // are for the tabs of the editor, as elsewhere.
        .bind_in(agents, "cmd-n", "workspace.new_agent_chat")
        .bind_in(agents, "ctrl-tab", "workspace.next_agent_chat")
        .bind_in(agents, "ctrl-shift-tab", "workspace.previous_agent_chat")
        .bind_in(prompt, "enter", "workspace.send_prompt")
        .bind_in(prompt, "shift-enter", "editor.newline")
        .bind_in(prompt, "cmd-.", "workspace.change_agent_options")
}

/// Registers every built-in action and installs the default keymap.
fn init_actions(cx: &mut App) {
    let mut registry = ActionRegistry::new();
    registry
        .register("app.quit", "Quit xmide", Quit)
        .and_then(|()| registry.register("app.about", "About xmide", About))
        .and_then(|()| registry.register("app.new_window", "New Window", NewWindow))
        .and_then(|()| registry.register("app.open_repository", "xmide Repository", OpenRepository))
        .and_then(|()| registry.register("app.report_problem", "Report a Problem", ReportProblem))
        .and_then(|()| platform::register_actions(&mut registry))
        .and_then(|()| xm_workspace::register_actions(&mut registry))
        .and_then(|()| xm_editor::register_actions(&mut registry))
        .and_then(|()| xm_theme::register_actions(&mut registry))
        .and_then(|()| xm_plugins::register_actions(&mut registry))
        .expect("built-in action ids are unique");
    let keymap = platform::bind_keys(default_keymap());
    keymap
        .install(&registry, cx)
        .expect("the default keymap is valid");
    cx.set_global(registry);
    cx.set_global(keymap);

    // Not `cx.quit()`: the workspace first asks about unsaved changes.
    cx.on_action(|_: &Quit, cx| xm_workspace::quit(cx));
    // No ssh nor socket of a connection to another machine outlives the IDE; before they
    // go, what edits held on those machines is gone, and what ran there. In a future, which
    // comes after all that is told that the IDE quits: that is what ends the programs.
    cx.on_app_quit(|_| async {
        let started = Instant::now();
        xm_workspace::finish_giving_up(xm_process::QUIT_TIMEOUT);
        let left = xm_process::QUIT_TIMEOUT.saturating_sub(started.elapsed());
        if !xm_process::finish_ending(left) {
            eprintln!("xmide: what ran on another machine may still run: it did not answer");
        }
        xm_ssh::close_all();
    })
    .detach();
    cx.on_action(|_: &About, cx| platform::show_about(env!("CARGO_PKG_VERSION"), cx));
    cx.on_action(|_: &OpenRepository, cx| cx.open_url(REPOSITORY));
    cx.on_action(|_: &ReportProblem, cx| cx.open_url(NEW_REPORT));
    platform::handle_actions(cx);
    // What is of this machine and was asked for in a window that works on another.
    xm_workspace::LocalWindows::set(
        |paths, cx| {
            let window = open_main_window(cx);
            let opened = window.update(cx, |workspace, window, cx| {
                for path in &paths {
                    match path.is_dir() {
                        true => drop(workspace.open_folder(path, window, cx)),
                        false => workspace.open_file(path, window, cx),
                    }
                }
            });
            if opened.is_ok() {
                cx.activate(true);
            }
        },
        cx,
    );
    xm_workspace::NewWindows::set(
        |cx| {
            let window = open_main_window(cx);
            cx.activate(true);
            Some(window)
        },
        cx,
    );
    // Later: the active window, which the new one goes beside, is handling the action now.
    cx.on_action(|_: &NewWindow, cx| {
        cx.defer(|cx| {
            open_main_window(cx);
            cx.activate(true);
        });
    });
    // A window handles these itself; they come here when there is none.
    cx.on_action(|_: &OpenSettings, cx| {
        in_a_window(cx, |workspace, window, cx| {
            workspace.open_settings(window, cx)
        });
    });
    cx.on_action(|_: &OpenSettingsFile, cx| {
        in_a_window(cx, |workspace, window, cx| {
            workspace.open_settings_file(SettingsScope::User, window, cx);
        });
    });

    cx.on_action(|recent: &OpenRecent, cx| {
        let folder = recent.0.clone();
        in_a_window(cx, move |workspace, window, cx| {
            workspace.open_recent(&folder, window, cx);
        });
    });

    // Code in Markdown, in a hover or a plugin's view, has the languages files have.
    xm_workspace::colour_code_blocks(cx);
}

/// Registers the settings of the core and reads the user's file.
fn init_settings(cx: &mut App) {
    let mut registry = SettingsRegistry::default();
    xm_editor::register_settings(&mut registry)
        .and_then(|()| xm_workspace::register_terminal_settings(&mut registry))
        .and_then(|()| xm_workspace::register_theme_settings(&mut registry))
        .and_then(|()| xm_workspace::register_exclude_settings(&mut registry))
        .and_then(|()| xm_workspace::register_container_settings(&mut registry))
        .and_then(|()| xm_workspace::register_auto_save_settings(&mut registry))
        .and_then(|()| xm_workspace::register_agent_settings(&mut registry))
        .and_then(|()| xm_workspace::register_breadcrumb_settings(&mut registry))
        .and_then(|()| xm_workspace::register_file_move_settings(&mut registry))
        .and_then(|()| xm_workspace::register_file_nesting_settings(&mut registry))
        .and_then(|()| xm_workspace::register_problem_settings(&mut registry))
        .and_then(|()| xm_workspace::register_rail_settings(&mut registry))
        .and_then(|()| xm_workspace::register_source_control_settings(&mut registry))
        .and_then(|()| xm_workspace::register_local_history_settings(&mut registry))
        .and_then(|()| xm_workspace::register_debug_settings(&mut registry))
        .and_then(|()| xm_workspace::register_suggestion_settings(&mut registry))
        .and_then(|()| xm_workspace::register_editor_association_settings(&mut registry))
        .expect("built-in settings are right");
    let file = xm_workspace::user_settings_file();
    let beside = |name| file.as_ref().map(|file| file.with_file_name(name));
    let (themes, icon_themes) = (beside("themes"), beside("icon-themes"));
    xm_workspace::init_settings(registry, file, cx);
    xm_workspace::init_themes(themes, cx);
    xm_workspace::init_icon_themes(icon_themes, cx);
}

/// Registers what the shell shows before any plugin exists.
fn init_contributions(cx: &mut App) {
    let mut panels = SidePanelRegistry::default();
    panels
        .register(Explorer::ID, "Explorer", Icon::Files, Explorer::build())
        .and_then(|()| {
            panels.register(
                SearchPanel::ID,
                "Search",
                Icon::Search,
                SearchPanel::build(),
            )
        })
        .and_then(|()| {
            panels.register(
                SourceControlPanel::ID,
                "Changes",
                Icon::GitBranch,
                SourceControlPanel::build(),
            )
        })
        .and_then(|()| panels.register(DebugPanel::ID, "Debug", Icon::Bug, DebugPanel::build()))
        .and_then(|()| {
            panels.register(
                TestsPanel::ID,
                "Tests",
                Icon::FlaskConical,
                TestsPanel::build(),
            )
        })
        .expect("built-in panel ids are unique");
    panels.set_buttons(Explorer::ID, Explorer::buttons());
    panels.set_buttons(SearchPanel::ID, SearchPanel::buttons());
    panels.set_buttons(SourceControlPanel::ID, SourceControlPanel::buttons());
    panels.set_buttons(TestsPanel::ID, TestsPanel::buttons());
    panels.set_buttons(DebugPanel::ID, DebugPanel::buttons());
    cx.set_global(panels);

    // Not set: plugins that loaded first may have put theirs there.
    let bottom = cx.default_global::<BottomPanelRegistry>();
    bottom
        .register(
            ProblemsPanel::ID,
            "Problems",
            Icon::TriangleAlert,
            ProblemsPanel::build(),
        )
        .and_then(|()| bottom.register(OutputPanel::ID, "Output", Icon::Logs, OutputPanel::build()))
        .and_then(|()| {
            bottom.register(
                TerminalPanel::ID,
                "Terminal",
                Icon::Terminal,
                TerminalPanel::build(),
            )
        })
        .and_then(|()| {
            bottom.register(
                ReferencesPanel::ID,
                "References",
                Icon::Search,
                ReferencesPanel::build(),
            )
        })
        .and_then(|()| {
            bottom.register(
                CallHierarchyPanel::ID,
                "Hierarchy",
                Icon::GitBranch,
                CallHierarchyPanel::build(),
            )
        })
        .expect("built-in panel ids are unique");
    bottom.set_focus(ProblemsPanel::ID, ProblemsPanel::focus());
    bottom.set_focus(ReferencesPanel::ID, ReferencesPanel::focus());
    bottom.set_focus(CallHierarchyPanel::ID, CallHierarchyPanel::focus());
    bottom.set_focus(TerminalPanel::ID, TerminalPanel::focus());

    // Not set either: beside the code, with what plugins put there.
    let secondary = cx.default_global::<SecondarySidePanelRegistry>();
    secondary
        .register(
            OutlinePanel::ID,
            "Outline",
            Icon::Logs,
            OutlinePanel::build(),
        )
        .and_then(|()| {
            secondary.register(
                AgentsPanel::ID,
                "Agents",
                Icon::Terminal,
                AgentsPanel::build(),
            )
        })
        .expect("built-in panel ids are unique");
    secondary.set_focus(OutlinePanel::ID, OutlinePanel::focus());
    secondary.set_focus(AgentsPanel::ID, AgentsPanel::focus());

    let mut status_bar = StatusBarRegistry::default();
    let version = format!("xmide {}", env!("CARGO_PKG_VERSION"));
    let platform = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    status_bar
        .register("app.version", version, StatusAlignment::Left)
        .and_then(|()| status_bar.register("app.platform", platform, StatusAlignment::Right))
        .expect("built-in status item ids are unique");
    cx.set_global(status_bar);
}

/// The folder to open at startup: the first command-line argument (`xmide path/to/folder`),
/// unless it looks like an option. One of another machine is `xmide ssh://host/path` or
/// `xmide container://name/path`, or `xmide ftps://user@host/path`
/// (`xm_workspace::remote_folder_argument`).
fn folder_argument() -> Option<RecentFolder> {
    let argument = std::env::args_os().nth(1)?;
    let text = argument.to_string_lossy();
    if text.starts_with('-') {
        return None;
    }
    let remote = xm_workspace::remote_folder_argument(&text);
    Some(remote.unwrap_or_else(|| PathBuf::from(&argument).into()))
}

/// Opens a window without a folder: where the window used last was, or in the middle of the
/// screen the first time; with a window open, a little below and to the right of the active
/// one, for both to be seen.
fn open_main_window(cx: &mut App) -> WindowHandle<Workspace> {
    let active = cx.active_window();
    let active = active.and_then(|it| it.update(cx, |_, window, _| window.bounds()).ok());
    let (bounds, display_id) = match active {
        Some(active) => {
            let bounds = Bounds::new(active.origin + point(px(28.0), px(28.0)), active.size);
            (WindowBounds::Windowed(bounds), None)
        }
        None => xm_workspace::saved_window_place(cx).unwrap_or_else(|| {
            let bounds = Bounds::centered(None, size(px(1200.0), px(800.0)), cx);
            (WindowBounds::Windowed(bounds), None)
        }),
    };
    let options = WindowOptions {
        window_bounds: Some(bounds),
        display_id,
        titlebar: Some(xm_workspace::title_bar_options("xmide")),
        window_min_size: Some(size(px(480.0), px(320.0))),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        cx.new(|cx| Workspace::new(window, cx))
    })
    .expect("failed to open the main window")
}

/// The application was opened again while running, as by a click on its Dock icon. Closing
/// the last window leaves it running, so there may be none to show.
fn reopen(cx: &mut App) {
    match cx.windows().first() {
        // A minimised window: macOS does not count it as open.
        Some(window) => {
            // Fails only for a window that is closing, which needs no showing.
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => {
            open_main_window(cx);
        }
    }
    cx.activate(true);
}

/// Shows a window, opened if there is none, and does `act` in it.
fn in_a_window(
    cx: &mut App,
    act: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) {
    // Later: a window that is handling the action now cannot be updated.
    cx.defer(|cx| {
        reopen(cx);
        let mut windows = cx.windows().into_iter();
        if let Some(window) = windows.find_map(|window| window.downcast::<Workspace>()) {
            // Fails only for a window that is closing.
            let _ = window.update(cx, act);
        }
    });
}

/// The menu bar, with the folders opened last and the themes: set again whenever they change.
fn set_menus(cx: &mut App) {
    let themes = cx.try_global::<ThemeChoices>().cloned().unwrap_or_default();
    let recent = xm_workspace::RecentFolders::folders(cx);
    cx.set_menus(menus::menus(recent, &themes));
    platform::check(&menus::in_use(&themes));
}

fn main() {
    // Started by an agent for the tools of xmide, or by ssh or git to ask something for it: not the
    // IDE this time.
    if let Some(code) = xm_process::carry::run().or_else(xm_process::ask::answer) {
        std::process::exit(code);
    }
    // Folders are watched for changes, and from the Dock there may be too few files for it.
    xm_process::raise_open_files();
    let application = Application::new().with_assets(IconAssets);
    application.on_reopen(reopen);
    application.run(|cx: &mut App| {
        platform::set_app_icon();
        xm_theme::init(cx);
        init_settings(cx);
        init_actions(cx);
        let settings = xm_workspace::user_settings_file();
        let keys = settings.map(|file| file.with_file_name(xm_workspace::USER_KEYS_FILE));
        xm_workspace::init_user_keys(keys, cx);
        init_contributions(cx);
        // The folders of the user where agents have their roles.
        if let Some(home) = std::env::home_dir() {
            let variable = |name: &str| std::env::var_os(name);
            let surroundings = xm_workspace::AgentSurroundings { home, variable };
            let agents = xm_workspace::Agents::global(cx);
            agents.update(cx, |it, _| it.set_surroundings(surroundings));
        }
        // Nothing is asked before a chat with an agent is opened.
        let client = xm_workspace::HttpClient::default();
        xm_workspace::Agents::global(cx).update(cx, |it, _| it.ask_for_updates(client));
        // What some agents start for the tools is this program: where it is now, as on Linux the
        // system gives another path once a build took its place.
        match std::env::current_exe() {
            Ok(program) => xm_workspace::lend_tools_by_program(&program, cx),
            Err(error) => eprintln!("xmide: some agents have no tools: {error}"),
        }
        // What is open in a folder is remembered here, to open it again with the folder.
        if let Some(sessions) = xm_workspace::SessionStore::of_user() {
            cx.set_global(sessions);
        }
        // What files had before is kept here.
        if let Some(history) = xm_workspace::LocalHistory::of_user(cx) {
            cx.set_global(history);
        }
        // Secrets, as the token of a connector, are in the keychain of the system and nowhere else.
        xm_workspace::Secrets::use_system(cx);
        // The certificates of FTP servers that the user accepted are remembered here.
        if let Some(certificates) = xm_workspace::FtpCertificates::of_user() {
            cx.set_global(certificates);
        }
        xm_workspace::RecentFolders::init(cx);
        set_menus(cx);
        cx.observe_global::<xm_workspace::RecentFolders>(set_menus)
            .detach();
        cx.observe_global::<ThemeChoices>(set_menus).detach();
        // The menu bar has the keys of its commands.
        cx.observe_global::<Keymap>(set_menus).detach();

        let window = open_main_window(cx);
        if let Some(folder) = folder_argument() {
            window
                .update(cx, |workspace, window, cx| {
                    // Of another machine: connected to first, and the window says how it went.
                    if !folder.is_local() {
                        return workspace.open_recent(&folder, window, cx);
                    }
                    let folder = &folder.folder;
                    if let Err(error) = workspace.open_folder(folder, window, cx) {
                        eprintln!("xmide: cannot open {}: {error}", folder.display());
                    }
                })
                .expect("the main window was just opened");
        }
        xm_workspace::close_left_connections(cx);
        // After the window: plugins load in the background and must not delay it.
        xm_plugins::init(cx);
        cx.activate(true);
    });
}
