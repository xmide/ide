//! Tests of what the binary wires: the application's menu and what works with no window.

use gpui::{Action, TestAppContext};

use super::*;

/// The application as it starts, before its window, with `file` as the user's settings.
fn start(file: PathBuf, cx: &mut TestAppContext) {
    cx.update(|cx| {
        xm_theme::init(cx);
        let mut registry = SettingsRegistry::default();
        xm_editor::register_settings(&mut registry).unwrap();
        xm_workspace::init_settings(registry, Some(file), cx);
        init_actions(cx);
        init_contributions(cx);
    });
}

#[test]
fn the_application_menu_has_the_settings() {
    let items = application_menu().items.into_iter();
    let items: Vec<_> = items
        .filter_map(|item| match item {
            MenuItem::Action { name, action, .. } => Some((name.to_string(), action.name())),
            _ => None,
        })
        .collect();
    let expected = [
        ("Settings...", OpenSettings.name()),
        ("Open Settings File", OpenSettingsFile.name()),
        ("Open Project Settings File", OpenProjectSettingsFile.name()),
        ("Quit xmide", Quit.name()),
    ];
    assert_eq!(items, expected.map(|(name, action)| (name.into(), action)));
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
