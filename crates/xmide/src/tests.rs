//! Tests of what the binary wires: the application's menu and what works with no window.

use gpui::{Action, Menu, MenuItem, TestAppContext};

use super::*;
use xm_workspace::{OpenProjectSettingsFile, recent_folder_label};

/// The application as it starts, before its window, with `file` as the user's settings.
fn start(file: PathBuf, cx: &mut TestAppContext) {
    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = SettingsRegistry::default();
        xm_editor::register_settings(&mut registry).unwrap();
        xm_workspace::register_terminal_settings(&mut registry).unwrap();
        xm_workspace::init_settings(registry, Some(file), cx);
        init_actions(cx);
        init_contributions(cx);
    });
}

/// The items of `menus` that do something, those of submenus too, with the menus they are in.
fn items(menus: Vec<Menu>) -> Vec<(String, Box<dyn Action>)> {
    let of_menu = |menu: Menu| {
        let within = menu.name;
        let items = menu.items.into_iter().flat_map(|item| match item {
            MenuItem::Action { name, action, .. } => vec![(name.to_string(), action)],
            MenuItem::Submenu(menu) => items(vec![menu]),
            _ => Vec::new(),
        });
        let items = items.map(move |(name, action)| (format!("{within} > {name}"), action));
        items.collect::<Vec<_>>()
    };
    menus.into_iter().flat_map(of_menu).collect()
}

#[gpui::test]
fn every_item_of_the_menus_is_a_command_of_the_palette(cx: &mut TestAppContext) {
    cx.update(|cx| {
        xm_theme::init(cx);
        init_actions(cx);
        let mut seen = Vec::new();
        for (name, action) in items(menus::menus(&[], &ThemeChoices::default())) {
            let mut commands = cx.global::<ActionRegistry>().iter();
            let command = commands.find(|command| command.build().partial_eq(&*action));
            let title = command.expect(&name).title().to_string();
            // Both say the same, but for what the menu says already ("Debug: ").
            let item = name.rsplit(" > ").next().unwrap().trim_end_matches("...");
            let same = title.contains(item) || name == "View > Command Palette...";
            assert!(same || name == "xmide > Settings...", "{name}: {title}");
            assert!(!seen.contains(&title), "{name} is there twice");
            seen.push(title);
        }
        let names: Vec<_> = menus::menus(&[], &ThemeChoices::default())
            .into_iter()
            .map(|menu| menu.name)
            .collect();
        let expected = ["xmide", "File", "Edit", "Selection", "View", "Go", "Run"];
        assert_eq!(names[..7], expected);
        assert_eq!(names[7..], ["Terminal", "Window", "Help"]);
    });
}

#[gpui::test]
fn the_keys_of_the_application_are_in_no_conflict(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_actions(cx);
        let conflicts = cx.global::<Keymap>().conflicts(cx.global());
        assert_eq!(conflicts, []);
    });
}

#[gpui::test]
fn enter_sends_a_prompt_and_makes_a_line_in_any_other_text(cx: &mut TestAppContext) {
    start(PathBuf::from("/nowhere/settings.toml"), cx);
    let first = |keys: &str, around: &[&str]| {
        let context = |it: &&str| gpui::KeyContext::parse(it).unwrap();
        let around: Vec<_> = around.iter().map(context).collect();
        let keys = [gpui::Keystroke::parse(keys).unwrap()];
        let keymap = cx.update(|cx| cx.key_bindings());
        let (bindings, _) = keymap.borrow().bindings_for_input(&keys, &around);
        bindings[0].action().boxed_clone()
    };
    let (send, line) = (xm_workspace::SendPrompt, xm_editor::Newline);
    assert!(first("enter", &["AgentPrompt", "Editor"]).partial_eq(&send));
    assert!(first("shift-enter", &["AgentPrompt", "Editor"]).partial_eq(&line));
    assert!(first("enter", &["Editor"]).partial_eq(&line));
}

