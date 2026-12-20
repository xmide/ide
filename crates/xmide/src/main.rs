//! xmide binary: wiring only. It starts the GPUI application, registers actions and the
//! default keymap, and opens the main window.

mod platform;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use gpui::{
    App, Application, Bounds, Context, Menu, MenuItem, OsAction, Window, WindowBounds,
    WindowHandle, WindowOptions, actions, prelude::*, px, size,
};
use xm_actions::{ActionRegistry, Keymap};
use xm_icons::{Icon, IconAssets};
use xm_settings::SettingsRegistry;
use xm_workspace::{
    BottomPanelRegistry, DebugPanel, Explorer, OpenFolder, OpenProjectSettingsFile, OpenSettings,
    OpenSettingsFile, OutputPanel, Save, SearchPanel, SettingsScope, SidePanelRegistry,
    StatusAlignment, StatusBarRegistry, TerminalPanel, TestsPanel, ToggleBottomDock,
    ToggleCommandPalette, ToggleSecondarySideDock, ToggleSideDock, Workspace,
};

actions!(xmide, [Quit]);

/// Keys that work out of the box. User keymaps will be layered on top later.
fn default_keymap() -> Keymap {
    let keymap = Keymap::new()
        .bind("cmd-q", "app.quit")
        .bind("cmd-b", "workspace.toggle_side_dock")
        .bind("cmd-alt-b", "workspace.toggle_secondary_side_dock")
        .bind("cmd-j", "workspace.toggle_bottom_dock")
        .bind("ctrl-shift-`", "workspace.new_terminal")
        .bind("cmd-shift-p", "workspace.toggle_command_palette")
        .bind("cmd-shift-o", "workspace.go_to_file")
        .bind_in(
            Explorer::KEY_CONTEXT,
            "cmd-backspace",
            "workspace.delete_entry",
        )
        .bind("cmd-shift-f", "workspace.find_in_files")
        .bind("cmd-shift-h", "workspace.replace_in_files")
        .bind("f4", "workspace.next_search_result")
        .bind("shift-f4", "workspace.previous_search_result")
        .bind("cmd-o", "workspace.open_folder")
        .bind("cmd-n", "workspace.new_tab")
        .bind("cmd-,", "workspace.open_settings")
        .bind("cmd-s", "workspace.save")
        .bind("shift-alt-f", "workspace.format_document")
        .bind("f9", "workspace.toggle_breakpoint")
        .bind("cmd-f8", "workspace.toggle_breakpoint")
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
    xm_editor::bind_default_keys(keymap)
}

/// Registers every built-in action and installs the default keymap.
fn init_actions(cx: &mut App) {
    let mut registry = ActionRegistry::new();
    registry
        .register("app.quit", "Quit xmide", Quit)
        .and_then(|()| xm_workspace::register_actions(&mut registry))
        .and_then(|()| xm_editor::register_actions(&mut registry))
        .and_then(|()| xm_theme::register_actions(&mut registry))
        .and_then(|()| xm_plugins::register_actions(&mut registry))
        .expect("built-in action ids are unique");
    let keymap = default_keymap();
    keymap
        .install(&registry, cx)
        .expect("the default keymap is valid");
    cx.set_global(registry);
    cx.set_global(keymap);

    // Not `cx.quit()`: the workspace first asks about unsaved changes.
    cx.on_action(|_: &Quit, cx| xm_workspace::quit(cx));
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

    // Code in Markdown, in a hover or a plugin's view, has the languages files have.
    xm_workspace::colour_code_blocks(cx);
}

