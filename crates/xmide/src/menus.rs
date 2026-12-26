//! The menus of the application: the menu bar of macOS. Elsewhere GPUI only keeps them, for the
//! window's own main menu button (TASK-97) to read with `App::get_menus`.
//!
//! An item is a command of the action registry. Its shortcut is the one of the keymap, and it
//! is disabled while nothing handles it: see `commands.rs` in `xm_workspace`.

use gpui::{Action, Menu, MenuItem, OsAction, SharedString};
use xm_editor::*;
use xm_plugins::{InstallFromFolder, ReloadPlugins};
use xm_theme::ToggleTheme;
use xm_workspace::*;

use crate::{About, NewWindow, OpenRepository, Quit, ReportProblem, platform};

/// Every menu, in the order of the menu bar. `recent` are the folders opened last, and
/// `themes` those that can be chosen.
pub fn menus(recent: &[RecentFolder], themes: &ThemeChoices) -> Vec<Menu> {
    vec![
        application(),
        file(recent),
        edit(),
        selection(),
        view(themes),
        go(),
        run(),
        menu(
            "Terminal",
            vec![MenuItem::action("New Terminal", NewTerminal)],
        ),
        window(),
        help(),
    ]
}

fn menu(name: &'static str, items: Vec<MenuItem>) -> Menu {
    Menu {
        name: name.into(),
        items,
    }
}

/// The menu with the application's name, where macOS has the settings.
fn application() -> Menu {
    let plugins = vec![
        MenuItem::action("Install from Folder...", InstallFromFolder),
        MenuItem::action("Reload Plugins", ReloadPlugins),
    ];
    let mut items = vec![
        MenuItem::action("About xmide", About),
        MenuItem::separator(),
        MenuItem::action("Settings...", OpenSettings),
        MenuItem::action("Open Settings File", OpenSettingsFile),
        MenuItem::action("Open Project Settings File", OpenProjectSettingsFile),
        MenuItem::action("Open Key Bindings", OpenKeyBindings),
        MenuItem::action("Open Key Bindings File", OpenUserKeys),
        MenuItem::action("Export Settings...", ExportSettings),
        MenuItem::action("Import Settings...", ImportSettings),
        MenuItem::separator(),
        MenuItem::action("Agents", OpenAgents),
        MenuItem::submenu(menu("Plugins", plugins)),
        MenuItem::separator(),
    ];
    items.extend(platform::application_items());
    items.push(MenuItem::action("Quit xmide", Quit));
    menu("xmide", items)
}

fn file(recent: &[RecentFolder]) -> Menu {
    let folder =
        |folder: &RecentFolder| MenuItem::action(recent_label(folder), OpenRecent(folder.clone()));
    let mut open_recent: Vec<_> = recent.iter().map(folder).collect();
    if !recent.is_empty() {
        open_recent.push(MenuItem::separator());
    }
    open_recent.push(MenuItem::action("Clear Recent", ClearRecent));
    let items = vec![
        MenuItem::action("New File", NewTab),
        MenuItem::action("New Window", NewWindow),
        MenuItem::action("New File in Folder...", NewFile),
        MenuItem::action("New Folder...", NewFolder),
        MenuItem::separator(),
        MenuItem::action("Open File...", OpenFile),
        MenuItem::action("Open Folder...", OpenFolder),
        MenuItem::action("Add Folder to Project...", AddFolder),
        MenuItem::action("Open Remote Folder...", OpenRemoteFolder),
        MenuItem::action("Open Folder in Container...", OpenContainerFolder),
        MenuItem::action("Open FTP Folder...", OpenFtpFolder),
        MenuItem::submenu(menu("Open Recent", open_recent)),
        MenuItem::action("Reopen With...", ReopenWith),
        MenuItem::separator(),
        MenuItem::action("Save", Save),
        MenuItem::action("Save As...", SaveAs),
        MenuItem::action("Save All", SaveAll),
        MenuItem::action("Compare with Saved", CompareWithSaved),
        MenuItem::separator(),
        MenuItem::action("Close Tab", CloseActiveTab),
        MenuItem::action("Close Folder", CloseFolder),
        MenuItem::action("Close Window", CloseWindow),
    ];
    menu("File", items)
}