#[gpui::test]
fn the_items_that_cannot_be_used_now_are_disabled(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir().join(format!("xmide-menus-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("project")).unwrap();
    start(folder.join("settings.toml"), cx);
    let window = cx.update(open_main_window);
    let disabled = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, cx| {
            // As GPUI asks for an item: the window first, then the application.
            window.activate_window();
            let mut items = items(menus::menus(&[], &ThemeChoices::default()));
            items.retain(|(_, action)| {
                !window.is_action_available(&**action, cx) && !cx.is_action_available(&**action)
            });
            let names = items.into_iter().map(|(name, _)| name);
            names.collect::<Vec<_>>()
        })
    };

    let without_tab = disabled(cx);
    for name in [
        "xmide > Open Project Settings File",
        "File > New File in Folder...",
        "File > New Folder...",
        "File > Open Recent > Clear Recent",
        "File > Reopen With...",
        "File > Save",
        "File > Save As...",
        "File > Save All",
        "File > Close Tab",
        "File > Close Folder",
        "Edit > Undo",
        "Edit > Copy",
        "Edit > Format Document",
        "Selection > Add Cursor Above",
        "Go > Go to Definition",
        "Go > Next Search Result",
        "Go > Next Tab",
        "Go > Focus Next Pane",
        "Go > Move Tab to Next Pane",
        "Run > Run Last",
        "Run > Stop",
        "Run > Stop Debugging",
        "Run > Continue",
        "Run > Pause",
        "Run > Step Over",
        "Run > Toggle Breakpoint",
        "Run > Edit Breakpoint > Edit Condition...",
    ] {
        assert!(without_tab.iter().any(|it| it == name), "{name}");
    }
    for name in [
        "View > Toggle Light/Dark Theme",
        // The Outline and the agents are always there to show.
        "View > Toggle Secondary Side Bar",
        "View > Show Outline",
        "View > Show Agents",
        "File > New File",
        "File > New Window",
        "File > Close Window",
        "File > Open File...",
        "File > Open Folder...",
        "Run > Start Debugging",
        "Terminal > New Terminal",
    ] {
        assert!(without_tab.iter().all(|it| it != name), "{name}");
    }

    // With a text, a folder, a second tab and a second pane.
    let update = |act: fn(&mut Workspace, &mut Window, &mut Context<Workspace>), cx: &mut _| {
        window.update(cx, act).unwrap();
    };
    update(|it, window, cx| it.open_untitled_tab(window, cx), cx);
    let with_tab = disabled(cx);
    let now =
        |name: &str| without_tab.iter().any(|it| it == name) && !with_tab.contains(&name.into());
    for name in [
        "File > Save",
        "File > Close Tab",
        "Edit > Undo",
        "Edit > Copy",
    ] {
        assert!(now(name), "{name}");
    }
    assert!(now("Selection > Add Cursor Above") && now("Run > Toggle Breakpoint"));
    assert!(with_tab.contains(&"Go > Next Tab".into()), "the only one");

    let project = folder.join("project");
    window
        .update(cx, |workspace, window, cx| {
            workspace.open_folder(&project, window, cx).unwrap();
            workspace.open_untitled_tab(window, cx);
            workspace.open_untitled_tab(window, cx);
            workspace.split_active_tab(xm_workspace::Direction::Right, window, cx);
        })
        .unwrap();
    let left = disabled(cx);
    for name in [
        "File > New File in Folder...",
        "Go > Focus Next Pane",
        "Go > Move Tab to Next Pane",
    ] {
        assert!(!left.contains(&name.into()), "{name}");
    }
    update(
        |it, window, cx| it.focus_adjacent_pane(true, window, cx),
        cx,
    );
    assert!(!disabled(cx).contains(&"Go > Next Tab".into()));
    let _ = std::fs::remove_dir_all(&folder);
}