/// Registers the settings of the core and reads the user's file.
fn init_settings(cx: &mut App) {
    let mut registry = SettingsRegistry::default();
    xm_editor::register_settings(&mut registry).expect("built-in settings are right");
    xm_workspace::init_settings(registry, xm_workspace::user_settings_file(), cx);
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
    panels.set_buttons(TestsPanel::ID, TestsPanel::buttons());
    panels.set_buttons(DebugPanel::ID, DebugPanel::buttons());
    cx.set_global(panels);

    // Not set: plugins that loaded first may have put theirs there.
    let bottom = cx.default_global::<BottomPanelRegistry>();
    bottom
        .register(OutputPanel::ID, "Output", Icon::Logs, OutputPanel::build())
        .and_then(|()| {
            bottom.register(
                TerminalPanel::ID,
                "Terminal",
                Icon::Terminal,
                TerminalPanel::build(),
            )
        })
        .expect("built-in panel ids are unique");
    bottom.set_focus(TerminalPanel::ID, TerminalPanel::focus());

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
/// unless it looks like an option.
fn folder_argument() -> Option<PathBuf> {
    let argument = std::env::args_os().nth(1)?;
    (!argument.to_string_lossy().starts_with('-')).then(|| PathBuf::from(argument))
}

fn open_main_window(cx: &mut App) -> WindowHandle<Workspace> {
    let bounds = Bounds::centered(None, size(px(1200.0), px(800.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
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

/// The menu with the application's name, where macOS has the settings.
fn application_menu() -> Menu {
    Menu {
        name: "xmide".into(),
        items: vec![
            MenuItem::action("Settings...", OpenSettings),
            MenuItem::action("Open Settings File", OpenSettingsFile),
            MenuItem::action("Open Project Settings File", OpenProjectSettingsFile),
            MenuItem::separator(),
            MenuItem::action("Quit xmide", Quit),
        ],
    }
}

fn main() {
    let application = Application::new().with_assets(IconAssets);
    application.on_reopen(reopen);
    application.run(|cx: &mut App| {
        platform::set_app_icon();
        xm_theme::init(cx);
        init_settings(cx);
        init_actions(cx);
        init_contributions(cx);
        // What is open in a folder is remembered here, to open it again with the folder.
        if let Some(sessions) = xm_workspace::SessionStore::of_user() {
            cx.set_global(sessions);
        }
        cx.set_menus(vec![
            application_menu(),
            Menu {
                name: "File".into(),
                items: vec![
                    MenuItem::action("Open Folder...", OpenFolder),
                    MenuItem::separator(),
                    MenuItem::action("Save", Save),
                ],
            },
            // The `OsAction` tells macOS which standard command an item is, so the same items
            // also work in the system's own text fields (an open or save dialog).
            Menu {
                name: "Edit".into(),
                items: vec![
                    MenuItem::os_action("Undo", xm_editor::Undo, OsAction::Undo),
                    MenuItem::os_action("Redo", xm_editor::Redo, OsAction::Redo),
                    MenuItem::separator(),
                    MenuItem::os_action("Cut", xm_editor::Cut, OsAction::Cut),
                    MenuItem::os_action("Copy", xm_editor::Copy, OsAction::Copy),
                    MenuItem::os_action("Paste", xm_editor::Paste, OsAction::Paste),
                    MenuItem::separator(),
                    MenuItem::os_action("Select All", xm_editor::SelectAll, OsAction::SelectAll),
                ],
            },
            Menu {
                name: "View".into(),
                items: vec![
                    MenuItem::action("Command Palette...", ToggleCommandPalette),
                    MenuItem::separator(),
                    MenuItem::action("Toggle Side Bar", ToggleSideDock),
                    MenuItem::action("Toggle Secondary Side Bar", ToggleSecondarySideDock),
                    MenuItem::action("Toggle Panel", ToggleBottomDock),
                    MenuItem::separator(),
                    MenuItem::action("Toggle Light/Dark Theme", xm_theme::ToggleTheme),
                ],
            },
        ]);

        let window = open_main_window(cx);
        if let Some(folder) = folder_argument() {
            window
                .update(cx, |workspace, window, cx| {
                    if let Err(error) = workspace.open_folder(&folder, window, cx) {
                        eprintln!("xmide: cannot open {}: {error}", folder.display());
                    }
                })
                .expect("the main window was just opened");
        }
        // After the window: plugins load in the background and must not delay it.
        xm_plugins::init(cx);
        cx.activate(true);
    });
}