/// The `OsAction` tells macOS which standard command an item is, so the same items also work in
/// the system's own text fields (an open or save dialog).
fn edit() -> Menu {
    let items = vec![
        MenuItem::os_action("Undo", Undo, OsAction::Undo),
        MenuItem::os_action("Redo", Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action("Cut", Cut, OsAction::Cut),
        MenuItem::os_action("Copy", Copy, OsAction::Copy),
        MenuItem::os_action("Paste", Paste, OsAction::Paste),
        MenuItem::separator(),
        MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        MenuItem::separator(),
        MenuItem::action("Find", Find),
        MenuItem::action("Replace", Replace),
        MenuItem::separator(),
        MenuItem::action("Find in Files", FindInFiles),
        MenuItem::action("Replace in Files", ReplaceInFiles),
        MenuItem::separator(),
        MenuItem::action("Toggle Line Comment", ToggleLineComment),
        MenuItem::action("Toggle Block Comment", ToggleBlockComment),
        MenuItem::separator(),
        MenuItem::action("Rename Symbol", RenameSymbol),
        MenuItem::action("Code Actions...", CodeActions),
        MenuItem::action("Refactor...", Refactor),
        MenuItem::action("Format Document", FormatDocument),
        MenuItem::action("Organize Imports", OrganizeImports),
        MenuItem::action("Source Action...", SourceAction),
    ];
    menu("Edit", items)
}

fn selection() -> Menu {
    let items = vec![
        MenuItem::action("Select Word Left", SelectWordLeft),
        MenuItem::action("Select Word Right", SelectWordRight),
        MenuItem::action("Select to Line Start", SelectToLineStart),
        MenuItem::action("Select to Line End", SelectToLineEnd),
        MenuItem::action("Select to Top", SelectToBufferStart),
        MenuItem::action("Select to Bottom", SelectToBufferEnd),
        MenuItem::separator(),
        MenuItem::action("Add Cursor Above", AddCursorAbove),
        MenuItem::action("Add Cursor Below", AddCursorBelow),
        MenuItem::separator(),
        MenuItem::action("Select Next Occurrence", SelectNextOccurrence),
        MenuItem::action("Select All Occurrences", SelectAllOccurrences),
    ];
    menu("Selection", items)
}

/// The themes of one sort, the built-in ones first. The one in use is marked by
/// `platform::check`, as GPUI has no mark for an item.
fn theme_items<A: Action>(list: &ThemeList, choose: fn(SharedString) -> A) -> Vec<MenuItem> {
    let item = |name: &SharedString| MenuItem::action(name.clone(), choose(name.clone()));
    let mut items: Vec<_> = list.built_in.iter().map(item).collect();
    if !list.of_user.is_empty() {
        items.push(MenuItem::separator());
        items.extend(list.of_user.iter().map(item));
    }
    items
}

/// Where the items of the themes in use are: the menu, the submenu and the item.
pub fn in_use(themes: &ThemeChoices) -> [[&str; 3]; 2] {
    [
        ["View", "Theme", &themes.colors.in_use],
        ["View", "Icon Theme", &themes.icons.in_use],
    ]
}

fn view(themes: &ThemeChoices) -> Menu {
    let items = vec![
        MenuItem::action("Command Palette...", ToggleCommandPalette),
        MenuItem::separator(),
        MenuItem::action("Toggle Side Bar", ToggleSideDock),
        MenuItem::action("Toggle Secondary Side Bar", ToggleSecondarySideDock),
        MenuItem::action("Toggle Panel", ToggleBottomDock),
        MenuItem::action("Show Outline", ShowOutline),
        MenuItem::action("Show Agents", ShowAgents),
        MenuItem::action("Toggle Word Wrap", ToggleWordWrap),
        MenuItem::separator(),
        MenuItem::action("Split Right", SplitRight),
        MenuItem::action("Split Down", SplitDown),
        MenuItem::separator(),
        MenuItem::action("Toggle Light/Dark Theme", ToggleTheme),
        MenuItem::submenu(menu("Theme", {
            let mut items = theme_items(&themes.colors, ChooseTheme);
            items.push(MenuItem::separator());
            items.push(MenuItem::action(
                "Create Theme from Current...",
                CreateTheme,
            ));
            items
        })),
        MenuItem::submenu(menu(
            "Icon Theme",
            theme_items(&themes.icons, ChooseIconTheme),
        )),
    ];
    menu("View", items)
}

fn go() -> Menu {
    let items = vec![
        MenuItem::action("Go to File...", GoToFile),
        MenuItem::action("Go to Line...", GoToLine),
        MenuItem::action("Go to Definition", GoToDefinition),
        MenuItem::action("Go to Type Definition", GoToTypeDefinition),
        MenuItem::action("Go to Implementations", GoToImplementation),
        MenuItem::action("Show Call Hierarchy", ShowCallHierarchy),
        MenuItem::action("Show Type Hierarchy", ShowTypeHierarchy),
        MenuItem::action("Go to Bracket", GoToBracket),
        MenuItem::separator(),
        MenuItem::action("Next Search Result", NextSearchResult),
        MenuItem::action("Previous Search Result", PreviousSearchResult),
        MenuItem::separator(),
        MenuItem::action("Next Problem", NextProblem),
        MenuItem::action("Previous Problem", PreviousProblem),
        MenuItem::action("Next Conflict", NextConflict),
        MenuItem::action("Previous Conflict", PreviousConflict),
        MenuItem::separator(),
        MenuItem::action("Next Tab", ActivateNextTab),
        MenuItem::action("Previous Tab", ActivatePreviousTab),
        MenuItem::separator(),
        MenuItem::action("Focus Next Pane", FocusNextPane),
        MenuItem::action("Focus Previous Pane", FocusPreviousPane),
        MenuItem::action("Move Tab to Next Pane", MoveTabToNextPane),
        MenuItem::action("Move Tab to New Window", MoveTabToNewWindow),
    ];
    menu("Go", items)
}

fn run() -> Menu {
    let breakpoint = vec![
        MenuItem::action("Edit Condition...", EditBreakpointCondition),
        MenuItem::action("Edit Hit Count...", EditBreakpointHitCount),
        MenuItem::action("Edit Log Message...", EditBreakpointLogMessage),
    ];
    let items = vec![
        MenuItem::action("Run Configuration...", PickRun),
        MenuItem::action("Run Last", RunLast),
        MenuItem::action("Profile...", PickProfile),
        MenuItem::action("Stop", StopRun),
        MenuItem::separator(),
        MenuItem::action("Start Debugging", StartDebugging),
        MenuItem::action("Start Debugging With...", StartDebuggingWith),
        MenuItem::action("Attach to Process...", AttachToProcess),
        MenuItem::action("Stop Debugging", StopDebugging),
        MenuItem::separator(),
        MenuItem::action("Edit Run Configurations", EditRunConfigurations),
        MenuItem::action("Add Run Configuration...", AddRunConfiguration),
        MenuItem::separator(),
        MenuItem::action("Continue", DebugContinue),
        MenuItem::action("Pause", DebugPause),
        MenuItem::action("Step Over", DebugStepOver),
        MenuItem::action("Step Into", DebugStepInto),
        MenuItem::action("Step Out", DebugStepOut),
        MenuItem::separator(),
        MenuItem::action("Toggle Breakpoint", ToggleBreakpoint),
        MenuItem::submenu(menu("Edit Breakpoint", breakpoint)),
    ];
    menu("Run", items)
}

/// By this name GPUI gives the menu to macOS, which adds the open windows to it: choosing one
/// brings it to the front.
fn window() -> Menu {
    let items = vec![
        MenuItem::action("Minimise", Minimise),
        MenuItem::action("Zoom", Zoom),
    ];
    menu("Window", items)
}

fn help() -> Menu {
    let items = vec![
        MenuItem::action("xmide Repository", OpenRepository),
        MenuItem::action("Report a Problem", ReportProblem),
    ];
    menu("Help", items)
}