#[gpui::test]
fn the_settings_open_in_a_new_window_if_there_is_none(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir().join(format!("xmide-menu-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    start(folder.join("settings.toml"), cx);
    let available = cx.update(|cx| {
        [
            cx.is_action_available(&OpenSettings),
            cx.is_action_available(&OpenSettingsFile),
            cx.is_action_available(&OpenProjectSettingsFile),
        ]
    });
    assert_eq!(available, [true, true, false]);

    // The second finds the window the first opened.
    let actions: [(Box<dyn Action>, &str); 2] = [
        (Box::new(OpenSettings), "Settings"),
        (Box::new(OpenSettingsFile), "settings.toml"),
    ];
    for (action, title) in actions {
        cx.update(|cx| cx.dispatch_action(&*action));
        cx.run_until_parked();
        let windows = cx.windows();
        assert_eq!(windows.len(), 1, "{title}");
        let window = windows[0].downcast::<Workspace>().unwrap();
        let shown = window.read_with(cx, |workspace, cx| {
            workspace.pane().read(cx).active_title().cloned()
        });
        assert_eq!(shown.unwrap().unwrap(), title);
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[gpui::test]
fn a_recent_folder_opens_from_the_menu_in_a_new_window_if_there_is_none(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir().join(format!("xmide-open-recent-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("site")).unwrap();
    let site = folder.join("site").canonicalize().unwrap();
    start(folder.join("settings.toml"), cx);
    let recent = [site.clone(), folder.join("blog")].map(xm_workspace::RecentFolder::from);
    let items = items(menus::menus(&recent, &ThemeChoices::default()));
    let names = items.iter().filter(|(name, _)| name.contains("Recent > "));
    let names: Vec<_> = names.map(|(name, _)| name.clone()).collect();
    let label = |recent: &xm_workspace::RecentFolder| {
        format!(
            "File > Open Recent > {}",
            recent_folder_label(&recent.folder)
        )
    };
    let clear = "File > Open Recent > Clear Recent".to_string();
    assert_eq!(names, [label(&recent[0]), label(&recent[1]), clear]);

    let (_, action) = items.iter().find(|(name, _)| *name == names[0]).unwrap();
    cx.update(|cx| cx.dispatch_action(&**action));
    cx.run_until_parked();
    let window = cx.windows()[0].downcast::<Workspace>().unwrap();
    let open = window.read_with(cx, |it, _| it.project_name().map(str::to_string));
    assert_eq!(open.unwrap().as_deref(), Some("site"));
    cx.update(|cx| assert_eq!(xm_workspace::RecentFolders::folders(cx), [site]));
    let _ = std::fs::remove_dir_all(&folder);
}

#[gpui::test]
fn a_new_window_has_its_own_folder(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir().join(format!("xmide-windows-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("site")).unwrap();
    std::fs::create_dir_all(folder.join("blog")).unwrap();
    start(folder.join("settings.toml"), cx);
    let first = cx.update(open_main_window);
    let open = |window: WindowHandle<Workspace>, name: &str, cx: &mut TestAppContext| {
        let opened = window.update(cx, |workspace, window, cx| {
            workspace.open_folder(folder.join(name), window, cx)
        });
        opened.unwrap().unwrap();
        cx.run_until_parked();
    };
    let name = |window: WindowHandle<Workspace>, cx: &mut TestAppContext| {
        let name = window.read_with(cx, |it, _| it.project_name().map(str::to_string));
        name.unwrap()
    };
    open(first, "site", cx);
    first
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.update(|cx| cx.dispatch_action(&NewWindow));
    cx.run_until_parked();
    let windows = cx.windows().into_iter();
    let mut windows = windows.filter_map(|window| window.downcast::<Workspace>());
    let second = windows.find(|window| *window != first).unwrap();
    assert_eq!(name(second, cx), None);
    open(second, "blog", cx);
    assert_eq!(name(first, cx).as_deref(), Some("site"));
    assert_eq!(name(second, cx).as_deref(), Some("blog"));
    let bounds = |window: WindowHandle<Workspace>, cx: &mut TestAppContext| {
        window.update(cx, |_, window, _| window.bounds()).unwrap()
    };
    let (below, size) = (bounds(second, cx), bounds(first, cx).size);
    assert_eq!(
        below.origin,
        bounds(first, cx).origin + point(px(28.0), px(28.0))
    );
    assert_eq!(below.size, size);

    cx.dispatch_action(second.into(), xm_workspace::CloseWindow);
    cx.run_until_parked();
    assert!(cx.windows() == [first.into()]);
    let _ = std::fs::remove_dir_all(&folder);
}

#[gpui::test]
fn help_opens_the_repository_and_a_new_report_without_a_window(cx: &mut TestAppContext) {
    let file = std::env::temp_dir().join(format!("xmide-help-{}", std::process::id()));
    start(file.join("settings.toml"), cx);
    let items = items(menus::menus(&[], &ThemeChoices::default()));
    for (name, url) in [
        ("Help > xmide Repository", "https://github.com/xmide/ide"),
        (
            "Help > Report a Problem",
            "https://github.com/xmide/ide/issues/new",
        ),
    ] {
        let (_, action) = items.iter().find(|(item, _)| item == name).unwrap();
        cx.update(|cx| cx.dispatch_action(&**action));
        assert_eq!(cx.opened_url().as_deref(), Some(url));
    }
    assert!(cx.windows().is_empty());
    assert!(cx.update(|cx| cx.is_action_available(&About)));
}

#[cfg(target_os = "macos")]
#[test]
fn the_menu_of_the_application_has_what_macos_expects() {
    let application = menus::menus(&[], &ThemeChoices::default()).remove(0);
    let name = |item: &MenuItem| match item {
        MenuItem::Action { name, .. } => name.to_string(),
        MenuItem::SystemMenu(menu) => menu.name.to_string(),
        MenuItem::Submenu(menu) => menu.name.to_string(),
        MenuItem::Separator => "-".to_string(),
    };
    let names: Vec<_> = application.items.iter().map(name).collect();
    assert_eq!(names[..2], ["About xmide", "-"]);
    let last = [
        "Services",
        "-",
        "Hide xmide",
        "Hide Others",
        "Show All",
        "-",
    ];
    assert_eq!(names[names.len() - 7..names.len() - 1], last);
    assert_eq!(names.last().unwrap(), "Quit xmide");
}

#[gpui::test]
fn the_themes_are_in_the_view_menu_and_one_is_chosen_there(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir().join(format!("xmide-theme-menu-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("icon-themes/Mine")).unwrap();
    std::fs::create_dir_all(folder.join("themes")).unwrap();
    std::fs::write(folder.join("icon-themes/Mine/icons.toml"), "").unwrap();
    std::fs::write(folder.join("themes/Paper.toml"), "appearance = 'light'").unwrap();
    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = SettingsRegistry::default();
        xm_workspace::register_theme_settings(&mut registry).unwrap();
        xm_workspace::init_settings(registry, Some(folder.join("settings.toml")), cx);
        xm_workspace::init_themes(Some(folder.join("themes")), cx);
        xm_workspace::init_icon_themes(Some(folder.join("icon-themes")), cx);
    });
    cx.run_until_parked();
    // The items of both submenus, and where the marks go.
    let state = |cx: &mut TestAppContext| {
        let themes = cx.update(|cx| cx.global::<ThemeChoices>().clone());
        let mut items = items(menus::menus(&[], &themes));
        items.retain(|(name, _)| name.contains("Theme > "));
        let marked = menus::in_use(&themes).map(|path| path.join(" > "));
        (items, marked)
    };
    let (items, marked) = state(cx);
    let names: Vec<_> = items.iter().map(|(name, _)| name.as_str()).collect();
    let expected = [
        "View > Theme > xmide Dark",
        "View > Theme > xmide Light",
        "View > Theme > Paper",
        "View > Theme > Create Theme from Current...",
        "View > Icon Theme > xmide Icons",
        "View > Icon Theme > Mine",
    ];
    assert_eq!(names, expected);
    assert_eq!(marked, [expected[0], expected[4]]);

    // With no window.
    for index in [2, 5] {
        cx.update(|cx| cx.dispatch_action(&*items[index].1));
        cx.run_until_parked();
    }
    assert_eq!(state(cx).1, [expected[2], expected[5]]);
    let _ = std::fs::remove_dir_all(&folder);
}
